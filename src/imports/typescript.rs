//! TypeScript imports: `import`, `export … from`, `import x = require()`, and calls to
//! `require()` and `import()` with a literal module.
//!
//! Follows ast-metrics' TypeScript adapter (internal/engine/typescript/
//! tree_sitter_typescript_adapter.go, `importsFromImportStatement` and
//! `importsFromExportStatement`; MIT). The calls are an addition.

use big_code_analysis::tree_sitter::{Node, Tree};

use super::{Declared, Exported, FileFacts, Import};
use crate::passes::{At, Visitor};

#[cfg(test)]
fn facts(tree: &Tree, code: &[u8]) -> FileFacts {
    let mut pass = Pass::new(tree, code);
    crate::passes::walk_one(tree.root_node(), &mut pass);
    pass.finish()
}

/// Reading a file's facts: [`Pass::new`] reads its top-level names, the walk its imports and
/// re-exports, and [`Pass::finish`] gives the facts.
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
            if item.kind() == "export_statement" {
                exported(item, code, &mut facts.exported);
            }
        }
        // `export { a, b as c }` without `from`: the file's own names, under their local names.
        let own: std::collections::HashSet<&str> =
            facts.declared.iter().map(|d| d.name.as_str()).collect();
        let mut more = Vec::new();
        let mut cursor = root.walk();
        for item in root.named_children(&mut cursor) {
            if item.kind() == "export_statement" && item.child_by_field_name("source").is_none() {
                let mut parts = item.walk();
                for part in item.named_children(&mut parts) {
                    if part.kind() == "export_clause" {
                        let mut specs = part.walk();
                        for spec in part.named_children(&mut specs) {
                            if let Some(name) = spec.child_by_field_name("name") {
                                let local = text(name, code);
                                if own.contains(local) {
                                    more.push(local.to_owned());
                                }
                            }
                        }
                    }
                }
            }
        }
        facts.exported.extend(more);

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
            "import_statement" => imports(node, self.code, &mut self.facts.imports),
            "export_statement" => {
                if let Some(source) = node.child_by_field_name("source") {
                    let before = self.facts.imports.len();
                    exports_from(
                        node,
                        &unquote(source, self.code),
                        self.code,
                        &mut self.facts,
                    );
                    let passed: Vec<String> = self.facts.imports[before..]
                        .iter()
                        .map(|i| i.binds.clone().unwrap_or_else(|| i.name.clone()))
                        .collect();
                    self.facts.reexports.extend(passed);
                } else {
                    passed_on(node, self.code, &mut self.facts);
                }
            }
            "call_expression" => {
                if let Some(module) = called_module(node, self.code) {
                    self.facts.imports.push(import(module, String::new()));
                }
            }
            _ => {}
        }
        true
    }
}

/// The names an `export` without a source passes on: `export { a, b as c }` (a, b, also
/// exported as a and c), and the base class of `export class Y extends X` (X).
fn passed_on(node: Node<'_>, code: &[u8], facts: &mut FileFacts) {
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        match n.kind() {
            "export_specifier" => {
                if let Some((local, name)) = specifier(n, code) {
                    facts.reexports.push(local.clone());
                    facts.exports.push(Exported {
                        name,
                        local,
                        from: None,
                    });
                }
                continue;
            }
            "extends_clause" => {
                let base = n.child_by_field_name("value").or_else(|| n.named_child(0));
                if let Some(base) = base.filter(|b| b.kind() == "identifier") {
                    facts.reexports.push(text(base, code).to_owned());
                }
                continue;
            }
            "statement_block" | "class_body" => continue,
            _ => {}
        }
        // In reverse, so they are popped in source order.
        super::push_children(n, &mut stack);
    }
}

fn import(module: String, name: String) -> Import {
    bound(module, name, None)
}

fn bound(module: String, name: String, binds: Option<String>) -> Import {
    Import::uses(module, name).binding(binds)
}

/// `import D, { a, b as c } from "m"`: one import per name (`default` for `D`); a namespace
/// or side-effect import names the whole module.
fn imports(node: Node<'_>, code: &[u8], out: &mut Vec<Import>) {
    let module = match node.child_by_field_name("source") {
        Some(source) => unquote(source, code),
        None => {
            // `import x = require("m")`
            let mut cursor = node.walk();
            let Some(clause) = node
                .named_children(&mut cursor)
                .find(|c| c.kind() == "import_require_clause")
            else {
                return;
            };
            let Some(source) = clause.child_by_field_name("source") else {
                return;
            };
            let mut inner = clause.walk();
            let binds = clause
                .named_children(&mut inner)
                .find(|c| c.kind() == "identifier")
                .map(|id| text(id, code).to_owned());
            out.push(bound(unquote(source, code), String::new(), binds));
            return;
        }
    };
    let before = out.len();
    let mut cursor = node.walk();
    for clause in node.named_children(&mut cursor) {
        if clause.kind() != "import_clause" {
            continue;
        }
        let mut inner = clause.walk();
        for part in clause.named_children(&mut inner) {
            match part.kind() {
                "identifier" => out.push(bound(
                    module.clone(),
                    "default".into(),
                    Some(text(part, code).to_owned()),
                )),
                "named_imports" => {
                    let mut specs = part.walk();
                    for spec in part.named_children(&mut specs) {
                        if let Some(name) = spec.child_by_field_name("name") {
                            let item = unquote(name, code);
                            let binds = spec
                                .child_by_field_name("alias")
                                .map(|a| text(a, code).to_owned())
                                .unwrap_or_else(|| item.clone());
                            out.push(bound(module.clone(), item, Some(binds)));
                        }
                    }
                }
                "namespace_import" => {
                    let mut ids = part.walk();
                    let binds = part
                        .named_children(&mut ids)
                        .find(|c| c.kind() == "identifier")
                        .map(|id| text(id, code).to_owned());
                    out.push(bound(module.clone(), String::new(), binds));
                }
                _ => {}
            }
        }
    }
    if out.len() == before {
        out.push(import(module, String::new()));
    }
}

/// `export { a, b as c } from "m"`, `export * as ns from "m"` (the whole module) and
/// `export * from "m"` (name `*`: every name `m` exports but `default`, re-exported). Each is
/// an import of the name from `m` and an export of it under its own name.
fn exports_from(node: Node<'_>, module: &str, code: &[u8], facts: &mut FileFacts) {
    let mut passed: Vec<(String, String)> = Vec::new();
    let mut whole = None;
    let mut cursor = node.walk();
    for part in node.named_children(&mut cursor) {
        match part.kind() {
            "namespace_export" => {
                let mut ids = part.walk();
                let name = part.named_children(&mut ids).next();
                whole = Some(name.map(|n| unquote(n, code)).unwrap_or_default());
            }
            "export_clause" => {
                let mut specs = part.walk();
                passed.extend(
                    part.named_children(&mut specs)
                        .filter_map(|spec| specifier(spec, code)),
                );
            }
            _ => {}
        }
    }
    if passed.is_empty() {
        // `export * as ns` passes on the whole module as `ns`; `export *` every name.
        let local = if whole.is_some() { "" } else { "*" };
        passed.push((local.to_owned(), whole.unwrap_or_else(|| "*".to_owned())));
    }
    for (local, name) in passed {
        facts.imports.push(import(module.to_owned(), local.clone()));
        facts.exports.push(Exported {
            name,
            local,
            from: Some(module.to_owned()),
        });
    }
}

/// The name an `export` specifier takes and the name it exports it as: `a as b` is (a, b).
fn specifier(spec: Node<'_>, code: &[u8]) -> Option<(String, String)> {
    let local = unquote(spec.child_by_field_name("name")?, code);
    let name = spec
        .child_by_field_name("alias")
        .map_or_else(|| local.clone(), |a| unquote(a, code));
    Some((local, name))
}

/// The module of `require("m")` or `import("m")`.
fn called_module(call: Node<'_>, code: &[u8]) -> Option<String> {
    let function = call.child_by_field_name("function")?;
    let is_loader = function.kind() == "import"
        || (function.kind() == "identifier" && text(function, code) == "require");
    if !is_loader {
        return None;
    }
    let first = call.child_by_field_name("arguments")?.named_child(0)?;
    (first.kind() == "string").then(|| unquote(first, code))
}

/// The names an `export` statement's own declaration declares (`export function f`,
/// `export default class C`), and `default` for a default export.
fn exported(item: Node<'_>, code: &[u8], out: &mut Vec<String>) {
    let mut names = Vec::new();
    let mut cursor = item.walk();
    let is_default = item.children(&mut cursor).any(|c| c.kind() == "default");
    if is_default || item.child_by_field_name("value").is_some() {
        out.push("default".to_owned());
    }
    if let Some(decl) = item.child_by_field_name("declaration") {
        declared(decl, code, &mut names);
    }
    out.extend(names.into_iter().map(|d| d.name));
}

/// Names a top-level statement declares.
fn declared(item: Node<'_>, code: &[u8], out: &mut Vec<Declared>) {
    let line = item.start_position().row + 1;
    match item.kind() {
        "function_declaration"
        | "generator_function_declaration"
        | "class_declaration"
        | "abstract_class_declaration"
        | "interface_declaration"
        | "type_alias_declaration"
        | "enum_declaration" => {
            if let Some(name) = item.child_by_field_name("name") {
                out.push(Declared::new(text(name, code), line));
            }
        }
        "lexical_declaration" | "variable_declaration" => {
            let mut cursor = item.walk();
            for d in item.named_children(&mut cursor) {
                if d.kind() == "variable_declarator"
                    && let Some(name) = d.child_by_field_name("name")
                    && name.kind() == "identifier"
                {
                    out.push(Declared::new(text(name, code), line));
                }
            }
        }
        "export_statement" => {
            let mut cursor = item.walk();
            let is_default = item.children(&mut cursor).any(|c| c.kind() == "default");
            if is_default || item.child_by_field_name("value").is_some() {
                out.push(Declared::new("default", line));
            }
            if let Some(decl) = item.child_by_field_name("declaration") {
                declared(decl, code, out);
            }
        }
        _ => {}
    }
}

fn text<'a>(node: Node<'_>, code: &'a [u8]) -> &'a str {
    node.utf8_text(code).unwrap_or("")
}

fn unquote(node: Node<'_>, code: &[u8]) -> String {
    let t = text(node, code);
    t.trim_matches(|c| c == '"' || c == '\'' || c == '`')
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use big_code_analysis::LANG;
    use big_code_analysis::tree_sitter::Parser;

    #[test]
    fn exported_names() {
        let f = facts_of(
            "export function a() {}\nfunction b() {}\nconst c = 1;\nexport { c };\nexport default class D {}\nexport { x } from './x';\n",
        );
        assert_eq!(f.exported, ["a", "default", "D", "c"]);
    }

    fn facts_of(code: &str) -> FileFacts {
        let mut parser = Parser::new();
        parser
            .set_language(&LANG::Typescript.tree_sitter_language().unwrap())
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
    fn import_forms() {
        assert_eq!(
            imports_of(
                "import D, { a, b as c } from './m';\nimport * as ns from \"pkg\";\nimport './side';\nimport type { T } from '@scope/x/y';\nimport fs = require('fs');\n"
            ),
            [
                pair("./m", "default"),
                pair("./m", "a"),
                pair("./m", "b"),
                pair("pkg", ""),
                pair("./side", ""),
                pair("@scope/x/y", "T"),
                pair("fs", ""),
            ]
        );
    }

    #[test]
    fn names_passed_on() {
        let f = facts_of(
            "import { Card } from './card.js';\nimport { Base } from './base.js';\nimport { x } from './x.js';\ncustomElements.define('c', Card);\nexport { Card };\nexport class MdThing extends Base {\n  static styles = [x];\n}\nexport { y } from './y.js';\n",
        );
        for n in ["Card", "Base", "y"] {
            assert!(
                f.reexports.iter().any(|r| r == n),
                "{n} in {:?}",
                f.reexports
            );
        }
        assert!(!f.reexports.iter().any(|r| r == "x"));
    }

    #[test]
    fn re_exports() {
        assert_eq!(
            imports_of(
                "export { a, b as c } from './x';\nexport * from './y';\nexport * as ns from './w';\nexport const z = 1;\n"
            ),
            [
                pair("./x", "a"),
                pair("./x", "b"),
                pair("./y", "*"),
                pair("./w", "")
            ]
        );
    }

    #[test]
    fn exports_record_the_name_they_export() {
        let f = facts_of(
            "import D from './d';\nimport { a } from './a';\nexport { D as dee, a };\nexport { default as pear, b as c } from './x';\nexport * from './y';\nexport * as ns from './w';\n",
        );
        let exports: Vec<(&str, &str, Option<&str>)> = f
            .exports
            .iter()
            .map(|e| (e.name.as_str(), e.local.as_str(), e.from.as_deref()))
            .collect();
        assert_eq!(
            exports,
            [
                ("dee", "D", None),
                ("a", "a", None),
                ("pear", "default", Some("./x")),
                ("c", "b", Some("./x")),
                ("*", "*", Some("./y")),
                ("ns", "", Some("./w")),
            ]
        );
    }

    #[test]
    fn require_and_dynamic_import() {
        assert_eq!(
            imports_of(
                "const a = require('./a');\nasync function f() { await import('./b'); }\nrequire(name);\n"
            ),
            [pair("./a", ""), pair("./b", "")]
        );
    }

    #[test]
    fn top_level_declarations() {
        let f = facts_of(
            "export function f() {}\nclass C {}\nexport interface I {}\ntype T = 1;\nexport const a = 1, b = 2;\nenum E {}\nexport default 3;\n",
        );
        let names =
            |f: &FileFacts| -> Vec<String> { f.declared.iter().map(|d| d.name.clone()).collect() };
        assert_eq!(names(&f), ["f", "C", "I", "T", "a", "b", "E", "default"]);
        let g = facts_of("export default function A() {}\nexport default class K {}\n");
        assert_eq!(names(&g), ["default", "A", "default", "K"]);
        assert_eq!(g.declared[3].line, 2);
    }

    #[test]
    fn imports_bind_names() {
        let f = facts_of(
            "import D, { a, b as c } from './m';\nimport * as ns from 'p';\nimport './side';\nimport fs = require('fs');\n",
        );
        let binds: Vec<Option<&str>> = f.imports.iter().map(|i| i.binds.as_deref()).collect();
        assert_eq!(
            binds,
            [
                Some("D"),
                Some("a"),
                Some("c"),
                Some("ns"),
                None,
                Some("fs")
            ]
        );
    }
}
