//! Effort that didn't stick, and where it lands: `fp mine waste`.
//!
//! A forge keeps what happened to each change after an agent made it. microforge keeps CI
//! results and review verdicts as git notes on the commits (`refs/notes/ci`, `refs/notes/review`)
//! and an audit log of merges (`refs/mf/audit`); the issue tracker says which issues are bugs.
//! From those, per change that reached main:
//!
//! - **CI failures**: runs of its branch that failed on the code (`fail`), with their minutes;
//!   runs that errored (the infrastructure, not the code) are counted apart and blamed on no file;
//! - **send-backs**: review verdicts asking for changes, and the files their comments cite
//!   (`path:line`, a file's name);
//! - **later fixes**: lines it introduced that a bug fix later changed (SZZ, with fixes known from
//!   the tracker: a commit naming a bug issue), and reverts.
//!
//! Each is attributed to the code files the change touched; per file, the share of its changes
//! that went each way, against fp's metrics (beyond size). The refs and the bug list are inputs,
//! so any forge that keeps the same records works.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::Value;

use crate::project::Project;
use crate::stats::{partial_spearman, spearman};

/// Where the forge keeps its records (microforge's defaults).
#[derive(Clone, Debug)]
pub struct Refs {
    pub ci_notes: String,
    pub review_notes: String,
    pub audit: String,
    pub audit_file: String,
}

impl Default for Refs {
    fn default() -> Self {
        Refs {
            ci_notes: "refs/notes/ci".into(),
            review_notes: "refs/notes/review".into(),
            audit: "refs/mf/audit".into(),
            audit_file: "audit.jsonl".into(),
        }
    }
}

fn git(repo: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()?;
    if !out.status.success() {
        anyhow::bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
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
        let blobs: String = pairs.iter().map(|(b, _)| format!("{b}\n")).collect();
        std::thread::spawn(move || {
            let _ = stdin.write_all(blobs.as_bytes());
        });
    }
    let out = child.wait_with_output()?;
    let bytes = out.stdout;
    let mut values = Vec::new();
    let mut at = 0;
    for (_, commit) in &pairs {
        let Some(nl) = bytes[at..].iter().position(|&b| b == b'\n') else {
            break;
        };
        let header = String::from_utf8_lossy(&bytes[at..at + nl]).into_owned();
        at += nl + 1;
        let size: usize = header
            .split_whitespace()
            .nth(2)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let body = String::from_utf8_lossy(&bytes[at..(at + size).min(bytes.len())]).into_owned();
        at += size + 1;
        let parsed: Vec<Value> = match serde_json::from_str::<Value>(body.trim()) {
            Ok(Value::Array(a)) => a,
            Ok(v) => vec![v],
            Err(_) => body
                .lines()
                .filter_map(|l| serde_json::from_str(l).ok())
                .collect(),
        };
        values.push((commit.clone(), parsed));
    }
    Ok(values)
}

/// A change that reached main: its branch and the commits it brought.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Change {
    pub branch: String,
    pub merged: String,
    pub previous_main: String,
    pub files: Vec<String>,
    /// Lines added and removed, all files.
    pub lines: usize,
    pub ci_failed_runs: usize,
    pub ci_failed_minutes: f64,
    pub ci_error_runs: usize,
    pub ci_error_minutes: f64,
    pub sent_back: usize,
    /// Files the review comments asking for changes cite.
    pub cited: Vec<String>,
    /// Files where lines it introduced were later changed by a bug fix.
    pub fixed_later: Vec<String>,
    pub reverted: bool,
    /// What the agent tasks that worked on its branch cost (from their `checkout` records and
    /// token records), when any is recorded: tokens (input, cache and output), model calls,
    /// tasks. A task that worked on several branches is split between them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<Cost>,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Cost {
    pub tokens: f64,
    pub calls: f64,
    pub tasks: f64,
}

/// Each branch's agent cost, from a database of activity records: each model call is charged to
/// the branch the task was last editing (its latest checkout record), and calls before a task's
/// first edit to the branch it then edits. A task that moves between branches (a coordinator
/// merging and steering others) splits its cost by where each call happened, not evenly.
pub fn branch_costs(conn: &rusqlite::Connection) -> Result<HashMap<String, Cost>> {
    let mut stmt = conn.prepare(
        "SELECT session, source, COALESCE(task, 0), kind, branch,
                COALESCE(input, 0) + COALESCE(cache_read, 0) + COALESCE(cache_write, 0)
                    + COALESCE(output, 0)
         FROM events
         WHERE kind = 'tokens' OR (kind = 'checkout' AND branch IS NOT NULL)
         ORDER BY session, source, task, id",
    )?;
    let mut rows = stmt.query([])?;
    let mut out: HashMap<String, Cost> = HashMap::new();
    let mut task: Option<(String, String, i64)> = None;
    let mut branch: Option<String> = None;
    let mut waiting = Cost::default(); // calls before the task's first checkout
    let mut touched: HashSet<String> = HashSet::new();
    let flush = |out: &mut HashMap<String, Cost>, touched: &mut HashSet<String>| {
        for b in touched.drain() {
            out.entry(b).or_default().tasks += 1.0;
        }
    };
    while let Some(r) = rows.next()? {
        let key = (
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
        );
        if task.as_ref() != Some(&key) {
            flush(&mut out, &mut touched);
            task = Some(key);
            branch = None;
            waiting = Cost::default();
        }
        if r.get::<_, String>(3)? == "checkout" {
            let b: String = r.get(4)?;
            if branch.is_none() {
                let c = out.entry(b.clone()).or_default();
                c.tokens += waiting.tokens;
                c.calls += waiting.calls;
            }
            touched.insert(b.clone());
            branch = Some(b);
            continue;
        }
        let tokens = r.get::<_, i64>(5)? as f64;
        match &branch {
            Some(b) => {
                let c = out.entry(b.clone()).or_default();
                c.tokens += tokens;
                c.calls += 1.0;
            }
            None => {
                waiting.tokens += tokens;
                waiting.calls += 1.0;
            }
        }
    }
    flush(&mut out, &mut touched);
    Ok(out)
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
    for line in audit.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v.get("event").and_then(Value::as_str) != Some("merge") {
            continue;
        }
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        let (sha, prev) = (s("sha"), s("previous_main"));
        if sha.is_empty() || prev.is_empty() {
            continue;
        }
        let numstat = git(repo, &["diff", "--numstat", &prev, &sha]).unwrap_or_default();
        let mut files = Vec::new();
        let mut lines = 0usize;
        for l in numstat.lines() {
            let mut p = l.split('\t');
            let (a, d, f) = (p.next(), p.next(), p.next());
            lines += a.and_then(|x| x.parse::<usize>().ok()).unwrap_or(0)
                + d.and_then(|x| x.parse::<usize>().ok()).unwrap_or(0);
            if let Some(f) = f {
                files.push(f.to_owned());
            }
        }
        merged.push(Change {
            branch: s("ref").trim_start_matches("refs/heads/").to_owned(),
            merged: sha,
            previous_main: prev,
            files,
            lines,
            ..Change::default()
        });
    }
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
    for (commit, vs) in notes(repo, &refs.review_notes)? {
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
        for run in ci_by_branch.get(&c.branch).into_iter().flatten() {
            let minutes = run.get("duration_s").and_then(Value::as_f64).unwrap_or(0.0) / 60.0;
            match run.get("status").and_then(Value::as_str) {
                Some("fail") => {
                    c.ci_failed_runs += 1;
                    c.ci_failed_minutes += minutes;
                }
                Some("error") => {
                    c.ci_error_runs += 1;
                    c.ci_error_minutes += minutes;
                }
                _ => {}
            }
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
    let inducing = super::szz::mine(repo, &commits, |_, _| {})?;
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
    for ind in inducing.iter().filter(|i| i.most_recent) {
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

/// Per code file, its changes and how they went.
#[derive(Clone, Debug, Default, Serialize)]
pub struct FileWaste {
    pub path: String,
    pub changes: usize,
    pub ci_failed: usize,
    pub ci_failed_minutes: f64,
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
    pub ci_failed_minutes: f64,
    pub ci_error_runs: usize,
    pub ci_error_minutes: f64,
    pub sent_back: usize,
    pub fixed_later: usize,
    pub reverted: usize,
    pub files: Vec<FileWaste>,
    pub correlations: Vec<Correlation>,
    /// Per change (the sound unit: a change is one decision), each outcome against the
    /// structure of the code files it touched, beyond the change's size (its code files and
    /// lines).
    pub change_correlations: Vec<Correlation>,
    pub changes_measured: usize,
    /// Changes with an agent cost recorded, and the median tokens and model calls of those that
    /// went each way against the rest.
    pub with_cost: usize,
    pub cost_by_outcome: Vec<CostByOutcome>,
    /// Per change with a cost, tokens and calls against the code it touched, beyond its size.
    pub cost_correlations: Vec<Correlation>,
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
                w.ci_failed_minutes += c.ci_failed_minutes / c.files.len().max(1) as f64;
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
        .map(|(_, fs)| change_metrics(project, fs))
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
        let rows: Vec<(&Change, Vec<f64>, f64)> = measured
            .iter()
            .zip(&values)
            .filter(|((c, _), _)| c.cost.is_some())
            .map(|((c, fs), v)| (*c, v.clone(), fs.len() as f64))
            .collect();
        let files_n: Vec<f64> = rows.iter().map(|r| r.2).collect();
        let lines_n: Vec<f64> = rows.iter().map(|r| r.0.lines as f64).collect();
        for (outcome, get) in [
            (
                "tokens",
                (|c: &Change| c.cost.unwrap().tokens) as fn(&Change) -> f64,
            ),
            ("calls", |c: &Change| c.cost.unwrap().calls),
        ] {
            let y: Vec<f64> = rows.iter().map(|r| get(r.0)).collect();
            for (k, &metric) in CHANGE_METRICS.iter().enumerate() {
                let x: Vec<f64> = rows.iter().map(|r| r.1[k]).collect();
                cost_correlations.push(Correlation {
                    outcome,
                    metric,
                    n: rows.len(),
                    raw: spearman(&x, &y),
                    beyond_size: partial_spearman(&x, &y, &[&files_n, &lines_n]),
                });
            }
        }
    }
    let sum = |f: &dyn Fn(&Change) -> f64| changes.iter().map(f).sum::<f64>();
    WasteReport {
        repo: project.name.clone(),
        changes: changes.len(),
        ci_failed_changes: changes.iter().filter(|c| c.ci_failed_runs > 0).count(),
        ci_failed_runs: sum(&|c| c.ci_failed_runs as f64) as usize,
        ci_failed_minutes: sum(&|c| c.ci_failed_minutes),
        ci_error_runs: sum(&|c| c.ci_error_runs as f64) as usize,
        ci_error_minutes: sum(&|c| c.ci_error_minutes),
        sent_back: changes.iter().filter(|c| c.sent_back > 0).count(),
        fixed_later: changes.iter().filter(|c| !c.fixed_later.is_empty()).count(),
        reverted: changes.iter().filter(|c| c.reverted).count(),
        files: per.into_values().collect(),
        correlations,
        change_correlations,
        changes_measured: measured.len(),
        with_cost: costed.len(),
        cost_by_outcome,
        cost_correlations,
    }
}

pub fn text(r: &WasteReport, min_changes: usize) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let pct = |a: usize| 100.0 * a as f64 / r.changes.max(1) as f64;
    let _ = writeln!(
        out,
        "{}: {} changes reached main; {:.0}% had a CI run fail on the code ({} runs, {:.0} minutes), {:.0}% were sent back in review, {:.0}% had lines a bug fix later changed, {} were reverted; {} CI runs errored on the infrastructure ({:.0} minutes, blamed on no file)",
        r.repo,
        r.changes,
        pct(r.ci_failed_changes),
        r.ci_failed_runs,
        r.ci_failed_minutes,
        pct(r.sent_back),
        pct(r.fixed_later),
        r.reverted,
        r.ci_error_runs,
        r.ci_error_minutes
    );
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
    table(&mut out, &r.change_correlations, CHANGE_METRICS);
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
        for &metric in CHANGE_METRICS {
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
            session: s(),
            task: 1,
            input: n,
            cache_read: 0,
            cache_write: 0,
            output: 0,
        };
        let checkout = |b: &str| Event::Checkout {
            session: s(),
            task: 1,
            repo: None,
            root: format!("/w/{b}"),
            branch: Some(b.to_string()),
            commit: None,
        };
        // Reading before the first edit goes to the first branch edited; then each call goes to
        // the branch last edited, back and forth.
        let events = [
            call(1),
            checkout("a"),
            call(10),
            checkout("b"),
            call(100),
            checkout("a"),
            call(1000),
        ];
        crate::db::append(&mut conn, "test", &events).unwrap();
        let costs = branch_costs(&conn).unwrap();
        assert_eq!(costs["a"].tokens, 1011.0);
        assert_eq!(costs["a"].calls, 3.0);
        assert_eq!(costs["b"].tokens, 100.0);
        assert_eq!((costs["a"].tasks, costs["b"].tasks), (1.0, 1.0));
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
}
