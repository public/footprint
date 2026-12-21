//! Python `import` and `from … import` statements.
//!
//! Follows ast-metrics' Python adapter (internal/engine/python/tree_sitter_python_adapter.go,
//! `importsFromImportStatement` and `importsFromImportFromStatement`; MIT), reading the
//! grammar's `module_name` and `name` fields instead of scanning tokens.

use big_code_analysis::tree_sitter::{Node, Tree};

use super::{Declared, FileFacts, Import};
use crate::passes::{At, Visitor};

#[cfg(test)]
fn facts(tree: &Tree, code: &[u8]) -> FileFacts {
    let mut pass = Pass::new(tree, code);
    crate::passes::walk_one(tree.root_node(), &mut pass);
    pass.finish()
}

/// Reading a file's facts: [`Pass::new`] reads its top-level names, the walk its imports, and
/// [`Pass::finish`] gives the facts.
pub struct Pass<'a> {
    code: &'a [u8],
    facts: FileFacts,
}

impl<'a> Pass<'a> {
    pub fn new(tree: &Tree, code: &'a [u8]) -> Self {
        let root = tree.root_node();
        let mut facts = FileFacts::default();

        let mut cursor = root.walk();
        for item in root.named_children(&mut cursor) {
            declared(item, code, &mut facts.declared);
        }
        // A leading `_` marks a name private by convention.
        facts.exported = facts
            .declared
            .iter()
            .filter(|d| !d.name.starts_with('_'))
            .map(|d| d.name.clone())
            .collect();

        Pass { code, facts }
    }

    /// What the file exports, known before the walk.
    pub fn exported(&self) -> &[String] {
        &self.facts.exported
    }

    pub fn finish(mut self) -> FileFacts {
        let mut seen = std::collections::HashSet::new();
        self.facts
            .imports
            .retain(|i| seen.insert((i.module.clone(), i.name.clone())));
        self.facts
    }
}

impl<'t> Visitor<'t> for Pass<'_> {
    fn enter(&mut self, at: &At<'t>) -> bool {
        let node = at.node;
        if !node.is_named() {
            return false;
        }
        match node.kind() {
            "import_statement" => {
                for name in field_nodes(node, "name") {
                    let module = module_of(name, self.code);
                    // `import a.b` binds `a`; `import a.b as c` binds `c`.
                    let binds = alias_of(name, self.code)
                        .or_else(|| module.split('.').next().map(str::to_owned));
                    self.facts
                        .imports
                        .push(import(module, String::new(), binds));
                }
                return false;
            }
            "import_from_statement" => {
                let module = node
                    .child_by_field_name("module_name")
                    .map(|m| text(m, self.code).replace(char::is_whitespace, ""))
                    .unwrap_or_default();
                let names = field_nodes(node, "name");
                if names.is_empty() {
                    // `from m import *`
                    self.facts
                        .imports
                        .push(import(module.clone(), String::new(), None));
                }
                for name in names {
                    let item = module_of(name, self.code);
                    let binds = alias_of(name, self.code).or_else(|| Some(item.clone()));
                    self.facts.imports.push(import(module.clone(), item, binds));
                }
                return false;
            }
            // `from __future__ import …` names no code.
            "future_import_statement" => return false,
            // A `from m import …` the parser couldn't read, such as one whose names are in
            // another encoding than UTF-8 (PEP 263): it still uses `m`.
            "ERROR" => {
                if let Some(module) = unreadable_from(node, self.code) {
                    self.facts.imports.push(import(module, String::new(), None));
                }
            }
            _ => {}
        }
        true
    }
}

/// The module of an unparsed `from m import …`: an error node starting with `from`, then
/// the module.
fn unreadable_from(node: Node<'_>, code: &[u8]) -> Option<String> {
    let mut cursor = node.walk();
    let mut children = node.children(&mut cursor);
    let first = children.next()?;
    let module = children.next()?;
    let names = children.next()?;
    (first.kind() == "from"
        && matches!(module.kind(), "dotted_name" | "relative_import")
        && names.kind() == "import")
        .then(|| text(module, code).replace(char::is_whitespace, ""))
}

fn import(module: String, name: String, binds: Option<String>) -> Import {
    Import::uses(module, name).binding(binds)
}

fn field_nodes<'t>(node: Node<'t>, field: &str) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.children_by_field_name(field, &mut cursor).collect()
}

/// The `as` alias of an import, if it has one.
fn alias_of(name: Node<'_>, code: &[u8]) -> Option<String> {
    (name.kind() == "aliased_import")
        .then(|| name.child_by_field_name("alias"))
        .flatten()
        .map(|a| text(a, code).to_owned())
}

/// The dotted name an import names, without its `as` alias.
fn module_of(name: Node<'_>, code: &[u8]) -> String {
    let name = if name.kind() == "aliased_import" {
        name.child_by_field_name("name").unwrap_or(name)
    } else {
        name
    };
    text(name, code).replace(char::is_whitespace, "")
}

/// Names a top-level statement defines: functions, classes and assigned variables.
fn declared(item: Node<'_>, code: &[u8], out: &mut Vec<Declared>) {
    let line = item.start_position().row + 1;
    match item.kind() {
        "function_definition" | "class_definition" => {
            if let Some(name) = item.child_by_field_name("name") {
                out.push(Declared::new(text(name, code), line));
            }
        }
        "decorated_definition" => {
            if let Some(def) = item.child_by_field_name("definition") {
                declared(def, code, out);
            }
        }
        "expression_statement" => {
            let mut cursor = item.walk();
            for assign in item.named_children(&mut cursor) {
                if assign.kind() == "assignment"
                    && let Some(left) = assign.child_by_field_name("left")
                    && left.kind() == "identifier"
                {
                    out.push(Declared::new(text(left, code), line));
                }
            }
        }
        _ => {}
    }
}

fn text<'a>(node: Node<'_>, code: &'a [u8]) -> &'a str {
    node.utf8_text(code).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;
    use big_code_analysis::LANG;
    use big_code_analysis::tree_sitter::Parser;

    #[test]
    fn exported_names_are_those_without_an_underscore() {
        let f = facts_of("def a(): pass\ndef _b(): pass\nclass C: pass\n_d = 1\nE = 2\n");
        assert_eq!(f.exported, ["a", "C", "E"]);
    }

    fn facts_of(code: &str) -> FileFacts {
        let mut parser = Parser::new();
        parser
            .set_language(&LANG::Python.tree_sitter_language().unwrap())
            .unwrap();
        let tree = parser.parse(code, None).unwrap();
        facts(&tree, code.as_bytes())
    }

    fn imports_of(code: &str) -> Vec<(String, String)> {
        facts_of(code)
            .imports
            .into_iter()
            .map(|i| (i.module, i.name))
            .collect()
    }

    fn pair(m: &str, n: &str) -> (String, String) {
        (m.to_owned(), n.to_owned())
    }

    #[test]
    fn unreadable_names() {
        let code: &[u8] = b"# -*- coding: shift_jis -*-\nfrom .imported import \x83\xce\n";
        let mut parser = Parser::new();
        parser
            .set_language(&LANG::Python.tree_sitter_language().unwrap())
            .unwrap();
        let tree = parser.parse(code, None).unwrap();
        let imports: Vec<(String, String)> = facts(&tree, code)
            .imports
            .into_iter()
            .map(|i| (i.module, i.name))
            .collect();
        assert_eq!(imports, [pair(".imported", "")]);
    }

    #[test]
    fn plain_imports() {
        assert_eq!(
            imports_of("import os\nimport a.b as c, d\n"),
            [pair("os", ""), pair("a.b", ""), pair("d", "")]
        );
    }

    #[test]
    fn from_imports() {
        assert_eq!(
            imports_of("from a.b import C, d as e\nfrom . import sib\nfrom ..pkg.mod import *\n"),
            [
                pair("a.b", "C"),
                pair("a.b", "d"),
                pair(".", "sib"),
                pair("..pkg.mod", ""),
            ]
        );
    }

    #[test]
    fn parenthesised_and_nested_imports() {
        assert_eq!(
            imports_of("from x import (\n    A,\n    B,\n)\ndef f():\n    import y\n"),
            [pair("x", "A"), pair("x", "B"), pair("y", "")]
        );
    }

    #[test]
    fn future_imports_are_not_code() {
        assert!(imports_of("from __future__ import annotations\n").is_empty());
    }

    #[test]
    fn top_level_declarations() {
        let f =
            facts_of("import os\nX = 1\ndef f(): pass\n@dec\nclass C: pass\nif True:\n    Y = 2\n");
        let names: Vec<&str> = f.declared.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["X", "f", "C"]);
        assert_eq!(f.declared[2].line, 5);
    }

    #[test]
    fn imports_bind_names() {
        let f = facts_of("import a.b\nimport c.d as e\nfrom m import n, o as p\nfrom q import *\n");
        let binds: Vec<Option<&str>> = f.imports.iter().map(|i| i.binds.as_deref()).collect();
        assert_eq!(binds, [Some("a"), Some("e"), Some("n"), Some("p"), None]);
    }
}
