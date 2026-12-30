//! A repository's history as the files each change touched: the ground truth for "how much
//! code a change touches", in any language.
//!
//! Each commit becomes a record of its changed files (lines added and deleted, renames
//! followed), with the module each file belongs to. Commits that don't stand for one change
//! are kept but marked `skipped` with the reason: merges, and commits touching more files
//! than `max_files` (sweeping reformats, imports, mass renames). Files that aren't anyone's
//! edit are dropped from every commit: lockfiles, and generated or vendored paths (built-in
//! patterns plus the caller's `--exclude` globs). Addresses aren't written out; a commit
//! whose author looks like a bot is marked so it can be left out, and co-authors named in
//! trailer lines are kept internally to count them as authors.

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
    "**/_vendor/**",
    "**/node_modules/**",
    "**/dist/**",
    "**/*.min.js",
    "**/*.pb.go",
    "**/*_pb2.py",
    "**/*.generated.*",
    "**/*_generated.*",
];

/// Manifests whose directory is a module boundary, and a project of its own to the test
/// conventions (`crate::testcode`).
pub(crate) const MANIFESTS: &[&str] = &[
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
    /// The author's email, to count distinct authors; never written out.
    #[serde(skip)]
    pub author: String,
    /// Emails of co-authors in the message's trailer block; never written out.
    #[serde(skip)]
    pub co_authors: Vec<String>,
    /// Why the commit doesn't stand for one change, if it doesn't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<&'static str>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bot: bool,
    /// What its message says about it (the message itself isn't kept).
    #[serde(flatten)]
    pub message: Message,
    pub files: Vec<FileChange>,
}

/// What a commit message says: its conventional-commit type and scope
/// (https://www.conventionalcommits.org), whether it is a fix, and the issues it names.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Message {
    /// `feat`, `fix`, `refactor`… from `type(scope)!: subject`.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub change_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub breaking: bool,
    /// How it was found to fix something: `type` (its type is `fix`), or `keyword` (no
    /// conventional type, and its subject starts with fix/bugfix or speaks of a bug).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<&'static str>,
    /// Issues it names: `#123`, `GH-123`, and ids in `(…)` at the end of the subject or
    /// after `Part of`, `Closes`, `Fixes` or `Refs` (Beads' `wk-6ynry.31`, Jira's `ABC-12`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<String>,
}

/// Conventional-commit types (the specification's `feat` and `fix`, and the common set from
/// @commitlint/config-conventional). Another word before a colon is an area
/// (`client: retry on reset`), not a type.
const TYPES: &[&str] = &[
    "feat", "fix", "docs", "style", "refactor", "perf", "test", "build", "ci", "chore", "revert",
];

/// Read a commit's subject and body.
pub fn message(subject: &str, body: &str) -> Message {
    let mut m = Message::default();
    let subject = subject.trim();
    if let Some((head, _)) = subject.split_once(": ") {
        let breaking = head.ends_with('!');
        let head = head.trim_end_matches('!');
        let (kind, scope) = match head.split_once('(') {
            Some((k, rest)) if rest.ends_with(')') => (k, Some(&rest[..rest.len() - 1])),
            Some(_) => ("", None),
            None => (head, None),
        };
        if TYPES.contains(&kind) {
            m.change_type = Some(kind.to_owned());
            m.scope = scope.filter(|s| !s.is_empty()).map(str::to_owned);
            m.breaking = breaking || body.contains("BREAKING CHANGE");
        }
    }
    m.fix = match m.change_type.as_deref() {
        Some("fix") => Some("type"),
        Some(_) => None,
        None => {
            // After an area prefix (`client: fix the retry`), the subject proper.
            let rest = subject.split_once(": ").map_or(subject, |(_, r)| r);
            let lower = rest.to_lowercase();
            let first = lower.split_whitespace().next().unwrap_or("");
            (matches!(first, "fix" | "fixes" | "fixed" | "bugfix" | "hotfix")
                || lower
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|w| w == "bug" || w == "bugs"))
            .then_some("keyword")
        }
    };
    m.issues = issue_refs(subject, body);
    m
}

fn issue_refs(subject: &str, body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |id: &str| {
        let id = id.trim_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | '(' | ')'));
        if is_issue_id(id) && !out.iter().any(|o| o == id) {
            out.push(id.to_owned());
        }
    };
    let text = format!("{subject}\n{body}");
    for word in text.split_whitespace() {
        let w = word.trim_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | '(' | ')'));
        if let Some(n) = w.strip_prefix('#')
            && !n.is_empty()
            && n.chars().all(|c| c.is_ascii_digit())
        {
            add(w);
        }
    }
    // `(id)` closing the subject; `(id, id)` too.
    if let Some(open) = subject.rfind('(')
        && subject.ends_with(')')
    {
        for id in subject[open + 1..subject.len() - 1].split([',', ' ']) {
            add(id);
        }
    }
    // `Part of id.`, `Closes id`, … (the word before the id).
    let words: Vec<&str> = text.split_whitespace().collect();
    for pair in words.windows(2) {
        let lead = pair[0].to_lowercase();
        if matches!(
            lead.as_str(),
            "of" | "closes" | "fixes" | "refs" | "resolves"
        ) {
            add(pair[1]);
        }
    }
    out
}

/// `#123`, or `prefix-id` where the prefix is letters and the id has a digit or is a
/// Beads-style base-36 id (`GH-12`, `ABC-123`, `wk-6ynry.31`, `fp-i3i`).
fn is_issue_id(id: &str) -> bool {
    if let Some(n) = id.strip_prefix('#') {
        return !n.is_empty() && n.chars().all(|c| c.is_ascii_digit());
    }
    let Some((prefix, rest)) = id.split_once('-') else {
        return false;
    };
    let base = rest.split('.').next().unwrap_or("");
    (2..=10).contains(&prefix.len())
        && prefix.chars().all(|c| c.is_ascii_alphabetic())
        && (3..=12).contains(&base.len())
        && base.chars().all(|c| c.is_ascii_alphanumeric())
        && base.chars().any(|c| c.is_ascii_digit())
        && rest
            .split('.')
            .skip(1)
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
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
    /// Files to leave out: gitignore lines, from the repository's root.
    pub exclude: Vec<String>,
    /// Passed to `git log` (`--since=…`, a revision range); empty for all of HEAD's history.
    pub log_args: Vec<String>,
}

/// A commit's header as NUL-separated fields behind a marker. Git commit messages can't hold
/// NUL, so message bytes can't end a field or start a record.
const LOG_FORMAT: &str = "--format=%x00fp-commit%x00%H%x00%P%x00%at%x00%ae%x00%s%x00%b%x00%(trailers:key=Co-authored-by,valueonly,separator=%x1f)%x00";
const MARKER: &str = "fp-commit";

/// A full object id: 40 (SHA-1) or 64 (SHA-256) lowercase hex digits.
pub(crate) fn is_object_id(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

struct RawCommit {
    commit: String,
    parents: Vec<String>,
    time: i64,
    email: String,
    subject: String,
    body: String,
    co_authors: Vec<String>,
    changes: Vec<FileChange>,
}

/// Read `git log -z --numstat` output made with `LOG_FORMAT`. Records start at the marker
/// token in header position; a record whose commit or parent isn't an object id is dropped.
fn parse_log(text: &str) -> Vec<RawCommit> {
    let mut out = Vec::new();
    let mut tokens = text.split('\0').peekable();
    while let Some(token) = tokens.next() {
        if token != MARKER {
            continue;
        }
        let mut field = || tokens.next().unwrap_or("");
        let commit = field().to_owned();
        let parents: Vec<String> = field().split_whitespace().map(str::to_owned).collect();
        let time = field().parse().unwrap_or(0);
        let email = field().to_owned();
        let subject = field().to_owned();
        let body = field().to_owned();
        let co_authors = field().split('\x1f').filter_map(coauthor_email).collect();
        let changes = numstat_entries(&mut tokens);
        if !is_object_id(&commit) || !parents.iter().all(|p| is_object_id(p)) {
            continue;
        }
        out.push(RawCommit {
            commit,
            parents,
            time,
            email,
            subject,
            body,
            co_authors,
            changes,
        });
    }
    out
}

/// Every commit reachable from HEAD (or as `log_args` say), newest first.
pub fn mine(repo: &Path, options: &Options) -> Result<Vec<CommitRecord>> {
    mine_cached(repo, options, None)
}

/// A commit as git reported it, before fp's reading of it: all that is kept on disk. It
/// depends only on the commit (ids are content hashes) and on `git log -M`, never on
/// `Options`, the manifests on disk or fp's rules, which are applied after loading.
#[derive(serde::Serialize, serde::Deserialize)]
struct StoredCommit {
    commit: String,
    parents: Vec<String>,
    time: i64,
    email: String,
    subject: String,
    body: String,
    co_authors: Vec<String>,
    /// (path, renamed from, added, deleted)
    changes: Vec<StoredChange>,
}

/// (path, renamed from, added, deleted)
type StoredChange = (String, Option<String>, Option<u64>, Option<u64>);

/// Bump when what `git log` is asked for, or how it is read into a `StoredCommit`, changes.
const STORE_VERSION: u32 = 3;

impl From<&RawCommit> for StoredCommit {
    fn from(r: &RawCommit) -> Self {
        StoredCommit {
            commit: r.commit.clone(),
            parents: r.parents.clone(),
            time: r.time,
            email: r.email.clone(),
            subject: r.subject.clone(),
            body: r.body.clone(),
            co_authors: r.co_authors.clone(),
            changes: r
                .changes
                .iter()
                .map(|c| (c.path.clone(), c.renamed_from.clone(), c.added, c.deleted))
                .collect(),
        }
    }
}

impl From<StoredCommit> for RawCommit {
    fn from(s: StoredCommit) -> Self {
        RawCommit {
            commit: s.commit,
            parents: s.parents,
            time: s.time,
            email: s.email,
            subject: s.subject,
            body: s.body,
            co_authors: s.co_authors,
            changes: s
                .changes
                .into_iter()
                .map(|(path, renamed_from, added, deleted)| FileChange {
                    path,
                    renamed_from,
                    added,
                    deleted,
                    module: String::new(),
                    language: None,
                })
                .collect(),
        }
    }
}

/// Where a repository's caches live: `fp/` in its git directory (shared by worktrees, never
/// part of a commit), or the directory in `FP_CACHE_DIR`; `FP_CACHE_DIR=off` turns them off.
/// Everything in it can be deleted at any time: fp rebuilds what it finds missing.
pub fn cache_dir(repo: &Path) -> Option<PathBuf> {
    match std::env::var_os("FP_CACHE_DIR") {
        Some(d) if d == "off" => return None,
        Some(d) if !d.is_empty() => return Some(PathBuf::from(d)),
        _ => {}
    }
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output()
        .ok()?;
    let dir = String::from_utf8(out.stdout).ok()?;
    (out.status.success() && !dir.trim().is_empty()).then(|| Path::new(dir.trim()).join("fp"))
}

fn store_path(dir: &Path) -> PathBuf {
    dir.join(format!("commits-v{STORE_VERSION}.jsonl"))
}

/// The stored commits in `dir`, by id. A missing, unreadable or damaged file is an empty cache
/// (a damaged line is only skipped).
fn load_store(dir: &Path) -> HashMap<String, StoredCommit> {
    let Ok(text) = std::fs::read_to_string(store_path(dir)) else {
        return HashMap::new();
    };
    text.lines()
        .filter_map(|l| serde_json::from_str::<StoredCommit>(l).ok())
        .filter(|c| is_object_id(&c.commit) && c.parents.iter().all(|p| is_object_id(p)))
        .map(|c| (c.commit.clone(), c))
        .collect()
}

/// Replace the store with `commits`, by writing beside it and renaming, so a reader never
/// sees half a file. Failing to write loses only the cache.
fn save_store(dir: &Path, commits: &[&StoredCommit]) {
    let write = || -> std::io::Result<()> {
        use std::io::Write;
        std::fs::create_dir_all(dir)?;
        static SAVES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let tmp = dir.join(format!(
            "commits.{}.{}.tmp",
            std::process::id(),
            SAVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
        for c in commits {
            serde_json::to_writer(&mut out, c)?;
            out.write_all(b"\n")?;
        }
        out.flush()?;
        drop(out);
        std::fs::rename(&tmp, store_path(dir)).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    };
    let _ = write();
}

/// The ids of the commits `log_args` select, newest first.
fn list_commits(repo: &Path, log_args: &[String]) -> Result<Vec<String>> {
    let output = crate::diff_text::command(repo)
        .args(["log", "--format=%H"])
        .env("LC_ALL", "C")
        .args(log_args)
        .output()
        .context("running git log")?;
    if !output.status.success() {
        bail!(
            "git log failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_owned)
        .collect())
}

/// `git log -z -M --numstat` for `args`, read into commits; `stdin` is fed to it when given.
fn log_commits(repo: &Path, args: &[String], stdin: Option<&str>) -> Result<Vec<RawCommit>> {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = crate::diff_text::command(repo)
        .args(["log", "-z", "-M", "--numstat"])
        .env("LC_ALL", "C")
        .args(crate::diff_text::AS_GIT_MAKES_IT)
        .arg(LOG_FORMAT)
        .args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("running git log")?;
    // Written from a thread: git answers while it reads, and a full pipe would block both.
    let feeder = stdin.map(|ids| {
        let mut pipe = child.stdin.take().expect("piped stdin");
        let ids = ids.to_owned();
        std::thread::spawn(move || pipe.write_all(ids.as_bytes()))
    });
    let output = child.wait_with_output().context("running git log")?;
    if let Some(f) = feeder {
        let _ = f.join();
    }
    if !output.status.success() {
        bail!(
            "git log failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(parse_log(&String::from_utf8_lossy(&output.stdout)))
}

/// The raw commits `log_args` select, newest first: from the store in `cache` for the ones it
/// holds, from git for the rest, which are then stored.
fn raw_commits(repo: &Path, log_args: &[String], cache: Option<&Path>) -> Result<Vec<RawCommit>> {
    let Some(dir) = cache else {
        return log_commits(repo, log_args, None);
    };
    let ids = list_commits(repo, log_args)?;
    let mut store = load_store(dir);
    let missing: Vec<&String> = ids.iter().filter(|id| !store.contains_key(*id)).collect();
    if !missing.is_empty() {
        let mut input = String::new();
        for id in &missing {
            input.push_str(id);
            input.push('\n');
        }
        let found = log_commits(
            repo,
            &["--no-walk=unsorted".into(), "--stdin".into()],
            Some(&input),
        )?;
        for raw in &found {
            store.insert(raw.commit.clone(), StoredCommit::from(raw));
        }
        let all: Vec<&StoredCommit> = store.values().collect();
        save_store(dir, &all);
    }
    Ok(ids
        .iter()
        .filter_map(|id| store.remove(id))
        .map(RawCommit::from)
        .collect())
}

/// `mine`, reading commits it has seen before from the store in `cache` (see `cache_dir`).
pub fn mine_cached(
    repo: &Path,
    options: &Options,
    cache: Option<&Path>,
) -> Result<Vec<CommitRecord>> {
    mine_cached_in(repo, None, options, cache)
}

/// `mine_cached`, with the work tree's root already known (`root`): git is asked for it only
/// when `None` (the caller has just asked `git rev-parse --show-toplevel` itself).
pub fn mine_cached_in(
    repo: &Path,
    root: Option<&Path>,
    options: &Options,
    cache: Option<&Path>,
) -> Result<Vec<CommitRecord>> {
    let raws = raw_commits(repo, &options.log_args, cache)?;
    let ignored = generated_paths()?;
    let excluded = crate::globs::compile(&options.exclude, "--exclude")?;
    // The paths git reports are from the repository's root, whatever directory `repo` is.
    let root = root
        .map(Path::to_path_buf)
        .unwrap_or_else(|| crate::history::whole_repo(repo));
    let mut modules = Modules::new(&root);

    let mut out = Vec::new();
    for raw in raws {
        let RawCommit {
            commit,
            parents,
            time,
            email,
            subject,
            body,
            co_authors,
            changes,
        } = raw;
        let (subject, body, email) = (subject.as_str(), body.as_str(), email.as_str());

        let files: Vec<FileChange> = changes
            .into_iter()
            .filter(|c| {
                !is_ignored(&c.path, &ignored) && !crate::globs::matches(&excluded, &c.path)
            })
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
            parent: parents.first().cloned().unwrap_or_default(),
            time,
            author: email.to_owned(),
            co_authors,
            skipped,
            bot: looks_like_bot(email),
            message: message(subject, body),
            files,
        });
    }
    Ok(out)
}

/// The file entries after a commit's header: `added\tdeleted\tpath\0`, or for a rename
/// `added\tdeleted\t\0old\0new\0`; binary files have `-` counts.
#[cfg(test)]
fn parse_numstat(body: &str) -> Vec<FileChange> {
    numstat_entries(&mut body.split('\0').peekable())
}

/// Entries up to the next header marker. Only a token where an entry starts can be a marker:
/// the paths of a rename are taken by position, whatever they are called.
fn numstat_entries<'a>(
    tokens: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
) -> Vec<FileChange> {
    let mut out = Vec::new();
    while let Some(&raw) = tokens.peek() {
        let token = raw.trim_start_matches('\n');
        let mut parts = token.splitn(3, '\t');
        let (Some(added), Some(deleted), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            if token == MARKER {
                break;
            }
            tokens.next();
            continue;
        };
        tokens.next();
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

fn generated_paths() -> Result<GlobSet> {
    let mut set = GlobSetBuilder::new();
    for pattern in GENERATED {
        set.add(Glob::new(pattern)?);
    }
    Ok(set.build()?)
}

fn is_ignored(path: &str, ignored: &GlobSet) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    LOCKFILES.contains(&name) || ignored.is_match(path)
}

/// The email in a Co-authored-by trailer's value: `Name <email>`, or a bare address.
fn coauthor_email(value: &str) -> Option<String> {
    let value = value.trim();
    let email = if let Some(start) = value.rfind('<') {
        let rest = &value[start + 1..];
        rest.split_once('>')?.0.trim()
    } else {
        value.split_whitespace().find(|word| word.contains('@'))?
    };
    (!email.is_empty() && email.contains('@')).then(|| email.to_owned())
}

/// Bots by their address: `…[bot]@…`, `bot@…`, `…-bot@…`, `noreply` service accounts.
pub(crate) fn looks_like_bot(email: &str) -> bool {
    let local = email.split('@').next().unwrap_or("").to_ascii_lowercase();
    local.contains("[bot]") || local == "bot" || local.ends_with("-bot") || local.ends_with("bot]")
}

/// Module boundaries, found from manifests on disk and remembered per directory.
pub(crate) struct Modules {
    repo: PathBuf,
    by_dir: HashMap<String, String>,
}

impl Modules {
    pub(crate) fn new(repo: &Path) -> Self {
        Modules {
            repo: repo.to_path_buf(),
            by_dir: HashMap::new(),
        }
    }

    /// The module of a repo-relative path: the nearest directory above it holding a manifest
    /// (as the repository is now), else its top-level directory, else `.` for a root file.
    pub(crate) fn of(&mut self, path: &str) -> String {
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
    fn conventional_messages() {
        let m = message("fix(edge): strip client headers (wk-6ynry.31)", "");
        assert_eq!(m.change_type.as_deref(), Some("fix"));
        assert_eq!(m.scope.as_deref(), Some("edge"));
        assert_eq!(m.fix, Some("type"));
        assert_eq!(m.issues, ["wk-6ynry.31"]);
        let m = message("feat!: drop v1", "Part of fp-i3i.\nCloses #12");
        assert_eq!(
            (m.change_type.as_deref(), m.breaking, m.fix),
            (Some("feat"), true, None)
        );
        assert_eq!(m.issues, ["#12", "fp-i3i"]);
        let m = message("refactor: split lexer", "BREAKING CHANGE: lexer API");
        assert!(m.breaking);
    }

    #[test]
    fn messages_without_a_type() {
        assert_eq!(message("Fix crash on empty input", "").fix, Some("keyword"));
        assert_eq!(message("Handle the bug in parser", "").fix, Some("keyword"));
        assert_eq!(message("Add debugging output", "").fix, None);
        assert_eq!(message("Update README", "").change_type, None);
        // A colon isn't a type unless the head is one lowercase word.
        assert_eq!(message("Note: this changes X", "").change_type, None);
        assert_eq!(message("WIP stuff: more", "").change_type, None);
        // An area prefix isn't a type; the keyword is read after it.
        let m = message("client: fix the retry on reset", "");
        assert_eq!((m.change_type, m.fix), (None, Some("keyword")));
        // Words that only look like ids aren't.
        assert!(message("Merge e-mail and x-ray work", "").issues.is_empty());
    }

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

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    #[test]
    fn object_ids_are_40_or_64_lowercase_hex() {
        assert!(is_object_id(A));
        assert!(is_object_id(&"0f".repeat(32)));
        for bad in [
            "",
            "../../x",
            &A[..39],
            &"a".repeat(41),
            &A.to_uppercase(),
            &format!("{}/", &A[..39]),
            &format!("{}\n", &A[..39]),
            &"g".repeat(40),
        ] {
            assert!(!is_object_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn records_with_bad_ids_are_dropped() {
        let rec =
            |c: &str, p: &str| format!("\0{MARKER}\0{c}\0{p}\01\0e@x\0s\0b\0\0\n1\t0\ta.rs\0");
        let text = [rec(A, B), rec("../../x", B), rec(A, "../../x"), rec(B, "")].concat();
        let got = parse_log(&text);
        let ids: Vec<&str> = got.iter().map(|c| c.commit.as_str()).collect();
        assert_eq!(ids, [A, B]);
        assert_eq!(got[0].changes.len(), 1);
    }

    #[test]
    fn message_bytes_cannot_make_records_and_a_path_cannot_make_a_header() {
        let msg = format!("hi\x1e{B}\x1f../../x\x1f1\x1fe\x1fs\x1fb\x1f");
        let text =
            format!("\0{MARKER}\0{A}\0\01\0e@x\0{msg}\0{msg}\0\0\n2\t0\t\0{MARKER}\0{MARKER}\0\0");
        let got = parse_log(&text);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].commit.as_str(), got[0].parents.len()), (A, 0));
        assert_eq!(got[0].changes[0].path, MARKER);
        assert_eq!(got[0].changes[0].renamed_from.as_deref(), Some(MARKER));
    }

    #[test]
    fn a_forged_message_in_a_real_repository_yields_only_real_commits() {
        let dir = std::env::temp_dir().join(format!("fp-forged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-q"]);
        std::fs::write(dir.join("a.rs"), "fn a() {}\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "one"]);
        std::fs::write(dir.join("a.rs"), "fn a() {}\nfn b() {}\n").unwrap();
        git(&["add", "."]);
        let msg = format!("evil\x1e{B}\x1f{A}\x1f1\x1fe\x1fs\x1fb\x1f\n\x1e{A}\x1f../../x\x1f");
        git(&["commit", "-q", "-m", &msg]);
        let options = Options {
            max_files: 50,
            exclude: Vec::new(),
            log_args: Vec::new(),
        };
        let commits = mine(&dir, &options).unwrap();
        let real: Vec<String> = git(&["log", "--format=%H"])
            .lines()
            .map(str::to_owned)
            .collect();
        let got: Vec<String> = commits.iter().map(|c| c.commit.clone()).collect();
        assert_eq!(got, real);
        assert!(
            commits
                .iter()
                .all(|c| c.parent.is_empty() || is_object_id(&c.parent))
        );
        assert_eq!(commits[0].parent, real[1]);
        assert_eq!(commits[0].files.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_second_read_comes_from_the_store_and_new_commits_are_added() {
        let dir = std::env::temp_dir().join(format!("fp-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = dir.join("store");
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}");
        };
        let commit = |text: &str, msg: &str| {
            std::fs::write(dir.join("a.rs"), text).unwrap();
            git(&["add", "a.rs"]);
            git(&["commit", "-q", "-m", msg]);
        };
        git(&["init", "-q"]);
        commit("fn a() {}\n", "one");
        let options = Options {
            max_files: 50,
            exclude: Vec::new(),
            log_args: Vec::new(),
        };
        let first = mine_cached(&dir, &options, Some(&store)).unwrap();
        assert_eq!(first, mine(&dir, &options).unwrap());
        assert!(store_path(&store).is_file());

        // Edit the stored subject: only a read from the store can show it.
        let path = store_path(&store);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(
            &path,
            text.replace("\"subject\":\"one\"", "\"subject\":\"fix: cached\""),
        )
        .unwrap();
        commit("fn a() {}\nfn b() {}\n", "two");
        let second = mine_cached(&dir, &options, Some(&store)).unwrap();
        assert_eq!(second.len(), 2);
        assert_eq!(second[0].message.change_type, None);
        assert_eq!(second[1].message.change_type.as_deref(), Some("fix"));

        // A damaged store is an empty one.
        std::fs::write(&path, "not json\n").unwrap();
        assert_eq!(
            mine_cached(&dir, &options, Some(&store)).unwrap(),
            mine(&dir, &options).unwrap()
        );
        // And a limited range uses the same store.
        let one = Options {
            log_args: vec!["-1".into()],
            ..options
        };
        assert_eq!(mine_cached(&dir, &one, Some(&store)).unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ignored_files() {
        let set = generated_paths().unwrap();
        assert!(is_ignored("Cargo.lock", &set));
        assert!(is_ignored("web/package-lock.json", &set));
        assert!(is_ignored("third_party/x/lib.rs", &set));
        assert!(!is_ignored("src/lib.rs", &set));
    }

    #[test]
    fn vendor_directories_are_ignored_at_any_depth_but_files_named_like_them_are_not() {
        let set = generated_paths().unwrap();
        assert!(is_ignored("_vendor/copied.py", &set));
        assert!(is_ignored("src/pip/_vendor/copied.py", &set));
        assert!(is_ignored("a/b/_vendor/sub/lib.rs", &set));
        assert!(!is_ignored("src/_vendor.py", &set));
        assert!(!is_ignored("src/_vendor.rs", &set));
        assert!(!is_ignored("src/myvendor/copied.py", &set));
    }

    #[test]
    fn coauthor_emails_are_read_from_angle_brackets_or_bare() {
        assert_eq!(
            coauthor_email("One <one@example.com>").as_deref(),
            Some("one@example.com")
        );
        assert_eq!(
            coauthor_email(" bare@example.com ").as_deref(),
            Some("bare@example.com")
        );
        assert_eq!(coauthor_email("no address"), None);
        assert_eq!(coauthor_email("Junk <not-an-email>"), None);
        assert_eq!(coauthor_email(""), None);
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
        // A small repository of its own, so the test never fetches blobs from a partial clone's
        // promisor remote (which fails when the forge answers 503).
        let dir = std::env::temp_dir().join(format!("fp-real-history-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-q"]);
        std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(dir.join("Cargo.lock"), "# lock\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "feat: first"]);
        let first_commit = git(&["rev-parse", "HEAD"]);
        std::fs::write(
            dir.join("src/main.rs"),
            "fn main() {\n    println!(\"hi\");\n}\n",
        )
        .unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "feat: later"]);

        let options = Options {
            max_files: 50,
            exclude: Vec::new(),
            log_args: Vec::new(),
        };
        let commits = mine(&dir, &options).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(commits.len(), 2);
        let first = commits.last().unwrap();
        assert!(first.parent.is_empty());
        assert_eq!(commits[0].parent, first_commit);
        for commit in &commits {
            let paths: Vec<&str> = commit.files.iter().map(|f| f.path.as_str()).collect();
            assert!(paths.contains(&"src/main.rs"), "{paths:?}");
            // Cargo.lock is no one's edit.
            assert!(!paths.contains(&"Cargo.lock"), "{paths:?}");
        }
        let main = first
            .files
            .iter()
            .find(|f| f.path == "src/main.rs")
            .unwrap();
        assert_eq!(main.module, "src");
        assert_eq!(main.language, Some(Language::Rust));
    }
}
