//! Gitignore-syntax path lists, compiled one way for everything that takes them from
//! `footprint.toml` (guidance `paths`, `[copies] skip`).

use std::path::Path;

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
            .with_context(|| format!("{what}: bad paths glob {g:?}"))?;
    }
    builder
        .build()
        .with_context(|| format!("{what}: bad paths globs"))
}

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
