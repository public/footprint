//! Go `import` declarations.
//!
//! Follows ast-metrics' Go adapter (internal/engine/golang/tree_sitter_go_adapter.go,
//! `Imports`; MIT), reading the grammar's `path` field.

use big_code_analysis::tree_sitter::{Node, Tree};

use super::{FileFacts, Import, ImportKind};

pub fn facts(tree: &Tree, code: &[u8]) -> FileFacts {
    let mut facts = FileFacts {
        excluded: build_ignored(code),
        ..FileFacts::default()
    };
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        if node.kind() == "import_spec" {
            if let Some(path) = node.child_by_field_name("path") {
                let module = path
                    .utf8_text(code)
                    .unwrap_or("")
                    .trim_matches(|c| c == '"' || c == '`')
                    .to_owned();
                if !module.is_empty() {
                    facts.imports.push(Import {
                        module,
                        name: String::new(),
                        kind: ImportKind::Use,
                        file: None,
                    });
                }
            }
            continue;
        }
        push_children(node, &mut stack);
    }
    facts
}

/// Whether a build constraint before the package clause excludes the file from every build
/// (`//go:build ignore`, or the older `// +build ignore`), as generator scripts have.
fn build_ignored(code: &[u8]) -> bool {
    let text = String::from_utf8_lossy(code);
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("package ") {
            return false;
        }
        if let Some(expr) = line.strip_prefix("//go:build ") {
            return expr.trim() == "ignore";
        }
        if let Some(expr) = line.strip_prefix("// +build ") {
            return expr.split_whitespace().any(|t| t == "ignore");
        }
    }
    false
}

fn push_children<'t>(node: Node<'t>, stack: &mut Vec<Node<'t>>) {
    for i in (0..node.named_child_count() as u32).rev() {
        if let Some(child) = node.named_child(i) {
            stack.push(child);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use big_code_analysis::LANG;
    use big_code_analysis::tree_sitter::Parser;

    #[test]
    fn single_grouped_aliased_and_raw_imports() {
        let code = "package m\n\nimport \"fmt\"\n\nimport (\n\tst \"example.com/x/store\"\n\t_ \"embed\"\n\t. `strings`\n)\n";
        let mut parser = Parser::new();
        parser
            .set_language(&LANG::Go.tree_sitter_language().unwrap())
            .unwrap();
        let tree = parser.parse(code, None).unwrap();
        let modules: Vec<String> = facts(&tree, code.as_bytes())
            .imports
            .into_iter()
            .map(|i| i.module)
            .collect();
        assert_eq!(modules, ["fmt", "example.com/x/store", "embed", "strings"]);
    }

    #[test]
    fn ignore_build_constraints() {
        assert!(build_ignored(
            b"// Copyright\n\n//go:build ignore\n\npackage main\n"
        ));
        assert!(build_ignored(b"// +build ignore\n\npackage main\n"));
        assert!(!build_ignored(b"//go:build linux\n\npackage x\n"));
        assert!(!build_ignored(b"package x\n\n//go:build ignore\n"));
    }
}
