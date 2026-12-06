//! How much of a file is test code: an agent reading a file to change its code reads its
//! tests too when they live in the same file (Rust's `#[cfg(test)] mod tests`).
//!
//! A test file, by its language's conventions, is all test code. In other files, Rust's
//! items marked `#[cfg(test)]` or `#[test]` (and `#[tokio::test]`-style test attributes) are.

use std::path::Path;

use big_code_analysis::tree_sitter::{Node, Tree};

use crate::lang::Language;

/// Whether a path is a test file by its language's conventions: `*_test.go`; `test_*.py`,
/// `*_test.py`, `conftest.py`; `*.test.ts(x)`, `*.spec.ts(x)`, `*_test.ts(x)`, `*_spec.ts(x)`;
/// (with the default rules: see [`TestRules`] for the configured ones) Rust's `tests.rs`, `test.rs`
/// and `*_tests.rs`; and any file under a
/// `tests`, `test`, `__tests__` or `testdata` directory.
pub fn is_test_file(language: Language, path: &Path) -> bool {
    TestRules::default().is_test_file(language, path)
}

/// Which files are tests: the language's naming conventions, and the configured test
/// directories and globs (`[tests]` in `footprint.toml`).
#[derive(Clone, Debug)]
pub struct TestRules {
    dirs: Vec<String>,
    files: globset::GlobSet,
}

impl Default for TestRules {
    fn default() -> Self {
        TestRules::new(&crate::config::Tests::default()).expect("the default rules compile")
    }
}

impl TestRules {
    pub fn new(config: &crate::config::Tests) -> anyhow::Result<Self> {
        let mut files = globset::GlobSetBuilder::new();
        for g in &config.files {
            files.add(globset::Glob::new(g.trim_start_matches('/'))?);
        }
        Ok(TestRules {
            dirs: config.dirs.clone(),
            files: files.build()?,
        })
    }

    /// Whether `path` (within the measured project) is a test file.
    pub fn is_test_file(&self, language: Language, path: &Path) -> bool {
        self.files.is_match(path) || by_convention(language, path, &self.dirs)
    }
}

fn by_convention(language: Language, path: &Path, dirs: &[String]) -> bool {
    let in_test_dir = path.components().any(|c| {
        c.as_os_str()
            .to_str()
            .is_some_and(|c| dirs.iter().any(|d| d == c))
    });
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let by_name = match language {
        Language::Go => name.ends_with("_test.go"),
        Language::Python => {
            (name.starts_with("test_") || name.ends_with("_test.py") || name == "conftest.py")
                && name.ends_with(".py")
        }
        Language::TypeScript | Language::JavaScript => {
            [".test.", ".spec."].iter().any(|m| name.contains(m))
                || Path::new(name)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.ends_with("_test") || s.ends_with("_spec"))
        }
        // A test module in its own file (`#[cfg(test)] mod tests;`).
        Language::Rust => name == "tests.rs" || name == "test.rs" || name.ends_with("_tests.rs"),
    };
    in_test_dir || by_name
}

/// A file's inline tests: their lexical tokens and the lines they span (1-based, inclusive),
/// each region from its test attribute to the end of the item it marks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InlineTests {
    pub tokens: u64,
    pub regions: Vec<(usize, usize)>,
}

impl InlineTests {
    /// Whether line `line` is in a test region.
    pub fn contains(&self, line: usize) -> bool {
        self.regions.iter().any(|&(a, b)| (a..=b).contains(&line))
    }
}

/// The file's inline test code (Rust items under a test attribute).
pub fn inline_tests(language: Language, tree: &Tree, code: &[u8]) -> InlineTests {
    let mut out = InlineTests::default();
    if language != Language::Rust {
        return out;
    }
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        let mut cursor = node.walk();
        let children: Vec<Node<'_>> = node.named_children(&mut cursor).collect();
        let mut marked: Option<usize> = None;
        for child in children {
            if child.kind() == "attribute_item" {
                if marked.is_none() && is_test_attribute(child.utf8_text(code).unwrap_or("")) {
                    marked = Some(child.start_position().row + 1);
                }
                if marked.is_some() {
                    out.tokens += leaves(child);
                }
                continue;
            }
            if child.kind().contains("comment") {
                continue;
            }
            match marked.take() {
                Some(start) => {
                    out.tokens += leaves(child);
                    out.regions.push((start, child.end_position().row + 1));
                }
                None => stack.push(child),
            }
        }
    }
    out.regions.sort_unstable();
    out
}

/// Lexical tokens in the file's inline test code.
pub fn inline_test_tokens(language: Language, tree: &Tree, code: &[u8]) -> u64 {
    inline_tests(language, tree, code).tokens
}

/// `#[cfg(test)]`, `#[test]`, or a test attribute from a crate (`#[tokio::test]`,
/// `#[rstest]`).
fn is_test_attribute(attr: &str) -> bool {
    let inner = attr
        .trim()
        .trim_start_matches("#[")
        .trim_end_matches(']')
        .replace(char::is_whitespace, "");
    inner == "cfg(test)"
        || inner == "test"
        || inner == "rstest"
        || inner.ends_with("::test")
        || inner.starts_with("cfg(all(test")
        || inner.starts_with("cfg(any(test")
}

/// Leaf tokens under a node, comments left out.
fn leaves(node: Node<'_>) -> u64 {
    if node.child_count() == 0 {
        return u64::from(!node.kind().contains("comment"));
    }
    let mut cursor = node.walk();
    node.children(&mut cursor).map(leaves).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use big_code_analysis::LANG;
    use big_code_analysis::tree_sitter::Parser;

    fn rust(code: &str) -> u64 {
        let mut parser = Parser::new();
        parser
            .set_language(&LANG::Rust.tree_sitter_language().unwrap())
            .unwrap();
        let tree = parser.parse(code, None).unwrap();
        inline_test_tokens(Language::Rust, &tree, code.as_bytes())
    }

    #[test]
    fn rust_inline_tests() {
        assert_eq!(rust("fn a() {}\n"), 0);
        // `#[cfg(test)]` (6 leaves: # [ cfg ( test ) ] is 7) and `mod t {}` (4).
        assert_eq!(rust("fn a() {}\n#[cfg(test)]\nmod t {}\n"), 7 + 4);
        // A test function inside a non-test module counts; the module's other code doesn't.
        let n = rust("mod m {\n    fn real() {}\n    #[test]\n    fn t() {}\n}\n");
        assert_eq!(n, 4 + 6);
        assert_eq!(rust("#[tokio::test]\nasync fn t() {}\n"), 6 + 7);
    }

    #[test]
    fn regions_span_attribute_to_item_end() {
        let code = "fn a() {}\n\n#[cfg(test)]\nmod t {\n    fn x() {}\n}\n\nfn b() {}\n";
        let mut parser = Parser::new();
        parser
            .set_language(&LANG::Rust.tree_sitter_language().unwrap())
            .unwrap();
        let tree = parser.parse(code, None).unwrap();
        let t = inline_tests(Language::Rust, &tree, code.as_bytes());
        assert_eq!(t.regions, [(3, 6)]);
        assert!(t.contains(5));
        assert!(!t.contains(8));
    }

    #[test]
    fn test_files() {
        let t = |l, p: &str| is_test_file(l, Path::new(p));
        assert!(t(Language::Go, "pkg/a_test.go"));
        assert!(!t(Language::Go, "pkg/a.go"));
        assert!(t(Language::Python, "pkg/test_a.py"));
        assert!(t(Language::Python, "conftest.py"));
        assert!(t(Language::TypeScript, "src/a.test.ts"));
        assert!(t(Language::TypeScript, "src/a.spec.tsx"));
        assert!(t(Language::Rust, "crate/tests/it.rs"));
        assert!(!t(Language::Rust, "crate/src/lib.rs"));
        assert!(t(Language::Rust, "crate/src/reconcile/tests.rs"));
    }
}
