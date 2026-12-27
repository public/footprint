//! How much of a file is test code: an agent reading a file to change its code reads its
//! tests too when they live in the same file (Rust's `#[cfg(test)] mod tests`).
//!
//! A test file, by its language's conventions, is all test code. In other files, Rust's
//! items marked `#[cfg(test)]` or `#[test]` (and `#[tokio::test]`-style test attributes) are.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use big_code_analysis::tree_sitter::{Node, Tree};

use crate::globs::{absolute, real_route};
use crate::lang::Language;
use crate::mine::git::MANIFESTS;
use crate::passes::{At, Visitor};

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
    files: ignore::gitignore::Gitignore,
    /// What `files` counts from, for a file measured by its path (empty: by its path within
    /// the project).
    base: crate::globs::Base,
    /// For each path measured (absolute), its path from where its test directories count
    /// (see [`TestRules::with_roots`]). Empty: a file is judged by its path within the path
    /// measured.
    counted: Vec<(PathBuf, PathBuf)>,
    /// What counts as a type escape, assertion and suppression (`crate::typing`): measuring a
    /// file takes these rules along with the test rules.
    pub typing: crate::typing::Rules,
    /// Whether to keep each function's tokens for the duplication measures (`crate::clones`).
    /// Off: the tokenising pass is skipped, and the clone measures are empty.
    pub clone_tokens: bool,
}

/// Everything `measure_file` reads besides the file's own bytes and name. A stored measurement
/// is good for the same bytes under the same inputs; the key of one (`key_text`) names every
/// field, so a field added here doesn't compile until it is in the key.
#[derive(Clone, Debug)]
pub struct MeasureInputs<'a> {
    /// The language it is measured as (decided by its path, which for a link isn't its role).
    pub language: Language,
    /// The grammar it is parsed with. `.ts` and `.tsx` are one language and two grammars
    /// (`<T>x` is an assertion in one and an element in the other), and a file named on the
    /// command line has no role to tell them apart by.
    pub grammar: big_code_analysis::LANG,
    /// Whether the file is test code.
    pub is_test: bool,
    /// Whether a header saying "generated" leaves the file out.
    pub header_counts: bool,
    /// What counts as a type escape, assertion and suppression.
    pub typing: &'a crate::typing::Rules,
    /// Whether to keep each function's tokens for the duplication measures.
    pub clone_tokens: bool,
}

impl MeasureInputs<'_> {
    /// The inputs as text: equal text, equal inputs.
    pub fn key_text(&self) -> String {
        let MeasureInputs {
            language,
            grammar,
            is_test,
            header_counts,
            typing,
            clone_tokens,
        } = self;
        format!("{language:?} {grammar:?} {is_test} {header_counts} {clone_tokens} {typing:?}")
    }
}

impl Default for TestRules {
    fn default() -> Self {
        TestRules::new(&crate::config::Tests::default()).expect("the default rules compile")
    }
}

impl TestRules {
    pub fn new(config: &crate::config::Tests) -> anyhow::Result<Self> {
        Ok(TestRules {
            dirs: config.dirs.clone(),
            files: crate::globs::compile(&config.files, "[tests] files")?,
            base: crate::globs::Base::default(),
            counted: Vec::new(),
            typing: crate::typing::Rules::default(),
            clone_tokens: true,
        })
    }

    /// These rules, counting type escapes by `config`'s `[typing]`.
    pub fn with_typing(mut self, config: &crate::config::Typing) -> anyhow::Result<Self> {
        self.typing = crate::typing::Rules::new(config)?;
        Ok(self)
    }

    /// What measuring the file at `path` (`role` within the project) reads from these rules.
    pub fn inputs(
        &self,
        language: Language,
        grammar: big_code_analysis::LANG,
        role: &Path,
        path: &Path,
        header_counts: bool,
    ) -> MeasureInputs<'_> {
        MeasureInputs {
            language,
            grammar,
            is_test: self.is_measured_test(language, role, path),
            header_counts,
            typing: &self.typing,
            clone_tokens: self.clone_tokens,
        }
    }

    /// These rules, with the tokens for duplication kept or not.
    pub fn with_clone_tokens(mut self, on: bool) -> Self {
        self.clone_tokens = on;
        self
    }

    /// These rules, matching `files` from `base`.
    pub fn with_base(mut self, base: crate::globs::Base) -> Self {
        self.base = base;
        self
    }

    /// These rules, judging the files under each of `roots` by their path from the nearest
    /// directory, at or above the one measured (a named file's directory), that holds a
    /// manifest ([`MANIFESTS`]), looking no higher than the root of `repo`, which it falls back
    /// to. So `tests/` measured alone is still test code, and a project of its own kept under
    /// `tests/` is still a project. A root outside `repo`, by its path or by where a link leads,
    /// counts from the directory measured.
    pub fn with_roots(mut self, repo: Option<&Path>, roots: &[PathBuf]) -> Self {
        let repo = repo.map(absolute);
        self.counted = roots
            .iter()
            .map(|root| {
                let root = absolute(root);
                (root.clone(), from_manifest(repo.as_deref(), &root))
            })
            .collect();
        self
    }

    /// Whether `path`, from the repository's root, is a test file.
    pub fn is_test_file(&self, language: Language, path: &Path) -> bool {
        self.matches_files(&crate::globs::Base::default(), path)
            || by_convention(language, path, &self.dirs)
    }

    /// Whether a measured file is a test: by its language's conventions on its path from the
    /// project it belongs to, or by `files` on `path`, where it is. `role` is its path within
    /// the path measured.
    pub(crate) fn is_measured_test(&self, language: Language, role: &Path, path: &Path) -> bool {
        self.lists(role, path)
            || by_convention(language, &self.project_path(role, path), &self.dirs)
    }

    /// The path the conventions judge a measured file by.
    fn project_path<'a>(&self, role: &'a Path, path: &Path) -> Cow<'a, Path> {
        if self.counted.is_empty() {
            return Cow::Borrowed(role);
        }
        // The path measured that the file was found under: `path` without `role`.
        let mut root = absolute(path);
        for _ in role.components() {
            root.pop();
        }
        match self.counted.iter().find(|(r, _)| *r == root) {
            // A root that is the file itself has an empty `role`.
            Some((_, from)) if role.as_os_str().is_empty() => Cow::Owned(from.clone()),
            Some((_, from)) => Cow::Owned(from.join(role)),
            None => Cow::Borrowed(role),
        }
    }

    /// Whether `files` names a measured file. Without a base, `role` counts as its path from
    /// the repository's root.
    pub(crate) fn lists(&self, role: &Path, path: &Path) -> bool {
        let path = if self.base.is_empty() { role } else { path };
        self.matches_files(&self.base, path)
    }

    fn matches_files(&self, base: &crate::globs::Base, path: &Path) -> bool {
        !self.files.is_empty()
            && base
                .relative(path)
                .is_some_and(|p| crate::globs::matches(&self.files, &p))
    }
}

/// The path of `root`, an absolute path measured, from where its test directories count.
fn from_manifest(repo: Option<&Path>, root: &Path) -> PathBuf {
    let (dir, name) = match root.parent() {
        Some(parent) if root.is_file() => (parent, root.file_name()),
        _ => (root, None),
    };
    let mut from = repo
        .and_then(|repo| {
            // Where the directory is, not the link it was reached by. No answer for a path a link
            // leads out to, nor for one that doesn't exist, which holds no file to judge: never
            // the link's name.
            let inside = real_route(repo, dir)?;
            // The directory by its route through the repository, then up to the root.
            let dir = repo.join(&inside);
            let project = dir
                .ancestors()
                .take(inside.components().count() + 1)
                .find(|d| MANIFESTS.iter().any(|m| d.join(m).is_file()))
                .unwrap_or(repo);
            dir.strip_prefix(project).ok().map(Path::to_path_buf)
        })
        .unwrap_or_default();
    if let Some(name) = name {
        from.push(name);
    }
    from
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

/// The lines of a file's inline test regions (1-based, inclusive), as the passes that leave
/// tests out ask about them. In the combined walk they are found as it goes, before the nodes
/// they hold are visited (a region is known when its parent is entered); see
/// [`InlineTestPass::needs_known_regions`] for the one case where that is too late.
#[derive(Clone, Debug, Default)]
pub struct Regions(std::rc::Rc<std::cell::RefCell<RegionList>>);

#[derive(Debug, Default)]
struct RegionList {
    list: Vec<(usize, usize)>,
    /// All the file's regions are in already: nothing more is added.
    known: bool,
}

impl Regions {
    /// Regions found while walking.
    pub fn found() -> Self {
        Regions::default()
    }

    /// All of a file's regions, known in advance.
    pub fn fixed(list: Vec<(usize, usize)>) -> Self {
        Regions(std::rc::Rc::new(std::cell::RefCell::new(RegionList {
            list,
            known: true,
        })))
    }

    pub fn contains(&self, line: usize) -> bool {
        self.0
            .borrow()
            .list
            .iter()
            .any(|&(a, b)| (a..=b).contains(&line))
    }

    fn add(&self, start: usize, end: usize) {
        let mut inner = self.0.borrow_mut();
        if !inner.known {
            inner.list.push((start, end));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.borrow().list.is_empty()
    }
}

/// The file's inline test code (Rust items under a test attribute).
pub fn inline_tests(language: Language, tree: &Tree, code: &[u8]) -> InlineTests {
    let mut pass = InlineTestPass::new(code, Regions::found());
    if language == Language::Rust {
        crate::passes::walk_one(tree.root_node(), &mut pass);
    }
    pass.finish()
}

/// The pass behind [`inline_tests`], for the combined walk (Rust only).
pub struct InlineTestPass<'a> {
    code: &'a [u8],
    regions: Regions,
    tokens: u64,
    /// Children whose subtrees this pass leaves out: test attributes, comments and the items
    /// the attributes mark.
    leave_out: std::collections::HashSet<usize>,
    needs_known: bool,
}

impl<'a> InlineTestPass<'a> {
    pub fn new(code: &'a [u8], regions: Regions) -> Self {
        InlineTestPass {
            code,
            regions,
            tokens: 0,
            leave_out: std::collections::HashSet::new(),
            needs_known: false,
        }
    }

    /// Whether a region starts on a line of a node already visited (an ancestor, or a node
    /// before it on the line): the passes that leave tests out had no way to know. Walk again
    /// with the regions this found, [`Regions::fixed`].
    pub fn needs_known_regions(&self) -> bool {
        self.needs_known
    }

    pub fn finish(self) -> InlineTests {
        let mut regions = self.regions.0.borrow().list.clone();
        regions.sort_unstable();
        InlineTests {
            tokens: self.tokens,
            regions,
        }
    }
}

impl<'t> Visitor<'t> for InlineTestPass<'_> {
    fn enter(&mut self, at: &At<'t>) -> bool {
        let node = at.node;
        if !node.is_named() || self.leave_out.remove(&node.id()) {
            return false;
        }
        let mut cursor = node.walk();
        let children: Vec<Node<'_>> = node.named_children(&mut cursor).collect();
        let mut marked: Option<usize> = None;
        for child in children {
            if child.kind() == "attribute_item" {
                if marked.is_none() && is_test_attribute(child.utf8_text(self.code).unwrap_or("")) {
                    marked = Some(child.start_position().row + 1);
                }
                if marked.is_some() {
                    self.tokens += leaves(child);
                }
                self.leave_out.insert(child.id());
                continue;
            }
            if child.kind().contains("comment") {
                self.leave_out.insert(child.id());
                continue;
            }
            if let Some(start) = marked.take() {
                self.tokens += leaves(child);
                // Nodes this far were visited before the region was known: those on its
                // first line.
                if node.start_position().row + 1 >= start {
                    self.needs_known = true;
                }
                self.regions.add(start, child.end_position().row + 1);
                self.leave_out.insert(child.id());
            }
        }
        true
    }
}

/// Lexical tokens in the file's inline test code.
pub fn inline_test_tokens(language: Language, tree: &Tree, code: &[u8]) -> u64 {
    inline_tests(language, tree, code).tokens
}

/// `#[cfg(test)]`, `#[test]`, or a test attribute from a crate (`#[tokio::test]`,
/// `#[rstest]`).
pub(crate) fn is_test_attribute(attr: &str) -> bool {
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

/// Leaf tokens under a node, comments left out. Walks an explicit stack, not recursion: a
/// deeply nested expression would otherwise take one stack frame per level.
fn leaves(node: Node<'_>) -> u64 {
    let mut count = 0u64;
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        if n.child_count() == 0 {
            if !n.kind().contains("comment") {
                count += 1;
            }
            continue;
        }
        let mut cursor = n.walk();
        stack.extend(n.children(&mut cursor));
    }
    count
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
