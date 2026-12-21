//! How much of a function's vocabulary comes from other files, and how far away the
//! definitions it uses from its own file are.
//!
//! No studied tool measures these (see the research notes): they stand in for the
//! "definition-to-usage span" and "external symbol ratio" of the metrics reference. Both are
//! read from the syntax tree, without type information:
//!
//! - a function's *imported names* are the distinct names it uses that an import of its file
//!   binds (`B` for `use a::B`, `np` for `import numpy as np`, `http` for Go's `net/http`);
//! - its *local names* are the distinct names it uses that its file declares at top level;
//! - *external ratio* is imported / (imported + local);
//! - *definition span* is the mean distance in lines from the function to the top-level
//!   definitions of the local names it uses.
//!
//! A use is an identifier in an expression or type, not a member name (`x.attr`, `a::b`'s
//! `b`), not the name a definition gives, and not inside an import. Locals and parameters
//! that shadow a file-level name are counted as that name: a rare case, accepted for a
//! single pass with no scope analysis.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use big_code_analysis::tree_sitter::{Node, Tree};

use crate::imports::FileFacts;
use crate::lang::Language;
use crate::passes::{At, Visitor};

/// Identifier node kinds that can be uses, per language.
fn use_kinds(language: Language) -> &'static [&'static str] {
    match language {
        Language::Python => &["identifier"],
        Language::TypeScript | Language::JavaScript | Language::Rust => {
            &["identifier", "type_identifier"]
        }
        Language::Go => &["identifier", "type_identifier", "package_identifier"],
    }
}

/// Node kinds whose identifiers aren't uses: imports and package clauses.
fn skipped(language: Language, node: Node<'_>) -> bool {
    match language {
        Language::Python => matches!(
            node.kind(),
            "import_statement" | "import_from_statement" | "future_import_statement"
        ),
        Language::TypeScript | Language::JavaScript => {
            node.kind() == "import_statement"
                || (node.kind() == "export_statement"
                    && node.child_by_field_name("source").is_some())
        }
        Language::Rust => {
            node.kind() == "use_declaration"
                || (node.kind() == "mod_item" && node.child_by_field_name("body").is_none())
        }
        Language::Go => matches!(node.kind(), "import_declaration" | "package_clause"),
    }
}

/// Whether an identifier names something rather than using it: the name a definition gives,
/// a keyword argument's name, or the member in `x.attr`.
///
/// Grammars put a definition's name in a `name` field, and also the tail of a path (`a::b`,
/// `pkg.T`); both are skipped. A few nodes use `name` for a use instead, and are kept: a
/// generic type's base (`Promise<T>`), a JSX element's tag (`<Button />`) and a Rust struct
/// literal's type (`Ledger { .. }`).
fn is_definition_or_member(node: Node<'_>, parent: Option<Node<'_>>) -> bool {
    let Some(parent) = parent else {
        return false;
    };
    let is_field = |field: &str| parent.child_by_field_name(field) == Some(node);
    let name_is_a_use = matches!(
        parent.kind(),
        "generic_type"
            | "jsx_opening_element"
            | "jsx_closing_element"
            | "jsx_self_closing_element"
            | "struct_expression"
    );
    (is_field("name") && !name_is_a_use) || (parent.kind() == "attribute" && is_field("attribute"))
}

/// Every use in a file, as (line, name), sorted by line. Lines are 1-based.
pub fn uses(language: Language, tree: &Tree, code: &[u8]) -> Vec<(usize, String)> {
    let mut pass = Uses::new(language, code);
    crate::passes::walk_one(tree.root_node(), &mut pass);
    pass.finish()
}

/// The pass behind [`uses`], for the combined walk.
pub struct Uses<'a> {
    language: Language,
    code: &'a [u8],
    kinds: &'static [&'static str],
    out: Vec<(usize, String)>,
}

impl<'a> Uses<'a> {
    pub fn new(language: Language, code: &'a [u8]) -> Self {
        Uses {
            language,
            code,
            kinds: use_kinds(language),
            out: Vec::new(),
        }
    }

    pub fn finish(mut self) -> Vec<(usize, String)> {
        self.out.sort();
        self.out
    }
}

impl<'t> Visitor<'t> for Uses<'_> {
    fn enter(&mut self, at: &At<'t>) -> bool {
        let node = at.node;
        if skipped(self.language, node) {
            return false;
        }
        if self.kinds.contains(&node.kind()) {
            if !is_definition_or_member(node, at.parent)
                && let Ok(name) = node.utf8_text(self.code)
            {
                self.out
                    .push((node.start_position().row + 1, name.to_owned()));
            }
            return false;
        }
        true
    }
}

/// A function's locality: how many names it takes from imports and from elsewhere in its file,
/// and how far away those definitions are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Locality {
    pub imported_names: usize,
    pub local_names: usize,
    pub external_ratio: Option<f64>,
    pub definition_span: Option<f64>,
}

/// A file's names: what its imports bind, where it declares its items, and where it uses
/// names; asked for the locality of any span of lines.
pub struct Names<'a> {
    uses: &'a [(usize, String)],
    imported: HashSet<&'a str>,
    declared: BTreeMap<&'a str, usize>,
}

impl<'a> Names<'a> {
    /// `uses` sorted by line, as `uses` returns them.
    pub fn new(uses: &'a [(usize, String)], facts: &'a FileFacts) -> Self {
        let imported = facts
            .imports
            .iter()
            .filter_map(|i| i.binds.as_deref())
            .collect();
        // A name declared twice (overloads, redefinitions) is placed at its first declaration.
        let mut declared = BTreeMap::new();
        for d in &facts.declared {
            declared.entry(d.name.as_str()).or_insert(d.line);
        }
        Names {
            uses,
            imported,
            declared,
        }
    }

    /// The locality of the function on lines `start_line..=end_line`.
    pub fn of(&self, start_line: usize, end_line: usize) -> Locality {
        let start = self.uses.partition_point(|(line, _)| *line < start_line);
        let end = self.uses.partition_point(|(line, _)| *line <= end_line);
        let mut ext = BTreeSet::new();
        let mut local = BTreeMap::new();
        for (_, name) in &self.uses[start..end] {
            let name = name.as_str();
            if let Some(&line) = self.declared.get(name) {
                // The function's own name, or a definition nested inside it, is no distance.
                if line < start_line || line > end_line {
                    local.insert(name, line);
                }
            } else if self.imported.contains(name) {
                ext.insert(name);
            }
        }
        let total = ext.len() + local.len();
        let distance = |line: usize| {
            if line < start_line {
                start_line - line
            } else {
                line - end_line
            }
        };
        Locality {
            imported_names: ext.len(),
            local_names: local.len(),
            external_ratio: (total > 0).then(|| ext.len() as f64 / total as f64),
            definition_span: (!local.is_empty()).then(|| {
                local.values().map(|&l| distance(l) as f64).sum::<f64>() / local.len() as f64
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use big_code_analysis::tree_sitter::Parser;

    use super::*;

    /// A file's names, from `code` read as the language `path` names.
    struct File {
        uses: Vec<(usize, String)>,
        facts: FileFacts,
    }

    fn parse(path: &str, code: &str) -> File {
        let (language, grammar) = Language::of(Path::new(path)).unwrap();
        let mut parser = Parser::new();
        parser
            .set_language(&grammar.tree_sitter_language().unwrap())
            .unwrap();
        let tree = parser.parse(code, None).unwrap();
        File {
            uses: uses(language, &tree, code.as_bytes()),
            facts: crate::imports::facts(language, &tree, code.as_bytes()),
        }
    }

    /// The locality of the function on `lines`.
    fn function(f: &File, lines: (usize, usize)) -> Locality {
        Names::new(&f.uses, &f.facts).of(lines.0, lines.1)
    }

    #[test]
    fn python() {
        let f = parse(
            "m.py",
            "import numpy as np\nfrom os import path\n\nLIMIT = 3\n\n\ndef helper(x):\n    return x\n\n\ndef work(v):\n    a = np.array(v)\n    b = path.join(a)\n    return helper(b) + LIMIT + v.size\n",
        );
        let work = function(&f, (11, 14));
        // np, path imported; helper (line 7) and LIMIT (line 4) local. `size` is a member.
        assert_eq!((work.imported_names, work.local_names), (2, 2));
        assert_eq!(work.external_ratio, Some(0.5));
        // work starts on line 11: helper is 4 lines up, LIMIT 7.
        assert_eq!(work.definition_span, Some(5.5));
        // A function using nothing from outside has no ratio.
        assert_eq!(function(&f, (7, 8)).external_ratio, None);
    }

    #[test]
    fn typescript() {
        let f = parse(
            "m.ts",
            "import { a, b as c } from './x';\nimport * as ns from 'y';\n\ntype T = number;\n\nexport function run(v: T): T {\n  return a(v) + c(v) + ns.k + v;\n}\n",
        );
        let run = function(&f, (6, 8));
        assert_eq!((run.imported_names, run.local_names), (3, 1));
        assert_eq!(run.external_ratio, Some(0.75));
        assert_eq!(run.definition_span, Some(2.0));
    }

    #[test]
    fn tsx_generics_and_elements() {
        let f = parse(
            "m.tsx",
            "import { Button } from './b';\nimport type { User } from './u';\n\nexport function View(): Promise<User> {\n  return render(<Button label=\"x\" />);\n}\n",
        );
        let view = function(&f, (4, 6));
        // User inside Promise<…>, and the <Button /> tag, are uses of imported names.
        assert_eq!(view.imported_names, 2);
    }

    #[test]
    fn rust() {
        let f = parse(
            "m.rs",
            "use std::collections::HashMap;\nuse crate::store::{Ledger, open, Config};\n\nstruct Local;\n\nfn work() -> HashMap<u8, Local> {\n    let l: Ledger = open();\n    let _ = l.field;\n    let _ = Config { depth: 1 };\n    crate::other::thing();\n    HashMap::new()\n}\n",
        );
        let work = function(&f, (6, 12));
        // HashMap, Ledger, open and Config (a struct literal) imported; `thing` is the end of a
        // path, not a use. Local is local.
        assert_eq!((work.imported_names, work.local_names), (4, 1));
        assert_eq!(work.definition_span, Some(2.0));
    }

    #[test]
    fn go() {
        let f = parse(
            "m.go",
            "package m\n\nimport (\n\t\"fmt\"\n\tst \"example.com/x/store\"\n)\n\ntype Local struct{}\n\nfunc Work() Local {\n\tfmt.Println(st.Open())\n\treturn Local{}\n}\n",
        );
        let work = function(&f, (10, 13));
        assert_eq!((work.imported_names, work.local_names), (2, 1));
        assert_eq!(work.external_ratio, Some(2.0 / 3.0));
        assert_eq!(work.definition_span, Some(2.0));
    }
}
