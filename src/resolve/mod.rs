//! Map each file's imports to the files they name.
//!
//! Shaped after ast-metrics' `dependency` package (internal/engine/dependency/resolver.go): a
//! resolver indexes the analysed files of its language once ("scoped" to them), then resolves
//! one import at a time. ast-metrics' `handled` flag and its `LibraryTeller` /
//! `StandardLibraryTeller` interfaces become the [`Target`] enum here.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::imports::Import;
use crate::lang::Language;
use crate::measure::FileMetrics;

mod go;
mod python;
mod python_stdlib;
mod rust;
pub(crate) mod typescript;

/// Index of a file in the slice the resolvers were scoped to.
pub type FileId = usize;

/// What an import names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// Files of the analysed code. Several when the import names a unit made of several files
    /// (a Go package), or when it is ambiguous among equals.
    Files(Vec<FileId>),
    /// The language's standard library, by top-level name (`std`, `os`, `fmt`).
    Std(String),
    /// A third-party library, by top-level name.
    Library(String),
    /// Looks like the project's own code, but names no analysed file.
    Unresolved,
    /// A file that exists but isn't code footprint reads (a stylesheet, a `.vue` or `.json`
    /// file): neither a dependency edge nor unresolved.
    Elsewhere,
}

/// Resolves the imports of one language's files.
pub trait ScopedResolver: Sync {
    fn resolve(&self, file: FileId, import: &Import) -> Target;

    /// Whether the language only compiles `file` when another file declares it (Rust's
    /// `mod`). Crate roots and files outside any package don't.
    fn needs_declaration(&self, _file: FileId) -> bool {
        false
    }

    /// The root files of the crate (or package) `file` is in, when the language has one
    /// (Rust's `lib.rs`): every use of the crate from outside goes through them.
    fn crate_roots(&self, _file: FileId) -> Vec<FileId> {
        Vec::new()
    }
}

/// A resolver for every language that has one, scoped to `files`.
pub fn scoped(files: &[FileMetrics]) -> BTreeMap<Language, Box<dyn ScopedResolver + '_>> {
    let mut out: BTreeMap<Language, Box<dyn ScopedResolver + '_>> = BTreeMap::new();
    out.insert(Language::Go, Box::new(go::Scoped::new(files)));
    out.insert(Language::Python, Box::new(python::Scoped::new(files)));
    out.insert(Language::Rust, Box::new(rust::Scoped::new(files)));
    out.insert(
        Language::TypeScript,
        Box::new(typescript::Scoped::new(files)),
    );
    out
}

/// Keys to the files registered under them, with sorted, de-duplicated results so the graph
/// is the same on every run, whatever order files were parsed in. Port of ast-metrics'
/// `dependency.Index` (internal/engine/dependency/index.go).
#[derive(Default)]
pub struct Index {
    entries: BTreeMap<String, BTreeSet<FileId>>,
}

impl Index {
    pub fn add(&mut self, key: String, file: FileId) {
        self.entries.entry(key).or_default().insert(file);
    }

    pub fn get(&self, key: &str) -> Vec<FileId> {
        self.entries
            .get(key)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    /// The files registered under `key`, only when there is exactly one: for guesses, which
    /// are only acceptable when there is nothing to choose between.
    pub fn get_unambiguous(&self, key: &str) -> Vec<FileId> {
        let found = self.get(key);
        if found.len() == 1 { found } else { Vec::new() }
    }
}

/// `path` with `.` and `..` components folded away, without touching the filesystem.
pub fn normalise(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_normalise() {
        assert_eq!(
            normalise(Path::new("./a/b/../c.rs")),
            PathBuf::from("a/c.rs")
        );
        assert_eq!(normalise(Path::new("a/./b.rs")), PathBuf::from("a/b.rs"));
    }
}
