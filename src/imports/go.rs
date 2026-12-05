//! Go `import` declarations.
//!
//! Follows ast-metrics' Go adapter (internal/engine/golang/tree_sitter_go_adapter.go,
//! `Imports`; MIT), reading the grammar's `path` field.

use big_code_analysis::tree_sitter::{Node, Tree};

use super::{Declared, FileFacts, Import, ImportKind};

pub fn facts(tree: &Tree, code: &[u8]) -> FileFacts {
    let mut facts = FileFacts {
        excluded: build_ignored(code),
        ..FileFacts::default()
    };
    let root = tree.root_node();
    let mut cursor = root.walk();
    for item in root.named_children(&mut cursor) {
        declared(item, code, &mut facts.declared);
    }
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if node.kind() == "import_spec" {
            if let Some(path) = node.child_by_field_name("path") {
                let module = path
                    .utf8_text(code)
                    .unwrap_or("")
                    .trim_matches(|c| c == '"' || c == '`')
                    .to_owned();
                if !module.is_empty() {
                    let alias = node
                        .child_by_field_name("name")
                        .and_then(|n| n.utf8_text(code).ok())
                        .map(str::to_owned);
                    let binds = match alias.as_deref() {
                        Some("_") | Some(".") => None,
                        Some(a) => Some(a.to_owned()),
                        None => package_name(&module),
                    };
                    facts.imports.push(Import {
                        module,
                        name: String::new(),
                        kind: ImportKind::Use,
                        file: None,
                        binds,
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

/// The name a package is used by when imported without an alias: the last element of its
/// path, past a major-version suffix (`/v2`) and a gopkg.in version (`yaml.v3`).
fn package_name(path: &str) -> Option<String> {
    let mut parts = path.rsplit('/');
    let mut last = parts.next()?;
    let is_version =
        |s: &str| s.len() > 1 && s.starts_with('v') && s[1..].chars().all(|c| c.is_ascii_digit());
    if is_version(last) {
        last = parts.next()?;
    }
    let last = match last.rsplit_once(".v") {
        Some((name, v)) if v.chars().all(|c| c.is_ascii_digit()) => name,
        _ => last,
    };
    Some(last.replace('-', "_"))
}

/// Names a top-level declaration introduces: functions, types, constants and variables.
fn declared(item: Node<'_>, code: &[u8], out: &mut Vec<Declared>) {
    let line = item.start_position().row + 1;
    let name_of = |n: Node<'_>| n.utf8_text(code).unwrap_or("").to_owned();
    match item.kind() {
        "function_declaration" => {
            if let Some(name) = item.child_by_field_name("name") {
                out.push(Declared::new(name_of(name), line));
            }
        }
        "type_declaration" | "const_declaration" | "var_declaration" => {
            let mut stack = vec![item];
            while let Some(node) = stack.pop() {
                match node.kind() {
                    "type_spec" | "type_alias" | "const_spec" | "var_spec" => {
                        let mut cursor = node.walk();
                        for name in node
                            .children_by_field_name("name", &mut cursor)
                            .filter(|n| n.is_named())
                        {
                            out.push(Declared::new(name_of(name), name.start_position().row + 1));
                        }
                    }
                    _ => push_children(node, &mut stack),
                }
            }
        }
        _ => {}
    }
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
    fn package_names() {
        assert_eq!(package_name("fmt").as_deref(), Some("fmt"));
        assert_eq!(package_name("net/http").as_deref(), Some("http"));
        assert_eq!(package_name("github.com/a/b/v2").as_deref(), Some("b"));
        assert_eq!(package_name("gopkg.in/yaml.v3").as_deref(), Some("yaml"));
    }

    #[test]
    fn declarations() {
        let code = "package m\n\nfunc F() {}\n\ntype (\n\tA struct{}\n\tB = A\n)\n\nconst C, D = 1, 2\n\nvar E int\n\nfunc (a A) M() {}\n";
        let mut parser = Parser::new();
        parser
            .set_language(&LANG::Go.tree_sitter_language().unwrap())
            .unwrap();
        let tree = parser.parse(code, None).unwrap();
        let f = facts(&tree, code.as_bytes());
        let names: Vec<&str> = f.declared.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["F", "A", "B", "C", "D", "E"]);
        assert_eq!(f.declared[1].line, 6);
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
