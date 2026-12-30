//! Research-only changed-line classifier for scripts/tests-later-fixes.
use std::io::{self, BufRead, Write};
use std::path::Path;

use big_code_analysis::LANG;
use big_code_analysis::tree_sitter::Parser;
use footprint::lang::Language;
use footprint::testcode::{inline_tests, is_test_file};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
struct Request {
    path: String,
    old: String,
    new: String,
    removed: Vec<usize>,
    added: Vec<usize>,
}
#[derive(Default)]
struct Counts {
    production: usize,
    tests: usize,
}
fn classify_rust(
    old: &str,
    new: &str,
    removed: &[usize],
    added: &[usize],
) -> Result<Counts, String> {
    let mut parser = Parser::new();
    parser
        .set_language(
            &LANG::Rust
                .tree_sitter_language()
                .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
    let old_tree = parser.parse(old, None).ok_or("old parse failed")?;
    let new_tree = parser.parse(new, None).ok_or("new parse failed")?;
    if old_tree.root_node().has_error() || new_tree.root_node().has_error() {
        return Err("Rust syntax tree has errors".into());
    }
    let old_tests = inline_tests(Language::Rust, &old_tree, old.as_bytes());
    let new_tests = inline_tests(Language::Rust, &new_tree, new.as_bytes());
    let tests = removed.iter().filter(|&&n| old_tests.contains(n)).count()
        + added.iter().filter(|&&n| new_tests.contains(n)).count();
    Ok(Counts {
        production: removed.len() + added.len() - tests,
        tests,
    })
}
fn classify(r: Request) -> Result<Counts, String> {
    let path = Path::new(&r.path);
    let Some((language, _)) = Language::of(path) else {
        return Ok(Counts::default());
    };
    if is_test_file(language, path) {
        return Ok(Counts {
            production: 0,
            tests: r.removed.len() + r.added.len(),
        });
    }
    if language == Language::Rust {
        return classify_rust(&r.old, &r.new, &r.removed, &r.added);
    }
    Ok(Counts {
        production: r.removed.len() + r.added.len(),
        tests: 0,
    })
}
fn main() {
    for line in io::stdin().lock().lines() {
        let result = line.map_err(|e| e.to_string()).and_then(|s| {
            serde_json::from_str::<Request>(&s)
                .map_err(|e| e.to_string())
                .and_then(classify)
        });
        let value = match result {
            Ok(counts) => json!({"production":counts.production,"tests":counts.tests}),
            Err(message) => json!({"error":message}),
        };
        println!("{value}");
        io::stdout().flush().expect("write classifier response");
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inline_test_and_production_edits_are_distinct() {
        let old = "fn real() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn check() {}\n}\n";
        let result = classify_rust(old, old, &[1, 5], &[1, 5]).unwrap();
        assert_eq!(result.production, 2);
        assert_eq!(result.tests, 2);
    }
    #[test]
    fn added_and_removed_test_attribute_regions_are_detected() {
        let old = "fn real() {}\n";
        let new = "fn real() {}\n#[test]\nfn check() {}\n";
        let result = classify_rust(old, new, &[], &[2, 3]).unwrap();
        assert_eq!(result.production, 0);
        assert_eq!(result.tests, 2);
    }
    #[test]
    fn invalid_rust_is_not_a_negative_test() {
        assert!(classify_rust("fn {", "fn {", &[1], &[1]).is_err());
    }
}
