//! A repository's history as the files each change touched: the ground truth for "how much
//! code a change touches", in any language.
//!
//! Each commit becomes a record of its changed files (lines added and deleted, renames
//! followed), with the module each file belongs to. Commits that don't stand for one change
//! are kept but marked `skipped` with the reason: merges, and commits touching more files
//! than `max_files` (sweeping reformats, imports, mass renames). Files that aren't anyone's
//! edit are dropped from every commit: lockfiles, and generated or vendored paths (built-in
//! patterns plus the caller's `--exclude` globs). Authors aren't stored; a commit whose
//! author looks like a bot is marked so it can be left out.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use globset::{Glob, GlobSet, GlobSetBuilder};
use serde::Serialize;

use crate::lang::Language;

/// Files no one edits by hand.
const LOCKFILES: &[&str] = &[
    "Cargo.lock",
    "package-lock.json",
    "npm-shrinkwrap.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lockb",
    "go.sum",
    "poetry.lock",
    "uv.lock",
    "Pipfile.lock",
    "pdm.lock",
];

/// Paths that are generated or vendored in most repositories.
const GENERATED: &[&str] = &[
    "**/vendor/**",
    "**/third_party/**",
    "**/node_modules/**",
    "**/dist/**",
    "**/*.min.js",
    "**/*.pb.go",
    "**/*_pb2.py",
    "**/*.generated.*",
    "**/*_generated.*",
];

/// Manifests whose directory is a module boundary.
const MANIFESTS: &[&str] = &[
    "Cargo.toml",
    "package.json",
    "go.mod",
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CommitRecord {
    pub kind: &'static str,
    pub commit: String,
    /// Its first parent, the revision the change started from (empty for a root commit).
    pub parent: String,
    /// Author time, Unix seconds.
    pub time: i64,
    /// Why the commit doesn't stand for one change, if it doesn't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<&'static str>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bot: bool,
    pub files: Vec<FileChange>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FileChange {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub renamed_from: Option<String>,
    /// Lines added and deleted; `None` for a binary file.
    pub added: Option<u64>,
    pub deleted: Option<u64>,
    /// The module it belongs to: the directory of the nearest manifest (`Cargo.toml`,
    /// `package.json`, `go.mod`, `pyproject.toml`…) above it, else its top-level directory.
    pub module: String,
    /// The language, when it is one fp reads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
}

pub struct Options {
    pub max_files: usize,
    pub exclude: Vec<String>,
    /// Passed to `git log` (`--since=…`, a revision range); empty for all of HEAD's history.
    pub log_args: Vec<String>,
}

/// Every commit reachable from HEAD (or as `log_args` say), newest first.
pub fn mine(repo: &Path, options: &Options) -> Result<Vec<CommitRecord>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["log", "-z", "-M", "--numstat"])
        .arg("--format=%x1e%H%x1f%P%x1f%at%x1f%ae%x1f")
        .args(&options.log_args)
        .output()
        .context("running git log")?;
    if !output.status.success() {
        bail!(
            "git log failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let ignored = ignored_paths(&options.exclude)?;
    let mut modules = Modules::new(repo);

    let mut out = Vec::new();
    for chunk in text.split('\x1e').filter(|c| !c.is_empty()) {
        let mut fields = chunk.splitn(5, '\x1f');
        let commit = fields.next().unwrap_or("").to_owned();
        let parents: Vec<&str> = fields.next().unwrap_or("").split_whitespace().collect();
        let time = fields.next().unwrap_or("0").parse().unwrap_or(0);
        let email = fields.next().unwrap_or("");
        let changes = parse_numstat(fields.next().unwrap_or(""));

        let files: Vec<FileChange> = changes
            .into_iter()
            .filter(|c| !is_ignored(&c.path, &ignored))
            .map(|c| {
                let module = modules.of(&c.path);
                let language = Language::of(Path::new(&c.path)).map(|(l, _)| l);
                FileChange {
                    module,
                    language,
                    ..c
                }
            })
            .collect();
        let skipped = if parents.len() > 1 {
            Some("merge")
        } else if files.len() > options.max_files {
            Some("too many files")
        } else {
            None
        };
        out.push(CommitRecord {
            kind: "commit",
            commit,
            parent: parents.first().copied().unwrap_or("").to_owned(),
            time,
            skipped,
            bot: looks_like_bot(email),
            files,
        });
    }
    Ok(out)
}

/// The file entries after a commit's header: `added\tdeleted\tpath\0`, or for a rename
/// `added\tdeleted\t\0old\0new\0`; binary files have `-` counts.
fn parse_numstat(body: &str) -> Vec<FileChange> {
    let mut out = Vec::new();
    let mut tokens = body.split('\0').map(|t| t.trim_start_matches('\n'));
    while let Some(token) = tokens.next() {
        let mut parts = token.splitn(3, '\t');
        let (Some(added), Some(deleted), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let count = |s: &str| s.parse::<u64>().ok();
        let (path, renamed_from) = if path.is_empty() {
            let old = tokens.next().unwrap_or("").to_owned();
            let new = tokens.next().unwrap_or("").to_owned();
            (new, Some(old))
        } else {
            (path.to_owned(), None)
        };
        if path.is_empty() {
            continue;
        }
        out.push(FileChange {
            path,
            renamed_from,
            added: count(added),
            deleted: count(deleted),
            module: String::new(),
            language: None,
        });
    }
    out
}

fn ignored_paths(exclude: &[String]) -> Result<GlobSet> {
    let mut set = GlobSetBuilder::new();
    for pattern in GENERATED
        .iter()
        .copied()
        .chain(exclude.iter().map(String::as_str))
    {
        // A bare directory (`experiments/`) means everything under it.
        let pattern = if pattern.ends_with('/') {
            format!("{pattern}**")
        } else {
            pattern.to_owned()
        };
        set.add(Glob::new(&pattern).with_context(|| format!("bad glob {pattern}"))?);
    }
    Ok(set.build()?)
}

fn is_ignored(path: &str, ignored: &GlobSet) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    LOCKFILES.contains(&name) || ignored.is_match(path)
}

/// Bots by their address: `…[bot]@…`, `bot@…`, `…-bot@…`, `noreply` service accounts.
fn looks_like_bot(email: &str) -> bool {
    let local = email.split('@').next().unwrap_or("").to_ascii_lowercase();
    local.contains("[bot]") || local == "bot" || local.ends_with("-bot") || local.ends_with("bot]")
}

/// Module boundaries, found from manifests on disk and remembered per directory.
struct Modules {
    repo: PathBuf,
    by_dir: HashMap<String, String>,
}

impl Modules {
    fn new(repo: &Path) -> Self {
        Modules {
            repo: repo.to_path_buf(),
            by_dir: HashMap::new(),
        }
    }

    /// The module of a repo-relative path: the nearest directory above it holding a manifest
    /// (as the repository is now), else its top-level directory, else `.` for a root file.
    fn of(&mut self, path: &str) -> String {
        let dir = match path.rfind('/') {
            Some(i) => &path[..i],
            None => "",
        };
        if let Some(m) = self.by_dir.get(dir) {
            return m.clone();
        }
        let mut current = dir.to_owned();
        let found = loop {
            let abs = self.repo.join(&current);
            if MANIFESTS.iter().any(|m| abs.join(m).is_file()) {
                break Some(if current.is_empty() {
                    ".".to_owned()
                } else {
                    current.clone()
                });
            }
            match current.rfind('/') {
                Some(i) => current.truncate(i),
                None if !current.is_empty() => current.clear(),
                None => break None,
            }
        };
        let module = found.unwrap_or_else(|| match dir.split('/').next() {
            Some(top) if !top.is_empty() => top.to_owned(),
            _ => ".".to_owned(),
        });
        // A manifest at the root makes everything one module; prefer the top-level directory
        // then, so a repository without nested manifests still has boundaries.
        let module = if module == "." && !dir.is_empty() {
            dir.split('/').next().unwrap_or(".").to_owned()
        } else {
            module
        };
        self.by_dir.insert(dir.to_owned(), module.clone());
        module
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numstat_entries_and_renames() {
        let body =
            "\0\n3\t1\tsrc/a.rs\0-\t-\timg.png\0".to_owned() + "2\t0\t\0old/b.rs\0new/b.rs\0";
        let files = parse_numstat(&body);
        assert_eq!(files.len(), 3);
        assert_eq!(
            (files[0].path.as_str(), files[0].added, files[0].deleted),
            ("src/a.rs", Some(3), Some(1))
        );
        assert_eq!((files[1].added, files[1].deleted), (None, None));
        assert_eq!(files[2].path, "new/b.rs");
        assert_eq!(files[2].renamed_from.as_deref(), Some("old/b.rs"));
    }

    #[test]
    fn ignored_files() {
        let set = ignored_paths(&["experiments/".to_owned()]).unwrap();
        assert!(is_ignored("Cargo.lock", &set));
        assert!(is_ignored("web/package-lock.json", &set));
        assert!(is_ignored("third_party/x/lib.rs", &set));
        assert!(is_ignored("experiments/a/b.rs", &set));
        assert!(!is_ignored("src/lib.rs", &set));
    }

    #[test]
    fn bots() {
        assert!(looks_like_bot("dependabot[bot]@users.noreply.github.com"));
        assert!(looks_like_bot("renovate-bot@x.org"));
        assert!(!looks_like_bot("alex@example.com"));
        assert!(!looks_like_bot("robot.smith@example.com"));
    }

    #[test]
    fn a_real_history() {
        // This repository's own history: its first commit added the crate.
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
        if !repo.join(".git").exists() {
            return;
        }
        let options = Options {
            max_files: 50,
            exclude: Vec::new(),
            log_args: Vec::new(),
        };
        let commits = mine(repo, &options).unwrap();
        let first = commits.last().unwrap();
        assert!(first.parent.is_empty());
        let paths: Vec<&str> = first.files.iter().map(|f| f.path.as_str()).collect();
        assert!(paths.contains(&"src/main.rs"));
        // Cargo.lock is no one's edit.
        assert!(!paths.contains(&"Cargo.lock"));
        let main = first
            .files
            .iter()
            .find(|f| f.path == "src/main.rs")
            .unwrap();
        assert_eq!(main.module, "src");
        assert_eq!(main.language, Some(Language::Rust));
    }
}
