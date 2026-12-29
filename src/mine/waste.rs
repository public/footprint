//! Effort that didn't stick, and where it lands: `fp mine waste`.
//!
//! A forge keeps what happened to each change after an agent made it. microforge keeps CI
//! results as git notes on the commits (`refs/notes/ci`), reviews as refs of their own
//! (`refs/mf/reviews/<n>`: verdicts and threads on file lines; `refs/notes/review` on older forges)
//! and an audit log of merges (`refs/mf/audit`); the issue tracker says which issues are bugs.
//! From those, per change that reached main:
//!
//! - **CI failures**: runs of its branch that failed on the code (`fail`), with their minutes;
//!   runs that errored (the infrastructure, not the code) are counted apart and blamed on no file;
//! - **send-backs**: review verdicts asking for changes, and the files their comments cite
//!   (`path:line`, a file's name) or their threads point at (threads dismissed are counted apart);
//! - **later fixes**: lines it introduced that a bug fix later changed (SZZ, with fixes known from
//!   the tracker: a commit naming a bug issue), and reverts.
//!
//! Each is attributed to the code files the change touched; per file, the share of its changes
//! that went each way, against fp's metrics (beyond size). The refs and the bug list are inputs,
//! so any forge that keeps the same records works.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::Value;

use crate::diff_text::git_diff;
use crate::lang::Language;
use crate::project::Project;
use crate::stats::{partial_spearman, spearman};

/// Where the forge keeps its records (microforge's defaults).
#[derive(Clone, Debug)]
pub struct Refs {
    pub ci_notes: String,
    /// Each review as its own ref under this prefix (`<prefix>/<n>`: `review.json` and
    /// `threads/<id>.json`).
    pub reviews: String,
    /// Reviews as notes, read only when there are no review refs (older forges).
    pub review_notes: String,
    pub audit: String,
    pub audit_file: String,
}

impl Default for Refs {
    fn default() -> Self {
        Refs {
            ci_notes: "refs/notes/ci".into(),
            reviews: "refs/mf/reviews".into(),
            review_notes: "refs/notes/review".into(),
            audit: "refs/mf/audit".into(),
            audit_file: "audit.jsonl".into(),
        }
    }
}

fn git(repo: &Path, args: &[&str]) -> Result<String> {
    let out = crate::diff_text::command(repo).args(args).output()?;
    if !out.status.success() {
        anyhow::bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The contents of each object `specs` names (`<blob>`, `<rev>:<path>`), `None` for one that
/// is missing, through one `git cat-file --batch`.
fn cat_batch(repo: &Path, specs: &[String]) -> Result<Vec<Option<String>>> {
    if specs.is_empty() {
        return Ok(Vec::new());
    }
    let mut child = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("git cat-file")?;
    {
        let mut stdin = child.stdin.take().context("stdin")?;
        let input: String = specs.iter().map(|b| format!("{b}\n")).collect();
        std::thread::spawn(move || {
            let _ = stdin.write_all(input.as_bytes());
        });
    }
    let bytes = child.wait_with_output()?.stdout;
    let mut out = Vec::with_capacity(specs.len());
    let mut at = 0;
    for _ in specs {
        let Some(nl) = bytes[at..].iter().position(|&b| b == b'\n') else {
            break;
        };
        let header = String::from_utf8_lossy(&bytes[at..at + nl]).into_owned();
        at += nl + 1;
        if header.ends_with(" missing") || header.ends_with(" ambiguous") {
            out.push(None);
            continue;
        }
        let size: usize = header
            .split_whitespace()
            .nth(2)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let end = (at + size).min(bytes.len());
        out.push(Some(String::from_utf8_lossy(&bytes[at..end]).into_owned()));
        at = end + 1;
    }
    Ok(out)
}

/// Every note under `notes_ref`, as (annotated commit, the note's JSON values). A note may hold
/// one JSON value, a JSON array, or JSON lines.
fn notes(repo: &Path, notes_ref: &str) -> Result<Vec<(String, Vec<Value>)>> {
    let list = match git(repo, &["notes", &format!("--ref={notes_ref}"), "list"]) {
        Ok(l) => l,
        Err(_) => return Ok(Vec::new()),
    };
    let pairs: Vec<(String, String)> = list
        .lines()
        .filter_map(|l| {
            let (blob, commit) = l.split_once(' ')?;
            Some((blob.to_owned(), commit.to_owned()))
        })
        .collect();
    let blobs: Vec<String> = pairs.iter().map(|(b, _)| b.clone()).collect();
    let bodies = cat_batch(repo, &blobs)?;
    Ok(pairs
        .into_iter()
        .zip(bodies)
        .map(|((_, commit), body)| {
            let body = body.unwrap_or_default();
            let parsed: Vec<Value> = match serde_json::from_str::<Value>(body.trim()) {
                Ok(Value::Array(a)) => a,
                Ok(v) => vec![v],
                Err(_) => body
                    .lines()
                    .filter_map(|l| serde_json::from_str(l).ok())
                    .collect(),
            };
            (commit, parsed)
        })
        .collect())
}

/// One review as the forge keeps it: the branch it's on (or, for old ones, the commit), its
/// verdicts (the fields notes had: `verdict`, `actor`, `comments`...) and its threads (`state`,
/// `anchor {path, lines}`, `messages`).
#[derive(Clone, Debug, Default)]
pub struct Review {
    pub branch: Option<String>,
    pub commit: Option<String>,
    pub verdicts: Vec<Value>,
    pub threads: Vec<Value>,
}

/// Every review under `prefix` (microforge's `refs/mf/reviews`); none when the repository has no
/// such refs (fetch them: `git fetch origin 'refs/mf/reviews/*:refs/mf/reviews/*'`).
fn reviews(repo: &Path, prefix: &str) -> Result<Vec<Review>> {
    let refs: Vec<String> = git(repo, &["for-each-ref", "--format=%(refname)", prefix])
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();
    let docs = cat_batch(
        repo,
        &refs
            .iter()
            .map(|r| format!("{r}:review.json"))
            .collect::<Vec<_>>(),
    )?;
    let mut thread_specs: Vec<(usize, String)> = Vec::new();
    for (i, r) in refs.iter().enumerate() {
        let names = git(
            repo,
            &["ls-tree", "-z", "--name-only", &format!("{r}:threads")],
        )
        .unwrap_or_default();
        thread_specs.extend(
            crate::gitpath::nul_text(&names)
                .into_iter()
                .filter(|n| n.ends_with(".json"))
                .map(|n| (i, format!("{r}:threads/{n}"))),
        );
    }
    let bodies = cat_batch(
        repo,
        &thread_specs
            .iter()
            .map(|(_, s)| s.clone())
            .collect::<Vec<_>>(),
    )?;
    let mut out: Vec<Review> = docs
        .into_iter()
        .map(|d| {
            let v: Value = d
                .and_then(|d| serde_json::from_str(&d).ok())
                .unwrap_or(Value::Null);
            let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
            Review {
                branch: s("branch").map(|b| b.trim_start_matches("refs/heads/").to_owned()),
                commit: s("commit"),
                verdicts: v
                    .get("verdicts")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
                threads: Vec::new(),
            }
        })
        .collect();
    for ((i, _), body) in thread_specs.into_iter().zip(bodies) {
        if let Some(t) = body.and_then(|b| serde_json::from_str(&b).ok()) {
            out[i].threads.push(t);
        }
    }
    Ok(out)
}

/// Count one CI note against a change: a failed run is box-ended when all its failed jobs
/// ended that way, else failed on the code; an errored run is counted apart. Minutes come from
/// `ran_s` only, and a run without a usable `ran_s` is counted as untimed, never as 0 minutes.
fn record_ci_run(c: &mut Change, run: &Value) {
    let accumulate = |runs: &mut usize, minutes: &mut Option<f64>, untimed: &mut usize| {
        *runs += 1;
        match run.get("ran_s").and_then(Value::as_f64) {
            Some(s) if s.is_finite() && s >= 0.0 => {
                *minutes = Some(minutes.unwrap_or(0.0) + s / 60.0);
            }
            _ => *untimed += 1,
        }
    };
    match run.get("status").and_then(Value::as_str) {
        Some("fail") if fail_ended_with_box(run) => accumulate(
            &mut c.ci_box_ended_runs,
            &mut c.ci_box_ended_minutes,
            &mut c.ci_box_ended_untimed_runs,
        ),
        Some("fail") => accumulate(
            &mut c.ci_failed_runs,
            &mut c.ci_failed_minutes,
            &mut c.ci_failed_untimed_runs,
        ),
        Some("error") => accumulate(
            &mut c.ci_error_runs,
            &mut c.ci_error_minutes,
            &mut c.ci_error_untimed_runs,
        ),
        _ => {}
    }
}

/// A failed run whose jobs all failed because their box ended without a status (out of memory,
/// stopped, or its timeout), so no test or build reported on the code. Older notes have no
/// `cause` and say so at the start of the job's summary; the run's cause is used only when there
/// are no jobs.
fn fail_ended_with_box(run: &Value) -> bool {
    let jobs = run.get("jobs").and_then(Value::as_array);
    match jobs {
        Some(jobs) if !jobs.is_empty() => {
            let failed: Vec<&Value> = jobs
                .iter()
                .filter(|j| j.get("status").and_then(Value::as_str) == Some("fail"))
                .collect();
            !failed.is_empty() && failed.iter().all(|j| job_ended_with_box(j))
        }
        _ => run.pointer("/cause/kind").and_then(Value::as_str) == Some("box-ended"),
    }
}

fn job_ended_with_box(job: &Value) -> bool {
    match job.get("cause") {
        None | Some(Value::Null) => job
            .get("summary")
            .and_then(Value::as_str)
            .is_some_and(|s| s.starts_with("its box ended without a status")),
        Some(Value::String(s)) => s == "box-ended",
        Some(v) => {
            v.get("kind").and_then(Value::as_str) == Some("box-ended")
                || v.get("cause").and_then(Value::as_str) == Some("box-ended")
        }
    }
}

/// A change that reached main: its branch and the commits it brought.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Change {
    pub branch: String,
    /// When it merged, as the audit log says (RFC 3339).
    pub at: String,
    pub merged: String,
    pub previous_main: String,
    pub files: Vec<String>,
    /// Lines added and removed, all files.
    pub lines: usize,
    pub ci_failed_runs: usize,
    /// Minutes of its failed-on-code runs that have a `ran_s`; `None` when none has one. Runs
    /// without a run time are in `ci_failed_untimed_runs` and add no minutes.
    pub ci_failed_minutes: Option<f64>,
    pub ci_failed_untimed_runs: usize,
    pub ci_error_runs: usize,
    /// Minutes of its errored runs that have a `ran_s`; `None` when none has one. Runs without
    /// a run time are in `ci_error_untimed_runs` and add no minutes.
    pub ci_error_minutes: Option<f64>,
    pub ci_error_untimed_runs: usize,
    pub ci_box_ended_runs: usize,
    /// Minutes of its box-ended runs that have a `ran_s`; `None` when none has one. Runs
    /// without a run time are in `ci_box_ended_untimed_runs` and add no minutes.
    pub ci_box_ended_minutes: Option<f64>,
    pub ci_box_ended_untimed_runs: usize,
    pub sent_back: usize,
    /// Review threads opened on it and not dismissed (points a reviewer raised), and those
    /// dismissed.
    pub threads: usize,
    pub threads_dismissed: usize,
    /// Files the review comments asking for changes cite, and files its threads point at.
    pub cited: Vec<String>,
    /// Files where lines it introduced were later changed by a bug fix.
    pub fixed_later: Vec<String>,
    pub reverted: bool,
    /// When its branch was first seen: its first CI run's start (RFC 3339), if any.
    pub opened: Option<String>,
    /// Other changes whose branches were open at the same time (first CI run to merge) and
    /// changed a file it changed: work that collided, or could have.
    pub concurrent: usize,
    /// Times the merge queue dropped it before it merged, with why.
    pub queue_drops: Vec<QueueDrop>,
    /// Times the forge named it as breaking main (`main_broken_by`) within a week of merging.
    pub broke_main: usize,
    /// What the agent tasks that worked on its branch cost (from their `checkout` records and
    /// token records), when any is recorded: tokens (input, cache and output), model calls,
    /// tasks. A task that worked on several branches is split between them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<Cost>,
}

/// The merge queue dropping a branch's candidate.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct QueueDrop {
    pub at: String,
    /// `ci` (its candidate failed CI), `conflict` (with main or what was ahead), or `other`.
    pub kind: String,
}

/// How long after merging a `main_broken_by` still counts against the change.
const BROKE_MAIN_DAYS: i64 = 7;

/// Seconds since the epoch of an RFC 3339 UTC time (`2026-12-09T10:00:00Z`).
pub fn epoch_secs(t: &str) -> Option<i64> {
    let n = |r: std::ops::Range<usize>| t.get(r)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, s) = (
        n(0..4)?,
        n(5..7)?,
        n(8..10)?,
        n(11..13)?,
        n(14..16)?,
        n(17..19)?,
    );
    Some(crate::calibrate::days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s)
}

/// Tie the audit log's queue drops and `main_broken_by` events to the changes. A drop belongs to
/// the branch's next merge; a break to its last merge before it, when within a week.
fn attach_audit_events(changes: &mut [Change], audit: &[Value]) {
    let str_of = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    let branch_of = |r: &str| r.trim_start_matches("refs/heads/").to_owned();
    for v in audit {
        let Some(at) = str_of(v, "at") else { continue };
        match v.get("event").and_then(Value::as_str) {
            Some("merge_queue_drop") => {
                let Some(b) = str_of(v, "ref").map(|r| branch_of(&r)) else {
                    continue;
                };
                let why = str_of(v, "why").unwrap_or_default();
                let kind = if why.starts_with("CI didn't pass") {
                    "ci"
                } else if why.starts_with("conflicts") {
                    "conflict"
                } else {
                    "other"
                };
                if let Some(c) = changes
                    .iter_mut()
                    .filter(|c| c.branch == b && c.at >= at)
                    .min_by(|a, b| a.at.cmp(&b.at))
                {
                    c.queue_drops.push(QueueDrop {
                        at,
                        kind: kind.into(),
                    });
                }
            }
            Some("main_broken_by") => {
                let mut refs: Vec<String> = str_of(v, "ref").iter().map(|r| branch_of(r)).collect();
                for r in v
                    .get("range")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    refs.extend(str_of(r, "ref").map(|r| branch_of(&r)));
                }
                refs.sort();
                refs.dedup();
                let now = epoch_secs(&at);
                for b in refs {
                    if let Some(c) = changes
                        .iter_mut()
                        .filter(|c| c.branch == b && c.at <= at)
                        .max_by(|a, b| a.at.cmp(&b.at))
                        && let (Some(now), Some(then)) = (now, epoch_secs(&c.at))
                        && now - then <= BROKE_MAIN_DAYS * 86_400
                    {
                        c.broke_main += 1;
                    }
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Cost {
    pub tokens: f64,
    pub calls: f64,
    pub tasks: f64,
}

/// Each branch's agent cost, from a database of activity records (`crate::branches::branch_activity`:
/// each model call charged to the branch the task was editing then).
pub fn branch_costs(conn: &rusqlite::Connection) -> Result<HashMap<String, Cost>> {
    Ok(crate::branches::branch_activity(conn)?
        .into_iter()
        .filter(|a| a.calls > 0)
        .map(|a| {
            let cost = Cost {
                tokens: a.tokens as f64,
                calls: a.calls as f64,
                tasks: a.tasks as f64,
            };
            (a.branch, cost)
        })
        .collect())
}

/// Attach each change's agent cost.
pub fn attach_costs(changes: &mut [Change], costs: &HashMap<String, Cost>) {
    for c in changes {
        c.cost = costs.get(&c.branch).copied();
    }
}

/// The parts of a send-back's comments that ask for something: without sections headed as
/// already resolved or sound (`Fixed:`, `Sound:`, `Resolved:`, `Done:`).
fn open_parts(text: &str) -> String {
    const RESOLVED: &[&str] = &["fixed", "sound", "resolved", "done", "what's fine", "good"];
    let mut keep = true;
    let mut out = String::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(head) = t.strip_suffix(':')
            && !head.is_empty()
            && head.len() < 30
            && head.chars().next().is_some_and(char::is_uppercase)
        {
            keep = !RESOLVED.contains(&head.to_lowercase().as_str());
            continue;
        }
        if keep {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// The file paths `text` cites: `path:line` and bare paths with an extension, as written.
fn citations(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for token in
        text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '`' | ',' | '"' | '\''))
    {
        let token = token.trim_matches(|c: char| matches!(c, '.' | ';' | '[' | ']'));
        let path = token.split(':').next().unwrap_or("");
        if path.len() > 3
            && path.contains('.')
            && path
                .rsplit('.')
                .next()
                .is_some_and(|e| (1..=4).contains(&e.len()))
            && path
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.'))
            && !path.starts_with("http")
            && path.chars().next().is_some_and(char::is_alphabetic)
        {
            out.push(path.to_owned());
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Gather each merged change and what happened to it.
pub fn changes(repo: &Path, refs: &Refs, bugs: &BTreeSet<String>) -> Result<Vec<Change>> {
    // Merges from the audit log, in order.
    let audit = git(
        repo,
        &["show", &format!("{}:{}", refs.audit, refs.audit_file)],
    )
    .context("reading the forge's audit log")?;
    let mut merged: Vec<Change> = Vec::new();
    let mut events: Vec<Value> = Vec::new();
    for line in audit.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if matches!(
            v.get("event").and_then(Value::as_str),
            Some("merge_queue_drop" | "main_broken_by")
        ) {
            events.push(v.clone());
        }
        if v.get("event").and_then(Value::as_str) != Some("merge") {
            continue;
        }
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        let (sha, prev) = (s("sha"), s("previous_main"));
        if sha.is_empty() || prev.is_empty() {
            continue;
        }
        let mut args = vec!["diff"];
        args.extend(crate::diff_text::AS_GIT_MAKES_IT);
        args.extend(["--numstat", "-z", &prev, &sha]);
        let numstat = git(repo, &args).unwrap_or_default();
        let mut files = Vec::new();
        let mut lines = 0usize;
        for entry in crate::gitpath::numstat_z(&numstat) {
            lines += entry.added.unwrap_or(0) as usize + entry.deleted.unwrap_or(0) as usize;
            files.push(entry.path);
        }
        merged.push(Change {
            branch: s("ref").trim_start_matches("refs/heads/").to_owned(),
            at: s("at"),
            merged: sha,
            previous_main: prev,
            files,
            lines,
            ..Change::default()
        });
    }
    attach_audit_events(&mut merged, &events);
    // CI runs by branch; reviews by the commit they're on, which CI's notes tie to a branch.
    let mut ci_by_branch: HashMap<String, Vec<Value>> = HashMap::new();
    let mut branch_of: HashMap<String, String> = HashMap::new();
    for (commit, vs) in notes(repo, &refs.ci_notes)? {
        for v in vs {
            if let Some(r) = v.get("ref").and_then(Value::as_str) {
                let b = r.trim_start_matches("refs/heads/").to_owned();
                branch_of.insert(commit.clone(), b.clone());
                ci_by_branch.entry(b).or_default().push(v);
            }
        }
    }
    let mut reviews_by_branch: HashMap<String, Vec<Value>> = HashMap::new();
    let mut threads_by_branch: HashMap<String, Vec<Value>> = HashMap::new();
    let stored = reviews(repo, &refs.reviews)?;
    let review_notes = if stored.is_empty() {
        notes(repo, &refs.review_notes)?
    } else {
        Vec::new()
    };
    for r in stored {
        let branch = r
            .branch
            .or_else(|| r.commit.as_ref().and_then(|c| branch_of.get(c).cloned()));
        if let Some(b) = branch {
            reviews_by_branch
                .entry(b.clone())
                .or_default()
                .extend(r.verdicts);
            threads_by_branch.entry(b).or_default().extend(r.threads);
        }
    }
    for (commit, vs) in review_notes {
        for v in vs {
            let branch = branch_of.get(&commit).cloned().or_else(|| {
                // "Changes requested on agent/x at …"
                v.get("comments")
                    .and_then(Value::as_str)
                    .and_then(|c| c.split(" on ").nth(1))
                    .and_then(|r| r.split_whitespace().next())
                    .map(str::to_owned)
            });
            if let Some(b) = branch {
                reviews_by_branch.entry(b).or_default().push(v);
            }
        }
    }
    for c in &mut merged {
        c.opened = ci_by_branch
            .get(&c.branch)
            .into_iter()
            .flatten()
            .filter_map(|r| r.get("started").and_then(Value::as_str))
            .min()
            .map(str::to_owned);
        for run in ci_by_branch.get(&c.branch).into_iter().flatten() {
            record_ci_run(c, run);
        }
        let mut cited = BTreeSet::new();
        for r in reviews_by_branch.get(&c.branch).into_iter().flatten() {
            if r.get("verdict").and_then(Value::as_str) == Some("changes") {
                c.sent_back += 1;
                let text = r.get("comments").and_then(Value::as_str).unwrap_or("");
                for cite in citations(&open_parts(text)) {
                    // A cited name counts when exactly one of the change's files ends with it.
                    let matches: Vec<&String> = c
                        .files
                        .iter()
                        .filter(|f| *f == &cite || f.ends_with(&format!("/{cite}")))
                        .collect();
                    if let [only] = matches.as_slice() {
                        cited.insert((*only).clone());
                    }
                }
            }
        }
        for t in threads_by_branch.get(&c.branch).into_iter().flatten() {
            if t.get("state").and_then(Value::as_str) == Some("dismissed") {
                c.threads_dismissed += 1;
                continue;
            }
            c.threads += 1;
            if let Some(path) = t.pointer("/anchor/path").and_then(Value::as_str)
                && c.files.iter().any(|f| f == path)
            {
                cited.insert(path.to_owned());
            }
        }
        c.cited = cited.into_iter().collect();
    }
    // Later fixes: SZZ over main, fixes being commits that name a bug issue (and reverts).
    let mut commits = super::git::mine(
        repo,
        &super::git::Options {
            max_files: 50,
            exclude: Vec::new(),
            log_args: vec!["--first-parent".into(), "HEAD".into()],
        },
    )?;
    for c in &mut commits {
        c.message.fix = c
            .message
            .issues
            .iter()
            .any(|i| bugs.contains(i))
            .then_some("issue");
    }
    let found = super::szz::mine(repo, &commits, |_, _| {})?;
    if let Some(warning) = found.warning() {
        crate::sanitize::eprintln(format_args!("{warning}"));
    }
    // Which merged change each main commit belongs to: the commits in (previous_main, merged].
    let mut change_of: HashMap<String, usize> = HashMap::new();
    for (i, c) in merged.iter().enumerate() {
        let range = format!("{}..{}", c.previous_main, c.merged);
        if let Ok(out) = git(repo, &["rev-list", &range]) {
            for sha in out.lines() {
                change_of.entry(sha.to_owned()).or_insert(i);
            }
        }
    }
    for ind in found.inducing.iter().filter(|i| i.most_recent) {
        if let Some(&i) = change_of.get(&ind.inducing) {
            merged[i].fixed_later.push(ind.path.clone());
        }
    }
    let reverts: Vec<(String, String)> = git(
        repo,
        &[
            "log",
            "--first-parent",
            "--format=%H%x1f%s%x1f%b%x1e",
            "HEAD",
        ],
    )?
    .split('\x1e')
    .filter_map(|r| {
        let mut p = r.trim().split('\x1f');
        let (h, s, b) = (p.next()?, p.next()?, p.next().unwrap_or(""));
        s.to_lowercase()
            .starts_with("revert")
            .then(|| (h.to_owned(), format!("{s}\n{b}")))
    })
    .collect();
    concurrency(&mut merged);
    for c in &mut merged {
        c.fixed_later.sort();
        c.fixed_later.dedup();
        let short = &c.merged[..c.merged.len().min(10)];
        c.reverted = reverts
            .iter()
            .any(|(h, text)| *h != c.merged && (text.contains(short) || text.contains(&c.branch)));
    }
    Ok(merged)
}

/// For each change, how many others were open at the same time (their spans, first CI run
/// to merge, overlap; RFC 3339 times compare as text) and changed a file it changed.
fn concurrency(changes: &mut [Change]) {
    let spans: Vec<Option<(String, String)>> = changes
        .iter()
        .map(|c| c.opened.clone().map(|o| (o, c.at.clone())))
        .collect();
    let files: Vec<BTreeSet<&str>> = changes
        .iter()
        .map(|c| c.files.iter().map(String::as_str).collect())
        .collect();
    let counts: Vec<usize> = (0..changes.len())
        .map(|i| {
            let Some((o, m)) = &spans[i] else { return 0 };
            (0..changes.len())
                .filter(|&j| j != i)
                .filter(|&j| spans[j].as_ref().is_some_and(|(oj, mj)| oj <= m && o <= mj))
                .filter(|&j| !files[i].is_disjoint(&files[j]))
                .count()
        })
        .collect();
    for (c, n) in changes.iter_mut().zip(counts) {
        c.concurrent = n;
    }
}

/// Per code file, its changes and how they went.
#[derive(Clone, Debug, Default, Serialize)]
pub struct FileWaste {
    pub path: String,
    pub changes: usize,
    pub ci_failed: usize,
    /// Minutes of its failed-on-code runs that have a run time, split over the change's files;
    /// `None` when none has one. Runs without a run time add no minutes and are counted in
    /// `ci_failed_untimed`.
    pub ci_failed_minutes: Option<f64>,
    /// Its failed changes with at least one failed run whose run time is missing.
    pub ci_failed_untimed: usize,
    pub sent_back: usize,
    pub cited: usize,
    pub fixed_later: usize,
    pub reverted: usize,
}

pub const OUTCOMES: &[&str] = &["ci_failed", "sent_back", "cited", "fixed_later"];

impl FileWaste {
    fn rate(&self, name: &str) -> f64 {
        let n = match name {
            "ci_failed" => self.ci_failed,
            "sent_back" => self.sent_back,
            "cited" => self.cited,
            "fixed_later" => self.fixed_later,
            _ => 0,
        };
        n as f64 / self.changes.max(1) as f64
    }
}

type Metric = fn(&Project, usize) -> f64;

const METRICS: &[(&str, Metric)] = &[
    ("code_tokens", |p, i| p.files[i].code_tokens as f64),
    ("branches_max", |p, i| {
        let f = &p.files[i].functions;
        f.iter()
            .filter(|f| !f.is_test)
            .map(|f| f.cyclomatic)
            .max()
            .unwrap_or(0) as f64
    }),
    ("reach_code_tokens", |p, i| {
        p.graph.files[i].reach_code_tokens as f64
    }),
    ("dependents", |p, i| p.graph.files[i].afferent as f64),
    ("dependencies", |p, i| p.graph.files[i].efferent as f64),
    ("two_way", |p, i| {
        let g = &p.graph.files;
        g[i].dependencies
            .iter()
            .filter(|&&d| g[d].dependencies.contains(&i))
            .count() as f64
    }),
    ("cycle_size", |p, i| p.graph.files[i].cycle_size as f64),
    ("affected_tests", |p, i| {
        p.graph.files[i].affected_tests as f64
    }),
    ("inline_test_tokens", |p, i| p.files[i].test_tokens as f64),
    ("interface_dof_sum", |p, i| {
        f64::from(p.files[i].hazards.interface_dof_sum)
    }),
    ("interface_dof_max", |p, i| {
        f64::from(p.files[i].hazards.interface_dof_max)
    }),
    ("bool_params", |p, i| {
        f64::from(p.files[i].hazards.bool_params)
    }),
    ("dof_per_export", |p, i| {
        p.files[i].hazards.dof_per_export.unwrap_or(0.0)
    }),
    ("comment_density", |p, i| {
        p.files[i].hazards.comment_density.unwrap_or(0.0)
    }),
    ("doc_comment_lines", |p, i| {
        f64::from(p.files[i].hazards.doc_comment_lines)
    }),
    ("doc_comment_density", |p, i| {
        p.files[i].hazards.doc_comment_density.unwrap_or(0.0)
    }),
    ("restating_comments", |p, i| {
        f64::from(p.files[i].hazards.restating_comments)
    }),
    ("stale_comments", |p, i| {
        f64::from(p.files[i].hazards.stale_comments)
    }),
    ("type_escapes", |p, i| {
        f64::from(p.files[i].hazards.typing.type_escapes)
    }),
    ("type_escapes_density", |p, i| {
        p.files[i]
            .hazards
            .typing
            .type_escapes_density
            .unwrap_or(0.0)
    }),
    ("type_assertions", |p, i| {
        f64::from(p.files[i].hazards.typing.type_assertions)
    }),
    ("type_assertions_density", |p, i| {
        p.files[i]
            .hazards
            .typing
            .type_assertions_density
            .unwrap_or(0.0)
    }),
    ("type_suppressions", |p, i| {
        f64::from(p.files[i].hazards.typing.type_suppressions)
    }),
    ("type_suppressions_density", |p, i| {
        p.files[i]
            .hazards
            .typing
            .type_suppressions_density
            .unwrap_or(0.0)
    }),
];

#[derive(Clone, Debug, Serialize)]
pub struct Correlation {
    pub outcome: &'static str,
    pub metric: &'static str,
    pub n: usize,
    pub raw: Option<f64>,
    pub beyond_size: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct WasteReport {
    pub repo: String,
    pub changes: usize,
    pub ci_failed_changes: usize,
    pub ci_failed_runs: usize,
    /// Minutes of the changes' failed-on-code runs that have a `ran_s`; `None` when none has
    /// one. Runs without a run time are in `ci_failed_untimed_runs` and add no minutes.
    pub ci_failed_minutes: Option<f64>,
    pub ci_failed_untimed_runs: usize,
    pub ci_error_runs: usize,
    /// Minutes of the changes' errored runs that have a `ran_s`; `None` when none has one.
    /// Runs without a run time are in `ci_error_untimed_runs` and add no minutes.
    pub ci_error_minutes: Option<f64>,
    pub ci_error_untimed_runs: usize,
    pub ci_box_ended_runs: usize,
    /// Minutes of the changes' box-ended runs that have a `ran_s`; `None` when none has one.
    /// Runs without a run time are in `ci_box_ended_untimed_runs` and add no minutes.
    pub ci_box_ended_minutes: Option<f64>,
    pub ci_box_ended_untimed_runs: usize,
    pub sent_back: usize,
    /// Review threads on the changes, not dismissed and dismissed.
    pub threads: usize,
    pub threads_dismissed: usize,
    pub fixed_later: usize,
    pub reverted: usize,
    pub files: Vec<FileWaste>,
    pub correlations: Vec<Correlation>,
    /// Per change (the sound unit: a change is one decision), each outcome against the
    /// structure of the code files it touched (and the comments it adds, `comments_added`
    /// and `comment_share_added`), beyond the change's size (its code files and lines).
    pub change_correlations: Vec<Correlation>,
    pub changes_measured: usize,
    /// Changes with an agent cost recorded, and the median tokens and model calls of those that
    /// went each way against the rest.
    pub with_cost: usize,
    pub cost_by_outcome: Vec<CostByOutcome>,
    /// Per change with a cost, tokens and calls against the code it touched, beyond its size.
    pub cost_correlations: Vec<Correlation>,
    /// Every file metric fp measures (`mine::agents`' list), each change taking its largest
    /// value over the code files it touched, against each outcome and, for changes with a
    /// cost, tokens and calls; beyond the change's code files and lines. Changes where a metric
    /// has no value are left out of that metric's row.
    pub file_metric_correlations: Vec<Correlation>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CostByOutcome {
    pub outcome: &'static str,
    pub changes: usize,
    pub median_tokens: f64,
    pub median_calls: f64,
    pub others_median_tokens: f64,
    pub others_median_calls: f64,
    pub tokens: f64,
}

/// Per change: the comment lines it adds in its code files and their share of the lines it
/// adds there (`comment_share_added` only for a change adding some).
const CHANGE_COMMENT_METRICS: &[&str] = &[
    "comments_added",
    "comment_share_added",
    "type_escapes_added",
    "type_assertions_added",
    "type_suppressions_added",
];

/// The per-change measures of what a change adds, and whether each is a share (defined only
/// for a change adding code lines).
const ADDED_METRICS: [(&str, bool); 5] = [
    ("comments_added", false),
    ("comment_share_added", true),
    ("type_escapes_added", false),
    ("type_assertions_added", false),
    ("type_suppressions_added", false),
];

/// One of `ADDED_METRICS` for a change: (comment lines, their share, [escapes, assertions,
/// suppressions] added).
fn added_value(v: &(usize, Option<f64>, [u32; 3]), metric: &str) -> f64 {
    match metric {
        "comments_added" => v.0 as f64,
        "comment_share_added" => v.1.unwrap_or(0.0),
        "type_escapes_added" => f64::from(v.2[0]),
        "type_assertions_added" => f64::from(v.2[1]),
        _ => f64::from(v.2[2]),
    }
}

/// Per change: the structure of the code files it touched.
const CHANGE_METRICS: &[&str] = &[
    "size_sum",
    "branches_max",
    "reach_max",
    "dependents_max",
    "dependencies_max",
    "two_way_partners",
    "cycle_max",
    "affected_tests_max",
    // Not the code's: other branches open at the same time on its files.
    "concurrent",
];

fn change_metrics(project: &Project, files: &[usize]) -> Vec<f64> {
    let g = &project.graph.files;
    let max = |f: &dyn Fn(usize) -> f64| files.iter().map(|&i| f(i)).fold(0.0, f64::max);
    let mut partners: BTreeSet<usize> = BTreeSet::new();
    for &i in files {
        for &d in &g[i].dependencies {
            if g[d].dependencies.contains(&i) {
                partners.insert(d);
            }
        }
    }
    vec![
        files
            .iter()
            .map(|&i| project.files[i].code_tokens as f64)
            .sum(),
        max(&|i| {
            let f = &project.files[i].functions;
            f.iter()
                .filter(|f| !f.is_test)
                .map(|f| f.cyclomatic)
                .max()
                .unwrap_or(0) as f64
        }),
        max(&|i| g[i].reach_code_tokens as f64),
        max(&|i| g[i].afferent as f64),
        max(&|i| g[i].efferent as f64),
        partners.len() as f64,
        max(&|i| g[i].cycle_size as f64),
        max(&|i| g[i].affected_tests as f64),
    ]
}

pub fn analyse(project: &Project, changes: &[Change], min_changes: usize) -> WasteReport {
    let relative = crate::overview::relative_to(&project.base);
    let index: HashMap<String, usize> = project
        .files
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.is_test)
        .filter_map(|(i, f)| Some((relative(&f.path)?, i)))
        .collect();
    let mut per: BTreeMap<String, FileWaste> = BTreeMap::new();
    for c in changes {
        for f in c.files.iter().filter(|f| index.contains_key(*f)) {
            let w = per.entry(f.clone()).or_insert_with(|| FileWaste {
                path: f.clone(),
                ..FileWaste::default()
            });
            w.changes += 1;
            if c.ci_failed_runs > 0 {
                w.ci_failed += 1;
                if let Some(m) = c.ci_failed_minutes {
                    *w.ci_failed_minutes.get_or_insert(0.0) += m / c.files.len().max(1) as f64;
                }
                if c.ci_failed_untimed_runs > 0 {
                    w.ci_failed_untimed += 1;
                }
            }
            if c.sent_back > 0 {
                w.sent_back += 1;
            }
            if c.cited.contains(f) {
                w.cited += 1;
            }
            if c.fixed_later.contains(f) {
                w.fixed_later += 1;
            }
            if c.reverted {
                w.reverted += 1;
            }
        }
    }
    let rows: Vec<&FileWaste> = per.values().filter(|w| w.changes >= min_changes).collect();
    let mut correlations = Vec::new();
    let size: Vec<f64> = rows
        .iter()
        .map(|w| project.files[index[&w.path]].code_tokens as f64)
        .collect();
    for &outcome in OUTCOMES {
        let y: Vec<f64> = rows.iter().map(|w| w.rate(outcome)).collect();
        for &(metric, get) in METRICS {
            let x: Vec<f64> = rows.iter().map(|w| get(project, index[&w.path])).collect();
            correlations.push(Correlation {
                outcome,
                metric,
                n: rows.len(),
                raw: spearman(&x, &y),
                beyond_size: (metric != "code_tokens")
                    .then(|| partial_spearman(&x, &y, &[&size]))
                    .flatten(),
            });
        }
    }
    // Per change.
    let measured: Vec<(&Change, Vec<usize>)> = changes
        .iter()
        .map(|c| {
            (
                c,
                c.files
                    .iter()
                    .filter_map(|f| index.get(f).copied())
                    .collect::<Vec<_>>(),
            )
        })
        .filter(|(_, fs)| !fs.is_empty())
        .collect();
    let controls: Vec<Vec<f64>> = vec![
        measured.iter().map(|(_, fs)| fs.len() as f64).collect(),
        measured.iter().map(|(c, _)| c.lines as f64).collect(),
    ];
    let control_refs: Vec<&[f64]> = controls.iter().map(Vec::as_slice).collect();
    let values: Vec<Vec<f64>> = measured
        .iter()
        .map(|(c, fs)| {
            let mut v = change_metrics(project, fs);
            v.push(c.concurrent as f64);
            v
        })
        .collect();
    // Comment lines the change adds in its code files, and their share of the lines it adds
    // there (`None` when it adds no code lines), and the type escapes, assertions and
    // suppressions it adds, from its diff against the previous main.
    let typing_rules = crate::typing::Rules::new(&project.config.typing).unwrap_or_default();
    let comment_values: Vec<(usize, Option<f64>, [u32; 3])> = measured
        .iter()
        .map(|(c, fs)| {
            let Some(repo) = project.repo.as_deref() else {
                return (0, None, [0; 3]);
            };
            let paths: BTreeSet<String> = fs
                .iter()
                .filter_map(|&i| relative(&project.files[i].path))
                .collect();
            let diff = git_diff(repo, &["--unified=3", "-M", &c.previous_main, &c.merged])
                .unwrap_or_default();
            let (mut added, mut comments) = (0usize, 0usize);
            let mut typed = [0u32; 3];
            for (path, (_, plus)) in super::tokens::patch_lines_by_file(&diff) {
                if !paths.contains(&path) {
                    continue;
                }
                let Some((language, _)) = Language::of(Path::new(&path)) else {
                    continue;
                };
                added += plus.lines().count();
                comments += super::tokens::comments_added(language, &plus);
                let (e, a, s) =
                    crate::typing::added(&typing_rules, language, Path::new(&path), &plus);
                typed = [typed[0] + e, typed[1] + a, typed[2] + s];
            }
            (
                comments,
                super::tokens::comment_share(comments, added),
                typed,
            )
        })
        .collect();
    let mut change_correlations = Vec::new();
    for &outcome in OUTCOMES {
        let y: Vec<f64> = measured
            .iter()
            .map(|(c, _)| {
                f64::from(match outcome {
                    "ci_failed" => c.ci_failed_runs > 0,
                    "sent_back" => c.sent_back > 0,
                    "cited" => !c.cited.is_empty(),
                    _ => !c.fixed_later.is_empty(),
                })
            })
            .collect();
        for (k, &metric) in CHANGE_METRICS.iter().enumerate() {
            let x: Vec<f64> = values.iter().map(|v| v[k]).collect();
            change_correlations.push(Correlation {
                outcome,
                metric,
                n: measured.len(),
                raw: spearman(&x, &y),
                beyond_size: partial_spearman(&x, &y, &control_refs),
            });
        }
        // The comment metrics on their own rows: `comment_share_added` only where it has a
        // value (the change added code lines), its controls restricted to those changes.
        for (metric, share) in ADDED_METRICS {
            let rows: Vec<usize> = (0..measured.len())
                .filter(|&i| !share || comment_values[i].1.is_some())
                .collect();
            let x: Vec<f64> = rows
                .iter()
                .map(|&i| added_value(&comment_values[i], metric))
                .collect();
            let yy: Vec<f64> = rows.iter().map(|&i| y[i]).collect();
            let nf: Vec<f64> = rows.iter().map(|&i| measured[i].1.len() as f64).collect();
            let nl: Vec<f64> = rows.iter().map(|&i| measured[i].0.lines as f64).collect();
            change_correlations.push(Correlation {
                outcome,
                metric,
                n: rows.len(),
                raw: spearman(&x, &yy),
                beyond_size: partial_spearman(&x, &yy, &[&nf, &nl]),
            });
        }
    }
    // Every file metric, at its worst over each change's files.
    let names = super::agents::metric_names();
    let maxima: Vec<Vec<Option<f64>>> = measured
        .iter()
        .map(|(_, fs)| super::agents::max_over(project, fs))
        .collect();
    let mut file_metric_correlations = Vec::new();
    let outcome_of = |c: &Change, o: &str| -> Option<f64> {
        match o {
            "ci_failed" => Some(f64::from(c.ci_failed_runs > 0)),
            "sent_back" => Some(f64::from(c.sent_back > 0)),
            "cited" => Some(f64::from(!c.cited.is_empty())),
            "fixed_later" => Some(f64::from(!c.fixed_later.is_empty())),
            "tokens" => c.cost.map(|k| k.tokens),
            _ => c.cost.map(|k| k.calls),
        }
    };
    for &outcome in OUTCOMES.iter().chain(&["tokens", "calls"]) {
        for (k, &metric) in names.iter().enumerate() {
            let rows: Vec<(f64, f64, f64, f64)> = measured
                .iter()
                .zip(&maxima)
                .filter_map(|((c, fs), m)| {
                    Some((
                        m[k]?,
                        outcome_of(c, outcome)?,
                        fs.len() as f64,
                        c.lines as f64,
                    ))
                })
                .collect();
            let col = |f: fn(&(f64, f64, f64, f64)) -> f64| rows.iter().map(f).collect::<Vec<_>>();
            let (x, y, nf, nl) = (col(|r| r.0), col(|r| r.1), col(|r| r.2), col(|r| r.3));
            file_metric_correlations.push(Correlation {
                outcome,
                metric,
                n: rows.len(),
                raw: spearman(&x, &y),
                beyond_size: partial_spearman(&x, &y, &[&nf, &nl]),
            });
        }
    }
    // Agent cost.
    let costed: Vec<&Change> = changes.iter().filter(|c| c.cost.is_some()).collect();
    let median = |mut v: Vec<f64>| -> f64 {
        v.sort_by(f64::total_cmp);
        if v.is_empty() { 0.0 } else { v[v.len() / 2] }
    };
    let went = |c: &Change, o: &str| match o {
        "ci_failed" => c.ci_failed_runs > 0,
        "sent_back" => c.sent_back > 0,
        "cited" => !c.cited.is_empty(),
        _ => !c.fixed_later.is_empty(),
    };
    let cost_by_outcome = OUTCOMES
        .iter()
        .map(|&o| {
            let (yes, no): (Vec<&&Change>, Vec<&&Change>) = costed.iter().partition(|c| went(c, o));
            let tok = |v: &[&&Change]| median(v.iter().map(|c| c.cost.unwrap().tokens).collect());
            let calls = |v: &[&&Change]| median(v.iter().map(|c| c.cost.unwrap().calls).collect());
            CostByOutcome {
                outcome: o,
                changes: yes.len(),
                median_tokens: tok(&yes),
                median_calls: calls(&yes),
                others_median_tokens: tok(&no),
                others_median_calls: calls(&no),
                tokens: yes.iter().map(|c| c.cost.unwrap().tokens).sum(),
            }
        })
        .collect();
    let mut cost_correlations = Vec::new();
    {
        let rows: Vec<(usize, &Change, Vec<f64>, f64)> = measured
            .iter()
            .enumerate()
            .zip(&values)
            .filter(|((_, (c, _)), _)| c.cost.is_some())
            .map(|((i, (c, fs)), v)| (i, *c, v.clone(), fs.len() as f64))
            .collect();
        let files_n: Vec<f64> = rows.iter().map(|r| r.3).collect();
        let lines_n: Vec<f64> = rows.iter().map(|r| r.1.lines as f64).collect();
        for (outcome, get) in [
            (
                "tokens",
                (|c: &Change| c.cost.unwrap().tokens) as fn(&Change) -> f64,
            ),
            ("calls", |c: &Change| c.cost.unwrap().calls),
        ] {
            let y: Vec<f64> = rows.iter().map(|r| get(r.1)).collect();
            for (k, &metric) in CHANGE_METRICS.iter().enumerate() {
                let x: Vec<f64> = rows.iter().map(|r| r.2[k]).collect();
                cost_correlations.push(Correlation {
                    outcome,
                    metric,
                    n: rows.len(),
                    raw: spearman(&x, &y),
                    beyond_size: partial_spearman(&x, &y, &[&files_n, &lines_n]),
                });
            }
            // The comment metrics too, `comment_share_added` only where it has a value.
            for (metric, share) in ADDED_METRICS {
                let picked: Vec<usize> = (0..rows.len())
                    .filter(|&j| !share || comment_values[rows[j].0].1.is_some())
                    .collect();
                let x: Vec<f64> = picked
                    .iter()
                    .map(|&j| added_value(&comment_values[rows[j].0], metric))
                    .collect();
                let yy: Vec<f64> = picked.iter().map(|&j| y[j]).collect();
                let nf: Vec<f64> = picked.iter().map(|&j| files_n[j]).collect();
                let nl: Vec<f64> = picked.iter().map(|&j| lines_n[j]).collect();
                cost_correlations.push(Correlation {
                    outcome,
                    metric,
                    n: picked.len(),
                    raw: spearman(&x, &yy),
                    beyond_size: partial_spearman(&x, &yy, &[&nf, &nl]),
                });
            }
        }
    }
    let sum = |f: &dyn Fn(&Change) -> usize| changes.iter().map(f).sum::<usize>();
    let minutes = |f: &dyn Fn(&Change) -> Option<f64>| {
        let xs: Vec<f64> = changes.iter().filter_map(f).collect();
        (!xs.is_empty()).then(|| xs.into_iter().sum())
    };
    WasteReport {
        repo: project.name.clone(),
        changes: changes.len(),
        ci_failed_changes: changes.iter().filter(|c| c.ci_failed_runs > 0).count(),
        ci_failed_runs: sum(&|c| c.ci_failed_runs),
        ci_failed_minutes: minutes(&|c| c.ci_failed_minutes),
        ci_failed_untimed_runs: sum(&|c| c.ci_failed_untimed_runs),
        ci_error_runs: sum(&|c| c.ci_error_runs),
        ci_error_minutes: minutes(&|c| c.ci_error_minutes),
        ci_error_untimed_runs: sum(&|c| c.ci_error_untimed_runs),
        ci_box_ended_runs: sum(&|c| c.ci_box_ended_runs),
        ci_box_ended_minutes: minutes(&|c| c.ci_box_ended_minutes),
        ci_box_ended_untimed_runs: sum(&|c| c.ci_box_ended_untimed_runs),
        sent_back: changes.iter().filter(|c| c.sent_back > 0).count(),
        threads: changes.iter().map(|c| c.threads).sum(),
        threads_dismissed: changes.iter().map(|c| c.threads_dismissed).sum(),
        fixed_later: changes.iter().filter(|c| !c.fixed_later.is_empty()).count(),
        reverted: changes.iter().filter(|c| c.reverted).count(),
        files: per.into_values().collect(),
        correlations,
        change_correlations,
        changes_measured: measured.len(),
        with_cost: costed.len(),
        cost_by_outcome,
        cost_correlations,
        file_metric_correlations,
    }
}

pub fn text(r: &WasteReport, min_changes: usize) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let pct = |a: usize| 100.0 * a as f64 / r.changes.max(1) as f64;
    let time = |runs: usize, minutes: Option<f64>, untimed: usize| -> String {
        match minutes {
            Some(m) if untimed == 0 => format!("{m:.0} minutes"),
            Some(m) => format!(
                "{m:.0} minutes in the {} with a run time; {untimed} without one",
                runs - untimed
            ),
            None => "run time unknown".to_owned(),
        }
    };
    let ci = |runs: usize, minutes: Option<f64>, untimed: usize| -> String {
        let word = if runs == 1 { "run" } else { "runs" };
        if runs == 0 {
            return "0 runs".to_owned();
        }
        format!("{runs} {word}, {}", time(runs, minutes, untimed))
    };
    let mut line = format!(
        "{}: {} changes reached main; {:.0}% had a CI run fail on the code ({}), {:.0}% were sent back in review, {:.0}% had lines a bug fix later changed, {} were reverted",
        r.repo,
        r.changes,
        pct(r.ci_failed_changes),
        ci(
            r.ci_failed_runs,
            r.ci_failed_minutes,
            r.ci_failed_untimed_runs
        ),
        pct(r.sent_back),
        pct(r.fixed_later),
        r.reverted,
    );
    if r.ci_error_runs > 0 {
        let word = if r.ci_error_runs == 1 { "run" } else { "runs" };
        line.push_str(&format!(
            "; {} CI {word} errored on the infrastructure ({}, blamed on no file)",
            r.ci_error_runs,
            time(r.ci_error_runs, r.ci_error_minutes, r.ci_error_untimed_runs)
        ));
    }
    if r.ci_box_ended_runs > 0 {
        let word = if r.ci_box_ended_runs == 1 {
            "run"
        } else {
            "runs"
        };
        line.push_str(&format!(
            "; in {} {word} the box ended without a status ({}; blamed on no file; it may still have been the code's fault: a hang, or too much memory)",
            r.ci_box_ended_runs,
            time(
                r.ci_box_ended_runs,
                r.ci_box_ended_minutes,
                r.ci_box_ended_untimed_runs
            )
        ));
    }
    let _ = writeln!(out, "{line}");
    if r.threads + r.threads_dismissed > 0 {
        let _ = writeln!(
            out,
            "  review threads: {} points raised on lines of the changes' files, {} more dismissed",
            r.threads, r.threads_dismissed
        );
    }
    let mut files: Vec<&FileWaste> = r
        .files
        .iter()
        .filter(|w| w.changes >= min_changes)
        .collect();
    let waste = |w: &FileWaste| {
        (w.ci_failed + w.sent_back + w.cited + 2 * w.fixed_later) as f64 / w.changes as f64
    };
    files.sort_by(|a, b| {
        waste(b)
            .total_cmp(&waste(a))
            .then(b.changes.cmp(&a.changes))
    });
    let _ = writeln!(
        out,
        "\n  most redone (files with {min_changes}+ changes): changes, CI failed, sent back, cited in review, fixed later"
    );
    for w in files.iter().take(15) {
        let _ = writeln!(
            out,
            "    {:<56} {:>4} {:>5.0}% {:>5.0}% {:>5.0}% {:>5.0}%",
            w.path,
            w.changes,
            100.0 * w.rate("ci_failed"),
            100.0 * w.rate("sent_back"),
            100.0 * w.rate("cited"),
            100.0 * w.rate("fixed_later")
        );
    }
    let table = |out: &mut String, rows: &[Correlation], metrics: &[&str]| {
        let f = |v: Option<f64>| v.map_or_else(|| "    -".to_owned(), |v| format!("{v:+.2}"));
        let _ = write!(out, "    {:<20}", "");
        for o in OUTCOMES {
            let _ = write!(out, " {o:>22}");
        }
        let _ = writeln!(
            out,
            "\n    {:<20}{}",
            "",
            "   raw  beyond size".repeat(OUTCOMES.len())
        );
        for &metric in metrics {
            let _ = write!(out, "    {metric:<20}");
            for &o in OUTCOMES {
                let c = rows.iter().find(|c| c.metric == metric && c.outcome == o);
                let _ = write!(
                    out,
                    "  {:>6} {:>12}",
                    f(c.and_then(|c| c.raw)),
                    f(c.and_then(|c| c.beyond_size))
                );
            }
            let _ = writeln!(out);
        }
    };
    let m = r.changes_measured;
    let _ = writeln!(
        out,
        "\n  per change (the sound unit), whether it went each way, against the code files it touched, beyond the change's code files and lines (n={m}; |ρ| under {:.2} is noise):",
        2.0 / (m.max(1) as f64).sqrt()
    );
    let rows: Vec<&str> = CHANGE_METRICS
        .iter()
        .chain(CHANGE_COMMENT_METRICS)
        .copied()
        .collect();
    table(&mut out, &r.change_correlations, &rows);
    if r.with_cost > 0 {
        let _ = writeln!(
            out,
            "\n  agent cost: {} changes tie to the agent tasks that worked on their branch; median tokens and model calls, those that went each way against the rest:",
            r.with_cost
        );
        for c in &r.cost_by_outcome {
            let _ = writeln!(
                out,
                "    {:<12} {:>3} changes: {:>6.1}M tokens, {:>4.0} calls   (others {:>6.1}M, {:>4.0}); {:.0}M tokens in all",
                c.outcome,
                c.changes,
                c.median_tokens / 1e6,
                c.median_calls,
                c.others_median_tokens / 1e6,
                c.others_median_calls,
                c.tokens / 1e6
            );
        }
        let m = r.cost_correlations.first().map_or(0, |c| c.n);
        let _ = writeln!(
            out,
            "  per change with a cost (n={m}; |ρ| under {:.2} is noise), tokens and calls against the code it touched, beyond its code files and lines:",
            2.0 / (m.max(1) as f64).sqrt()
        );
        let f = |v: Option<f64>| v.map_or_else(|| "    -".to_owned(), |v| format!("{v:+.2}"));
        for &metric in &rows {
            let get = |o: &str| {
                r.cost_correlations
                    .iter()
                    .find(|c| c.metric == metric && c.outcome == o)
            };
            let _ = writeln!(
                out,
                "    {metric:<20} tokens {:>6} {:>6}   calls {:>6} {:>6}",
                f(get("tokens").and_then(|c| c.raw)),
                f(get("tokens").and_then(|c| c.beyond_size)),
                f(get("calls").and_then(|c| c.raw)),
                f(get("calls").and_then(|c| c.beyond_size))
            );
        }
    }
    let n = r.correlations.first().map_or(0, |c| c.n);
    let _ = writeln!(
        out,
        "\n  per file, share of its changes that went each way, against fp's metrics (n={n}; |ρ| under {:.2} is noise; files sharing a change aren't independent: read the per-change table first):",
        2.0 / (n.max(1) as f64).sqrt()
    );
    let f = |v: Option<f64>| v.map_or_else(|| "    -".to_owned(), |v| format!("{v:+.2}"));
    let _ = write!(out, "    {:<20}", "");
    for o in OUTCOMES {
        let _ = write!(out, " {o:>22}");
    }
    let _ = writeln!(
        out,
        "\n    {:<20}{}",
        "",
        "   raw  beyond size".repeat(OUTCOMES.len())
    );
    for &(metric, _) in METRICS {
        let _ = write!(out, "    {metric:<20}");
        for &o in OUTCOMES {
            let c = r
                .correlations
                .iter()
                .find(|c| c.metric == metric && c.outcome == o);
            let _ = write!(
                out,
                "  {:>6} {:>12}",
                f(c.and_then(|c| c.raw)),
                f(c.and_then(|c| c.beyond_size))
            );
        }
        let _ = writeln!(out);
    }
    // Every file metric: those clearing noise beyond the change's size, per outcome.
    for outcome in OUTCOMES.iter().chain(&["tokens", "calls"]) {
        let mut rows: Vec<&Correlation> = r
            .file_metric_correlations
            .iter()
            .filter(|c| c.outcome == *outcome && c.n > 0)
            .filter(|c| {
                c.beyond_size
                    .is_some_and(|b| b.abs() >= 2.0 / (c.n as f64).sqrt())
            })
            .collect();
        if rows.is_empty() {
            continue;
        }
        rows.sort_by(|a, b| {
            b.beyond_size
                .unwrap_or(0.0)
                .abs()
                .total_cmp(&a.beyond_size.unwrap_or(0.0).abs())
        });
        let list: Vec<String> = rows
            .iter()
            .map(|c| {
                format!(
                    "{} {:+.2} (n={})",
                    c.metric,
                    c.beyond_size.unwrap_or(0.0),
                    c.n
                )
            })
            .collect();
        let _ = writeln!(
            out,
            "  {outcome}, file metrics beyond the change's size and past noise: {}",
            list.join(", ")
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::Event;

    #[test]
    fn calls_are_charged_to_the_branch_being_edited() {
        let path = std::env::temp_dir().join(format!("fp-waste-costs-{}.db", std::process::id()));
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
        }
        let mut conn = crate::db::open(&path, std::time::Duration::from_millis(200)).unwrap();
        let s = || "s".to_string();
        let call = |n| Event::Tokens {
            at: None,
            session: s(),
            task: 1,
            input: n,
            cache_read: 0,
            cache_write: 0,
            output: 0,
            model: None,
            cost: None,
            cost_from_provider: None,
            agent: None,
            purpose: None,
        };
        let checkout = |b: &str| Event::Checkout {
            agent: None,
            at: None,
            session: s(),
            task: 1,
            repo: None,
            root: format!("/w/{b}"),
            branch: Some(b.to_string()),
            commit: None,
        };
        // Reading before the first edit goes to the first branch edited; then each call goes to
        // the branch last edited, back and forth; after a checkout of unknown branch, to none.
        let events = [
            call(1),
            checkout("a"),
            call(10),
            checkout("b"),
            call(100),
            checkout("a"),
            call(1000),
            Event::Checkout {
                agent: None,
                at: None,
                session: s(),
                task: 1,
                repo: None,
                root: "/w/own".into(),
                branch: None,
                commit: None,
            },
            call(10000),
        ];
        crate::db::append(&mut conn, "test", &events).unwrap();
        let costs = branch_costs(&conn).unwrap();
        assert_eq!(costs["a"].tokens, 1011.0);
        assert_eq!(costs["a"].calls, 3.0);
        assert_eq!(costs["b"].tokens, 100.0);
        assert_eq!((costs["a"].tasks, costs["b"].tasks), (1.0, 1.0));
    }

    #[test]
    fn reviews_and_their_threads_are_read_from_review_refs() {
        let repo = std::env::temp_dir().join(format!("fp-waste-reviews-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repo);
        std::fs::create_dir_all(&repo).unwrap();
        let run = |args: &[&str], input: Option<&str>| -> String {
            let mut c = Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            c.stdin
                .take()
                .unwrap()
                .write_all(input.unwrap_or("").as_bytes())
                .unwrap();
            String::from_utf8(c.wait_with_output().unwrap().stdout)
                .unwrap()
                .trim()
                .to_owned()
        };
        run(&["init", "-q"], None);
        let blob = |text: &str| run(&["hash-object", "-w", "--stdin"], Some(text));
        let review = blob(
            r#"{"branch":"refs/heads/agent/x-1-y","verdicts":[{"verdict":"changes","comments":"see a.rs"}]}"#,
        );
        let open = blob(r#"{"id":"r1","state":"open","anchor":{"path":"src/a.rs","lines":[3,4]}}"#);
        let gone = blob(r#"{"id":"r2","state":"dismissed"}"#);
        let threads = run(
            &["mktree"],
            Some(&format!(
                "100644 blob {open}\tr1.json\n100644 blob {gone}\tr2.json\n"
            )),
        );
        let tree = run(
            &["mktree"],
            Some(&format!(
                "100644 blob {review}\treview.json\n040000 tree {threads}\tthreads\n"
            )),
        );
        let commit = run(&["commit-tree", &tree, "-m", "review"], None);
        run(&["update-ref", "refs/mf/reviews/1", &commit], None);

        let got = reviews(&repo, "refs/mf/reviews").unwrap();
        let _ = std::fs::remove_dir_all(&repo);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].branch.as_deref(), Some("agent/x-1-y"));
        assert_eq!(got[0].verdicts[0]["verdict"], "changes");
        let states: Vec<&str> = got[0]
            .threads
            .iter()
            .filter_map(|t| t["state"].as_str())
            .collect();
        assert_eq!(states, ["open", "dismissed"]);
        assert_eq!(
            got[0].threads[0].pointer("/anchor/path").unwrap(),
            "src/a.rs"
        );
    }

    fn note_applied(note: Value) -> Change {
        let mut c = Change::default();
        record_ci_run(&mut c, &note);
        c
    }

    #[test]
    fn a_new_failed_run_takes_minutes_from_ran_s_not_duration_s() {
        let c = note_applied(serde_json::json!({
            "status": "fail", "duration_s": 600, "waited_s": 420, "ran_s": 180,
            "cause": {"cause": "fail", "kind": "failed"},
            "jobs": [{"status": "fail", "cause": "failed",
                      "summary": "step 4 (tests) failed: exit 101", "ran_s": 180}]
        }));
        assert_eq!(
            (
                c.ci_failed_runs,
                c.ci_failed_minutes,
                c.ci_failed_untimed_runs
            ),
            (1, Some(3.0), 0)
        );
        assert_eq!((c.ci_box_ended_runs, c.ci_error_runs), (0, 0));
    }

    #[test]
    fn box_ended_runs_are_counted_apart_in_both_note_forms() {
        let new = note_applied(serde_json::json!({
            "status": "fail", "duration_s": 500, "waited_s": 380, "ran_s": 120,
            "cause": {"cause": "fail", "kind": "box-ended"},
            "jobs": [{"status": "fail", "cause": "box-ended",
                      "summary": "its box ended without a status: out of memory, stopped, or its 1200s timeout (the log says which)",
                      "ran_s": 120}]
        }));
        assert_eq!(
            (
                new.ci_box_ended_runs,
                new.ci_box_ended_minutes,
                new.ci_box_ended_untimed_runs
            ),
            (1, Some(2.0), 0)
        );
        assert_eq!(new.ci_failed_runs, 0);
        // Old form: no cause anywhere, only the job's summary says the box ended; no ran_s.
        let old = note_applied(serde_json::json!({
            "status": "fail", "duration_s": 400,
            "jobs": [{"status": "fail",
                      "summary": "its box ended without a status: out of memory, stopped, or its 1200s timeout (the log says which)"}]
        }));
        assert_eq!(
            (
                old.ci_box_ended_runs,
                old.ci_box_ended_minutes,
                old.ci_box_ended_untimed_runs
            ),
            (1, None, 1)
        );
        assert_eq!(old.ci_failed_runs, 0);
    }

    #[test]
    fn old_runs_without_cause_are_classified_from_the_job_summary() {
        // Old form: no cause, a plain failure, and no ran_s (duration_s is never used).
        let c = note_applied(serde_json::json!({
            "status": "fail", "duration_s": 300, "waited_s": 300,
            "jobs": [{"status": "fail", "summary": "exit 1"}]
        }));
        assert_eq!(
            (
                c.ci_failed_runs,
                c.ci_failed_minutes,
                c.ci_failed_untimed_runs
            ),
            (1, None, 1)
        );
    }

    #[test]
    fn a_run_without_ran_s_counts_with_its_minutes_left_out() {
        let c = note_applied(serde_json::json!({
            "status": "fail", "duration_s": 300, "waited_s": 100,
            "cause": {"cause": "fail", "kind": "failed"},
            "jobs": [{"status": "fail", "cause": "failed", "summary": "exit 1"}]
        }));
        assert_eq!(
            (
                c.ci_failed_runs,
                c.ci_failed_minutes,
                c.ci_failed_untimed_runs
            ),
            (1, None, 1)
        );
        // An explicit ran_s of 0 is a time (0 minutes), not an unknown one.
        let zero = note_applied(serde_json::json!({
            "status": "fail", "duration_s": 900, "ran_s": 0,
            "jobs": [{"status": "fail", "cause": "failed", "summary": "exit 1", "ran_s": 0}]
        }));
        assert_eq!(
            (
                zero.ci_failed_runs,
                zero.ci_failed_minutes,
                zero.ci_failed_untimed_runs
            ),
            (1, Some(0.0), 0)
        );
    }

    #[test]
    fn a_failed_run_with_no_duration_at_all_still_counts() {
        let c = note_applied(serde_json::json!({
            "status": "fail",
            "jobs": [{"status": "fail", "summary": "exit 1"}]
        }));
        assert_eq!(
            (
                c.ci_failed_runs,
                c.ci_failed_minutes,
                c.ci_failed_untimed_runs
            ),
            (1, None, 1)
        );
    }

    #[test]
    fn two_jobs_one_failed_on_code_is_a_run_failed_on_code() {
        // The run's old cause object says box-ended, but jobs exist and only the failed jobs
        // decide; the passing job is ignored.
        let c = note_applied(serde_json::json!({
            "status": "fail", "duration_s": 400, "waited_s": 100, "ran_s": 300,
            "cause": {"cause": "fail", "kind": "box-ended"},
            "jobs": [
                {"status": "pass", "summary": "exit 0", "ran_s": 100},
                {"status": "fail", "cause": "failed",
                 "summary": "step 7 (tests) failed: exit 101", "ran_s": 200}
            ]
        }));
        assert_eq!(
            (
                c.ci_failed_runs,
                c.ci_failed_minutes,
                c.ci_failed_untimed_runs
            ),
            (1, Some(5.0), 0)
        );
        assert_eq!(c.ci_box_ended_runs, 0);
        // Two failed jobs, one box-ended and one failed on the code: failed on the code.
        let mixed = note_applied(serde_json::json!({
            "status": "fail", "ran_s": 60,
            "jobs": [
                {"status": "fail", "cause": "box-ended", "summary": "its box ended without a status", "ran_s": 20},
                {"status": "fail", "cause": "failed", "summary": "exit 1", "ran_s": 40}
            ]
        }));
        assert_eq!((mixed.ci_failed_runs, mixed.ci_box_ended_runs), (1, 0));
        // No jobs: the run's cause.kind decides.
        let no_jobs = note_applied(serde_json::json!({
            "status": "fail", "ran_s": 60, "cause": {"cause": "fail", "kind": "box-ended"}
        }));
        assert_eq!(
            (no_jobs.ci_box_ended_runs, no_jobs.ci_box_ended_minutes),
            (1, Some(1.0))
        );
        let failed_no_jobs = note_applied(
            serde_json::json!({"status": "fail", "ran_s": 60, "cause": {"cause": "fail", "kind": "failed"}}),
        );
        assert_eq!(
            (
                failed_no_jobs.ci_failed_runs,
                failed_no_jobs.ci_failed_minutes
            ),
            (1, Some(1.0))
        );
    }

    #[test]
    fn an_exit_96_job_is_not_box_ended() {
        let c = note_applied(serde_json::json!({
            "status": "fail", "duration_s": 464, "waited_s": 134, "ran_s": 330,
            "jobs": [
                {"status": "pass", "summary": "exit 0", "run": 9237},
                {"status": "fail", "ran_s": 330,
                 "summary": "exit 96; $MF_OUT: kept nothing: the job's box ended without sending it, though the job ran (its upload failed, the box's own line above says how if it could; or the job removed $MF_OUT)"}
            ]
        }));
        assert_eq!(
            (
                c.ci_failed_runs,
                c.ci_failed_minutes,
                c.ci_failed_untimed_runs
            ),
            (1, Some(5.5), 0)
        );
        assert_eq!(c.ci_box_ended_runs, 0);
    }

    #[test]
    fn a_failed_job_summary_with_the_phrase_in_the_middle_is_failed_on_code() {
        let c = note_applied(serde_json::json!({
            "status": "fail", "ran_s": 60,
            "jobs": [{"status": "fail",
                      "summary": "step 4 (tests) failed: exit 101, not because its box ended without a status"}]
        }));
        assert_eq!(
            (
                c.ci_failed_runs,
                c.ci_failed_minutes,
                c.ci_failed_untimed_runs
            ),
            (1, Some(1.0), 0)
        );
        assert_eq!(c.ci_box_ended_runs, 0);
    }

    #[test]
    fn error_runs_take_minutes_from_ran_s_and_count_untimed() {
        let mut c = Change::default();
        record_ci_run(&mut c, &serde_json::json!({"status": "error", "ran_s": 30}));
        record_ci_run(
            &mut c,
            &serde_json::json!({"status": "error", "duration_s": 500}),
        );
        assert_eq!(
            (c.ci_error_runs, c.ci_error_minutes, c.ci_error_untimed_runs),
            (2, Some(0.5), 1)
        );
    }

    #[test]
    fn file_waste_keeps_untimed_failed_changes_apart_and_box_ended_out_of_ci_failed() {
        let repo = crate::diff_text::scratch::Repo::new("waste-untimed");
        let head = repo.git(&["rev-parse", "HEAD"]);
        let previous = repo.git(&["rev-parse", "HEAD~"]);
        let changes = vec![
            Change {
                previous_main: previous.clone(),
                merged: head.clone(),
                files: vec!["a.py".into()],
                ci_failed_runs: 1,
                ci_failed_minutes: Some(2.0),
                ..Change::default()
            },
            Change {
                previous_main: previous.clone(),
                merged: head.clone(),
                files: vec!["a.py".into()],
                ci_failed_runs: 1,
                ci_failed_minutes: None,
                ci_failed_untimed_runs: 1,
                ..Change::default()
            },
            Change {
                previous_main: previous,
                merged: head,
                files: vec!["a.py".into()],
                ci_box_ended_runs: 1,
                ci_box_ended_minutes: Some(5.0),
                ..Change::default()
            },
        ];
        let options = crate::project::Options {
            history: false,
            agents_db: None,
            ..crate::project::Options::default()
        };
        let project = Project::load(&[repo.path().to_owned()], &options).unwrap();
        let report = analyse(&project, &changes, 1);
        let file = &report.files[0];
        assert_eq!((file.ci_failed, file.ci_failed_untimed), (2, 1));
        assert_eq!(file.ci_failed_minutes, Some(2.0));
        assert_eq!(
            (
                report.ci_failed_changes,
                report.ci_failed_runs,
                report.ci_failed_minutes,
                report.ci_failed_untimed_runs
            ),
            (2, 2, Some(2.0), 1)
        );
        assert_eq!(
            (
                report.ci_box_ended_runs,
                report.ci_box_ended_minutes,
                report.ci_box_ended_untimed_runs
            ),
            (1, Some(5.0), 0)
        );
        let rendered = text(&report, 1);
        assert!(
            rendered.contains("2 runs, 2 minutes in the 1 with a run time; 1 without one"),
            "{rendered}"
        );
        assert!(
            rendered.contains("in 1 run the box ended without a status (5 minutes; blamed on no file; it may still have been the code's fault: a hang, or too much memory)"),
            "{rendered}"
        );
        assert!(
            !rendered.contains("errored on the infrastructure"),
            "{rendered}"
        );
        let mut none = report.clone();
        none.ci_failed_changes = 0;
        none.ci_failed_runs = 0;
        none.ci_failed_minutes = None;
        none.ci_failed_untimed_runs = 0;
        none.ci_box_ended_runs = 0;
        none.ci_box_ended_minutes = None;
        none.ci_box_ended_untimed_runs = 0;
        let no_ci = text(&none, 1);
        assert!(
            no_ci.contains("had a CI run fail on the code (0 runs)"),
            "{no_ci}"
        );
        assert!(!no_ci.contains("errored on the infrastructure"), "{no_ci}");
        assert!(!no_ci.contains("box ended without a status"), "{no_ci}");
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["files"][0]["ci_failed_untimed"], 1);
        assert!(json["ci_error_minutes"].is_null());
    }

    #[test]
    fn concurrent_changes_overlap_in_time_and_share_a_file() {
        let c = |opened: &str, at: &str, files: &[&str]| Change {
            opened: Some(opened.into()),
            at: at.into(),
            files: files.iter().map(|f| (*f).into()).collect(),
            ..Change::default()
        };
        let mut changes = vec![
            c("2026-12-01T00:00:00Z", "2026-12-03T00:00:00Z", &["a.rs"]),
            // Open while the first was, on the same file.
            c(
                "2026-12-02T00:00:00Z",
                "2026-12-04T00:00:00Z",
                &["a.rs", "b.rs"],
            ),
            // Open at the same time, other files.
            c("2026-12-02T00:00:00Z", "2026-12-02T12:00:00Z", &["c.rs"]),
            // The same file, later.
            c("2026-12-05T00:00:00Z", "2026-12-06T00:00:00Z", &["a.rs"]),
        ];
        concurrency(&mut changes);
        let n: Vec<usize> = changes.iter().map(|c| c.concurrent).collect();
        assert_eq!(n, [1, 1, 0, 0]);
    }

    #[test]
    fn resolved_sections_are_left_out() {
        let t = "Changes requested\n\nFixed:\n- a.rs:3 is fine now\nRemaining:\n1. b.rs:9 still drops it\n";
        let o = open_parts(t);
        assert!(!o.contains("a.rs") && o.contains("b.rs"));
    }

    #[test]
    fn citations_in_review_comments() {
        let c = citations(
            "The flow is removed (chan.rs:1645-1648) and resumed() returns false (:1817); see crates/wicket-node/src/nodesrv.rs and https://x.io/a.html.",
        );
        assert_eq!(c, ["chan.rs", "crates/wicket-node/src/nodesrv.rs"]);
    }

    #[test]
    fn diff_settings_do_not_change_the_comments_a_change_adds() {
        let repo = crate::diff_text::scratch::Repo::new("waste");
        let mut changes = Vec::new();
        // The scratch change adds one comment line in two files; then changes adding three
        // and none, so that the count's correlation has something to say.
        let head = || repo.git(&["rev-parse", "HEAD"]);
        let mut add = |previous_main: String, failed: usize| {
            changes.push(Change {
                previous_main,
                merged: head(),
                files: vec!["a.py".into()],
                ci_failed_runs: failed,
                ..Change::default()
            });
        };
        add(repo.git(&["rev-parse", "HEAD~"]), 1);
        for (text, failed) in [("# c\n# d\n# e\n", 2), ("y = 1\n", 0)] {
            let previous = head();
            let path = repo.path().join("a.py");
            let old = std::fs::read_to_string(&path).unwrap();
            std::fs::write(&path, old + text).unwrap();
            repo.git(&["commit", "-q", "-a", "-m", "more"]);
            add(previous, failed);
        }
        let options = crate::project::Options {
            history: false,
            agents_db: None,
            ..crate::project::Options::default()
        };
        let project = Project::load(&[repo.path().to_owned()], &options).unwrap();
        let report = || serde_json::to_string(&analyse(&project, &changes, 1)).unwrap();
        let plain = report();
        let comments = analyse(&project, &changes, 1)
            .change_correlations
            .into_iter()
            .find(|c| c.metric == "comments_added" && c.outcome == "ci_failed")
            .unwrap();
        assert!(comments.raw.is_some(), "{comments:?}");
        repo.unusual_settings();
        assert_eq!(report(), plain);
    }
}

#[cfg(test)]
mod audit_event_tests {
    use super::*;

    fn change(branch: &str, at: &str) -> Change {
        Change {
            branch: branch.into(),
            at: at.into(),
            ..Change::default()
        }
    }

    #[test]
    fn drops_and_breaks_attach_to_the_right_merge() {
        let mut cs = vec![
            change("agent/a", "2026-12-10T10:00:00Z"),
            change("agent/b", "2026-12-01T10:00:00Z"),
            change("agent/c", "2026-12-12T00:00:00Z"),
        ];
        let audit = [
            serde_json::json!({"event":"merge_queue_drop","at":"2026-12-09T00:00:00Z",
                "ref":"refs/heads/agent/a","why":"CI didn't pass for its candidate x"}),
            serde_json::json!({"event":"merge_queue_drop","at":"2026-12-09T01:00:00Z",
                "ref":"refs/heads/agent/a","why":"conflicts with main: a.rs"}),
            // Dropped, then merged in the past: not this change.
            serde_json::json!({"event":"merge_queue_drop","at":"2026-12-11T00:00:00Z",
                "ref":"refs/heads/agent/b","why":"?"}),
            // Eight days after b merged: too late; c is in the range and within a week.
            serde_json::json!({"event":"main_broken_by","at":"2026-12-12T13:00:00Z",
                "ref":"refs/heads/agent/b",
                "range":[{"ref":"refs/heads/agent/c"},{"ref":"refs/heads/agent/b"}]}),
        ];
        attach_audit_events(&mut cs, &audit);
        let kinds: Vec<&str> = cs[0].queue_drops.iter().map(|d| d.kind.as_str()).collect();
        assert_eq!(kinds, ["ci", "conflict"]);
        assert!(cs[1].queue_drops.is_empty());
        assert_eq!(
            (cs[0].broke_main, cs[1].broke_main, cs[2].broke_main),
            (0, 0, 1)
        );
    }

    #[test]
    fn rfc3339_times_are_seconds() {
        assert_eq!(epoch_secs("1970-01-02T00:00:01Z"), Some(86_401));
        assert_eq!(epoch_secs("soon"), None);
    }
}
