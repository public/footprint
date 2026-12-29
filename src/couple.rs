//! How likely two branches are to interfere (`fp couple`), for a merge queue deciding what to
//! batch, how far to speculate and where to split a failed batch.
//!
//! Five signals, cheapest first, each reported with its reasons and combined into one score
//! between 0 and 1 (docs/reference/commands.md, "fp couple"):
//!
//! 1. **shared files**: both branches change the same file, and whether they change the same
//!    lines of it;
//! 2. **tree**: how near the files they change are in the directory tree, tests and the code
//!    they test, and the global files (manifests, lockfiles, lint configuration: the
//!    `[couple] global` list in `footprint.toml`) that every build reads;
//! 3. **co-change**: files one changes that git history says change with files the other changes;
//! 4. **imports**: a file one changes imports a file the other changes;
//! 5. **symbols**: one branch removes or renames a name that code the other changes uses (a
//!    merge that is textually clean and then fails to compile).
//!
//! A branch's change is what it adds to the commit it shares with the base branch (git's
//! merge base). Signals 2 to 4 read the project as checked out: files a branch adds are in none
//! of them but 1, 2 and 5.
//!
//! The score is 1 − Π(1 − sᵢ) over the signals' strengths sᵢ, so each signal raises it and none
//! lowers it. A score of 0 means no signal fired. It never claims safety: the combined build
//! still runs.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use ignore::gitignore::Gitignore;
use serde::Serialize;

use crate::diff_text::{Line, Reader, git_diff};
use crate::lang::Language;
use crate::project::Project;

/// The version of the JSON `fp couple --json` writes. Fields are added, never changed or
/// removed, within a version.
pub const SCHEMA_VERSION: u32 = 1;

/// Base branches tried when none is given, in order.
const BASES: &[&str] = &["main", "origin/main", "master", "origin/master"];

/// One branch's change: the paths it changes, relative to the repository root, and the lines of
/// each it changes in the base's version of it. `couple` maps those lines from each branch's
/// merge base onto the base branch's current commit before comparing them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change {
    pub branch: String,
    /// The commit it shares with the base.
    pub merge_base: String,
    pub files: BTreeMap<String, Vec<(usize, usize)>>,
    /// What kind of change each file is; every changed file is in it, with line hunks or without.
    kinds: BTreeMap<String, FileKind>,
}

/// What kind of change a file has, as far as its diff header tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileKind {
    Text,
    Add,
    Delete,
    Replace,
    Mode,
    Binary,
}

/// One signal's part in a pair's score.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Signal {
    /// `shared_files`, `tree`, `co_change`, `imports` or `symbols`.
    pub kind: &'static str,
    /// How strongly it says the two interfere, in (0, 1].
    pub strength: f64,
    /// What it found, one line each.
    pub reasons: Vec<String>,
}

/// Two branches and how likely they are to interfere.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Pair {
    pub a: String,
    pub b: String,
    /// 0 when no signal fired (not a claim of safety), up to 1.
    pub score: f64,
    /// The signals that fired, strongest first; empty at score 0.
    pub signals: Vec<Signal>,
}

/// One branch of a result: its name and the files it changes.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Branch {
    pub name: String,
    pub files: Vec<String>,
}

/// What `fp couple` reports.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Coupling {
    pub schema_version: u32,
    /// The branch each change is measured from.
    pub base: String,
    pub branches: Vec<Branch>,
    /// Every pair in the order the branches were given, `a` before `b`.
    pub pairs: Vec<Pair>,
}

/// The global files of a project: paths matching the `[couple] global` globs.
pub struct Globals(Gitignore);

impl Globals {
    pub fn new(globs: &[String]) -> Result<Self> {
        Ok(Globals(crate::globs::compile(globs, "[couple] global")?))
    }

    pub fn is_global(&self, path: &str) -> bool {
        crate::globs::matches(&self.0, path)
    }
}

fn git(repo: &Path, args: &[&str]) -> Result<String> {
    Ok(String::from_utf8_lossy(&crate::review::git(repo, args)?).into_owned())
}

/// The first of `BASES` that exists in `repo`.
pub fn default_base(repo: &Path) -> Result<String> {
    BASES
        .iter()
        .find(|b| {
            git(
                repo,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("{b}^{{commit}}"),
                ],
            )
            .is_ok()
        })
        .map(|b| (*b).to_owned())
        .with_context(|| {
            format!(
                "none of {} exists: say which branch changes are measured from with --base",
                BASES.join(", ")
            )
        })
}

/// What `branch` changes from where it left `base`.
pub fn change_of(repo: &Path, base: &str, branch: &str) -> Result<Change> {
    let merge_base = git(repo, &["merge-base", base, branch])
        .with_context(|| format!("{branch} and {base} share no commit"))?
        .trim()
        .to_owned();
    let diff = git_diff(repo, &["-U0", "--no-renames", &merge_base, branch, "--"])?;
    let parsed = parse_diff(&diff);
    Ok(Change {
        branch: branch.to_owned(),
        merge_base,
        files: parsed.files,
        kinds: parsed.kinds,
    })
}

/// The files of a `git diff -U0` and, for each, the lines of its old version each hunk
/// replaces, plus what kind of change each file is. A file that is added or deleted has the
/// hunk its whole self, or `(0, 0)`.
struct ParsedDiff {
    files: BTreeMap<String, Vec<(usize, usize)>>,
    kinds: BTreeMap<String, FileKind>,
}

#[derive(Default)]
struct FileMeta {
    added: bool,
    deleted: bool,
    mode: bool,
    binary: bool,
    hunk: bool,
}

fn parse_diff(diff: &str) -> ParsedDiff {
    let mut files: BTreeMap<String, Vec<(usize, usize)>> = BTreeMap::new();
    let mut meta: BTreeMap<String, FileMeta> = BTreeMap::new();
    let mut current: Option<String> = None;
    let mut old: Option<String> = None;
    let mut reader = Reader::default();
    for line in diff.lines() {
        match reader.read(line) {
            Line::Other(line) => {
                if let Some(rest) = line.strip_prefix("diff --git ") {
                    // A binary file, a mode-only change and an empty new file have no
                    // `---`/`+++` lines or hunks, only this header.
                    old = None;
                    current = crate::gitpath::diff_git_path(rest);
                    if let Some(f) = &current {
                        files.entry(f.clone()).or_default();
                        meta.entry(f.clone()).or_default();
                    }
                } else if let Some(rest) = line.strip_prefix("--- ") {
                    if crate::gitpath::header_path(rest, 'a').is_none() {
                        if let Some(f) = &current {
                            meta.entry(f.clone()).or_default().added = true;
                        }
                    } else {
                        old = crate::gitpath::header_path(rest, 'a');
                    }
                } else if let Some(rest) = line.strip_prefix("+++ ") {
                    // `/dev/null` on the new side: a deleted file, named by the old side.
                    let path = crate::gitpath::header_path(rest, 'b');
                    let deleted = path.is_none();
                    current = path.or(old.take());
                    if let Some(f) = &current {
                        files.entry(f.clone()).or_default();
                        let m = meta.entry(f.clone()).or_default();
                        if deleted {
                            m.deleted = true;
                        }
                    }
                } else if let Some(f) = &current {
                    let m = meta.entry(f.clone()).or_default();
                    if line.starts_with("new file mode ") {
                        m.added = true;
                    } else if line.starts_with("deleted file mode ") {
                        m.deleted = true;
                    } else if line.starts_with("old mode ") || line.starts_with("new mode ") {
                        m.mode = true;
                    } else if line.starts_with("Binary files ") || line == "GIT binary patch" {
                        m.binary = true;
                    }
                }
            }
            Line::Hunk(hunk) => {
                if let Some(file) = &current {
                    meta.entry(file.clone()).or_default().hunk = true;
                    let (start, len) = (hunk.old_start, hunk.old_len);
                    // The lines replaced, inclusive; an insertion (length 0, after line
                    // `start`) is the line it goes after.
                    let end = start.saturating_add(len.saturating_sub(1));
                    files.entry(file.clone()).or_default().push((start, end));
                }
            }
            _ => {}
        }
    }
    // A file with no hunks (a mode change, a binary file, an empty new file): changed, in no
    // known lines.
    let kinds = meta
        .into_iter()
        .map(|(path, m)| {
            let kind = if m.added && m.deleted {
                FileKind::Replace
            } else if m.added {
                FileKind::Add
            } else if m.deleted {
                FileKind::Delete
            } else if m.binary {
                FileKind::Binary
            } else if m.mode && !m.hunk {
                FileKind::Mode
            } else {
                FileKind::Text
            };
            (path, kind)
        })
        .collect();
    ParsedDiff { files, kinds }
}

/// A hunk of the base branch's own changes between two commits, from its `-U0` diff.
#[derive(Clone, Copy, Debug)]
struct LineShift {
    old_start: usize,
    old_len: usize,
    new_start: usize,
    new_len: usize,
}

/// The hunks of a `-U0` diff, by file and in order, with both sides' line numbers.
fn parse_line_shifts(diff: &str) -> BTreeMap<String, Vec<LineShift>> {
    let mut files: BTreeMap<String, Vec<LineShift>> = BTreeMap::new();
    let mut current: Option<String> = None;
    let mut old: Option<String> = None;
    let mut reader = Reader::default();
    for line in diff.lines() {
        match reader.read(line) {
            Line::Other(line) => {
                if let Some(rest) = line.strip_prefix("diff --git ") {
                    old = None;
                    current = crate::gitpath::diff_git_path(rest);
                } else if let Some(rest) = line.strip_prefix("--- ") {
                    old = crate::gitpath::header_path(rest, 'a');
                } else if let Some(rest) = line.strip_prefix("+++ ") {
                    if let Some(path) = crate::gitpath::header_path(rest, 'b') {
                        current = Some(path);
                    } else if current.is_none() {
                        current = old.take();
                    }
                }
            }
            Line::Hunk(hunk) => {
                if let Some(file) = &current {
                    files.entry(file.clone()).or_default().push(LineShift {
                        old_start: hunk.old_start,
                        old_len: hunk.old_len,
                        new_start: hunk.new_start,
                        new_len: hunk.new_len,
                    });
                }
            }
            _ => {}
        }
    }
    files
}

/// A line the base deleted has no line in its new version; it gets a marked old line number so
/// that distinct deleted lines stay distinct and cannot clash with surviving lines.
const DELETED_LINE: usize = usize::MAX / 2 + 1;

fn deleted_line(line: usize) -> usize {
    DELETED_LINE.saturating_add(line)
}

/// The real line number in a conflict reason, for a line that may have been deleted.
fn reason_line(line: usize) -> usize {
    if line >= DELETED_LINE {
        line - DELETED_LINE
    } else {
        line
    }
}

/// Where `line` in the old version of a file is in the new version after `hunks`: unchanged
/// lines move by the net lines added or removed above them, a line inside a replaced hunk maps
/// into the replacement, and one inside a deleted hunk gets a marked old line number.
fn map_line(hunks: &[LineShift], line: usize) -> usize {
    let mut delta: i128 = 0;
    for hunk in hunks {
        if hunk.old_len == 0 {
            if line > hunk.old_start {
                delta += hunk.new_len as i128;
            }
            continue;
        }
        let old_end = hunk.old_start.saturating_add(hunk.old_len - 1);
        if line < hunk.old_start {
            break;
        }
        if line <= old_end {
            if hunk.new_len == 0 {
                return deleted_line(line);
            }
            let offset = (line - hunk.old_start).min(hunk.new_len - 1);
            return hunk.new_start.saturating_add(offset).max(1);
        }
        delta += hunk.new_len as i128 - hunk.old_len as i128;
    }
    let moved = line as i128 + delta;
    moved.clamp(1, usize::MAX as i128) as usize
}

/// A branch's inclusive line range mapped from its merge base onto the base's commit, split
/// where it crosses a deleted hunk. A new file's `(0, 0)` stays; surviving and replaced lines
/// move monotonically, deleted lines keep their old numbers marked.
fn map_ranges(hunks: &[LineShift], (start, end): (usize, usize)) -> Vec<(usize, usize)> {
    if start == 0 && end == 0 {
        return vec![(0, 0)];
    }
    let mut out = Vec::new();
    let mut cursor = start;
    for hunk in hunks {
        if hunk.old_len == 0 {
            continue;
        }
        let old_end = hunk.old_start.saturating_add(hunk.old_len - 1);
        if old_end < start {
            continue;
        }
        if hunk.old_start > end {
            break;
        }
        if cursor < hunk.old_start {
            let segment_end = end.min(hunk.old_start - 1);
            if cursor <= segment_end {
                out.push((map_line(hunks, cursor), map_line(hunks, segment_end)));
            }
        }
        let low = start.max(hunk.old_start);
        let high = end.min(old_end);
        if low <= high {
            if hunk.new_len == 0 {
                out.push((deleted_line(low), deleted_line(high)));
            } else {
                out.push((map_line(hunks, low), map_line(hunks, high)));
            }
        }
        cursor = old_end.saturating_add(1);
        if cursor > end {
            break;
        }
    }
    if cursor <= end {
        out.push((map_line(hunks, cursor), map_line(hunks, end)));
    }
    out
}

/// The names a branch's change removes from the files it changes, and the names the files it
/// changes use.
#[derive(Clone, Debug, Default)]
pub struct Symbols {
    /// Exported names a changed file had in the base and no longer declares, with the files.
    removed: BTreeMap<String, Vec<String>>,
    /// Names the changed files use at the branch (that they don't declare themselves), with
    /// the files.
    used: BTreeMap<String, Vec<String>>,
}

impl Symbols {
    /// Read the changed files at the merge base and at the branch.
    pub fn of(repo: &Path, change: &Change) -> Symbols {
        let mut out = Symbols::default();
        for path in change.files.keys() {
            let Some((language, grammar)) = Language::of(Path::new(path)) else {
                continue;
            };
            let at = |rev: &str| {
                let bytes = crate::review::git(repo, &["show", &format!("{rev}:{path}")]).ok()?;
                crate::measure::measure_source(Path::new(path), language, grammar, &bytes).ok()
            };
            let before = at(&change.merge_base);
            let after = at(&change.branch);
            if let Some(before) = &before {
                let kept: BTreeSet<&str> = after
                    .iter()
                    .flat_map(|a| a.facts.declared.iter().map(|d| d.name.as_str()))
                    .collect();
                for name in &before.facts.exported {
                    if !kept.contains(name.as_str()) {
                        out.removed
                            .entry(name.clone())
                            .or_default()
                            .push(path.clone());
                    }
                }
            }
            if let Some(after) = &after {
                for name in &after.facts.used {
                    out.used.entry(name.clone()).or_default().push(path.clone());
                }
            }
        }
        out
    }
}

/// What scoring a pair reads besides the changes: the project as checked out, and the
/// project's global files.
pub struct Ctx<'p> {
    pub project: &'p Project,
    pub globals: &'p Globals,
    /// Repository root, absolute.
    pub repo: PathBuf,
    ids: HashMap<PathBuf, usize>,
    /// How many of the project's files are under each directory (the root is `""`).
    under: HashMap<String, usize>,
}

impl<'p> Ctx<'p> {
    pub fn new(project: &'p Project, globals: &'p Globals, repo: &Path) -> Result<Self> {
        let repo = crate::resolve::normalise(&std::path::absolute(repo)?);
        let ids = project
            .files
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                Some((
                    crate::resolve::normalise(&std::path::absolute(&f.path).ok()?),
                    i,
                ))
            })
            .collect();
        let mut under: HashMap<String, usize> = HashMap::new();
        for file in &project.files {
            let Some(path) = relative(&repo, &file.path) else {
                continue;
            };
            let mut dir = String::new();
            *under.entry(dir.clone()).or_default() += 1;
            for part in dir_of(&path) {
                if !dir.is_empty() {
                    dir.push('/');
                }
                dir.push_str(part);
                *under.entry(dir.clone()).or_default() += 1;
            }
        }
        Ok(Ctx {
            project,
            globals,
            repo,
            ids,
            under,
        })
    }

    /// The project's file at a repository-relative path.
    fn id(&self, path: &str) -> Option<usize> {
        self.ids
            .get(&crate::resolve::normalise(&self.repo.join(path)))
            .copied()
    }

    /// The project files among a change's, with their paths.
    fn ids_of<'c>(&self, change: &'c Change) -> Vec<(usize, &'c str)> {
        change
            .files
            .keys()
            .filter_map(|p| Some((self.id(p)?, p.as_str())))
            .collect()
    }

    /// A project file's repository-relative path.
    fn name(&self, id: usize) -> String {
        relative(&self.repo, &self.project.files[id].path)
            .unwrap_or_else(|| self.project.files[id].path.clone())
    }

    /// The share of the project's files that are under the directory `parts` (the root:
    /// all of them).
    fn share(&self, parts: &[&str]) -> f64 {
        let total = self.under.get("").copied().unwrap_or(0);
        let here = self.under.get(&parts.join("/")).copied().unwrap_or(0);
        if total == 0 {
            1.0
        } else {
            here as f64 / total as f64
        }
    }
}

/// A file's path relative to the repository root, with `/` separators.
fn relative(repo: &Path, path: &str) -> Option<String> {
    let abs = crate::resolve::normalise(&std::path::absolute(path).ok()?);
    abs.strip_prefix(repo)
        .ok()
        .map(|r| r.to_string_lossy().replace('\\', "/"))
}

/// `1 − Π(1 − s)`.
fn combine(strengths: impl IntoIterator<Item = f64>) -> f64 {
    1.0 - strengths.into_iter().map(|s| 1.0 - s).product::<f64>()
}

fn round(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn list(names: &[String]) -> String {
    const SHOWN: usize = 3;
    if names.len() <= SHOWN {
        names.join(", ")
    } else {
        format!(
            "{} and {} more",
            names[..SHOWN].join(", "),
            names.len() - SHOWN
        )
    }
}

/// Whether two sets of inclusive line ranges overlap.
fn overlap(a: &[(usize, usize)], b: &[(usize, usize)]) -> Option<(usize, usize)> {
    a.iter().find_map(|&(s1, e1)| {
        b.iter()
            .find(|&&(s2, e2)| s1 <= e2 && s2 <= e1)
            .map(|&(s2, e2)| (s1.max(s2), e1.min(e2)))
    })
}

/// The reason for two branches changing a file with no line hunks to compare, saying what
/// each actually did to it.
fn no_hunk_reason(path: &str, a: FileKind, b: FileKind) -> String {
    match (a, b) {
        (FileKind::Add, FileKind::Add) => format!("both add {path}"),
        (FileKind::Delete, FileKind::Delete) => format!("both delete {path}"),
        (FileKind::Replace, FileKind::Replace) => format!("both replace {path}"),
        (FileKind::Mode, FileKind::Mode) => format!("both change the mode of {path}"),
        (FileKind::Binary, FileKind::Binary) => format!("both change the binary file {path}"),
        _ => format!("both change {path} without common line changes"),
    }
}

/// Signal 1: files both change.
fn shared_files(a: &Change, b: &Change, globals: &Globals) -> Option<Signal> {
    let mut shared = Vec::new();
    let mut clashes = Vec::new();
    for (path, hunks_a) in &a.files {
        let Some(hunks_b) = b.files.get(path) else {
            continue;
        };
        if globals.is_global(path) {
            continue;
        }
        let kind_a = a.kinds.get(path).copied().unwrap_or(FileKind::Text);
        let kind_b = b.kinds.get(path).copied().unwrap_or(FileKind::Text);
        match overlap(hunks_a, hunks_b) {
            Some((raw_s, raw_e)) if raw_s > 0 => {
                let s = reason_line(raw_s);
                let e = reason_line(raw_e);
                if s != e {
                    clashes.push(format!("both change lines {s}-{e} of {path}"));
                } else {
                    clashes.push(format!("both change line {s} of {path}"));
                }
            }
            // No lines to compare: a file both add, delete, replace, change mode or binary,
            // or change without a hunk.
            _ if hunks_a.is_empty() || hunks_b.is_empty() || hunks_a == &[(0, 0)] => {
                clashes.push(no_hunk_reason(path, kind_a, kind_b));
            }
            _ => shared.push(path.clone()),
        }
    }
    let n = shared.len() + clashes.len();
    if n == 0 {
        return None;
    }
    let mut strength = 1.0 - 0.4f64.powi(n as i32);
    let mut reasons = clashes.clone();
    if !shared.is_empty() {
        reasons.push(format!("both change {} (different lines)", list(&shared)));
    }
    if !clashes.is_empty() {
        strength = strength.max(0.95);
    }
    Some(Signal {
        kind: "shared_files",
        strength,
        reasons,
    })
}

/// The directory of a repository-relative path, as components.
fn dir_of(path: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop();
    parts
}

/// Steps between two directories through their common ancestor.
fn tree_distance(a: &[&str], b: &[&str]) -> usize {
    let common = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    a.len() - common + b.len() - common
}

/// The most of the project the directory two files share may hold for their being near to say
/// anything: in a repository with all its code in one directory, being in it is no sign.
const MAX_SHARE: f64 = 0.5;

/// The strength of two changes being `distance` apart in the directory tree, under a directory
/// that holds `share` of the project's files: none past 4 steps apart or when that directory
/// holds more than `MAX_SHARE`, less the more of the project it holds.
fn nearness(distance: usize, share: f64) -> Option<f64> {
    (distance <= 4 && share <= MAX_SHARE)
        .then(|| 0.3 * 0.6f64.powi(distance as i32) * (1.0 - share))
}

/// The directory two directories share, as components.
fn common<'a>(a: &[&'a str], b: &[&str]) -> Vec<&'a str> {
    a.iter()
        .zip(b)
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| *x)
        .collect()
}

/// Signal 2: where the changes sit in the directory tree, their tests, and global files.
fn tree(a: &Change, b: &Change, cx: &Ctx) -> Option<Signal> {
    let mut reasons = Vec::new();
    let mut parts = Vec::new();
    let globals_of = |c: &Change| -> Vec<String> {
        c.files
            .keys()
            .filter(|p| cx.globals.is_global(p))
            .cloned()
            .collect()
    };
    let (ga, gb) = (globals_of(a), globals_of(b));
    let both: Vec<String> = ga.iter().filter(|p| gb.contains(p)).cloned().collect();
    if !both.is_empty() {
        reasons.push(format!(
            "both change {}, which every build reads",
            list(&both)
        ));
        parts.push(0.5);
    } else if !ga.is_empty() || !gb.is_empty() {
        let (who, files) = if ga.is_empty() {
            (&b.branch, &gb)
        } else {
            (&a.branch, &ga)
        };
        reasons.push(format!(
            "{who} changes {}, which every build reads",
            list(files)
        ));
        parts.push(0.2);
    }
    // A test and the code it tests.
    let mut tests = Vec::new();
    for (x, y) in [(a, b), (b, a)] {
        for path in x.files.keys() {
            let Some(id) = cx.id(path) else { continue };
            for other in y.files.keys() {
                let Some(oid) = cx.id(other) else { continue };
                if cx.project.graph.files[oid].tested_by.contains(&id) {
                    tests.push(format!(
                        "{} changes {path}, which tests {other}, changed by {}",
                        x.branch, y.branch
                    ));
                }
            }
        }
    }
    if !tests.is_empty() {
        tests.sort();
        tests.dedup();
        parts.push(0.4);
        reasons.extend(tests);
    }
    // The nearest two files, one from each.
    let code = |c: &Change| -> Vec<String> {
        c.files
            .keys()
            .filter(|p| !cx.globals.is_global(p))
            .cloned()
            .collect()
    };
    let (ca, cb) = (code(a), code(b));
    // The two files, one from each, whose nearness says the most.
    let nearest = ca
        .iter()
        .flat_map(|x| {
            cb.iter().filter_map(move |y| {
                let (dx, dy) = (dir_of(x), dir_of(y));
                let shared = common(&dx, &dy);
                let share = cx.share(&shared);
                let distance = tree_distance(&dx, &dy);
                let strength = nearness(distance, share)?;
                Some((strength, distance, share, shared.join("/"), x, y))
            })
        })
        .max_by(|p, q| {
            p.0.total_cmp(&q.0)
                .then_with(|| (q.4, q.5).cmp(&(p.4, p.5)))
        });
    if let Some((strength, distance, share, under, x, y)) = nearest {
        parts.push(strength);
        let near = match distance {
            0 => format!("{x} and {y} are in the same directory"),
            d => format!("{x} and {y} are {d} directories apart"),
        };
        let held = if under.is_empty() {
            format!("the root, {:.0}% of the project's files", share * 100.0)
        } else {
            format!("{under}, {:.0}% of the project's files", share * 100.0)
        };
        reasons.push(format!("{near}, in {held}"));
    }
    (!parts.is_empty()).then(|| Signal {
        kind: "tree",
        strength: combine(parts),
        reasons,
    })
}

/// Signal 3: files git history says change together.
fn co_change(a: &Change, b: &Change, cx: &Ctx) -> Option<Signal> {
    let history = cx.project.history.as_ref()?;
    let (ia, ib) = (cx.ids_of(a), cx.ids_of(b));
    let mut found: Vec<(f64, String)> = Vec::new();
    for (xs, ys) in [(&ia, &ib), (&ib, &ia)] {
        for &(x, xname) in xs {
            for (partner, share) in crate::plan::partners_of(&history[x]) {
                if let Some(&(_, yname)) = ys.iter().find(|(y, _)| *y == partner) {
                    found.push((
                        share,
                        format!(
                            "{xname} changed together with {yname} in {:.0}% of its changes",
                            share * 100.0
                        ),
                    ));
                }
            }
        }
    }
    found.sort_by(|p, q| q.0.total_cmp(&p.0).then_with(|| p.1.cmp(&q.1)));
    found.dedup_by(|p, q| p.1 == q.1);
    let best = found.first()?.0;
    Some(Signal {
        kind: "co_change",
        strength: 0.8 * best,
        reasons: found.into_iter().map(|(_, r)| r).collect(),
    })
}

/// Signal 4: a file one changes imports a file the other changes.
fn imports(a: &Change, b: &Change, cx: &Ctx) -> Option<Signal> {
    let mut reasons = Vec::new();
    for (x, y) in [(a, b), (b, a)] {
        for path in x.files.keys() {
            let Some(id) = cx.id(path) else { continue };
            for &dep in &cx.project.graph.files[id].dependencies {
                let name = cx.name(dep);
                if y.files.contains_key(&name) {
                    reasons.push(format!(
                        "{path}, changed by {}, imports {name}, changed by {}",
                        x.branch, y.branch
                    ));
                }
            }
        }
    }
    reasons.sort();
    reasons.dedup();
    (!reasons.is_empty()).then(|| Signal {
        kind: "imports",
        strength: 1.0 - 0.5f64.powi(reasons.len() as i32),
        reasons,
    })
}

/// Signal 5: names one removes or renames that the other's changed code uses.
fn symbols(a: (&Change, &Symbols), b: (&Change, &Symbols)) -> Option<Signal> {
    let mut reasons = Vec::new();
    for ((x, sx), (_, sy)) in [(a, b), (b, a)] {
        for (name, removed_in) in &sx.removed {
            if let Some(users) = sy.used.get(name) {
                reasons.push(format!(
                    "{} uses {name}, which {} removes or renames in {}",
                    list(users),
                    x.branch,
                    list(removed_in)
                ));
            }
        }
    }
    reasons.sort();
    reasons.dedup();
    (!reasons.is_empty()).then(|| Signal {
        kind: "symbols",
        strength: 1.0 - 0.3f64.powi(reasons.len() as i32),
        reasons,
    })
}

/// How likely two branches are to interfere, from every signal.
pub fn pair(a: (&Change, &Symbols), b: (&Change, &Symbols), cx: &Ctx) -> Pair {
    let mut signals: Vec<Signal> = [
        shared_files(a.0, b.0, cx.globals),
        tree(a.0, b.0, cx),
        co_change(a.0, b.0, cx),
        imports(a.0, b.0, cx),
        symbols(a, b),
    ]
    .into_iter()
    .flatten()
    .map(|s| Signal {
        strength: round(s.strength),
        ..s
    })
    .filter(|s| s.strength > 0.0)
    .collect();
    signals.sort_by(|p, q| q.strength.total_cmp(&p.strength).then(p.kind.cmp(q.kind)));
    Pair {
        a: a.0.branch.clone(),
        b: b.0.branch.clone(),
        score: round(combine(signals.iter().map(|s| s.strength))),
        signals,
    }
}

/// Score every pair of `branches` (at least two), each measured from `base`.
pub fn couple(project: &Project, repo: &Path, base: &str, branches: &[String]) -> Result<Coupling> {
    if branches.len() < 2 {
        bail!("name at least two branches");
    }
    let globals = Globals::new(&project.config.couple.global)?;
    let cx = Ctx::new(project, &globals, repo)?;
    let mut changes: Vec<Change> = branches
        .iter()
        .map(|b| change_of(repo, base, b))
        .collect::<Result<_>>()?;
    let target = git(repo, &["rev-parse", &format!("{base}^{{commit}}")])?
        .trim()
        .to_owned();
    let mut shifts: HashMap<String, BTreeMap<String, Vec<LineShift>>> = HashMap::new();
    for change in &mut changes {
        if change.merge_base == target {
            continue;
        }
        if !shifts.contains_key(&change.merge_base) {
            let diff = git_diff(
                repo,
                &["-U0", "--no-renames", &change.merge_base, &target, "--"],
            )?;
            shifts.insert(change.merge_base.clone(), parse_line_shifts(&diff));
        }
        let by_file = &shifts[&change.merge_base];
        for (path, ranges) in change.files.iter_mut() {
            if ranges.is_empty() {
                continue;
            }
            let hunks = by_file.get(path).map(Vec::as_slice).unwrap_or(&[]);
            let mut mapped = Vec::new();
            for range in ranges.iter() {
                mapped.extend(map_ranges(hunks, *range));
            }
            *ranges = mapped;
        }
    }
    let symbols: Vec<Symbols> = changes.iter().map(|c| Symbols::of(repo, c)).collect();
    let mut pairs = Vec::new();
    for i in 0..changes.len() {
        for j in i + 1..changes.len() {
            pairs.push(pair(
                (&changes[i], &symbols[i]),
                (&changes[j], &symbols[j]),
                &cx,
            ));
        }
    }
    Ok(Coupling {
        schema_version: SCHEMA_VERSION,
        base: base.to_owned(),
        branches: changes
            .iter()
            .map(|c| Branch {
                name: c.branch.clone(),
                files: c.files.keys().cloned().collect(),
            })
            .collect(),
        pairs,
    })
}

/// The pairs as text: for two branches, every signal with its reasons; for a queue, a line
/// per pair, the likeliest first.
pub fn text(c: &Coupling) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    if let [only] = &c.pairs[..] {
        let _ = writeln!(out, "fp couple {} {}: {:.2}", only.a, only.b, only.score);
        for b in &c.branches {
            let _ = writeln!(
                out,
                "  {} changes {} file{} since {}",
                b.name,
                b.files.len(),
                if b.files.len() == 1 { "" } else { "s" },
                c.base
            );
        }
        for s in &only.signals {
            let _ = writeln!(out, "  {:<13} {:.2}  {}", s.kind, s.strength, s.reasons[0]);
            for r in &s.reasons[1..] {
                let _ = writeln!(out, "  {:<13}       {r}", "");
            }
        }
        if only.signals.is_empty() {
            let _ = writeln!(out, "  no signal fired");
        }
    } else {
        let mut pairs: Vec<&Pair> = c.pairs.iter().collect();
        pairs.sort_by(|p, q| q.score.total_cmp(&p.score));
        for p in pairs {
            let why = p
                .signals
                .first()
                .map(|s| format!("{}: {}", s.kind, s.reasons[0]))
                .unwrap_or_else(|| "no signal fired".to_owned());
            let _ = writeln!(out, "{:.2}  {}  {}  {why}", p.score, p.a, p.b);
        }
    }
    let _ = writeln!(
        out,
        "A low score is not a claim of safety: the combined build still runs."
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hunks_and_files_of_a_diff() {
        let diff = "diff --git a/src/a.rs b/src/a.rs\nindex 1..2 100644\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -3,2 +3,3 @@ fn x\n-a\n-b\n+c\n+d\n+e\n@@ -10 +11 @@\n-x\n+y\ndiff --git a/new.rs b/new.rs\nnew file mode 100644\n--- /dev/null\n+++ b/new.rs\n@@ -0,0 +1,2 @@\n+a\n+b\ndiff --git a/gone.rs b/gone.rs\ndeleted file mode 100644\n--- a/gone.rs\n+++ /dev/null\n@@ -1,3 +0,0 @@\n-a\n-b\n-c\n";
        let parsed = parse_diff(diff);
        assert_eq!(parsed.files["src/a.rs"], [(3, 4), (10, 10)]);
        assert_eq!(parsed.files["new.rs"], [(0, 0)]);
        assert_eq!(parsed.files["gone.rs"], [(1, 3)]);
        assert_eq!(parsed.kinds["src/a.rs"], FileKind::Text);
        assert_eq!(parsed.kinds["new.rs"], FileKind::Add);
        assert_eq!(parsed.kinds["gone.rs"], FileKind::Delete);
    }

    #[test]
    fn files_without_hunks_keep_the_kind_of_change_they_are() {
        let diff = "diff --git a/bin.dat b/bin.dat\nindex 1..2 100644\nBinary files a/bin.dat and b/bin.dat differ\ndiff --git a/tool.sh b/tool.sh\nold mode 100644\nnew mode 100755\ndiff --git a/blank.txt b/blank.txt\nnew file mode 100644\nindex 0..1\ndiff --git a/gone.dat b/gone.dat\ndeleted file mode 100644\nindex 1..0\nBinary files a/gone.dat and /dev/null differ\ndiff --git a/link.txt b/link.txt\ndeleted file mode 100644\nindex 0..0\ndiff --git a/link.txt b/link.txt\nnew file mode 120000\nindex 0..1\n--- /dev/null\n+++ b/link.txt\n@@ -0,0 +1 @@\n+target\n";
        let parsed = parse_diff(diff);
        assert_eq!(parsed.kinds["bin.dat"], FileKind::Binary);
        assert_eq!(parsed.kinds["tool.sh"], FileKind::Mode);
        assert_eq!(parsed.kinds["blank.txt"], FileKind::Add);
        assert_eq!(parsed.kinds["gone.dat"], FileKind::Delete);
        assert_eq!(parsed.kinds["link.txt"], FileKind::Replace);
        for name in ["bin.dat", "tool.sh", "blank.txt", "gone.dat"] {
            assert!(parsed.files[name].is_empty(), "{name}");
        }
        assert_eq!(parsed.files["link.txt"], [(0, 0)]);
    }

    #[test]
    fn diff_headers_keep_non_ascii_and_space_names() {
        let diff = "diff --git a/caf\u{e9}.py b/caf\u{e9}.py\n--- a/caf\u{e9}.py\n+++ b/caf\u{e9}.py\n@@ -0,0 +1 @@\n+x\ndiff --git a/with space.py b/with space.py\n--- a/with space.py\t\n+++ b/with space.py\t\n@@ -0,0 +1 @@\n+y\n";
        let parsed = parse_diff(diff);
        assert_eq!(parsed.files["caf\u{e9}.py"], [(0, 0)]);
        assert_eq!(parsed.files["with space.py"], [(0, 0)]);
    }

    #[test]
    fn line_ranges_overlap_inclusively() {
        assert_eq!(overlap(&[(3, 4)], &[(4, 9)]), Some((4, 4)));
        assert_eq!(overlap(&[(3, 4)], &[(5, 9)]), None);
        assert_eq!(overlap(&[(1, 2), (20, 30)], &[(25, 26)]), Some((25, 26)));
    }

    #[test]
    fn directories_are_steps_apart() {
        let d = |a: &str, b: &str| tree_distance(&dir_of(a), &dir_of(b));
        assert_eq!(d("src/a.rs", "src/b.rs"), 0);
        assert_eq!(d("src/a.rs", "src/x/b.rs"), 1);
        assert_eq!(d("src/x/a.rs", "src/y/b.rs"), 2);
        assert_eq!(d("a.rs", "src/x/y/b.rs"), 3);
        assert!(nearness(0, 0.1).unwrap() > nearness(2, 0.1).unwrap());
        assert_eq!(nearness(5, 0.1), None);
    }

    #[test]
    fn nearness_in_a_directory_that_holds_the_project_says_nothing() {
        // The same distance, under a directory holding a tenth, half, most of the project.
        assert!((nearness(0, 0.1).unwrap() - 0.27).abs() < 1e-12);
        assert!((nearness(0, 0.5).unwrap() - 0.15).abs() < 1e-12);
        assert_eq!(nearness(0, 0.51), None);
        assert_eq!(nearness(0, 1.0), None);
        assert_eq!(
            common(&["crates", "a", "src"], &["crates", "a", "tests"]),
            ["crates", "a"]
        );
        assert!(common(&["src"], &["docs"]).is_empty());
    }

    #[test]
    fn signals_combine_without_one_lowering_another() {
        assert_eq!(combine([]), 0.0);
        assert!((combine([0.5]) - 0.5).abs() < 1e-12);
        assert!((combine([0.5, 0.5]) - 0.75).abs() < 1e-12);
        assert!(combine([0.2, 0.0]) >= combine([0.2]));
    }

    #[test]
    fn global_files_match_at_any_depth_unless_anchored() {
        let g = Globals::new(&[
            "Cargo.lock".into(),
            "/rust-toolchain.toml".into(),
            ".github/".into(),
        ])
        .unwrap();
        assert!(g.is_global("Cargo.lock"));
        assert!(g.is_global("crates/x/Cargo.lock"));
        assert!(g.is_global("rust-toolchain.toml"));
        assert!(!g.is_global("sub/rust-toolchain.toml"));
        assert!(g.is_global(".github/workflows/ci.yml"));
        assert!(!g.is_global("src/lib.rs"));
    }

    /// The default list's answers, which reading it as gitignore must not change.
    #[test]
    fn the_default_global_files_are_these() {
        let g = Globals::new(&crate::config::Couple::default().global).unwrap();
        for path in [
            "Cargo.toml",
            "crates/x/Cargo.lock",
            "web/tsconfig.base.json",
            "web/eslint.config.mjs",
            ".eslintrc.json",
            "a/.prettierrc",
            "requirements.txt",
            "requirements-dev.txt",
            "requirements/dev.txt",
            "requirements/ci/lint.txt",
            "sub/requirements-test/dev.txt",
            "a/b/requirements_old.txt",
            "Makefile",
            "sub/Makefile",
            "sub/footprint.toml",
            ".github/workflows/ci.yml",
            ".github/CODEOWNERS",
            ".mf/config.toml",
            ".mf/workflows/ci.yml",
        ] {
            assert!(g.is_global(path), "{path}");
        }
        for path in [
            "sub/.github/workflows/ci.yml",
            "sub/.mf/config.toml",
            ".github",
            "a/.mf",
            "requirements/dev.in",
            "myrequirements.txt",
            "docs/requirements.md",
            "makefile",
            "src/lib.rs",
            "Cargo.toml.orig",
            "config/eslint.js",
        ] {
            assert!(!g.is_global(path), "{path}");
        }
    }

    #[test]
    fn lines_that_look_like_headers_are_a_hunks_content() {
        let parsed = parse_diff(crate::diff_text::scratch::DIFF);
        assert_eq!(parsed.files["a.py"], [(2, 2), (8, 8)]);
        assert_eq!(parsed.files.keys().collect::<Vec<_>>(), ["a.py", "b.py"]);
    }

    #[test]
    fn a_hunk_near_the_top_of_the_number_range_does_not_overflow() {
        let big = usize::MAX;
        let diff = format!("--- a/x\n+++ b/x\n@@ -{big},1 +{big},1 @@\n-a\n+b\n");
        assert_eq!(parse_diff(&diff).files["x"], [(big, big)]);
    }

    #[test]
    fn diff_settings_do_not_move_a_change() {
        let repo = crate::diff_text::scratch::Repo::new("couple");
        repo.unusual_settings();
        let change = change_of(repo.path(), "HEAD~", "HEAD").unwrap();
        assert_eq!(change.files["a.py"], [(2, 2), (8, 8)]);
        assert_eq!(change.files["b.py"], [(2, 2)]);
    }

    #[test]
    fn line_ranges_map_through_replacements_deletions_and_insertions() {
        let hunks = [
            LineShift {
                old_start: 2,
                old_len: 2,
                new_start: 2,
                new_len: 1,
            },
            LineShift {
                old_start: 5,
                old_len: 3,
                new_start: 4,
                new_len: 0,
            },
            LineShift {
                old_start: 9,
                old_len: 0,
                new_start: 7,
                new_len: 2,
            },
        ];
        assert_eq!(map_ranges(&hunks, (0, 0)), [(0, 0)]);
        assert_eq!(map_ranges(&hunks, (1, 1)), [(1, 1)]);
        assert_eq!(map_ranges(&hunks, (2, 2)), [(2, 2)]);
        assert_eq!(map_ranges(&hunks, (4, 4)), [(3, 3)]);
        assert_eq!(
            map_ranges(&hunks, (4, 8)),
            [(3, 3), (deleted_line(5), deleted_line(7)), (4, 4)]
        );
        assert_eq!(map_ranges(&hunks, (9, 10)), [(5, 8)]);
        assert_eq!(
            map_ranges(&hunks, (5, 5)),
            [(deleted_line(5), deleted_line(5))]
        );
        assert_eq!(reason_line(deleted_line(5)), 5);
    }

    #[test]
    fn deleted_lines_do_not_collapse_onto_one_line() {
        let hunks = [LineShift {
            old_start: 1,
            old_len: 30,
            new_start: 0,
            new_len: 0,
        }];
        assert_eq!(
            map_ranges(&hunks, (5, 5)),
            [(deleted_line(5), deleted_line(5))]
        );
        assert_eq!(
            map_ranges(&hunks, (20, 20)),
            [(deleted_line(20), deleted_line(20))]
        );
        assert_ne!(deleted_line(5), deleted_line(20));
    }
}
