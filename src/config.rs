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
//! files = ["**/*.stories.ts"]                         # and files matching these (globs)
//! mirror_dirs = ["unit", "integration", "functional", "e2e"]
//! generic_names = ["mod", "lib", "main", "common", "tests", "test", "__init__", "conftest"]
//! max_steps = 3              # how far a test named for a file may sit from it
//! wrapper_max_tokens = 150   # a thin wrapper's size, in tokens of code
//! wrapper_max_functions = 1
//!
//! [selection]
//! tool = "determinator"                  # determinator | nextest-rdeps | cargo-test
//! rules = "ci/determinator/rules.toml"   # the determinator's rules file
//! ci = [".mf/workflows", "ci"]           # more files or directories CI's commands are in
//! ```

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

/// The file fp looks for at the root of what it measures.
pub const FILE: &str = "footprint.toml";

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub paths: Paths,
    pub tests: Tests,
    pub selection: Selection,
}

/// What to measure.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Paths {
    /// Globs (gitignore syntax, from the root) to leave out, on top of `--exclude`: code the
    /// project keeps but didn't write (a copied library, test inputs).
    pub exclude: Vec<String>,
}

/// Which files are tests, and how tests are linked to the code they test.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Tests {
    /// Directories whose files are all tests.
    pub dirs: Vec<String>,
    /// Globs (gitignore syntax, from the root) of more test files.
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

impl Config {
    /// The configuration for measuring `root`: the file `explicit` names, else `root`'s
    /// `footprint.toml`, else the defaults.
    pub fn load(root: &Path, explicit: Option<&Path>) -> Result<Config> {
        let path: PathBuf = match explicit {
            Some(p) => p.to_path_buf(),
            None => {
                let p = root.join(FILE);
                if !p.is_file() {
                    return Ok(Config::default());
                }
                p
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
}
