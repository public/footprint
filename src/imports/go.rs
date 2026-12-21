//! Go `import` declarations.
//!
//! Follows ast-metrics' Go adapter (internal/engine/golang/tree_sitter_go_adapter.go,
//! `Imports`; MIT), reading the grammar's `path` field.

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
        let mut facts = FileFacts {
            excluded: build_ignored(code),
            ..FileFacts::default()
        };
        let root = tree.root_node();
        let mut cursor = root.walk();
        for item in root.named_children(&mut cursor) {
            declared(item, code, &mut facts.declared);
        }
        // An identifier starting with a capital letter is exported from its package.
        facts.exported = facts
            .declared
            .iter()
            .filter(|d| d.name.chars().next().is_some_and(char::is_uppercase))
            .map(|d| d.name.clone())
            .collect();
        Pass { code, facts }
    }

    /// What the file exports, known before the walk.
    pub fn exported(&self) -> &[String] {
        &self.facts.exported
    }

    pub fn finish(self) -> FileFacts {
        self.facts
    }
}

impl<'t> Visitor<'t> for Pass<'_> {
    fn enter(&mut self, at: &At<'t>) -> bool {
        let node = at.node;
        if !node.is_named() {
            return false;
        }
        if node.kind() == "import_spec" {
            if let Some(path) = node.child_by_field_name("path") {
                let module = path
                    .utf8_text(self.code)
                    .unwrap_or("")
                    .trim_matches(|c| c == '"' || c == '`')
                    .to_owned();
                if !module.is_empty() {
                    let alias = node
                        .child_by_field_name("name")
                        .and_then(|n| n.utf8_text(self.code).ok())
                        .map(str::to_owned);
                    let binds = match alias.as_deref() {
                        Some("_") | Some(".") => None,
                        Some(a) => Some(a.to_owned()),
                        None => package_name(&module),
                    };
                    self.facts
                        .imports
                        .push(Import::uses(module, "").binding(binds));
                }
            }
            return false;
        }
        true
    }
}

/// Whether a build constraint before the package clause keeps the file out of every build:
/// it can't hold without the `ignore` tag, as generator scripts have (`//go:build ignore`,
/// `//go:build ignore && linux`, or the older `// +build ignore`).
fn build_ignored(code: &[u8]) -> bool {
    let text = String::from_utf8_lossy(code);
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("package ") {
            return false;
        }
        if let Some(expr) = line.strip_prefix("//go:build ") {
            return Constraint::parse(expr).is_some_and(|c| !c.can_hold_without("ignore"));
        }
        // Space-separated options, each of comma-separated tags; lines must all hold.
        if let Some(expr) = line.strip_prefix("// +build ")
            && expr
                .split_whitespace()
                .all(|option| option.split(',').any(|t| t == "ignore"))
        {
            return true;
        }
    }
    false
}

/// A `//go:build` expression.
#[derive(Debug)]
enum Constraint {
    Tag(String),
    Not(Box<Constraint>),
    And(Box<Constraint>, Box<Constraint>),
    Or(Box<Constraint>, Box<Constraint>),
}

impl Constraint {
    /// The expression, or `None` if it doesn't parse.
    fn parse(expr: &str) -> Option<Constraint> {
        let spaced = expr
            .replace("&&", " && ")
            .replace("||", " || ")
            .replace('(', " ( ")
            .replace(')', " ) ")
            .replace('!', " ! ");
        let tokens: Vec<String> = spaced.split_whitespace().map(str::to_owned).collect();
        let mut at = 0;
        let parsed = Self::or(&tokens, &mut at)?;
        (at == tokens.len()).then_some(parsed)
    }

    fn or(tokens: &[String], at: &mut usize) -> Option<Constraint> {
        let mut left = Self::and(tokens, at)?;
        while tokens.get(*at).is_some_and(|t| t == "||") {
            *at += 1;
            left = Constraint::Or(Box::new(left), Box::new(Self::and(tokens, at)?));
        }
        Some(left)
    }

    fn and(tokens: &[String], at: &mut usize) -> Option<Constraint> {
        let mut left = Self::not(tokens, at)?;
        while tokens.get(*at).is_some_and(|t| t == "&&") {
            *at += 1;
            left = Constraint::And(Box::new(left), Box::new(Self::not(tokens, at)?));
        }
        Some(left)
    }

    fn not(tokens: &[String], at: &mut usize) -> Option<Constraint> {
        let token = tokens.get(*at)?;
        *at += 1;
        match token.as_str() {
            "!" => Some(Constraint::Not(Box::new(Self::not(tokens, at)?))),
            "(" => {
                let inner = Self::or(tokens, at)?;
                (tokens.get(*at)? == ")").then(|| {
                    *at += 1;
                    inner
                })
            }
            "&&" | "||" | ")" => None,
            tag => Some(Constraint::Tag(tag.to_owned())),
        }
    }

    fn holds(&self, on: &dyn Fn(&str) -> bool) -> bool {
        match self {
            Constraint::Tag(t) => on(t),
            Constraint::Not(c) => !c.holds(on),
            Constraint::And(a, b) => a.holds(on) && b.holds(on),
            Constraint::Or(a, b) => a.holds(on) || b.holds(on),
        }
    }

    fn tags<'a>(&'a self, out: &mut Vec<&'a str>) {
        match self {
            Constraint::Tag(t) => {
                if !out.contains(&t.as_str()) {
                    out.push(t);
                }
            }
            Constraint::Not(c) => c.tags(out),
            Constraint::And(a, b) | Constraint::Or(a, b) => {
                a.tags(out);
                b.tags(out);
            }
        }
    }

    /// Whether some setting of the other tags makes it hold with `tag` off. With too many
    /// tags to try them all, assumed so.
    fn can_hold_without(&self, tag: &str) -> bool {
        let mut tags = Vec::new();
        self.tags(&mut tags);
        tags.retain(|t| *t != tag);
        if tags.len() > 12 {
            return true;
        }
        (0..1u32 << tags.len()).any(|bits| {
            self.holds(&|t: &str| {
                tags.iter()
                    .position(|x| *x == t)
                    .is_some_and(|i| bits & (1 << i) != 0)
            })
        })
    }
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
                    _ => super::push_children(node, &mut stack),
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use big_code_analysis::LANG;
    use big_code_analysis::tree_sitter::Parser;

    #[test]
    fn exported_names_are_capitalised() {
        let code = "package m\n\nfunc Add() {}\nfunc sub() {}\ntype T struct{}\nconst (\n\tA = 1\n\tb = 2\n)\n";
        let mut parser = Parser::new();
        parser
            .set_language(&LANG::Go.tree_sitter_language().unwrap())
            .unwrap();
        let tree = parser.parse(code, None).unwrap();
        assert_eq!(facts(&tree, code.as_bytes()).exported, ["Add", "T", "A"]);
    }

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
        // Never built without `ignore`, whatever the other tags.
        assert!(build_ignored(b"//go:build ignore && linux\n\npackage x\n"));
        assert!(build_ignored(
            b"//go:build (ignore || tools) && !(linux || !ignore)\n\npackage x\n"
        ));
        assert!(build_ignored(b"// +build ignore,linux\n\npackage x\n"));
        assert!(build_ignored(
            b"// +build linux\n// +build ignore\n\npackage x\n"
        ));
        // Built in some configuration without it.
        assert!(!build_ignored(b"//go:build !ignore\n\npackage x\n"));
        assert!(!build_ignored(b"//go:build linux || ignore\n\npackage x\n"));
        assert!(!build_ignored(b"// +build linux ignore\n\npackage x\n"));
        // An expression that doesn't parse keeps the file.
        assert!(!build_ignored(b"//go:build ignore &&\n\npackage x\n"));
    }
}
