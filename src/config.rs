//! A repository's own rules for fp: `footprint.toml` at the root of what is measured (or the
//! file `--config` names).
//!
//! fp's code holds only language and tool conventions (Go's `_test.go`, Cargo's `src/bin`),
//! and those as defaults this file can change. Anything one project decides, such as where its
//! test-selection rules live or how it lays out its tests, belongs here. Every key is optional:
//!
//! ```toml
//! [paths]
//! exclude = ["tests/fixtures/", "docs/assets/vendor/"]   # on top of --exclude
//!
//! [tests]
//! dirs = ["tests", "test", "__tests__", "testdata"]   # files under these are tests
//! files = ["**/*.stories.ts"]                         # and files matching these (gitignore syntax)
//! mirror_dirs = ["unit", "integration", "functional", "e2e"]
//! generic_names = ["mod", "lib", "main", "common", "tests", "test", "__init__", "conftest"]
//! max_steps = 3              # how far a test named for a file may sit from it
//! wrapper_max_tokens = 150   # a thin wrapper's size, in tokens of code
//! wrapper_max_functions = 1
//!
//! [selection]
//! tool = "determinator"                  # determinator | nextest-rdeps | cargo-test
//! rules = "ci/determinator/rules.toml"   # the determinator's rules file
//! # CI's commands are read already from files directly in ci/, scripts/ and each
//! # .<forge>/workflows, and from the usual files at the root; this adds more files
//! # or directories.
//! ci = ["scripts/ci"]
//!
//! [beads]
//! branch = "agent/{id}-"   # where a branch names its issue; {id} is a Beads id (abc-123)
//!
//! [decide]
//! purposes = ["rework"]    # what decides fp plan's and fp review's verdicts: reading, spread,
//!                          # rework, testing or health
//!
//! [couple]
//! global = ["Cargo.lock", "package.json"]   # files every build reads (fp couple); default list below
//!
//! [typing.typescript]   # also python, rust, go; JavaScript reads as typescript
//! escape_types = ["any", "Function", "Object", "{}"]   # types that give up checking
//! param_escape_types = []              # types that do only as a parameter's (Python's `object`)
//! escape_calls = []                    # calls: a dotted path, or ".name" for a method
//! assertion_types = []                 # Rust: the types an `as` cast counts toward
//! suppressions = ['@ts-ignore']        # regexes over a comment (Rust: an attribute)
//!
//! [guidance]
//! files = ["docs/defect-shapes.md"]   # markdown blocks guarded by <!-- trigger: {json} -->
//!
//! [[guidance.block]]
//! title = "Path keys"
//! text = "Key maps by relative path, not by resolved path."
//! paths = ["clients/path-*.ts"]       # gitignore-style globs from the root
//! diff = 'PathKeyedMap|path\.resolve\('   # regex over added lines
//! # always = true                    # fires for every change
//! ```

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::overview::Purpose;

/// The file fp looks for at the root of what it measures.
pub const FILE: &str = "footprint.toml";

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub paths: Paths,
    pub tests: Tests,
    pub selection: Selection,
    pub beads: Beads,
    pub decide: Decide,
    pub guidance: Guidance,
    pub copies: Copies,
    pub studying: Studying,
    pub couple: Couple,
    pub typing: Typing,
    pub dead: crate::dead::Config,
}

/// What counts as a type escape, a type assertion and a type suppression, per language. A key
/// left out keeps the language's default (`crate::typing`); one given replaces it whole.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Typing {
    pub python: TypingLanguage,
    pub typescript: TypingLanguage,
    pub rust: TypingLanguage,
    pub go: TypingLanguage,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct TypingLanguage {
    /// Types that give up the checker, wherever they are written (`any`, `interface{}`).
    pub escape_types: Option<Vec<String>>,
    /// Types that do so only as a parameter's type (Python's `object`).
    pub param_escape_types: Option<Vec<String>>,
    /// Calls that do: a dotted path (`typing.cast`, `mem::transmute`), or `.name` for a method.
    pub escape_calls: Option<Vec<String>>,
    /// The types an `as` cast to counts as an assertion (Rust's numeric types).
    pub assertion_types: Option<Vec<String>>,
    /// Regexes over a comment, or in Rust an attribute, that suppress the checker.
    pub suppressions: Option<Vec<String>>,
}

/// What to measure.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Paths {
    /// Paths to leave out, on top of `--exclude`: code the project keeps but didn't write (a
    /// copied library, test inputs). Gitignore syntax, from the repository's root (outside a
    /// repository, from the directory measured).
    pub exclude: Vec<String>,
}

/// Which files are tests, and how tests are linked to the code they test.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Tests {
    /// Directories whose files are all tests.
    pub dirs: Vec<String>,
    /// More test files: paths in gitignore syntax (`crate::globs`), from the repository's root.
    pub files: Vec<String>,
    /// Directories a mirrored test tree may add before the code's own path
    /// (`tests/unit/core/` for `pkg/core/`).
    pub mirror_dirs: Vec<String>,
    /// File names a test is never matched to by name (Rust's and Python's module and package
    /// files); TypeScript tests named for any file match it.
    pub generic_names: Vec<String>,
    /// How many directory steps a test named for a file may sit from it.
    pub max_steps: usize,
    /// A thin wrapper (whose test tests what it passes on): at most this many tokens of code
    /// and functions.
    pub wrapper_max_tokens: u64,
    pub wrapper_max_functions: usize,
}

impl Default for Tests {
    fn default() -> Self {
        let s = |v: &[&str]| v.iter().map(|x| (*x).to_owned()).collect();
        Tests {
            dirs: s(&["tests", "test", "__tests__", "testdata"]),
            files: Vec::new(),
            mirror_dirs: s(&["unit", "integration", "functional", "e2e"]),
            generic_names: s(&[
                "mod", "lib", "main", "common", "tests", "test", "__init__", "conftest",
            ]),
            max_steps: 3,
            wrapper_max_tokens: 150,
            wrapper_max_functions: 1,
        }
    }
}

/// How the repository's CI selects tests (see `crate::selection`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Selection {
    /// The selection to model; found from the repository when absent.
    pub tool: Option<String>,
    /// The determinator's rules file, from the root; found by its contents when absent.
    pub rules: Option<String>,
    /// More files or directories holding CI's commands, from the root.
    pub ci: Vec<String>,
}

/// Which purposes decide `fp plan`'s and `fp review`'s verdicts (docs/explanation/decision-model.md): a
/// finding whose strength for one of them is confidently above zero calls for a refactor first.
/// A purpose that isn't here only advises: its confident strength shows as a line of what the
/// code costs, and never changes the verdict.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Decide {
    /// `reading`, `spread`, `rework`, `testing` or `health`; anything else is an error naming
    /// the ones fp knows.
    pub purposes: Vec<Purpose>,
}

impl Default for Decide {
    fn default() -> Self {
        Decide {
            purposes: vec![Purpose::Rework],
        }
    }
}

/// How `fp couple` scores two branches.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Couple {
    /// Files every build reads, so a change to one touches everything: manifests, lockfiles,
    /// lint and CI configuration. Paths in gitignore syntax (`crate::globs`), from the
    /// repository's root. Replaces the default list.
    pub global: Vec<String>,
}

impl Default for Couple {
    fn default() -> Self {
        Couple {
            global: [
                "Cargo.toml",
                "Cargo.lock",
                "rust-toolchain.toml",
                "rustfmt.toml",
                "clippy.toml",
                "deny.toml",
                "package.json",
                "package-lock.json",
                "yarn.lock",
                "pnpm-lock.yaml",
                "pnpm-workspace.yaml",
                "tsconfig.json",
                "tsconfig.base.json",
                "eslint.config.*",
                ".eslintrc*",
                ".prettierrc*",
                "go.mod",
                "go.sum",
                "pyproject.toml",
                "poetry.lock",
                "uv.lock",
                "requirements*.txt",
                "setup.py",
                "setup.cfg",
                "tox.ini",
                "Makefile",
                "justfile",
                "**/requirements*/**/*.txt",
                "/.github/",
                "/.mf/",
                "footprint.toml",
            ]
            .map(str::to_owned)
            .to_vec(),
        }
    }
}

/// Triggered guidance blocks shown when a file list or change matches them.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Guidance {
    /// Markdown files (from the repository root) whose blocks are guarded by
    /// `<!-- trigger: {json} -->` lines.
    pub files: Vec<String>,
    /// Inline blocks: `[[guidance.block]]` in `footprint.toml`.
    #[serde(rename = "block")]
    pub blocks: Vec<GuidanceBlock>,
}

/// The measures shown while they are being studied (`crate::studying`).
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Studying {
    /// Show them, for reference, in `fp plan`. On by default.
    pub show: bool,
}

impl Default for Studying {
    fn default() -> Self {
        Studying { show: true }
    }
}

/// The advice on copies (research note 37).
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Copies {
    /// Advise on copies ("whoever changes this one should look at the other"). Off by default:
    /// the advice was right 33 of 40 times on our own repositories, but 7 of 20 and later 12 of 20
    /// on others.
    pub advice: bool,
    /// Paths (gitignore syntax, from the root, at any depth) whose copies are never advised: a
    /// pair with either side there is left out. A list given replaces the default whole; a `!`
    /// line brings a path back.
    pub skip: Vec<String>,
}

impl Default for Copies {
    fn default() -> Self {
        Copies {
            advice: false,
            skip: [
                "example/",
                "examples/",
                "bench/",
                "benches/",
                "fixture/",
                "fixtures/",
                "testdata/",
            ]
            .map(String::from)
            .to_vec(),
        }
    }
}

impl Copies {
    /// Whether the advice is on; ask before any measuring.
    pub fn is_on(&self) -> bool {
        self.advice
    }
}

/// Whether a configured relative path stays inside the repository: not absolute, and no
/// `..` that leaves the root once normalised.
pub fn is_confined(rel: &str) -> bool {
    use std::path::Component;
    let path = Path::new(rel);
    if rel.starts_with('/') || rel.starts_with('\\') || path.is_absolute() {
        return false;
    }
    let mut depth = 0usize;
    for part in rel.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
            }
            _ => depth += 1,
        }
    }
    path.components().all(|c| {
        matches!(
            c,
            Component::Normal(_) | Component::CurDir | Component::ParentDir
        )
    })
}

/// A configured file or directory under `root`, if it stays inside the repository: the
/// joined path, or `None` with a warning naming `what` when it is absolute, leaves the root
/// by `..`, or (once it exists) resolves through a symlink to somewhere outside.
pub fn confine(root: &Path, rel: &str, what: &str) -> Option<PathBuf> {
    if !is_confined(rel) {
        crate::sanitize::eprintln(format_args!(
            "warning: {what} {rel:?} is outside the repository; skipped"
        ));
        return None;
    }
    let path = root.join(rel);
    if let (Ok(real), Ok(base)) = (path.canonicalize(), root.canonicalize())
        && !real.starts_with(&base)
    {
        crate::sanitize::eprintln(format_args!(
            "warning: {what} {rel:?} resolves outside the repository; skipped"
        ));
        return None;
    }
    Some(path)
}

/// Whether an existing file reached from `root` resolves inside it (for files found by
/// listing a directory, whose entries may be symlinks).
pub fn resolves_inside(root: &Path, path: &Path) -> bool {
    match (path.canonicalize(), root.canonicalize()) {
        (Ok(real), Ok(base)) => real.starts_with(base),
        _ => false,
    }
}

/// One guidance block: its text and what fires it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GuidanceBlock {
    pub title: String,
    pub text: String,
    /// Gitignore-style globs over changed paths, from the repository root.
    #[serde(default)]
    pub paths: Vec<String>,
    /// A regex over added lines.
    #[serde(default)]
    pub diff: Option<String>,
    /// Fires for every change.
    #[serde(default)]
    pub always: bool,
}

/// How branch names name the issue they're for.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Beads {
    /// A branch's start when it is for an issue: literal text around one `{id}`, which matches
    /// a Beads id (`prefix-hash`, then `.n` for each level of child). The branch must start
    /// with it, or end right after the id.
    pub branch: String,
}

impl Default for Beads {
    fn default() -> Self {
        Beads {
            branch: "agent/{id}-".to_owned(),
        }
    }
}

impl Beads {
    /// The issue `branch` is for, if its name says.
    pub fn issue_of<'a>(&self, branch: &'a str) -> Option<&'a str> {
        let (before, after) = self.branch.split_once("{id}")?;
        let rest = branch.strip_prefix(before)?;
        let len = beads_id_len(rest)?;
        let tail = &rest[len..];
        (tail.is_empty() || tail.starts_with(after)).then(|| &rest[..len])
    }
}

/// The length of the Beads id `s` starts with: a lowercase prefix, `-`, an alphanumeric hash,
/// then `.n` for each level of child.
fn beads_id_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let run =
        |from: usize, ok: fn(u8) -> bool| from + b[from..].iter().take_while(|c| ok(**c)).count();
    let lower = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    if !b.first()?.is_ascii_lowercase() {
        return None;
    }
    let mut i = run(0, lower);
    if b.get(i) != Some(&b'-') {
        return None;
    }
    let hash = run(i + 1, lower);
    if hash == i + 1 {
        return None;
    }
    i = hash;
    while b.get(i) == Some(&b'.') {
        let n = run(i + 1, |c| c.is_ascii_digit());
        if n == i + 1 {
            break;
        }
        i = n;
    }
    Some(i)
}

/// Whether an error says there is no such file.
pub(crate) fn is_missing(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    matches!(e.kind(), NotFound | NotADirectory)
}

impl Config {
    /// The configuration for measuring `root`: the file `explicit` names, else `root`'s
    /// `footprint.toml`, else the defaults.
    pub fn load(root: &Path, explicit: Option<&Path>) -> Result<Config> {
        let path: PathBuf = match explicit {
            Some(p) => p.to_path_buf(),
            None => {
                let p = root.join(FILE);
                match std::fs::metadata(&p) {
                    Ok(m) if m.is_file() => p,
                    // Not knowing whether there is one is no default.
                    Err(e) if !is_missing(&e) => {
                        return Err(e).with_context(|| format!("reading {}", p.display()));
                    }
                    _ => return Ok(Config::default()),
                }
            }
        };
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        toml::from_str(&text).with_context(|| format!("reading {}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn couple_globals_default_to_manifests_and_are_replaced_whole() {
        let defaults = Config::default().couple.global;
        assert!(defaults.iter().any(|g| g == "Cargo.lock"));
        let c: Config = toml::from_str("[couple]\nglobal = [\"deps.lock\"]\n").unwrap();
        assert_eq!(c.couple.global, ["deps.lock"]);
    }

    #[test]
    fn keys_are_optional_and_unknown_ones_refused() {
        let c: Config = toml::from_str("[tests]\nmax_steps = 2\n").unwrap();
        assert_eq!(c.tests.max_steps, 2);
        assert_eq!(c.tests.dirs, Tests::default().dirs);
        assert_eq!(c.selection, Selection::default());
        assert!(toml::from_str::<Config>("[tests]\nmax_step = 2\n").is_err());
        let c: Config = toml::from_str(
            "[selection]\nrules = \"ci/determinator/rules.toml\"\nci = [\".mf/workflows\"]\n",
        )
        .unwrap();
        assert_eq!(
            c.selection.rules.as_deref(),
            Some("ci/determinator/rules.toml")
        );
    }

    #[test]
    fn copies_table_is_off_by_default_and_refuses_unknown_keys() {
        let c = Config::default();
        assert!(!c.copies.is_on());
        assert!(c.copies.skip.iter().any(|g| g == "testdata/"));
        assert!(!c.copies.skip.iter().any(|g| g.starts_with("experiments")));
        let c: Config = toml::from_str("[copies]\nadvice = true\nskip = [\"x/\"]\n").unwrap();
        assert!(c.copies.is_on());
        assert_eq!(c.copies.skip, ["x/"]);
        assert!(toml::from_str::<Config>("[copies]\nadvise = true\n").is_err());
    }

    #[test]
    fn a_purpose_fp_does_not_know_is_an_error_naming_the_ones_it_does() {
        let err = toml::from_str::<Config>("[decide]\npurposes = [\"read\"]\n")
            .unwrap_err()
            .to_string();
        for purpose in ["reading", "spread", "rework", "testing", "health"] {
            assert!(err.contains(purpose), "{err}");
        }
        let c: Config = toml::from_str("[decide]\npurposes = [\"rework\", \"reading\"]\n").unwrap();
        assert_eq!(c.decide.purposes, vec![Purpose::Rework, Purpose::Reading]);
        // Absent, rework decides.
        assert_eq!(Config::default().decide.purposes, vec![Purpose::Rework]);
        assert_eq!(
            toml::from_str::<Config>("").unwrap().decide.purposes,
            vec![Purpose::Rework]
        );
    }

    #[test]
    fn guidance_blocks_parse_inline_and_from_files() {
        let c: Config = toml::from_str(
            "[guidance]\nfiles = [\"docs/defect-shapes.md\"]\n\n[[guidance.block]]\ntitle = \"Path keys\"\ntext = \"Keep keys relative.\"\npaths = [\"clients/path-*.ts\"]\ndiff = \"PathKeyedMap\"\n\n[[guidance.block]]\ntitle = \"Always\"\ntext = \"Read this.\"\nalways = true\n",
        )
        .unwrap();
        assert_eq!(c.guidance.files, vec!["docs/defect-shapes.md"]);
        assert_eq!(c.guidance.blocks.len(), 2);
        assert_eq!(c.guidance.blocks[0].title, "Path keys");
        assert_eq!(c.guidance.blocks[0].paths, vec!["clients/path-*.ts"]);
        assert_eq!(c.guidance.blocks[0].diff.as_deref(), Some("PathKeyedMap"));
        assert!(c.guidance.blocks[1].always);
        assert_eq!(Config::default().guidance, Guidance::default());
    }

    #[test]
    fn branches_name_their_issue() {
        let b = Beads::default();
        assert_eq!(b.issue_of("agent/fp-qyv-checkout-costs"), Some("fp-qyv"));
        assert_eq!(
            b.issue_of("agent/wk-6ynry.12-standing-link-grants"),
            Some("wk-6ynry.12")
        );
        assert_eq!(
            b.issue_of("agent/fp-6v1.5-mine-analysis-2"),
            Some("fp-6v1.5")
        );
        assert_eq!(b.issue_of("agent/mf-2gc"), Some("mf-2gc"));
        assert_eq!(b.issue_of("main"), None);
        assert_eq!(
            b.issue_of("agent/ma-explore-expressive"),
            Some("ma-explore")
        );
        let c: Config = toml::from_str("[beads]\nbranch = \"feature/{id}/\"\n").unwrap();
        assert_eq!(c.beads.issue_of("feature/abc-1x2/thing"), Some("abc-1x2"));
        assert_eq!(c.beads.issue_of("feature/abc-1x2-thing"), None);
    }
}
