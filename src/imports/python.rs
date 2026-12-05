//! Python `import` and `from … import` statements.
//!
//! Follows ast-metrics' Python adapter (internal/engine/python/tree_sitter_python_adapter.go,
//! `importsFromImportStatement` and `importsFromImportFromStatement`; MIT), reading the
//! grammar's `module_name` and `name` fields instead of scanning tokens.

use big_code_analysis::tree_sitter::{Node, Tree};

use super::{FileFacts, Import, ImportKind};

pub fn facts(tree: &Tree, code: &[u8]) -> FileFacts {
    let root = tree.root_node();
    let mut facts = FileFacts::default();

    let mut cursor = root.walk();
    for item in root.named_children(&mut cursor) {
        declared(item, code, &mut facts.declared);
    }

    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "import_statement" => {
                for name in field_nodes(node, "name") {
                    facts
                        .imports
                        .push(import(module_of(name, code), String::new()));
                }
                continue;
            }
            "import_from_statement" => {
                let module = node
                    .child_by_field_name("module_name")
                    .map(|m| text(m, code).replace(char::is_whitespace, ""))
                    .unwrap_or_default();
                let names = field_nodes(node, "name");
                if names.is_empty() {
                    // `from m import *`
                    facts.imports.push(import(module.clone(), String::new()));
                }
                for name in names {
                    facts
                        .imports
                        .push(import(module.clone(), module_of(name, code)));
                }
                continue;
            }
            // `from __future__ import …` names no code.
            "future_import_statement" => continue,
            _ => {}
        }
        for i in (0..node.named_child_count() as u32).rev() {
            if let Some(child) = node.named_child(i) {
                stack.push(child);
            }
        }
    }

    let mut seen = std::collections::HashSet::new();
    facts
        .imports
        .retain(|i| seen.insert((i.module.clone(), i.name.clone())));
    facts
}

fn import(module: String, name: String) -> Import {
    Import {
        module,
        name,
        kind: ImportKind::Use,
        file: None,
    }
}

fn field_nodes<'t>(node: Node<'t>, field: &str) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.children_by_field_name(field, &mut cursor).collect()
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
fn declared(item: Node<'_>, code: &[u8], out: &mut Vec<String>) {
    match item.kind() {
        "function_definition" | "class_definition" => {
            if let Some(name) = item.child_by_field_name("name") {
                out.push(text(name, code).to_owned());
            }
        }
        "decorated_definition" => {
            if let Some(def) = item.child_by_field_name("definition") {
                declared(def, code, out);
            }
        }
        "expression_statement" => {
            for i in 0..item.named_child_count() as u32 {
                if let Some(assign) = item.named_child(i)
                    && assign.kind() == "assignment"
                    && let Some(left) = assign.child_by_field_name("left")
                    && left.kind() == "identifier"
                {
                    out.push(text(left, code).to_owned());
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
        assert_eq!(f.declared, ["X", "f", "C"]);
    }
}
