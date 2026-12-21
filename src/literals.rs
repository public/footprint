//! The literals a file holds that may tie it to other files without an import: strings that
//! look like keys (config names, event names, columns, headers, routes) and numbers long
//! enough to be particular (ports, sizes, limits). Kept in memory to compare files, never
//! written out (see `graph::FileGraph::shared_literals`).

use std::collections::BTreeSet;

use big_code_analysis::tree_sitter::{Node, Tree};

use crate::lang::Language;
use crate::passes::{At, Visitor};
use crate::testcode::Regions;

/// A string literal is a key when it is 4 to 64 characters of letters, digits and `_ - . : /`,
/// with at least one letter: `"max_children"`, `"wicket.box.start"`, `"/v1/runs"`; not prose.
fn is_key(s: &str) -> bool {
    (4..=64).contains(&s.len())
        && s.chars().any(|c| c.is_ascii_alphabetic())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':' | '/'))
}

/// A number is particular when it has three or more digits and isn't a round power of ten.
fn is_particular(n: &str) -> bool {
    let digits: String = n.chars().filter(char::is_ascii_digit).collect();
    digits.len() >= 3 && !(digits.starts_with('1') && digits[1..].chars().all(|c| c == '0'))
}

/// The file's key strings (`s:` + text) and particular numbers (`n:` + digits), each once,
/// outside the lines in `test_regions`.
pub fn literals(
    language: Language,
    tree: &Tree,
    code: &[u8],
    test_regions: &[(usize, usize)],
) -> Vec<String> {
    let mut pass = Literals::new(language, code, Regions::fixed(test_regions.to_vec()));
    crate::passes::walk_one(tree.root_node(), &mut pass);
    pass.finish()
}

/// The pass behind [`literals`], for the combined walk.
pub struct Literals<'a> {
    code: &'a [u8],
    regions: Regions,
    strings: &'static [&'static str],
    numbers: &'static [&'static str],
    out: BTreeSet<String>,
}

impl<'a> Literals<'a> {
    pub fn new(language: Language, code: &'a [u8], regions: Regions) -> Self {
        let (strings, numbers): (&[&str], &[&str]) = match language {
            Language::Rust => (
                &["string_literal", "raw_string_literal"],
                &["integer_literal", "float_literal"],
            ),
            Language::Python => (&["string"], &["integer", "float"]),
            Language::TypeScript | Language::JavaScript => {
                (&["string", "template_string"], &["number"])
            }
            Language::Go => (
                &["interpreted_string_literal", "raw_string_literal"],
                &["int_literal", "float_literal"],
            ),
        };
        Literals {
            code,
            regions,
            strings,
            numbers,
            out: BTreeSet::new(),
        }
    }

    pub fn finish(self) -> Vec<String> {
        self.out.into_iter().collect()
    }
}

impl<'t> Visitor<'t> for Literals<'_> {
    fn enter(&mut self, at: &At<'t>) -> bool {
        let n = at.node;
        if self.regions.contains(n.start_position().row + 1) {
            return false;
        }
        let kind = n.kind();
        if self.strings.contains(&kind) {
            let t = unquote(n, self.code);
            if is_key(t) {
                self.out.insert(format!("s:{t}"));
            }
            return false;
        }
        if self.numbers.contains(&kind) {
            let t = n.utf8_text(self.code).unwrap_or("");
            if is_particular(t) {
                let digits: String = t
                    .chars()
                    .filter(|c| c.is_ascii_digit() || *c == '.')
                    .collect();
                self.out.insert(format!("n:{digits}"));
            }
            return false;
        }
        true
    }
}

/// A string literal's text without its quotes (and Python's prefixes, Rust's `r#`).
fn unquote<'a>(n: Node<'_>, code: &'a [u8]) -> &'a str {
    let t = n.utf8_text(code).unwrap_or("");
    let t = t.trim_start_matches(|c: char| c.is_ascii_alphabetic() || c == '#');
    t.trim_matches(|c| matches!(c, '"' | '\'' | '`' | '#'))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use big_code_analysis::tree_sitter::Parser;

    use super::*;

    fn of(path: &str, code: &str) -> Vec<String> {
        let (language, grammar) = Language::of(Path::new(path)).unwrap();
        let mut parser = Parser::new();
        parser
            .set_language(&grammar.tree_sitter_language().unwrap())
            .unwrap();
        let tree = parser.parse(code, None).unwrap();
        literals(language, &tree, code.as_bytes(), &[])
    }

    #[test]
    fn keys_and_particular_numbers_not_prose() {
        let code = "fn f() { let a = \"box.start\"; let b = \"hello world, friend\"; let p = 8470; let t = 1000; let n = 12; g(\"max_children\", 3600); }\n";
        assert_eq!(
            of("a.rs", code),
            ["n:3600", "n:8470", "s:box.start", "s:max_children"]
        );
        assert_eq!(
            of("a.py", "X = {'run_id': 9001, 'x': 'no spaces please'}\n"),
            ["n:9001", "s:run_id"]
        );
        assert_eq!(
            of("a.go", "package m\nconst K = \"wicket/v1\"\n"),
            ["s:wicket/v1"]
        );
    }
}
