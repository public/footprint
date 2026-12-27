//! Gitignore-syntax path lists, compiled one way for everything that takes them from
//! `footprint.toml` (guidance `paths`, `[copies] skip`, `[tests] files`, `[couple] global`,
//! `[dead] roots`), and what their paths count from ([`Base`]).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

/// Compile gitignore lines (a leading `!` re-includes). `what` names the setting in errors.
pub fn compile<S: AsRef<str>>(lines: &[S], what: &str) -> Result<Gitignore> {
    let mut builder = GitignoreBuilder::new(".");
    builder.allow_unclosed_class(false);
    for g in lines {
        let g = g.as_ref();
        builder
            .add_line(None, g)
            .with_context(|| format!("{what}: bad pattern {g:?}"))?;
    }
    builder
        .build()
        .with_context(|| format!("{what}: bad patterns"))
}

/// A file name no pattern spells out or meets by chance, short of a negated class (`[!a]*`
/// meets it): what a list says of a file by this name in a directory, it says of whatever that
/// directory could hold.
pub const ANY_NAME: &str = "\u{1}any file\u{1}";

/// Whether the repository-relative `path` matches: the path itself or any parent directory.
/// Check the path before its parents, so a `!` negation can bring a file back even when its
/// directory matched an earlier pattern (git's own check-ignore cannot re-include it). Skip
/// the empty parent of a root-level path: a wildcard directory pattern must not match the
/// root itself.
pub fn matches(set: &Gitignore, path: &str) -> bool {
    let path = Path::new(path);
    if path.has_root() {
        return set.matched(path, false).is_ignore();
    }
    let mut current = path;
    loop {
        let is_dir = current != path;
        match set.matched(current, is_dir) {
            Match::Ignore(_) => return true,
            Match::Whitelist(_) => return false,
            Match::None => {}
        }
        match current.parent() {
            Some(parent) if !parent.as_os_str().is_empty() && parent != Path::new(".") => {
                current = parent;
            }
            _ => return false,
        }
    }
}

/// What a setting's paths count from: the repository's root, or outside a repository the
/// directory measured (a named file's directory). So a file's answer doesn't depend on the
/// directory fp is started in, or on how much of the repository it measures.
#[derive(Clone, Debug, Default)]
pub struct Base {
    dirs: Vec<PathBuf>,
    /// Paths measured that go through a symlink, each with where it leads within `dirs`.
    links: Vec<(PathBuf, PathBuf)>,
}

impl Base {
    /// `repo` is the root of the repository whose configuration is read, if it is in one;
    /// `roots` are the paths measured.
    pub fn new(repo: Option<&Path>, roots: &[PathBuf]) -> Base {
        let measured = roots.iter().map(|r| {
            let mut r = absolute(r);
            if r.is_file() {
                r.pop();
            }
            r
        });
        let dirs = match repo {
            Some(repo) => vec![absolute(repo)],
            None => measured.clone().collect(),
        };
        let links = measured
            .filter_map(|root| {
                let route = dirs
                    .iter()
                    .find_map(|d| Some(d.join(real_route(d, &root)?)))?;
                (route != root).then_some((root, route))
            })
            .collect();
        Base { dirs, links }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.dirs.is_empty()
    }

    /// `path` (as given, so from the current directory or absolute) from this base, with `/`
    /// separators; `None` outside it, where no setting's path matches. The empty base (the
    /// default) takes `path` as relative to it already.
    pub fn relative(&self, path: &Path) -> Option<String> {
        self.split(path).map(|(_, relative)| relative)
    }

    /// `relative`, and the base directory it is from (empty for the empty base).
    pub(crate) fn split(&self, path: &Path) -> Option<(&Path, String)> {
        let (base, relative) = if self.dirs.is_empty() {
            (
                Path::new(""),
                path.strip_prefix(".").unwrap_or(path).to_path_buf(),
            )
        } else {
            let mut path = absolute(path);
            // What was found through a link counts where it is.
            if let Some(real) = self.links.iter().find_map(|(link, real)| {
                let rest = path.strip_prefix(link).ok()?;
                Some(real.components().chain(rest.components()).collect())
            }) {
                path = real;
            }
            self.dirs
                .iter()
                .find_map(|d| Some((d.as_path(), path.strip_prefix(d).ok()?.to_path_buf())))?
        };
        Some((base, relative.to_string_lossy().replace('\\', "/")))
    }
}

/// `path` from `base`, with the symlinks of both followed, so that a second route to a directory
/// gives the same answers as the first; `None` where it isn't in it, or either doesn't exist.
pub(crate) fn real_route(base: &Path, path: &Path) -> Option<PathBuf> {
    let (base, path) = (base.canonicalize().ok()?, path.canonicalize().ok()?);
    path.strip_prefix(base).ok().map(Path::to_path_buf)
}

pub(crate) fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path)
        .map(|p| crate::resolve::normalise(&p))
        .unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(lines: &[&str]) -> Gitignore {
        compile(lines, "test").unwrap()
    }

    #[test]
    fn star_does_not_cross_slashes() {
        let s = set(&["src/*.rs"]);
        assert!(matches(&s, "src/a.rs"));
        assert!(!matches(&s, "src/a/b.rs"));
    }

    #[test]
    fn directory_wildcards_do_not_match_root_level_files() {
        for g in ["*/", "/*/", "**/", "/**/"] {
            let s = set(&[g]);
            assert!(!matches(&s, "a.rs"), "{g}");
            assert!(matches(&s, "src/a.rs"), "{g}");
        }
    }

    #[test]
    fn a_bang_line_brings_a_file_back_and_an_empty_list_matches_nothing() {
        let s = set(&["docs/", "!docs/a.md"]);
        assert!(!matches(&s, "docs/a.md"));
        assert!(matches(&s, "docs/b.md"));
        let none = set(&[] as &[&str]);
        assert!(!matches(&none, "examples/a.rs"));
    }
}
