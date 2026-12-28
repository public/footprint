//! `fp review`: before committing, whether the change wants refactoring first. It measures
//! each changed file before and after and reports what the change added: discarded errors,
//! functions pushed among the repository's most branching, paired operations (these decide the
//! verdict), and new I/O and configuration gates, how many code files it spans and the usual
//! partners it leaves out (notes). A finding whose confident strength is for a purpose
//! `[decide]` doesn't list costs one line, as in `fp plan`, and never the verdict. Advice
//! only: it never fails.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};
use serde::Serialize;

use crate::diff_text::{AS_GIT_MAKES_IT, git_diff};
use crate::hazards::Spot;
use crate::measure::{FileMetrics, operation_pairs};
use crate::project::Project;
use crate::testcode::TestRules;

/// What to compare.
#[derive(Clone, Debug)]
pub enum Against {
    /// The working tree (and untracked files) against the commit it shares with this base
    /// (`git merge-base <base> HEAD`).
    WorkingTree(String),
    /// The index against HEAD: what `git commit` would record.
    Staged,
}

/// One thing the change added.
#[derive(Clone, Debug, Serialize)]
pub struct Added {
    pub kind: &'static str,
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    pub text: String,
    /// Whether it decides the verdict (otherwise a note).
    pub decides: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Review {
    pub files: Vec<String>,
    /// Changed paths fp doesn't measure (docs, scripts, data), named once rather than dropped.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_measured: Vec<String>,
    pub code_files: usize,
    pub verdict: &'static str,
    pub added: Vec<Added>,
    /// What the findings the change brings whose strength only advises cost here, strongest
    /// first (`fp plan`'s cost line, for the same reason).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cost: Vec<crate::plan::Cost>,
    /// What the findings the change brings add up to in agent turns, for reference.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_turns: Option<crate::priors::ExpectedTurns>,
    /// Files that changed with a changed file in at least half its changes, left out here. In the
    /// data always; the text names them only with `all`.
    pub missing_partners: Vec<(String, String, f64)>,
    /// Why the repository's committed calibration may no longer describe it, if so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale_calibration: Option<String>,
    /// Project guidance blocks fired by the change's paths or added lines, in configuration
    /// order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub guidance: Vec<crate::guidance::Fired>,
    /// Changed code files whose clean result fp can't vouch for, and why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unvouched: Vec<Unvouched>,
    /// What the change did to duplication and dead code (`crate::change`): in the JSON only, and
    /// only when it could be measured (the reason is said on stderr otherwise).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change_measures: Option<crate::change::Change>,
    /// What the change names and can't be read, so none of the above counts it.
    #[serde(skip)]
    pub unreadable: Vec<String>,
}

/// A changed code file whose clean result fp can't vouch for: fp couldn't read all of it, or a
/// finding that decides here was never measured in its language (and the repository isn't
/// calibrated for it), so finding nothing says less than it seems to.
#[derive(Clone, Debug, Serialize)]
pub struct Unvouched {
    pub file: String,
    pub language: &'static str,
    /// fp couldn't measure it at all.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unmeasured: bool,
    /// The first line its parser found a syntax error at: past it, checks may miss things.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parse_error: Option<usize>,
    /// Findings fp review's checks decide on here that no later-fix study measured in its
    /// language, with no calibration for them here (`priors::unstudied_in`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unstudied: Vec<&'static str>,
}

/// The findings fp review's checks may decide on: what a clean result in a file says it hasn't.
const DECIDING_CHECKS: &[&str] = &["swallowed_errors", "complex_function", "paired_state"];

pub(crate) fn git(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = crate::diff_text::command(repo)
        .args(args)
        .output()
        .context("running git")?;
    if !out.status.success() {
        anyhow::bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}

/// A changed path (relative to the repository), and its contents before and after (`None`:
/// it didn't exist then).
type Change = (String, Option<Vec<u8>>, Option<Vec<u8>>);

/// What a change to the working tree names that can't be read, relative to the repository: a
/// file, or the directory that keeps the files in it from being looked at. A review of the index
/// reads none of them.
fn unreadable_in<'a>(
    repo: &Path,
    against: &Against,
    names: impl IntoIterator<Item = &'a String>,
) -> BTreeSet<String> {
    let mut unread = BTreeSet::new();
    if matches!(against, Against::Staged) {
        return unread;
    }
    for name in names {
        match std::fs::symlink_metadata(repo.join(name)) {
            Ok(m) if m.is_file() => {
                let opened = std::fs::File::open(repo.join(name));
                if opened.is_err_and(|e| crate::walk::cannot_read(&e)) {
                    unread.insert(name.clone());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                let seen = Path::new(name)
                    .ancestors()
                    .find(|d| repo.join(d).symlink_metadata().is_ok());
                if let Some(dir) = seen.filter(|d| !d.as_os_str().is_empty()) {
                    unread.insert(dir.to_string_lossy().into_owned());
                }
            }
            _ => {}
        }
    }
    unread
}

/// Whether `name` is one of `unread`, or in one.
fn under(unread: &BTreeSet<String>, name: &str) -> bool {
    unread.iter().any(|u| Path::new(name).starts_with(u))
}

/// Arguments for `git diff` that keep it from opening any of `unread`.
fn without(unread: &BTreeSet<String>) -> Vec<String> {
    let mut args: Vec<String> = unread
        .iter()
        .map(|u| format!(":(top,literal,exclude){u}"))
        .collect();
    if !args.is_empty() {
        args.insert(0, "--".to_owned());
    }
    args
}

/// The changed paths and their contents before and after.
fn changes(repo: &Path, against: &Against) -> Result<Vec<Change>> {
    let (base, names) = match against {
        Against::Staged => (
            "HEAD".to_owned(),
            crate::gitpath::nul_paths(&git(
                repo,
                &[
                    "diff",
                    "--cached",
                    "--name-only",
                    "-z",
                    "--no-renames",
                    "HEAD",
                ],
            )?),
        ),
        Against::WorkingTree(base) => {
            let mut n = crate::gitpath::nul_paths(&git(
                repo,
                &["diff", "--name-only", "-z", "--no-renames", base],
            )?);
            n.extend(crate::gitpath::nul_paths(&git(
                repo,
                &["ls-files", "-z", "--others", "--exclude-standard"],
            )?));
            (base.clone(), n)
        }
    };
    let names: BTreeSet<String> = names.into_iter().filter(|l| !l.is_empty()).collect();
    // One that can't be read is left out, not taken for deleted.
    let unread = unreadable_in(repo, against, &names);
    let names: Vec<String> = names
        .into_iter()
        .filter(|n| crate::lang::Language::of(Path::new(n)).is_some() && !under(&unread, n))
        .collect();
    // Every object in one `git cat-file --batch`, not two `git show` processes per file.
    let mut specs = Vec::new();
    for name in &names {
        specs.push(format!("{base}:{name}"));
        if matches!(against, Against::Staged) {
            specs.push(format!(":{name}"));
        }
    }
    let mut objects = blobs(repo, &specs).into_iter();
    let mut out = Vec::new();
    for name in names {
        let before = objects.next().flatten();
        let after = match against {
            Against::Staged => objects.next().flatten(),
            Against::WorkingTree(_) => std::fs::read(repo.join(&name)).ok(),
        };
        out.push((name, before, after));
    }
    Ok(out)
}

/// What `git cat-file blob` would print for each of `specs` (`<rev>:<path>`, or `:<path>` for
/// the index), `None` where git has no such blob, in one `git cat-file --batch`. What isn't a blob at a path
/// (a directory, a submodule's pointer: git has a tree or a commit there) is no file, and is
/// `None` as a missing path is. A spec git can't be asked in one line (a name with a line break)
/// and any trouble with the batch go to `git cat-file blob` one by one, which says the same.
fn blobs(repo: &Path, specs: &[String]) -> Vec<Option<Vec<u8>>> {
    blobs_by(repo, specs, batch)
}

/// `blobs`, with the batch (`batch` itself, or what a test puts in its place).
fn blobs_by(
    repo: &Path,
    specs: &[String],
    batch: impl FnOnce(&Path, &[String]) -> Option<Vec<Option<Vec<u8>>>>,
) -> Vec<Option<Vec<u8>>> {
    let one_by_one = |specs: &[String]| -> Vec<Option<Vec<u8>>> {
        specs
            .iter()
            .map(|s| git(repo, &["cat-file", "blob", s]).ok())
            .collect()
    };
    if specs.is_empty() {
        return Vec::new();
    }
    if specs.iter().any(|s| s.contains(['\n', '\r'])) {
        return one_by_one(specs);
    }
    batch(repo, specs).unwrap_or_else(|| one_by_one(specs))
}

/// The batch itself; `None` when git or its answer isn't as expected. The requests are written
/// from another thread while the answers are read, so neither side waits on a full pipe.
fn batch(repo: &Path, specs: &[String]) -> Option<Vec<Option<Vec<u8>>>> {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "core.quotePath=false", "cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let mut stdout = std::io::BufReader::new(child.stdout.take()?);
    let got = std::thread::scope(|scope| {
        scope.spawn(move || {
            let mut w = std::io::BufWriter::new(&mut stdin);
            for s in specs {
                if writeln!(w, "{s}").is_err() {
                    break;
                }
            }
            let _ = w.flush();
            // `stdin` drops here: git sees the end of the requests.
        });
        let got = answers(specs, &mut stdout);
        if got.is_none() {
            // So the thread writing the requests, if git is no longer reading, gets an error.
            let _ = child.kill();
        }
        got
    });
    let _ = child.wait();
    got
}

/// The most `answers` reserves before the bytes of an object have arrived.
const FIRST_RESERVE: usize = 1 << 20;

/// What `git cat-file --batch` answered (`stdout`) for each of `specs`, as `batch` reads it:
/// `None` where it isn't as expected, or shorter than it announced. The size it announces is
/// no more than a claim until the bytes have come: the buffer starts at `FIRST_RESERVE` at most
/// and grows with what arrives.
fn answers(specs: &[String], stdout: &mut impl std::io::BufRead) -> Option<Vec<Option<Vec<u8>>>> {
    use std::io::Read;
    let mut got: Vec<Option<Vec<u8>>> = Vec::with_capacity(specs.len());
    for _ in specs {
        let mut head = String::new();
        if stdout.read_line(&mut head).ok()? == 0 {
            return None;
        }
        let head = head.trim_end_matches('\n');
        let mut parts = head.rsplitn(3, ' ');
        let last = parts.next()?;
        if last == "missing" || last == "ambiguous" {
            got.push(None);
            continue;
        }
        let size: usize = last.parse().ok()?;
        let kind = parts.next()?;
        let mut body = Vec::with_capacity(size.min(FIRST_RESERVE));
        let mut object = std::io::Read::take(&mut *stdout, size as u64);
        let read = if kind == "blob" {
            object.read_to_end(&mut body).ok()?
        } else {
            // A tree or a commit is no file: its bytes are read past, not kept.
            std::io::copy(&mut object, &mut std::io::sink()).ok()? as usize
        };
        if read != size {
            return None;
        }
        let mut newline = [0u8; 1];
        stdout.read_exact(&mut newline).ok()?;
        got.push((kind == "blob").then_some(body));
    }
    Some(got)
}

/// Every changed path for guidance matching: all files, not only the languages fp reads, and
/// untracked files when reviewing the working tree.
fn changed_names(repo: &Path, against: &Against) -> Result<Vec<String>> {
    let raw = match against {
        Against::Staged => crate::gitpath::nul_paths(&git(
            repo,
            &[
                "diff",
                "--cached",
                "--name-only",
                "-z",
                "--no-renames",
                "HEAD",
            ],
        )?),
        Against::WorkingTree(base) => {
            let mut n = crate::gitpath::nul_paths(&git(
                repo,
                &["diff", "--name-only", "-z", "--no-renames", base],
            )?);
            n.extend(crate::gitpath::nul_paths(&git(
                repo,
                &["ls-files", "-z", "--others", "--exclude-standard"],
            )?));
            n
        }
    };
    let names: BTreeSet<String> = raw.into_iter().filter(|l| !l.is_empty()).collect();
    Ok(names.into_iter().collect())
}

/// The lines a change adds, for guidance diff triggers: git diff -U0 (staged against HEAD or
/// the working tree against the base), plus every line of untracked files in the working tree.
fn added_lines_for_guidance(
    repo: &Path,
    against: &Against,
    unread: &BTreeSet<String>,
) -> Result<Vec<String>> {
    let leave = without(unread);
    let mut args = match against {
        Against::Staged => vec!["--cached", "-U0", "--no-renames", "HEAD"],
        Against::WorkingTree(base) => vec!["-U0", "--no-renames", base],
    };
    args.extend(leave.iter().map(String::as_str));
    let out = git_diff(repo, &args)?;
    let mut lines = Vec::new();
    let mut in_hunk = false;
    for line in out.lines() {
        if line.starts_with("diff --git ") {
            in_hunk = false;
        } else if line.starts_with("@@") {
            in_hunk = true;
        } else if in_hunk && let Some(added) = line.strip_prefix('+') {
            lines.push(added.to_owned());
        }
    }
    if let Against::WorkingTree(_) = against {
        let untracked = crate::gitpath::nul_paths(&git(
            repo,
            &["ls-files", "-z", "--others", "--exclude-standard"],
        )?);
        for name in untracked.iter().filter(|l| !l.is_empty()) {
            if let Ok(bytes) = std::fs::read(repo.join(name)) {
                let text = String::from_utf8_lossy(&bytes);
                lines.extend(text.lines().map(str::to_owned));
            }
        }
    }
    Ok(lines)
}

fn measured(
    repo: &Path,
    name: &str,
    code: &[u8],
    tests: &crate::testcode::TestRules,
) -> Option<FileMetrics> {
    let path = PathBuf::from(name);
    let (language, grammar) = crate::lang::Language::of(&path)?;
    let full = repo.join(name);
    let inputs = tests.inputs(language, grammar, &path, &full, true);
    crate::measure::measure_file(&full, &path, code, &inputs).ok()
}

/// The branches past which a function stands out: the repository's top 1% (at least 10), as
/// the overview's complex_function has it.
pub fn complex_threshold(project: &Project) -> u64 {
    let v: Vec<u64> = project
        .files
        .iter()
        .filter(|f| !f.is_test)
        .flat_map(|f| &f.functions)
        .filter(|g| !g.is_test)
        .map(|g| g.cyclomatic)
        .collect();
    complex_threshold_of(v)
}

/// The branches past which a function stands out, from the branches of every function.
pub fn complex_threshold_of(mut v: Vec<u64>) -> u64 {
    v.sort_unstable();
    let i = ((v.len() as f64) * 0.99).floor() as usize;
    v.get(i.min(v.len().saturating_sub(1)))
        .copied()
        .unwrap_or(0)
        .max(10)
}

/// What a changed file read to (`review` reads them in parallel).
#[allow(clippy::large_enum_variant)] // one value per changed file, used once and dropped
enum Read {
    Deleted,
    Unmeasured(String),
    Test(String),
    Code {
        name: String,
        now: FileMetrics,
        was: Option<FileMetrics>,
        spots_was: Vec<Spot>,
        spots_now: Vec<Spot>,
        before: Option<Vec<u8>>,
        after: Vec<u8>,
    },
}

/// One changed file, before and after.
struct Changed {
    shown: String,
    now: FileMetrics,
    was: Option<FileMetrics>,
    spots_now: Vec<Spot>,
    spots_was: Vec<Spot>,
}

/// Hazards in the new version whose code wasn't there before: discarded errors (they decide)
/// and I/O calls, by kind (notes).
fn new_hazards(c: &Changed, out: &mut Vec<Added>) {
    let mut had: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for s in &c.spots_was {
        *had.entry((s.kind, s.code.as_str())).or_default() += 1;
    }
    let mut io_new: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for s in &c.spots_now {
        let left = had.entry((s.kind, s.code.as_str())).or_default();
        if *left > 0 {
            *left -= 1;
        } else if s.kind == "swallowed_errors" {
            out.push(Added {
                kind: "swallowed_errors",
                file: c.shown.clone(),
                line: Some(s.line),
                text: format!("discards an error: {}", s.code),
                decides: true,
            });
        } else if s.kind == "external_io" {
            io_new.entry(s.what.as_str()).or_default().push(s.line);
        }
    }
    for (what, lines) in io_new {
        let what = if what == "files" { "file" } else { what };
        out.push(Added {
            kind: "external_io",
            file: c.shown.clone(),
            line: lines.first().copied(),
            text: count(lines.len(), &format!("{what} I/O call")),
            decides: false,
        });
    }
}

/// Configuration gates the new version has and the old didn't (notes).
fn new_gates(c: &Changed, out: &mut Vec<Added>) {
    let gates = |s: &[Spot]| -> BTreeSet<String> {
        s.iter()
            .filter(|s| s.kind == "config_gates")
            .map(|s| s.what.clone())
            .collect()
    };
    for g in gates(&c.spots_now).difference(&gates(&c.spots_was)) {
        let line = c
            .spots_now
            .iter()
            .find(|s| s.kind == "config_gates" && &s.what == g);
        out.push(Added {
            kind: "config_gates",
            file: c.shown.clone(),
            line: line.map(|s| s.line),
            text: format!("a new configuration gate, {g}: the change must hold under it"),
            decides: false,
        });
    }
}

/// Paired operations (open/close and the like) the new version has and the old didn't.
fn new_pairs(c: &Changed, out: &mut Vec<Added>) {
    let pairs = |f: &FileMetrics| -> BTreeSet<(String, String)> {
        operation_pairs(f.functions.iter().map(|g| g.name.as_str()))
            .into_iter()
            .collect()
    };
    let was = c.was.as_ref().map(pairs).unwrap_or_default();
    for (a, b) in pairs(&c.now).difference(&was) {
        out.push(Added {
            kind: "paired_state",
            file: c.shown.clone(),
            line: c
                .now
                .functions
                .iter()
                .find(|g| &g.name == a)
                .map(|g| g.start_line),
            text: format!(
                "a new paired operation, {a} / {b}: keep the pair in one place or behind a guard"
            ),
            decides: true,
        });
    }
}

/// The branches each function of the result had before the change, by position in
/// `c.now.functions`. A name that is unique on both sides is its function's. Closures share one
/// (`outer.<anonymous>`), so those are paired within the name by their tokens (the clone
/// tokens): identical ones first, then the most alike first, at least [`CLOSURE_SIMILARITY`] of
/// the longer one's tokens, one to one, ties in file order. One with no old version is new, and
/// is never compared with another closure's branches. Known limit: a single closure replaced
/// by another of the same name still pairs, and can read as grown. A closure too short to have
/// tokens (under `clones::MIN_TOKENS`) pairs only with an unchanged one (the same counts). Only
/// the functions `grown_functions` can report (not tests, at least `complex` branches) are
/// looked up; a name with none of those is left alone.
fn branches_before(c: &Changed, complex: u64, max_work: usize) -> Vec<Option<u64>> {
    use std::collections::{HashMap, VecDeque};
    let Some(was) = c.was.as_ref() else {
        return vec![None; c.now.functions.len()];
    };
    let mut old: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, g) in was.functions.iter().enumerate() {
        old.entry(g.name.as_str()).or_default().push(i);
    }
    let mut new: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, g) in c.now.functions.iter().enumerate() {
        new.entry(g.name.as_str()).or_default().push(i);
    }
    // Each function's tokens, by its place in `functions`.
    fn tokens(f: &FileMetrics) -> Vec<Option<&[u32]>> {
        let mut v = vec![None; f.functions.len()];
        for t in &f.clone_tokens {
            if let Some(slot) = v.get_mut(t.function) {
                *slot = Some(t.ids.as_slice());
            }
        }
        v
    }
    let (ids_was, ids_now) = (tokens(was), tokens(&c.now));
    let mut out = vec![None; c.now.functions.len()];
    for (name, rs) in &new {
        let Some(ps) = old.get(name) else { continue };
        if !rs.iter().any(|&r| {
            let g = &c.now.functions[r];
            !g.is_test && g.cyclomatic >= complex
        }) {
            continue;
        }
        if let ([r], [p]) = (rs.as_slice(), ps.as_slice()) {
            out[*r] = Some(was.functions[*p].cyclomatic);
            continue;
        }
        let (mut ps, mut rs) = (ps.clone(), rs.clone());
        ps.sort_unstable();
        rs.sort_unstable();
        // Identical first: the same tokens, or, too short to have any, the same counts; the
        // first old one in file order.
        let counts = |g: &crate::measure::FunctionMetrics| (g.cyclomatic, g.lexical_tokens, g.sloc);
        let mut by_tokens: HashMap<&[u32], VecDeque<usize>> = HashMap::new();
        let mut by_counts: HashMap<(u64, u64, u64), VecDeque<usize>> = HashMap::new();
        for &p in &ps {
            match ids_was[p] {
                Some(t) => by_tokens.entry(t).or_default().push_back(p),
                None => by_counts
                    .entry(counts(&was.functions[p]))
                    .or_default()
                    .push_back(p),
            }
        }
        let mut taken_p = vec![false; was.functions.len()];
        let mut left = Vec::new();
        for r in rs {
            let found = match ids_now[r] {
                Some(t) => by_tokens.get_mut(t).and_then(VecDeque::pop_front),
                None => by_counts
                    .get_mut(&counts(&c.now.functions[r]))
                    .and_then(VecDeque::pop_front),
            };
            match found {
                Some(p) => {
                    out[r] = Some(was.functions[p].cyclomatic);
                    taken_p[p] = true;
                }
                None => left.push(r),
            }
        }
        ps.retain(|&p| !taken_p[p]);
        // Then the most alike first. The longest common subsequence is at most the shorter
        // one's length, so a pair whose lengths differ by more than the bar is not compared.
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        let mut work = 0usize;
        'count: for &r in &left {
            let Some(b) = ids_now[r] else { continue };
            for &p in &ps {
                let Some(a) = ids_was[p] else { continue };
                if (a.len().min(b.len()) as f64) >= CLOSURE_SIMILARITY * a.len().max(b.len()) as f64
                {
                    pairs.push((r, p));
                    // The bit-parallel comparison reads each token of one against the words of the other.
                    work = work.saturating_add(b.len() * a.len().div_ceil(64));
                    if work > max_work {
                        // Leave at once: the pairs listed so far would only use memory.
                        break 'count;
                    }
                }
            }
        }
        if work > max_work {
            // Too many to compare: none of these pairs, so they read as new, not as grown.
            continue;
        }
        let mut masks: HashMap<usize, crate::clones::lcs::Masks> = HashMap::new();
        let mut cand: Vec<(f64, usize, usize)> = Vec::new();
        for (r, p) in pairs {
            let (Some(a), Some(b)) = (ids_was[p], ids_now[r]) else {
                continue;
            };
            let m = masks
                .entry(p)
                .or_insert_with(|| crate::clones::lcs::Masks::new(a));
            let sim = m.lcs(b) as f64 / a.len().max(b.len()) as f64;
            if sim >= CLOSURE_SIMILARITY {
                cand.push((sim, r, p));
            }
        }
        cand.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
        let mut taken_r = vec![false; c.now.functions.len()];
        for (_, r, p) in cand {
            if !taken_r[r] && !taken_p[p] {
                out[r] = Some(was.functions[p].cyclomatic);
                taken_r[r] = true;
                taken_p[p] = true;
            }
        }
    }
    out
}

/// The most work (word steps of the bit-parallel comparison: the tokens of one closure times the
/// 64-token words of the other, summed over the pairs) spent on the closures of one name, after
/// the identical ones are paired and the ones whose lengths differ by more than the bar are left
/// out. More, and none of them is compared: they read as new, not as grown. About 2,000
/// callbacks of one name, all edited, are 4 million pairs; 300 closures of 150 branches, 90,000
/// pairs of 1,700 tokens each.
const MAX_CLOSURE_WORK: usize = 20_000_000;

/// How much of the longer closure's tokens the two share (their longest common subsequence)
/// for one to be the other's old version. A choice, not a measurement: the clone search's bar
/// is 0.93 of the shorter, which would lose a closure that really grows.
const CLOSURE_SIMILARITY: f64 = 0.5;

/// Functions the change pushed past the repository's most branching.
fn grown_functions(c: &Changed, complex: u64, out: &mut Vec<Added>) {
    grown_within(c, complex, MAX_CLOSURE_WORK, out);
}

/// `grown_functions`, comparing closures by their tokens up to `max_work`.
fn grown_within(c: &Changed, complex: u64, max_work: usize, out: &mut Vec<Added>) {
    let before = branches_before(c, complex, max_work);
    for (g, old) in c.now.functions.iter().zip(before) {
        if g.is_test || g.cyclomatic < complex {
            continue;
        }
        // Already past the line, a branch or two more says little: it counts when the change
        // takes it past the line, or adds 5 or more.
        if old.is_some_and(|o| o >= complex && g.cyclomatic < o + 5) {
            continue;
        }
        let what = match old {
            Some(o) => format!("{} grew from {o} to {} branches", g.name, g.cyclomatic),
            None => format!("new function {} has {} branches", g.name, g.cyclomatic),
        };
        out.push(Added {
            kind: "complex_function",
            file: c.shown.clone(),
            line: Some(g.start_line),
            text: format!("{what} (the repository's top 1% starts at {complex})"),
            decides: true,
        });
    }
}

/// What the findings of one changed code file add: its hazards, gates, pairs and grown
/// functions.
fn added_for(c: &Changed, complex: u64, out: &mut Vec<Added>) {
    new_hazards(c, out);
    new_gates(c, out);
    new_pairs(c, out);
    grown_functions(c, complex, out);
}

/// One changed file: its name, its contents before and after the change (`None` where the file
/// isn't there).
pub type ChangedFile = (String, Option<Vec<u8>>, Option<Vec<u8>>);

/// What a change adds, from its changed files' contents before and after (`None`: the file
/// didn't exist then), as `fp review --base` would report them before the research decides
/// which may call for a refactor: `decides` is what the rules allow (true for the discarded
/// errors, paired operations and grown functions). `base` is the root the names are under (for
/// the display path and test conventions); `complex` the repository's top-1% branches
/// (`complex_threshold`). Files fp doesn't read, test files and deletions are skipped.
pub fn added_of(
    base: &Path,
    tests: &TestRules,
    complex: u64,
    changed: &[ChangedFile],
) -> Vec<Added> {
    let mut added = Vec::new();
    for (name, before, after) in changed {
        let Some(after) = after else { continue };
        let Some(now) = measured(base, name, after, tests).filter(|m| !m.is_test) else {
            continue;
        };
        let spots = |code: &[u8]| crate::plan::spots_in(Path::new(name), code).unwrap_or_default();
        let c = Changed {
            shown: name.clone(),
            was: before
                .as_deref()
                .and_then(|b| measured(base, name, b, tests)),
            spots_was: before.as_deref().map(spots).unwrap_or_default(),
            spots_now: spots(after),
            now,
        };
        added_for(&c, complex, &mut added);
    }
    added
}

/// The commit at which `repo` forked from `base`: `git merge-base base HEAD`.
fn merge_base(repo: &Path, base: &str) -> Result<String> {
    let out = git(repo, &["merge-base", base, "HEAD"])?;
    let sha = String::from_utf8_lossy(&out).trim().to_owned();
    anyhow::ensure!(
        !sha.is_empty(),
        "git merge-base {base} HEAD: no common ancestor"
    );
    Ok(sha)
}

/// `git diff --numstat` with `args`.
fn numstat(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let mut all = vec!["diff"];
    all.extend(AS_GIT_MAKES_IT);
    all.push("--numstat");
    all.extend(args);
    git(repo, &all)
}

/// Lines the change adds and removes, in every file (git's numstat; binary files count 0).
pub(crate) fn changed_lines(repo: &Path, against: &Against, unread: &BTreeSet<String>) -> usize {
    let leave = without(unread);
    let mut args = match against {
        Against::Staged => vec!["--cached", "-z", "HEAD"],
        Against::WorkingTree(base) => vec!["-z", base],
    };
    args.extend(leave.iter().map(String::as_str));
    let out = numstat(repo, &args);
    let text = String::from_utf8_lossy(&out.unwrap_or_default()).into_owned();
    crate::gitpath::numstat_z(&text)
        .iter()
        .map(|e| (e.added.unwrap_or(0) + e.deleted.unwrap_or(0)) as usize)
        .sum()
}

/// The names a change brings into its files (identifiers each file didn't use before), and
/// how many lines it changed, for a note when it brings in more than this repository's changes
/// usually do for their size (research note 22: such changes go wrong more often).
#[derive(Default)]
struct NewNames {
    names: BTreeMap<String, String>,
    changed_lines: usize,
}

/// New names per changed line past which a change is noted, when the repository has no
/// calibration: wicket's 75th percentile (791 changes, note 22).
const NEW_NAMES_PER_LINE: f64 = 0.13;

impl NewNames {
    fn add(&mut self, c: &Changed, before: &[u8], after: &[u8]) {
        // Names its version before the change didn't use; changed lines are counted for the
        // whole change, after (`changed_lines`).
        let (before, after) = (
            String::from_utf8_lossy(before),
            String::from_utf8_lossy(after),
        );
        let language = c.now.language;
        let known: BTreeSet<String> = crate::symbols::identifiers(language, &before)
            .into_iter()
            .collect();
        for w in crate::symbols::identifiers(language, &after) {
            if !known.contains(&w) {
                self.names.entry(w).or_insert_with(|| c.shown.clone());
            }
        }
    }

    fn note(&self, p75: Option<f64>, out: &mut Vec<Added>) {
        let bar = p75.unwrap_or(NEW_NAMES_PER_LINE);
        let n = self.names.len();
        if n < 5 || self.changed_lines == 0 || (n as f64 / self.changed_lines as f64) <= bar {
            return;
        }
        let shown: Vec<&str> = self.names.keys().take(5).map(String::as_str).collect();
        let more = if n > 5 { ", …" } else { "" };
        let whose = if p75.is_some() {
            "this repository's"
        } else {
            "wicket's"
        };
        out.push(Added {
            kind: "new_symbols",
            file: self.names.values().next().cloned().unwrap_or_default(),
            line: None,
            text: format!(
                "brings in {n} names its files didn't use ({}{more}): {:.2} per changed line, past {whose} usual {bar:.2}; changes bringing in many new names go wrong more often (note 22)",
                shown.join(", "),
                n as f64 / self.changed_lines as f64
            ),
            decides: false,
        });
    }
}

/// Partners that change with a changed code file in at least half its changes, left out. The
/// 0.5 stays: no share measured better (note 31), so the text keeps them behind `--all`.
fn missing_partners(
    project: &Project,
    code_ids: &BTreeSet<usize>,
    show: &dyn Fn(&str) -> String,
) -> Vec<(String, String, f64)> {
    let Some(h) = &project.history else {
        return Vec::new();
    };
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for &id in code_ids {
        for (p, share) in crate::plan::partners_of(&h[id]) {
            if share >= 0.5 && !code_ids.contains(&p) && !project.files[p].is_test && seen.insert(p)
            {
                out.push((
                    show(&project.files[p].path),
                    show(&project.files[id].path),
                    share,
                ));
            }
        }
    }
    out
}

/// Account for a changed file fp couldn't measure: unless its path says it is a test, it counts
/// as a changed code file and is labelled, so a clean result isn't read as one fp vouches for.
fn unmeasured_code_file(
    name: &str,
    shown: String,
    tests: &TestRules,
    code_files: &mut usize,
    unvouched: &mut Vec<Unvouched>,
) {
    let Some((language, _)) = crate::lang::Language::of(Path::new(name)) else {
        return;
    };
    if tests.is_test_file(language, Path::new(name)) {
        return;
    }
    *code_files += 1;
    unvouched.push(Unvouched {
        file: shown,
        language: language.family().name(),
        unmeasured: true,
        parse_error: None,
        unstudied: Vec::new(),
    });
}

/// Review the change in `repo` (`project` is its working tree, for thresholds and history).
pub fn review(
    project: &Project,
    repo: &Path,
    against: &Against,
    show: &dyn Fn(&str) -> String,
) -> Result<Review> {
    // A branch is reviewed from where it forked, not from the base branch's moving tip.
    let resolved;
    let against = match against {
        Against::WorkingTree(base) => {
            resolved = Against::WorkingTree(merge_base(repo, base)?);
            &resolved
        }
        Against::Staged => against,
    };
    let config = &project.config;
    let tests = crate::testcode::TestRules::new(&config.tests)?
        .with_typing(&config.typing)?
        .with_clone_tokens(true);
    let guidance_paths = changed_names(repo, against)?;
    let unread = unreadable_in(repo, against, &guidance_paths);
    // To be named: those the walk's rules don't leave out anyway.
    let visible = crate::walk::Visible::new(repo, &project.exclude, project.left_out.clone())?;
    let unreadable: BTreeSet<String> = unreadable_in(
        repo,
        against,
        guidance_paths
            .iter()
            .filter(|n| visible.keep(Path::new(n), Some(Vec::new())).is_some()),
    );
    let guidance_lines = added_lines_for_guidance(repo, against, &unread)?;
    let guidance = project.guidance.fired(&guidance_paths, &guidance_lines);
    let not_measured: Vec<String> = guidance_paths
        .iter()
        .filter(|n| crate::lang::Language::of(Path::new(n)).is_none())
        .map(|n| show(&repo.join(n).to_string_lossy()))
        .collect();
    let complex = complex_threshold(project);
    let mut names = NewNames::default();
    let (mut added, mut files, mut code_ids, mut code_files) =
        (Vec::new(), Vec::new(), BTreeSet::new(), 0);
    // Each code file read, with its language and first syntax error; and those fp couldn't.
    let (mut checked, mut unvouched) = (Vec::new(), Vec::new());
    // Each changed file's sides are read in parallel (the work of one file doesn't touch
    // another's); the results come back in the files' order and are used one after another.
    let read: Vec<Read> = {
        use rayon::prelude::*;
        let tests = &tests;
        changes(repo, against)?
            .into_par_iter()
            .map(|(name, before, after)| {
                let Some(after) = after else {
                    return Read::Deleted;
                };
                let Some(now) = measured(repo, &name, &after, tests) else {
                    return Read::Unmeasured(name);
                };
                if now.is_test {
                    return Read::Test(name);
                }
                let spots =
                    |code: &[u8]| crate::plan::spots_in(Path::new(&name), code).unwrap_or_default();
                let was = before
                    .as_deref()
                    .and_then(|b| measured(repo, &name, b, tests));
                let spots_was = before.as_deref().map(spots).unwrap_or_default();
                let spots_now = spots(&after);
                Read::Code {
                    was,
                    spots_was,
                    spots_now,
                    now,
                    before,
                    after,
                    name,
                }
            })
            .collect()
    };
    for r in read {
        let (c, before, after) = match r {
            Read::Deleted => continue,
            Read::Unmeasured(name) => {
                let shown = show(&repo.join(&name).to_string_lossy());
                files.push(shown.clone());
                unmeasured_code_file(&name, shown, &tests, &mut code_files, &mut unvouched);
                continue;
            }
            Read::Test(name) => {
                files.push(show(&repo.join(&name).to_string_lossy()));
                continue;
            }
            Read::Code {
                name,
                now,
                was,
                spots_was,
                spots_now,
                before,
                after,
            } => {
                let shown = show(&repo.join(&name).to_string_lossy());
                files.push(shown.clone());
                code_files += 1;
                checked.push((shown.clone(), now.language, now.parse_error));
                code_ids.extend(project.find(&repo.join(&name)));
                let c = Changed {
                    shown,
                    was,
                    spots_was,
                    spots_now,
                    now,
                };
                (c, before, after)
            }
        };
        added_for(&c, complex, &mut added);
        if let Some(before) = before.as_deref() {
            names.add(&c, before, &after);
        }
    }
    // Per changed line of the whole change, every file included, as the research measured it.
    names.changed_lines = changed_lines(repo, against, &unread);
    names.note(
        crate::calibrate::load(repo).and_then(|c| c.new_names_per_line_p75),
        &mut added,
    );
    // The research decides which additions may call for a refactor (priors.toml, and
    // footprint.toml's `[decide]` says for which purposes).
    let cal = crate::calibrate::load(repo);
    let purposes = &config.decide.purposes;
    for a in &mut added {
        if a.decides && !crate::priors::decides_in(a.kind, purposes, cal.as_ref()) {
            a.decides = false;
        }
    }
    // What the notes cost, where the research is confident about a purpose that doesn't decide.
    let mut cost: Vec<crate::plan::Cost> = Vec::new();
    for a in &added {
        if cost.iter().any(|c| c.kind == a.kind) {
            continue;
        }
        if let Some((purpose, strength)) = crate::priors::advises_in(a.kind, purposes, cal.as_ref())
        {
            cost.push(crate::plan::Cost {
                kind: a.kind,
                purpose,
                mean: strength.mean,
            });
        }
    }
    cost.sort_by(|a, b| b.mean.total_cmp(&a.mean));
    // A clean result fp can't vouch for: a file it couldn't read all of, or one in a language
    // the research behind a deciding check never measured.
    for (file, language, parse_error) in checked {
        let mut unstudied =
            crate::priors::unstudied_in(language, DECIDING_CHECKS, purposes, cal.as_ref());
        // A finding the change added is present, not one whose absence needs vouching for.
        unstudied.retain(|kind| {
            !added
                .iter()
                .any(|a| a.file.as_str() == file.as_str() && a.kind == *kind)
        });
        if parse_error.is_some() || !unstudied.is_empty() {
            unvouched.push(Unvouched {
                file,
                language: language.family().name(),
                unmeasured: false,
                parse_error,
                unstudied,
            });
        }
    }
    let verdict = if added.iter().any(|a| a.decides) {
        "consider_refactoring"
    } else {
        "commit_as_is"
    };
    let expected_turns = crate::priors::expected_turns(added.iter().map(|a| a.kind), cal.as_ref());
    Ok(Review {
        files,
        not_measured,
        code_files,
        verdict,
        added,
        cost,
        expected_turns,
        missing_partners: missing_partners(project, &code_ids, show),
        stale_calibration: cal.as_ref().and_then(|c| crate::calibrate::stale(repo, c)),
        guidance,
        unvouched,
        change_measures: None,
        unreadable: unreadable.into_iter().collect(),
    })
}

/// What the change did to duplication and dead code, for `fp review --json`. The result is the
/// working tree read again with clone tokens and dead facts (a changed file as `against` has it:
/// the index's for `--staged`); the parent is the same files with each changed file's bytes at
/// the base. Metadata and scripts are read from the working tree, as the base had them where
/// they changed.
///
/// `project` is that tree measured once, with its clone tokens (`Options::clone_tokens`): the
/// review and the change measures read the same files, nothing is measured twice.
pub fn change_measures(
    repo: &Path,
    against: &Against,
    project: &crate::project::Project,
) -> Result<crate::change::Change> {
    use crate::change::{self, Edit, Setup};
    let against = match against {
        Against::WorkingTree(base) => Against::WorkingTree(merge_base(repo, base)?),
        Against::Staged => Against::Staged,
    };
    anyhow::ensure!(
        project.clone_tokens,
        "the project was measured without clone tokens (the change measures need them)"
    );
    let rules = crate::testcode::TestRules::new(&project.config.tests)?
        .with_typing(&project.config.typing)?
        .with_clone_tokens(true);
    let visible = crate::walk::Visible::new(repo, &project.exclude, project.left_out.clone())?;
    // The files the change touched that the project did not measure as they are in the result,
    // measured from their bytes at the result.
    let project_paths: std::collections::HashSet<&str> =
        project.files.iter().map(|f| f.path.as_str()).collect();
    let mut fresh: Vec<crate::measure::FileMetrics> = Vec::new();
    let mut touched: std::collections::HashSet<String> = std::collections::HashSet::new();
    let base = match &against {
        Against::Staged => "HEAD".to_owned(),
        Against::WorkingTree(base) => base.clone(),
    };
    let at_base = |name: &str| blob_at(repo, &base, name);
    let mut edits = Vec::new();
    for (name, before, after) in changes(repo, &against)? {
        // The walk skips symlinks: a link is no file here, on either side (its "bytes" would be
        // its target's, or its target path). Nor is a submodule's pointer one, though its path
        // may look like a file's: the working tree has a directory there.
        let link_now = match &against {
            Against::Staged => is_link(repo, &["ls-files", "-s", "--", &name])?,
            Against::WorkingTree(_) => std::fs::symlink_metadata(repo.join(&name))
                .is_ok_and(|m| m.file_type().is_symlink() || m.is_dir()),
        };
        let link_was = is_link(repo, &["ls-tree", &base, "--", &name])?;
        let (before, after) = (before.filter(|_| !link_was), after.filter(|_| !link_now));
        let gone = link_now
            || match &against {
                Against::Staged => !exists(repo, &format!(":{name}"))?,
                Against::WorkingTree(_) => !repo.join(&name).exists(),
            };
        anyhow::ensure!(
            after.is_some() || gone,
            "{name}: its changed version can't be read"
        );
        anyhow::ensure!(
            before.is_some() || link_was || at_base(&name)?.is_none(),
            "{name}: its version at {base} can't be read"
        );
        let rel = Path::new(&name);
        let before = visible.keep(rel, before);
        let after = visible.keep(rel, after);
        let path = crate::walk::tidy(&repo.join(&name))
            .to_string_lossy()
            .into_owned();
        // The project measured these very bytes when the file is in the working tree as `after`
        // has it (always, but for a staged change the working tree has changed again).
        let measured = after.is_some()
            && project_paths.contains(path.as_str())
            && match &against {
                Against::WorkingTree(_) => true,
                Against::Staged => std::fs::read(repo.join(&name)).ok() == after,
            };
        if !measured {
            touched.insert(path.clone());
            if let (Some(bytes), Some((language, grammar))) =
                (&after, crate::lang::Language::of(rel))
            {
                fresh.push(crate::measure::measure_file(
                    Path::new(&path),
                    rel,
                    bytes,
                    &rules.inputs(language, grammar, rel, Path::new(&path), true),
                )?);
            }
        }
        if before.is_some() || after.is_some() {
            edits.push(Edit {
                path,
                role: name,
                before,
                after,
            });
        }
    }
    // Packaging files and scripts that changed, with their bytes at the base.
    let mut packaging: Vec<(String, Option<Vec<u8>>)> = Vec::new();
    for name in packaging_changes(repo, &against, &base)? {
        let metadata = matches!(name.as_str(), "pyproject.toml" | "setup.py" | "setup.cfg");
        let bare = Path::new(&name).extension().is_none();
        if !metadata && !bare {
            continue;
        }
        let before = at_base(&name)?;
        packaging.push((
            name.clone(),
            if metadata {
                before
            } else {
                visible.keep(Path::new(&name), before)
            },
        ));
    }
    let mut result_pack = crate::dead::sweep::Packaging::read(repo);
    result_pack.scripts = crate::dead::scripts::read(&project.bare);
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let scratch = std::env::temp_dir().join(format!(
        "fp-review-{}-{}",
        std::process::id(),
        CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&scratch)?;
    let parent_pack =
        change::parent_packaging(repo, &project.bare, &result_pack, &packaging, &scratch);
    let _ = std::fs::remove_dir_all(&scratch);
    let parent_pack = parent_pack?;
    let read = |path: &str| std::fs::read(path).ok();
    let files: Vec<&crate::measure::FileMetrics> = project
        .files
        .iter()
        .filter(|f| !touched.contains(&f.path))
        .chain(&fresh)
        .collect();
    change::measure_refs(
        &files,
        &edits,
        &Setup {
            tests: &rules,
            dead: &project.config.dead,
            result_pack: &result_pack,
            parent_pack: &parent_pack,
            params: crate::clones::Params::default(),
            read: Some(&read),
        },
    )
}

/// The bytes of the file `name` at `base`; `None` where it isn't there. A side that has the
/// file but whose bytes can't be had is an error, not "not there". What is no file at the base
/// (a submodule's pointer, a directory) is not there as one, whatever objects the repository
/// has: a pointer's commit may be among them. `cat-file blob` takes only a blob, and a path
/// with a glob character (`*`, `?`, `[`) that isn't there is an error for it: `git show
/// BASE:no*pe` of that prints nothing and succeeds.
fn blob_at(repo: &Path, base: &str, name: &str) -> Result<Option<Vec<u8>>> {
    let spec = format!("{base}:{name}");
    match git(repo, &["cat-file", "blob", &spec]) {
        Ok(b) => Ok(Some(b)),
        Err(_) if !exists(repo, &spec)? => Ok(None),
        Err(_) if listed_as(repo, &["ls-tree", base, "--", name], &["160000", "040000"])? => {
            Ok(None)
        }
        Err(e) => Err(e.context(format!("{name} at {base}"))),
    }
}

/// Whether the listing a git command gives (`ls-files -s`, `ls-tree`) says its path is a
/// symbolic link (mode 120000) or a submodule (160000): neither is a file with bytes to read.
fn is_link(repo: &Path, args: &[&str]) -> Result<bool> {
    listed_as(repo, args, &["120000", "160000"])
}

/// Whether the listing a git command gives (`ls-files -s`, `ls-tree`) starts with one of
/// `modes`. The path is a name, not a pattern: a `*` or `[` in it matches itself only.
fn listed_as(repo: &Path, args: &[&str], modes: &[&str]) -> Result<bool> {
    let mut literal = vec!["--literal-pathspecs"];
    literal.extend_from_slice(args);
    let out = git(repo, &literal)?;
    let out = String::from_utf8_lossy(&out);
    Ok(modes.iter().any(|m| out.starts_with(m)))
}

/// Whether git has a path by this name (`rev:path`, `:path` for the index), whether or not its
/// blob can be read: `rev-parse --verify` is 0 for a path that is there, 1 for none, and
/// anything else is an error.
fn exists(repo: &Path, spec: &str) -> Result<bool> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "-q", "--verify", spec])
        .output()
        .context("running git rev-parse")?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => anyhow::bail!(
            "git rev-parse {spec}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ),
    }
}

/// The changed paths: from them the packaging files at the root (`setup.py` among the code
/// files) and the files without an extension are read.
fn packaging_changes(repo: &Path, against: &Against, base: &str) -> Result<Vec<String>> {
    let mut names = match against {
        Against::Staged => crate::gitpath::nul_paths(&git(
            repo,
            &[
                "diff",
                "--cached",
                "--name-only",
                "-z",
                "--no-renames",
                "HEAD",
            ],
        )?),
        Against::WorkingTree(_) => {
            let mut n = crate::gitpath::nul_paths(&git(
                repo,
                &["diff", "--name-only", "-z", "--no-renames", base],
            )?);
            n.extend(crate::gitpath::nul_paths(&git(
                repo,
                &["ls-files", "-z", "--others", "--exclude-standard"],
            )?));
            n
        }
    };
    names.sort();
    names.dedup();
    let unread = unreadable_in(repo, against, &names);
    names.retain(|n| !under(&unread, n));
    Ok(names)
}

/// How the review reads as text.
#[derive(Clone, Copy, Debug, Default)]
pub struct Shown<'a> {
    /// For a hook: nothing at all when there is nothing to say.
    pub hint: bool,
    /// List the reference tier in full, not as counts.
    pub all: bool,
    /// The command that reviewed it (`fp review --staged`, say), for the one that lists the
    /// rest.
    pub command: &'a str,
}

/// The review as text for an agent, in two tiers (research note 25): *act on this*, what the
/// change added that decides the verdict or whose cost the research is confident of; and *for
/// reference*, the rest, as counts per file with the command that lists them (`all` lists
/// them here). Then the files whose clean result fp can't vouch for. Advice either way.
pub fn text(r: &Review, how: Shown) -> String {
    text_with_repo(r, how, None)
}

/// Like [`text`], with the repository reviewed (so unstudied text can say when this clone's
/// history is plainly too short to calibrate).
pub fn text_with_repo(r: &Review, how: Shown, repo: Option<&Path>) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    // Partners left out are named only with `all`: no share predicted that a left-out partner
    // gets changed soon after, beyond how often the file changes anyway (docs/commands.md, "Partners
    // left out"), so they neither show nor keep a clean change from reading as clean.
    let hidden;
    let r = if how.all || r.missing_partners.is_empty() {
        r
    } else {
        hidden = Review {
            missing_partners: Vec::new(),
            ..r.clone()
        };
        &hidden
    };
    // A hook speaks up for two-file commits only when something else is to be said.
    let wide = if how.hint { 3 } else { 2 };
    let guidance = guidance_text(r, how);
    let notes = !r.added.is_empty()
        || !r.missing_partners.is_empty()
        || r.code_files >= wide
        || !r.unvouched.is_empty()
        || !guidance.is_empty();
    if how.hint && r.verdict == "commit_as_is" && !notes {
        return out;
    }
    if r.code_files == 0 && r.unvouched.is_empty() {
        if !how.hint {
            out.push_str("fp review: no code files fp reads changed\n");
            out.push_str(&not_measured_text(r, how.hint));
        }
        out.push_str(&guidance);
        return out;
    }
    // A clean change has nothing to act on or for reference: one line, not the tiers.
    if !how.hint && is_clean(r) {
        let _ = writeln!(
            out,
            "fp review: COMMIT AS IS  ({} changed)",
            count(r.code_files, "code file")
        );
        return out;
    }
    let verdict = if r.verdict == "consider_refactoring" {
        "CONSIDER REFACTORING FIRST"
    } else {
        "COMMIT AS IS"
    };
    let _ = writeln!(
        out,
        "fp review: {verdict}  ({} changed)",
        count(r.code_files, "code file")
    );
    out.push_str(&not_measured_text(r, how.hint));
    out.push_str(&guidance);
    let act = act_text(r, how.command);
    if !act.is_empty() {
        out.push_str("act on this\n");
        out.push_str(&act);
    }
    let reference = if how.all {
        reference_all(r, wide)
    } else {
        reference_counts(r, wide)
    };
    if !reference.is_empty() {
        if how.all {
            out.push_str("for reference\n");
        } else {
            let _ = writeln!(out, "for reference  ({} --all lists them)", how.command);
        }
        out.push_str(&reference);
    }
    let too_few = if r.unvouched.iter().any(|u| !u.unstudied.is_empty()) {
        crate::plan::too_few_changes(repo)
    } else {
        None
    };
    unvouched_text(&r.unvouched, &mut out, too_few);
    // Said once, and only beside other advice: a hint isn't the place to start with it.
    if let Some(why) = &r.stale_calibration
        && !out.is_empty()
    {
        let _ = writeln!(out, "  calibration  {why}");
    }
    out
}

/// Nothing to act on or for reference: no added finding or note, cost, missing partner,
/// unvouched file, guidance, unmeasured path or stale calibration.
fn is_clean(r: &Review) -> bool {
    r.verdict == "commit_as_is"
        && r.added.is_empty()
        && r.cost.is_empty()
        && r.expected_turns.is_none()
        && r.missing_partners.is_empty()
        && r.unvouched.is_empty()
        && r.guidance.is_empty()
        && r.not_measured.is_empty()
        && r.stale_calibration.is_none()
}

/// The files fp doesn't measure, named once on one line instead of failing or vanishing.
fn not_measured_text(r: &Review, hint: bool) -> String {
    if hint || r.not_measured.is_empty() {
        return String::new();
    }
    format!(
        "not measured  {}  (fp reads Python, TypeScript, Rust or Go code, not ignored)\n",
        r.not_measured.join(", ")
    )
}

/// The guidance section for this review: titles only in a hook hint (change-triggered blocks
/// only), otherwise every fired block in full.
fn guidance_text(r: &Review, how: Shown) -> String {
    if how.hint {
        crate::guidance::hint_text(&r.guidance, how.command)
    } else {
        crate::guidance::text(&r.guidance)
    }
}

/// The tier to act on: what the change added that decides the verdict, and what the research
/// is confident its findings cost.
fn act_text(r: &Review, command: &str) -> String {
    use std::fmt::Write;
    let mut act = String::new();
    let decided: Vec<&Added> = r.added.iter().filter(|a| a.decides).collect();
    for a in decided.iter().take(8) {
        let at = a.line.map(|l| format!(":{l}")).unwrap_or_default();
        let _ = writeln!(act, "  {}{at}  {}", a.file, a.text);
    }
    if decided.len() > 8 {
        let _ = writeln!(
            act,
            "  and {} more ({command} --json lists them)",
            decided.len() - 8,
        );
    }
    for purpose in crate::overview::PURPOSES {
        let these: Vec<String> = r
            .cost
            .iter()
            .filter(|c| c.purpose == *purpose)
            .map(|c| format!("{} {:+.2}", c.kind, c.mean))
            .collect();
        if let Some(what) = crate::plan::cost_text(*purpose)
            && !these.is_empty()
        {
            let _ = writeln!(act, "  cost     {what} ({}, research)", these.join(", "));
        }
    }
    act
}

/// The change-level expected-turns line, for reference.
fn turns_text(r: &Review, out: &mut String) {
    use std::fmt::Write;
    if let Some(t) = &r.expected_turns {
        let _ = writeln!(out, "  turns    {}", t.text());
    }
}

/// The reference tier in full: every note, the partners left out, the files spanned.
fn reference_all(r: &Review, wide: usize) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    turns_text(r, &mut out);
    for a in r.added.iter().filter(|a| !a.decides) {
        let at = a.line.map(|l| format!(":{l}")).unwrap_or_default();
        let _ = writeln!(out, "  note     {}{at}  {}", a.file, a.text);
    }
    for (p, of, share) in &r.missing_partners {
        let _ = writeln!(
            out,
            "  partner  {p} changed in {:.0}% of {of}'s changes, and isn't in this one",
            share * 100.0
        );
    }
    if r.code_files >= wide {
        let _ = writeln!(
            out,
            "  change   {}: agents fail and are fixed later more as a change spans more code files; check each is needed",
            count(r.code_files, "code file")
        );
    }
    out
}

/// The reference tier as counts: notes per file, by kind, then the change's partners left out
/// and the files it spans in one line.
fn reference_counts(r: &Review, wide: usize) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    turns_text(r, &mut out);
    let mut by_file: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for a in r.added.iter().filter(|a| !a.decides) {
        by_file.entry(a.file.as_str()).or_default().push(a.kind);
    }
    for (file, kinds) in by_file {
        let mut seen = BTreeSet::new();
        let unique: Vec<&str> = kinds.iter().copied().filter(|k| seen.insert(*k)).collect();
        let _ = writeln!(
            out,
            "  {file}  {}: {}",
            count(kinds.len(), "note"),
            unique.join(", ")
        );
    }
    let mut change = Vec::new();
    if r.code_files >= wide {
        change.push(count(r.code_files, "code file"));
    }
    match r.missing_partners.len() {
        0 => {}
        1 => change.push("1 usual partner isn't in it".into()),
        n => change.push(format!("{n} usual partners aren't in it")),
    }
    if !change.is_empty() {
        let _ = writeln!(out, "  change   {}", change.join("; "));
    }
    out
}

/// The files whose clean result fp can't vouch for: those it couldn't read all of, one line
/// each, then those in a language the research never measured, one line per language.
fn unvouched_text(unvouched: &[Unvouched], out: &mut String, too_few: Option<usize>) {
    use std::fmt::Write;
    if unvouched.is_empty() {
        return;
    }
    out.push_str("not vouched for\n");
    for u in unvouched {
        if u.unmeasured {
            let _ = writeln!(
                out,
                "  {}  fp couldn't measure it: nothing found there means nothing",
                u.file
            );
        } else if let Some(line) = u.parse_error {
            let _ = writeln!(
                out,
                "  {}  a syntax error at line {line}: fp's checks may miss what the change adds past it",
                u.file
            );
        }
    }
    let mut by: BTreeMap<(&str, &[&str]), Vec<&str>> = BTreeMap::new();
    for u in unvouched.iter().filter(|u| !u.unstudied.is_empty()) {
        by.entry((u.language, u.unstudied.as_slice()))
            .or_default()
            .push(u.file.as_str());
    }
    for ((language, kinds), files) in by {
        let shown: Vec<&str> = files.iter().take(3).copied().collect();
        let more = if files.len() > 3 { ", …" } else { "" };
        let _ = writeln!(
            out,
            "  {}{more}  {}",
            shown.join(", "),
            crate::plan::unstudied_text(language, kinds, too_few)
        );
    }
}

fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository of its own with `big` (3 MB), `small`, and `dir/` in its one commit.
    fn blob_repo(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("fp-blobs-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("dir")).unwrap();
        std::fs::write(root.join("big"), vec![b'x'; 3 << 20]).unwrap();
        std::fs::write(root.join("small"), "one\n").unwrap();
        std::fs::write(root.join("dir/f"), "two\n").unwrap();
        for args in [
            &["init", "-q"][..],
            &["add", "."],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "c",
            ],
        ] {
            git(&root, args).unwrap();
        }
        root
    }

    /// `repo` gets a submodule's commit among its objects, and the index a pointer to it at `name`.
    fn pointer_at(repo: &Path, name: &str) {
        let sub = repo.with_file_name(format!(
            "{}-sub",
            repo.file_name().unwrap().to_string_lossy()
        ));
        let _ = std::fs::remove_dir_all(&sub);
        std::fs::create_dir_all(&sub).unwrap();
        let run = |dir: &Path, args: &[&str]| {
            let o = Command::new("git")
                .current_dir(dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap();
            assert!(o.status.success(), "{args:?}");
            String::from_utf8(o.stdout).unwrap().trim().to_owned()
        };
        run(&sub, &["init", "-q"]);
        std::fs::write(sub.join("x"), "1\n").unwrap();
        run(&sub, &["add", "."]);
        run(&sub, &["commit", "-q", "-m", "s"]);
        let sha = run(&sub, &["rev-parse", "HEAD"]);
        run(repo, &["fetch", "-q", sub.to_str().unwrap()]);
        let info = format!("160000,{sha},{name}");
        run(repo, &["update-index", "--add", "--cacheinfo", &info]);
    }

    fn specs(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }

    #[test]
    fn a_big_object_is_read_whole_and_a_short_answer_is_a_failed_batch() {
        let repo = blob_repo("big");
        let s = specs(&["HEAD:big", "HEAD:small", "HEAD:nothing"]);
        let got = blobs(&repo, &s);
        assert_eq!(got[0].as_deref(), Some(&vec![b'x'; 3 << 20][..]));
        assert_eq!(got[1].as_deref(), Some(&b"one\n"[..]));
        assert_eq!(got[2], None, "git has no such blob");
        let one = |text: &[u8]| answers(&specs(&["a"]), &mut std::io::Cursor::new(text));
        assert_eq!(one(b"h blob 3\nabc\n"), Some(vec![Some(b"abc".to_vec())]));
        assert_eq!(one(b"a missing\n"), Some(vec![None]));
        // Fewer bytes than announced, no bytes, a missing newline, a head that isn't one.
        assert_eq!(one(b"h blob 10\nabc"), None);
        assert_eq!(one(b"h blob 3\nabc"), None);
        assert_eq!(one(b""), None);
        assert_eq!(one(b"junk\n"), None);
        // An announced size is only a claim: this one is far past what memory could hold, and
        // the answer is a failed batch, not an allocation.
        assert_eq!(one(b"h blob 1099511627776\nabc\n"), None);
        assert_eq!(
            one(format!("h blob {}\nabc", usize::MAX >> 1).as_bytes()),
            None
        );
    }

    #[test]
    fn a_failed_batch_is_answered_one_by_one_as_git_cat_file_blob_says() {
        let repo = blob_repo("failed");
        let s = specs(&["HEAD:small", "HEAD:nothing", "HEAD:dir/f"]);
        let shown: Vec<_> = s
            .iter()
            .map(|s| git(&repo, &["cat-file", "blob", s]).ok())
            .collect();
        assert_eq!(shown[0].as_deref(), Some(&b"one\n"[..]));
        let got = blobs_by(&repo, &s, |_, _| None);
        assert_eq!(got, shown);
        // And a name with a line break never goes to a batch at all.
        let broken = specs(&["HEAD:a\nb"]);
        let got = blobs_by(&repo, &broken, |_, _| panic!("asked the batch"));
        assert_eq!(got, vec![None]);
    }

    #[test]
    fn a_pointer_or_a_directory_that_became_a_file_has_no_version_before() {
        let repo = blob_repo("became");
        pointer_at(&repo, "lib.py");
        std::fs::create_dir_all(repo.join("bar.py")).unwrap();
        std::fs::write(repo.join("bar.py/in.py"), "x = 1\n").unwrap();
        let run = |args: &[&str]| {
            let o = Command::new("git")
                .current_dir(&repo)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap();
            assert!(o.status.success(), "{args:?}");
        };
        run(&["add", "bar.py"]);
        run(&["commit", "-q", "-m", "a pointer and a directory"]);
        // Each becomes a file, staged.
        run(&["rm", "-q", "--cached", "lib.py"]);
        run(&["rm", "-q", "-r", "--cached", "bar.py"]);
        std::fs::remove_dir_all(repo.join("bar.py")).unwrap();
        let _ = std::fs::remove_dir_all(repo.join("lib.py"));
        for name in ["lib.py", "bar.py"] {
            std::fs::write(repo.join(name), "y = 2\n").unwrap();
        }
        run(&["add", "lib.py", "bar.py"]);
        let mut got = changes(&repo, &Against::Staged).unwrap();
        got.retain(|c| c.0 == "lib.py" || c.0 == "bar.py");
        let new = Some(b"y = 2\n".to_vec());
        assert_eq!(
            got,
            vec![
                ("bar.py".to_owned(), None, new.clone()),
                ("lib.py".to_owned(), None, new),
            ]
        );
    }

    #[test]
    fn an_object_that_is_no_blob_is_no_file_by_the_batch_and_one_by_one_alike() {
        let repo = blob_repo("tree");
        // A directory (a tree), and a submodule's pointer whose commit is among the objects
        // (`git show` would print it).
        pointer_at(&repo, "ptr.py");
        let s = specs(&[
            "HEAD:dir",
            "HEAD:small",
            ":ptr.py",
            "HEAD:nothing",
            "HEAD:big",
        ]);
        let shown = git(&repo, &["show", ":ptr.py"]).unwrap();
        assert!(
            shown.starts_with(b"commit "),
            "git show prints it: {shown:?}"
        );
        let one_by_one = blobs_by(&repo, &s, |_, _| None);
        let got = blobs(&repo, &s);
        assert_eq!(got[1].as_deref(), Some(&b"one\n"[..]));
        assert_eq!(got[4].as_deref(), Some(&vec![b'x'; 3 << 20][..]));
        for i in [0, 2, 3] {
            assert_eq!(got[i], None, "{}", s[i]);
        }
        assert_eq!(got, one_by_one, "the batch and one by one agree");
    }

    fn rust(code: &str) -> FileMetrics {
        let path = Path::new("a.rs");
        let (language, grammar) = crate::lang::Language::of(path).unwrap();
        let tests = crate::testcode::TestRules::default();
        let inputs = tests.inputs(language, grammar, path, path, true);
        crate::measure::measure_file(path, path, code.as_bytes(), &inputs).unwrap()
    }

    /// A closure with `n` branches (plus one). Literals are blanked in the tokens, so closures of
    /// one shape are alike whatever `tag` is; a `tag` starting with `L` is the other shape.
    fn closure(tag: &str, n: usize) -> String {
        let one = |k: usize| {
            if tag.starts_with('L') {
                format!("for i in 0..{k} {{ t += i * x; }}\\n")
            } else {
                format!("if x == {k} {{ return {k}{tag}; }}\\n")
            }
        };
        let ifs: String = (0..n).map(one).collect();
        format!("let _{tag} = |x: u32| -> u32 {{ let mut t = 0; {ifs} t }};\\n")
    }

    fn findings(was: &[(&str, usize)], now: &[(&str, usize)]) -> Vec<String> {
        findings_within(was, now, super::MAX_CLOSURE_WORK)
    }

    fn findings_within(
        was: &[(&str, usize)],
        now: &[(&str, usize)],
        max_work: usize,
    ) -> Vec<String> {
        let host = |cs: &[(&str, usize)]| {
            let body: String = cs.iter().map(|(t, n)| closure(t, *n)).collect();
            format!("fn host() {{\n{body}}}\n")
        };
        let c = Changed {
            shown: "a.rs".into(),
            now: rust(&host(now)),
            was: Some(rust(&host(was))),
            spots_now: Vec::new(),
            spots_was: Vec::new(),
        };
        let mut out = Vec::new();
        grown_within(&c, 10, max_work, &mut out);
        out.into_iter().map(|a| a.text).collect()
    }

    #[test]
    fn a_closure_is_not_compared_with_another_closure_of_the_same_name() {
        // `a` is removed; `b` and `c` are not touched. Paired by name alone, `b` and `c` were
        // compared with whichever closure came last.
        let (a, b, c) = (("a", 1), ("b", 23), ("c", 24));
        assert_eq!(findings(&[a, b, c], &[b, c]), Vec::<String>::new());
        assert_eq!(findings(&[b, c], &[a, b, c]), Vec::<String>::new());
        assert_eq!(findings(&[c, b], &[b, c]), Vec::<String>::new());
        // The old last closure is small: by name alone every closure was compared with it.
        assert_eq!(findings(&[b, c, a], &[b, c]), Vec::<String>::new());
    }

    #[test]
    fn an_untouched_dense_short_closure_is_not_new() {
        // Eleven branches in under 50 tokens: no tokens to pair by, and past the line of 10.
        let dense = "let _d = |a: bool, b: bool| a && b && a && b && a && b && a && b && a && b && a && b;\n";
        let host = |cs: String| rust(&format!("fn host() {{\n{cs}}}\n"));
        let c = Changed {
            shown: "a.rs".into(),
            now: host(format!("{dense}{}", closure("b", 30))),
            was: Some(host(format!("{}{dense}", closure("a", 1)))),
            spots_now: Vec::new(),
            spots_was: Vec::new(),
        };
        assert!(
            c.now
                .functions
                .iter()
                .any(|g| g.cyclomatic >= 10 && g.sloc <= 2)
        );
        let mut out = Vec::new();
        grown_functions(&c, 10, &mut out);
        let t: Vec<_> = out.iter().map(|a| a.text.as_str()).collect();
        assert_eq!(t.len(), 1, "{t:?}");
        assert!(t[0].contains("has 31 branches"), "{t:?}");
    }

    /// `n` closures of one name, each of `branches` branches.
    fn many(n: usize, branches: usize) -> Vec<(String, usize)> {
        (0..n).map(|k| (format!("m{k}"), branches)).collect()
    }

    /// The findings with a small limit on the work: 100,000 word steps, which 10 x 10 closures of
    /// 12 branches use a third of, and 40 x 40 six times over.
    fn findings_of(was: &[(String, usize)], now: &[(String, usize)]) -> Vec<String> {
        let w: Vec<(&str, usize)> = was.iter().map(|(t, n)| (t.as_str(), *n)).collect();
        let c: Vec<(&str, usize)> = now.iter().map(|(t, n)| (t.as_str(), *n)).collect();
        findings_within(&w, &c, 100_000)
    }

    #[test]
    fn many_edited_closures_of_one_name_pair_within_the_limit_and_read_new_beyond_it() {
        // 10 x 10: paired, each grew by one branch, and nothing is said.
        let r = findings_of(&many(10, 12), &many(10, 13));
        assert!(
            r.is_empty(),
            "{} findings, the first {:?}",
            r.len(),
            r.first()
        );
        // 40 x 40 is past the limit: none is compared, each reads as new, never as grown.
        let r = findings_of(&many(40, 12), &many(40, 13));
        assert_eq!(r.len(), 40);
        assert!(
            r.iter().all(|t| t.starts_with("new function")),
            "{:?}",
            r.first()
        );
        // Past the limit the untouched ones still pair (they are identical): only the edited ones
        // read new. Five untouched closures of 30 branches stand among 40 edited ones.
        let (mut was, mut now) = (many(40, 12), many(40, 13));
        for k in 0..5 {
            was.push((format!("u{k}"), 30));
            now.push((format!("u{k}"), 30));
        }
        let r = findings_of(&was, &now);
        assert_eq!(
            r.len(),
            40,
            "{:?}",
            r.iter().find(|t| t.contains("31 branches"))
        );
        assert!(r.iter().all(|t| t.contains("has 14 branches")));
        // The same closures unedited pair by their tokens, however many.
        assert!(findings_of(&many(40, 12), &many(40, 12)).is_empty());
    }

    #[test]
    fn a_closure_of_another_shape_is_not_paired_below_the_bar() {
        // A rewritten closure shares under half of its tokens with the old one: new, not grown.
        // (With the bar at 0 it would pair and read "grew from 13 to 26".)
        let r = findings(&[("s", 30), ("a", 12)], &[("s", 30), ("La", 25)]);
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(r[0].starts_with("new function"), "{r:?}");
    }

    #[test]
    fn one_old_closure_is_paired_with_one_new_closure_only() {
        // Two new closures are alike to the one old one; only one is its new version, the other
        // is new. (Paired with both, the second would say nothing.)
        let r = findings(
            &[("p", 15), ("La", 30)],
            &[("q", 16), ("r", 17), ("La", 30)],
        );
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(r[0].starts_with("new function"), "{r:?}");
    }

    #[test]
    fn alike_new_closures_take_the_old_one_in_file_order() {
        // Two new closures with the same tokens, one old one close to both: the first is its
        // new version.
        let host = |cs: &[(&str, usize)]| {
            let body: String = cs.iter().map(|(t, n)| closure(t, *n)).collect();
            rust(&format!("fn host() {{\n{body}}}\n"))
        };
        let c = Changed {
            shown: "a.rs".into(),
            now: host(&[("b", 31), ("c", 31)]),
            was: Some(host(&[("a", 30), ("La", 15)])),
            spots_now: Vec::new(),
            spots_was: Vec::new(),
        };
        let before = branches_before(&c, 10, MAX_CLOSURE_WORK);
        let first = c
            .now
            .functions
            .iter()
            .position(|g| g.name == "host.<anonymous>")
            .unwrap();
        assert_eq!(before[first], Some(31), "{before:?}");
        assert_eq!(before[first + 1], None, "{before:?}");
    }

    #[test]
    fn alike_closures_pair_in_file_order() {
        // Literals are blanked in tokens and the sizes here are equal: the first old one goes
        // with the first new one, so removing one before two alike closures changes nothing.
        let (a, b, c) = (("a", 12), ("b", 12), ("c", 12));
        assert_eq!(findings(&[a, b, c], &[b, c]), Vec::<String>::new());
    }

    #[test]
    fn a_closure_without_an_old_version_is_new_not_grown() {
        let r = findings(&[("a", 12)], &[("a", 12), ("b", 30)]);
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(
            r[0].starts_with("new function host.<anonymous> has 31 branches"),
            "{r:?}"
        );
    }

    #[test]
    fn a_closure_left_over_is_new_not_grown_from_a_small_one() {
        // A small closure is removed and an unrelated big one added: the only two left are not
        // each other's old version.
        let r = findings(&[("s", 30), ("a", 1)], &[("s", 30), ("b", 23)]);
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(
            r[0].starts_with("new function host.<anonymous> has 24 branches"),
            "{r:?}"
        );
    }

    #[test]
    fn a_closure_that_grew_is_not_lost_to_a_removed_bigger_one() {
        // A (other shape, 26 branches) is removed and B grows from 20 to 28: B is not A's
        // successor, and its growth is said.
        let r = findings(&[("La", 26), ("b", 20)], &[("b", 28)]);
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(r[0].contains("grew from 21 to 29 branches"), "{r:?}");
    }

    #[test]
    fn a_closure_that_grew_is_reported_also_when_another_was_removed() {
        let r = findings(&[("a", 1), ("b", 3), ("c", 24)], &[("b", 3), ("c", 26)]);
        assert_eq!(r.len(), 0, "2 is not 5 more: {r:?}");
        let r = findings(&[("a", 1), ("b", 20), ("c", 30)], &[("b", 20), ("c", 40)]);
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(r[0].contains("grew from 31 to 41 branches"), "{r:?}");
    }

    #[test]
    fn exists_tells_a_lost_blob_from_a_missing_path() {
        let root = std::env::temp_dir().join(format!("review-exists-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let git = |args: &[&str]| {
            let o = Command::new("git")
                .current_dir(&root)
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(o.status.success(), "{args:?}");
            String::from_utf8(o.stdout).unwrap()
        };
        git(&["init", "-q"]);
        std::fs::write(root.join("a.py"), "x = 1\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "m"]);
        let sha = git(&["rev-parse", "HEAD:a.py"]);
        let sha = sha.trim();
        std::fs::remove_file(root.join(".git/objects").join(&sha[..2]).join(&sha[2..])).unwrap();
        assert!(exists(&root, "HEAD:a.py").unwrap());
        assert!(!exists(&root, "HEAD:b.py").unwrap());
        // A path with a glob character that isn't there is none, as a path without one.
        for spec in ["HEAD:b*.py", "HEAD:b?.py", "HEAD:b[1].py"] {
            assert!(!exists(&root, spec).unwrap(), "{spec}");
        }
        assert!(exists(&root.join("nowhere"), "HEAD:a.py").is_err());
    }

    #[test]
    fn a_path_at_the_base_is_its_bytes_or_not_there_or_an_error_when_git_cannot_read_it() {
        let root = std::env::temp_dir().join(format!("review-blob-at-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (sub, par) = (root.join("sub"), root.join("par"));
        let git = |dir: &Path, args: &[&str]| {
            let o = Command::new("git")
                .current_dir(dir)
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "protocol.file.allow=always",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(o.status.success(), "{args:?}");
            String::from_utf8(o.stdout).unwrap()
        };
        for d in [&sub, &par.join("dir")] {
            std::fs::create_dir_all(d).unwrap();
        }
        git(&sub, &["init", "-q"]);
        std::fs::write(sub.join("x"), "1\n").unwrap();
        git(&sub, &["add", "."]);
        git(&sub, &["commit", "-q", "-m", "s"]);
        git(&par, &["init", "-q"]);
        std::fs::write(par.join("a.py"), "x = 1\n").unwrap();
        std::fs::write(par.join("star*.py"), "y = 2\n").unwrap();
        std::fs::write(par.join("dir/in.py"), "z = 3\n").unwrap();
        git(&par, &["add", "."]);
        for pointer in ["sm", "lib*.py"] {
            git(&par, &["submodule", "add", "-q", "../sub", pointer]);
        }
        git(&par, &["commit", "-q", "-m", "m"]);
        let at = |name: &str| blob_at(&par, "HEAD", name);
        assert_eq!(at("a.py").unwrap(), Some(b"x = 1\n".to_vec()));
        assert_eq!(at("star*.py").unwrap(), Some(b"y = 2\n".to_vec()));
        for none in ["b.py", "b*.py", "b?.py", "b[1].py", "dir", "sm", "lib*.py"] {
            assert_eq!(at(none).unwrap(), None, "{none}");
        }
        // Answered one by one (a name with a line break goes to `git cat-file blob` so): a path
        // with a glob character that isn't there is none (`git show REV:no*` alone prints nothing
        // and succeeds), and one that is there is read.
        let one_by_one = blobs(&par, &["HEAD:no*\nx".to_owned(), "HEAD:a.py".to_owned()]);
        assert_eq!(one_by_one, vec![None, Some(b"x = 1\n".to_vec())]);
        // The pointer's commit is among the parent's objects too: `git show HEAD:sm` prints it.
        git(&par, &["fetch", "-q", "../sub"]);
        let shown = git(&par, &["show", "HEAD:sm"]);
        assert!(shown.starts_with("commit "), "{shown}");
        for none in ["sm", "lib*.py"] {
            assert_eq!(at(none).unwrap(), None, "{none}: its commit is no file");
        }
        // A blob git has lost is an error that names the path, not "not there".
        let sha = git(&par, &["rev-parse", "HEAD:a.py"]);
        let sha = sha.trim();
        std::fs::remove_file(par.join(".git/objects").join(&sha[..2]).join(&sha[2..])).unwrap();
        let lost = format!("{:#}", at("a.py").unwrap_err());
        assert!(lost.contains("a.py at HEAD"), "{lost}");
    }

    #[test]
    fn an_unmeasured_file_is_labelled_unless_it_is_a_test_and_still_counts_as_changed() {
        let tests = TestRules::default();
        let mut code_files = 0;
        let mut unvouched = Vec::new();
        // A test file fp couldn't measure is passed over, not labelled.
        unmeasured_code_file(
            "tests/test_a.py",
            "tests/test_a.py".into(),
            &tests,
            &mut code_files,
            &mut unvouched,
        );
        assert_eq!(code_files, 0);
        assert!(unvouched.is_empty());
        // A code file fp couldn't measure counts as changed and is labelled, so the header
        // doesn't read "0 code files changed".
        unmeasured_code_file(
            "src/a.py",
            "src/a.py".into(),
            &tests,
            &mut code_files,
            &mut unvouched,
        );
        assert_eq!(code_files, 1);
        assert_eq!(unvouched.len(), 1);
        assert!(unvouched[0].unmeasured);
        assert_eq!(unvouched[0].language, "python");
        let r = Review {
            files: vec!["src/a.py".into()],
            not_measured: Vec::new(),
            code_files,
            verdict: "commit_as_is",
            added: Vec::new(),
            cost: Vec::new(),
            expected_turns: None,
            missing_partners: Vec::new(),
            stale_calibration: None,
            guidance: Vec::new(),
            unvouched,
            change_measures: None,
            unreadable: Vec::new(),
        };
        let said = text(&r, Shown::default());
        assert!(
            said.contains("fp review: COMMIT AS IS  (1 code file changed)\n"),
            "{said}"
        );
        assert!(
            said.contains(
                "not vouched for\n  src/a.py  fp couldn't measure it: nothing found there means nothing\n"
            ),
            "{said}"
        );
        assert!(!said.contains("0 code files changed"), "{said}");
        assert!(
            !text(
                &r,
                Shown {
                    hint: true,
                    ..Shown::default()
                }
            )
            .is_empty()
        );
    }

    #[test]
    fn partners_left_out_are_named_only_with_all_and_never_spoil_a_clean_change() {
        let r = Review {
            files: vec!["src/a.py".into()],
            not_measured: Vec::new(),
            code_files: 1,
            verdict: "commit_as_is",
            added: Vec::new(),
            cost: Vec::new(),
            expected_turns: None,
            missing_partners: vec![("src/b.py".into(), "src/a.py".into(), 0.8)],
            stale_calibration: None,
            guidance: Vec::new(),
            unvouched: Vec::new(),
            change_measures: None,
            unreadable: Vec::new(),
        };
        let said = text(&r, Shown::default());
        assert_eq!(said, "fp review: COMMIT AS IS  (1 code file changed)\n");
        let hint = text(
            &r,
            Shown {
                hint: true,
                ..Shown::default()
            },
        );
        assert!(hint.is_empty(), "{hint}");
        let all = text(
            &r,
            Shown {
                all: true,
                ..Shown::default()
            },
        );
        assert!(
            all.contains("src/b.py changed in 80% of src/a.py's changes, and isn't in this one"),
            "{all}"
        );
    }

    #[test]
    fn diff_settings_do_not_hide_the_added_lines() {
        let repo = crate::diff_text::scratch::Repo::new("review");
        repo.unusual_settings();
        let against = Against::WorkingTree("HEAD~".into());
        let got = added_lines_for_guidance(repo.path(), &against, &BTreeSet::new()).unwrap();
        assert_eq!(got, ["++ new plus", "# note", "x8 = 80", "m = 3"]);
    }

    /// git takes a file in a directory that is shut for one that is gone: none of its lines count
    /// as removed, and its name stands for the directory.
    #[cfg(unix)]
    #[test]
    fn lines_of_a_file_that_cant_be_read_are_no_lines_removed() {
        use std::os::unix::fs::PermissionsExt;
        let repo = crate::diff_text::scratch::Repo::empty("unreadable");
        let locked = repo.path().join("locked");
        std::fs::create_dir(&locked).unwrap();
        let shut = |mode| {
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        std::fs::write(repo.path().join("a.py"), "x = 1\n").unwrap();
        std::fs::write(locked.join("b.py"), "y = 1\n".repeat(50)).unwrap();
        repo.git(&["add", "."]);
        repo.git(&["commit", "-q", "-m", "one"]);
        std::fs::write(repo.path().join("a.py"), "x = 2\n").unwrap();
        shut(0);
        let refused = std::fs::read_dir(&locked).is_err();
        let against = Against::WorkingTree("HEAD".into());
        let names = ["a.py".to_owned(), "locked/b.py".to_owned()];
        let unread = unreadable_in(repo.path(), &against, &names);
        let lines = changed_lines(repo.path(), &against, &unread);
        let staged = unreadable_in(repo.path(), &Against::Staged, &names);
        shut(0o755);
        assert!(
            refused,
            "these tests need a user that chmod shuts out (not root)"
        );
        assert_eq!(unread.into_iter().collect::<Vec<_>>(), ["locked"]);
        assert_eq!(lines, 2);
        assert!(staged.is_empty(), "the index is read from git's objects");
    }
}
