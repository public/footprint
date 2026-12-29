//! One row per issue's branch that reached main: `fp mine outcomes`.
//!
//! What fp knows about the work (what agents spent on the branch, on which models) joined with
//! what the forge and the tracker know about how it went (`crate::mine::waste`'s reading of
//! CI, reviews, later bug fixes and reverts; the issue's type, priority and labels). Rows are
//! derived, never hand-written: run it again for the same answer.
//!
//! The code's metrics are fp's, measured on the touched files at the commit the branch was made
//! on (`previous_main`), as `fp mine tokens` measures a task's. `--into-db` keeps the rows in a
//! table, replaced on each run.
//!
//! Not yet: branches that never merged (they need the forge's outcome history, microforge's
//! mf-em5; the command says they're left out).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use super::tokens::{Task, measure_snapshots};
use super::waste::Change;
use crate::branches::{BranchActivity, ModelShare};
use crate::config::Beads;
use crate::diff_text::git_diff;

/// An issue from the tracker's export (`bd list --all --json`).
#[derive(Clone, Debug, Default)]
pub struct Issue {
    pub issue_type: String,
    pub priority: Option<i64>,
    pub labels: Vec<String>,
    /// When the issue was claimed (RFC 3339), if the export says.
    pub claimed_at: Option<String>,
}

/// The issues in a tracker export (a JSON array of objects with `id`), by id.
pub fn issues(export: &Value) -> HashMap<String, Issue> {
    let mut out = HashMap::new();
    for i in export.as_array().into_iter().flatten() {
        let Some(id) = i.get("id").and_then(Value::as_str) else {
            continue;
        };
        out.insert(
            id.to_owned(),
            Issue {
                issue_type: i
                    .get("issue_type")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                priority: i.get("priority").and_then(Value::as_i64),
                labels: i
                    .get("labels")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|l| l.as_str().map(str::to_owned))
                    .collect(),
                claimed_at: ["claimed_at", "started_at"]
                    .iter()
                    .find_map(|k| i.get(*k).and_then(Value::as_str))
                    .map(str::to_owned),
            },
        );
    }
    out
}

/// What agents spent on a branch.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Spend {
    pub tokens: u64,
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
    pub calls: u64,
    pub edits: u64,
    pub tasks: u64,
    pub sessions: u64,
}

/// One branch that reached main.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Outcome {
    /// The issue its name names (`[beads] branch`), if any, and what the tracker says of it.
    pub issue: Option<String>,
    pub issue_type: Option<String>,
    pub priority: Option<i64>,
    pub labels: Vec<String>,
    pub branch: String,
    pub merged: String,
    pub merged_at: String,
    pub files: usize,
    pub lines: usize,
    /// The areas it changed: each file's package (the nearest directory above it with a
    /// package manifest), else its top directory.
    pub areas: Vec<String>,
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
    pub threads: usize,
    pub threads_dismissed: usize,
    /// Files whose lines it introduced a bug fix later changed.
    pub fixed_later: usize,
    pub reverted: bool,
    /// fp's metrics of the files it touched, at its base (`previous_main`): each file metric at
    /// its worst over them, and the change's own (functions changed, files, reach), as `fp mine
    /// tokens` measures them; else why not.
    pub base_metrics: Option<BTreeMap<String, f64>>,
    /// The same metrics of each touched code file on its own, by path.
    pub base_files: BTreeMap<String, BTreeMap<String, f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_base_metrics: Option<String>,
    /// Times the merge queue dropped it before it merged (CI failed on its candidate, or it
    /// conflicted), and each one's kind.
    pub queue_drops: usize,
    pub queue_drop_kinds: Vec<String>,
    /// Times the forge named it as breaking main (`main_broken_by`) within 7 days of merging.
    pub broke_main: usize,
    /// When work on it began: the tracker's claim, else its first CI run; and which.
    pub claimed_at: Option<String>,
    pub claimed_from: Option<&'static str>,
    /// Minutes from that to the merge.
    pub claim_to_merge_minutes: Option<f64>,
    /// Why the claim time is missing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_claim: Option<String>,
    /// Other branches open at the same time that changed a file it changed.
    pub concurrent: usize,
    /// Merged with no failed-on-code CI run and never sent back (box-ended runs, like errors,
    /// are left out: whether the code was at fault is unknown).
    pub first_pass: bool,
    /// What agents spent on it, when any session is tied to the branch; else why not.
    pub spend: Option<Spend>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_spend: Option<String>,
    pub models: Vec<ModelShare>,
    /// Its main agents' calls were served by more than one model (a switch, or work begun on
    /// one model and finished on another); subagents on another model don't count.
    pub escalated: bool,
}

/// Keep `rows` in the `outcomes` table of `conn`, for the repository `repo`: the rows merged in
/// `[since, until)` (all, when none given) are replaced by these, so running it again for the
/// same window changes nothing. The `row` column holds the whole row as JSON.
pub fn into_db(
    conn: &mut rusqlite::Connection,
    repo: &str,
    rows: &[Outcome],
    since: Option<&str>,
    until: Option<&str>,
) -> anyhow::Result<()> {
    let tx = conn.transaction()?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS outcomes (
            repo TEXT NOT NULL,
            branch TEXT NOT NULL,
            merged TEXT NOT NULL,
            issue TEXT,
            issue_type TEXT,
            priority INTEGER,
            merged_at TEXT NOT NULL,
            tokens INTEGER,
            queue_drops INTEGER NOT NULL,
            broke_main INTEGER NOT NULL,
            claim_to_merge_minutes REAL,
            first_pass INTEGER NOT NULL,
            row TEXT NOT NULL,
            PRIMARY KEY (repo, merged)
        );",
    )?;
    tx.execute(
        "DELETE FROM outcomes WHERE repo = ?1 AND (?2 IS NULL OR merged_at >= ?2)
            AND (?3 IS NULL OR merged_at < ?3)",
        rusqlite::params![repo, since, until],
    )?;
    for r in rows {
        tx.execute(
            "INSERT OR REPLACE INTO outcomes VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            rusqlite::params![
                repo,
                r.branch,
                r.merged,
                r.issue,
                r.issue_type,
                r.priority,
                r.merged_at,
                r.spend.as_ref().map(|s| s.tokens as i64),
                r.queue_drops as i64,
                r.broke_main as i64,
                r.claim_to_merge_minutes,
                r.first_pass,
                serde_json::to_string(r)?,
            ],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Package manifests: the directory holding one is a package (language conventions).
const MANIFESTS: &[&str] = &[
    "Cargo.toml",
    "package.json",
    "go.mod",
    "pyproject.toml",
    "setup.py",
];

/// The area of `path` in the checkout at `root`: the nearest directory above it holding a
/// package manifest, else its top directory, else `.`.
pub fn area(root: &Path, path: &str) -> String {
    let p = Path::new(path);
    let mut dir = p.parent();
    while let Some(d) = dir {
        if d.as_os_str().is_empty() {
            break;
        }
        if MANIFESTS.iter().any(|m| root.join(d).join(m).is_file()) {
            return d.to_string_lossy().into_owned();
        }
        dir = d.parent();
    }
    match p.components().next() {
        Some(c) if p.components().count() > 1 => c.as_os_str().to_string_lossy().into_owned(),
        _ => ".".into(),
    }
}

/// A change's metrics at its base: over its touched files, and for each.
pub type BaseMetrics = (
    BTreeMap<String, f64>,
    BTreeMap<String, BTreeMap<String, f64>>,
);

/// fp's metrics at each change's base, by the commit it merged at: the touched files as they
/// were at `previous_main`, with the change's patch. A change fp couldn't measure is left out.
pub fn base_metrics(repo: &Path, changes: &[Change]) -> HashMap<String, BaseMetrics> {
    let tasks: Vec<Task> = changes
        .iter()
        .filter(|c| !c.previous_main.is_empty())
        .filter_map(|c| {
            let patch = git_diff(repo, &["--unified=3", "-M", &c.previous_main, &c.merged]);
            Some(Task {
                instance_id: c.merged.clone(),
                repo: "repo".into(),
                base_commit: c.previous_main.clone(),
                patch: patch.ok()?,
                head_commit: None,
            })
        })
        .collect();
    let mut by_snapshot: BTreeMap<(String, String), Vec<&Task>> = BTreeMap::new();
    for t in &tasks {
        by_snapshot
            .entry((t.repo.clone(), t.base_commit.clone()))
            .or_default()
            .push(t);
    }
    let (measured, _) =
        measure_snapshots(&by_snapshot, |_| Ok(repo.to_path_buf()), &mut |_, _, _| {});
    measured
        .into_iter()
        .map(|m| {
            let owned = |v: BTreeMap<&str, f64>| -> BTreeMap<String, f64> {
                v.into_iter().map(|(k, x)| (k.to_owned(), x)).collect()
            };
            let files = m.files.into_iter().map(|(f, v)| (f, owned(v))).collect();
            (m.instance_id, (owned(m.values), files))
        })
        .collect()
}

/// A row for each change.
pub fn outcomes(
    root: &Path,
    changes: &[Change],
    activity: &[BranchActivity],
    issues: &HashMap<String, Issue>,
    beads: &Beads,
    base: &HashMap<String, BaseMetrics>,
) -> Vec<Outcome> {
    let by_branch: HashMap<&str, &BranchActivity> =
        activity.iter().map(|a| (a.branch.as_str(), a)).collect();
    changes
        .iter()
        .map(|c| {
            let issue = beads.issue_of(&c.branch).map(str::to_owned);
            let known = issue.as_ref().and_then(|i| issues.get(i));
            let areas: BTreeSet<String> = c.files.iter().map(|f| area(root, f)).collect();
            let a = by_branch.get(c.branch.as_str());
            let main_models: BTreeSet<&str> = a
                .into_iter()
                .flat_map(|a| &a.models)
                .filter(|m| !m.subagent && m.model != "unknown")
                .map(|m| m.model.as_str())
                .collect();
            let (claimed_at, claimed_from) =
                match (known.and_then(|i| i.claimed_at.clone()), &c.opened) {
                    (Some(t), _) => (Some(t), Some("tracker")),
                    (None, Some(t)) => (Some(t.clone()), Some("first_ci_run")),
                    (None, None) => (None, None),
                };
            let claim_to_merge_minutes = claimed_at.as_deref().and_then(|t| {
                let (from, to) = (
                    super::waste::epoch_secs(t)?,
                    super::waste::epoch_secs(&c.at)?,
                );
                Some((to - from) as f64 / 60.0)
            });
            Outcome {
                issue_type: known.map(|i| i.issue_type.clone()),
                priority: known.and_then(|i| i.priority),
                labels: known.map(|i| i.labels.clone()).unwrap_or_default(),
                issue,
                branch: c.branch.clone(),
                merged: c.merged.clone(),
                merged_at: c.at.clone(),
                files: c.files.len(),
                lines: c.lines,
                areas: areas.into_iter().collect(),
                ci_failed_runs: c.ci_failed_runs,
                ci_failed_minutes: c.ci_failed_minutes,
                ci_failed_untimed_runs: c.ci_failed_untimed_runs,
                ci_error_runs: c.ci_error_runs,
                ci_error_minutes: c.ci_error_minutes,
                ci_error_untimed_runs: c.ci_error_untimed_runs,
                ci_box_ended_runs: c.ci_box_ended_runs,
                ci_box_ended_minutes: c.ci_box_ended_minutes,
                ci_box_ended_untimed_runs: c.ci_box_ended_untimed_runs,
                sent_back: c.sent_back,
                threads: c.threads,
                threads_dismissed: c.threads_dismissed,
                fixed_later: c.fixed_later.len(),
                reverted: c.reverted,
                base_metrics: base.get(&c.merged).map(|b| b.0.clone()),
                base_files: base.get(&c.merged).map(|b| b.1.clone()).unwrap_or_default(),
                no_base_metrics: (!base.contains_key(&c.merged)).then(|| {
                    "fp could not measure the repository at the change's base commit".to_owned()
                }),
                queue_drops: c.queue_drops.len(),
                queue_drop_kinds: c.queue_drops.iter().map(|d| d.kind.clone()).collect(),
                broke_main: c.broke_main,
                no_claim: claimed_at.is_none().then(|| {
                    "the tracker's export has no claim time and the branch had no CI run".to_owned()
                }),
                claimed_at,
                claimed_from,
                claim_to_merge_minutes,
                concurrent: c.concurrent,
                first_pass: c.ci_failed_runs == 0 && c.sent_back == 0,
                spend: a.map(|a| Spend {
                    tokens: a.tokens,
                    input: a.input,
                    cache_read: a.cache_read,
                    cache_write: a.cache_write,
                    output: a.output,
                    calls: a.calls,
                    edits: a.edits,
                    tasks: a.tasks,
                    sessions: a.sessions,
                }),
                no_spend: a.is_none().then(|| {
                    "no recorded agent session worked on this branch (its sessions ran elsewhere, \
                     or before fp recorded checkouts)"
                        .to_owned()
                }),
                models: a.map(|a| a.models.clone()).unwrap_or_default(),
                escalated: main_models.len() > 1,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_in_its_package_else_its_top_directory() {
        let root = std::env::temp_dir().join(format!("fp-outcomes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("crates/a/src/x")).unwrap();
        std::fs::write(root.join("crates/a/Cargo.toml"), "").unwrap();
        let got = [
            area(&root, "crates/a/src/x/y.rs"),
            area(&root, "docs/b.md"),
            area(&root, "README.md"),
        ];
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(got, ["crates/a", "docs", "."]);
    }

    #[test]
    fn a_row_joins_the_branch_its_issue_and_its_spend() {
        let change = Change {
            branch: "agent/wk-1-fix".into(),
            at: "2026-12-09T10:00:00Z".into(),
            files: vec!["src/a.rs".into()],
            ci_failed_runs: 1,
            ..Change::default()
        };
        let share = |model: &str, subagent| ModelShare {
            model: model.into(),
            subagent,
            tokens: 10,
            calls: 1,
        };
        let spent = BranchActivity {
            branch: "agent/wk-1-fix".into(),
            tokens: 30,
            calls: 3,
            models: vec![
                share("opus", false),
                share("sonnet", false),
                share("haiku", true),
            ],
            ..BranchActivity::default()
        };
        let issues = issues(&serde_json::json!([
            {"id":"wk-1","issue_type":"bug","priority":1,"labels":["lane:cheap"]}
        ]));
        let root = Path::new("/nonexistent");
        let rows = outcomes(
            root,
            std::slice::from_ref(&change),
            &[spent],
            &issues,
            &Beads::default(),
            &HashMap::new(),
        );
        let r = &rows[0];
        assert_eq!(r.issue.as_deref(), Some("wk-1"));
        assert_eq!(
            (r.issue_type.as_deref(), r.priority),
            (Some("bug"), Some(1))
        );
        assert_eq!(r.labels, ["lane:cheap"]);
        assert!(!r.first_pass);
        assert_eq!(r.spend.as_ref().map(|s| s.calls), Some(3));
        // Two models as main agent is an escalation; a subagent on a third isn't counted.
        assert!(r.escalated);
        assert_eq!(r.claim_to_merge_minutes, None);
        assert!(r.no_claim.is_some());
        let none = outcomes(
            root,
            &[change],
            &[],
            &issues,
            &Beads::default(),
            &HashMap::new(),
        );
        assert!(none[0].spend.is_none() && none[0].no_spend.is_some());
    }

    #[test]
    fn outcomes_carry_ci_times_and_box_ended_runs_apart_from_first_pass() {
        let clean = Change {
            branch: "agent/wk-1-box".into(),
            at: "2026-12-09T10:00:00Z".into(),
            ci_box_ended_runs: 1,
            ci_box_ended_minutes: Some(2.0),
            ci_error_runs: 1,
            ci_error_minutes: None,
            ci_error_untimed_runs: 1,
            ..Change::default()
        };
        let failed = Change {
            branch: "agent/wk-2-fail".into(),
            at: "2026-12-09T11:00:00Z".into(),
            ci_failed_runs: 1,
            ci_failed_minutes: None,
            ci_failed_untimed_runs: 1,
            ..Change::default()
        };
        let rows = outcomes(
            Path::new("/nonexistent"),
            &[clean, failed],
            &[],
            &HashMap::new(),
            &Beads::default(),
            &HashMap::new(),
        );
        assert!(rows[0].first_pass);
        assert!(!rows[1].first_pass);
        assert_eq!(rows[0].ci_box_ended_runs, 1);
        assert_eq!(rows[0].ci_box_ended_minutes, Some(2.0));
        assert_eq!(rows[0].ci_error_minutes, None);
        assert_eq!(rows[0].ci_error_untimed_runs, 1);
        assert_eq!(rows[1].ci_failed_minutes, None);
        assert_eq!(rows[1].ci_failed_untimed_runs, 1);
        let json = serde_json::to_value(&rows[1]).unwrap();
        assert!(json["ci_failed_minutes"].is_null());
        assert!(json["ci_box_ended_minutes"].is_null());
        assert_eq!(json["ci_failed_untimed_runs"], 1);
        assert_eq!(json["ci_box_ended_runs"], 0);
    }

    #[test]
    fn claim_to_merge_uses_the_tracker_else_the_first_ci_run() {
        let change = Change {
            branch: "agent/wk-1-fix".into(),
            at: "2026-12-09T10:00:00Z".into(),
            opened: Some("2026-12-09T09:00:00Z".into()),
            queue_drops: vec![crate::mine::waste::QueueDrop {
                at: "2026-12-09T09:30:00Z".into(),
                kind: "ci".into(),
            }],
            broke_main: 1,
            ..Change::default()
        };
        let claimed =
            issues(&serde_json::json!([{"id":"wk-1","claimed_at":"2026-12-09T06:00:00Z"}]));
        let root = Path::new("/nonexistent");
        let beads = Beads::default();
        let with = &outcomes(
            root,
            std::slice::from_ref(&change),
            &[],
            &claimed,
            &beads,
            &HashMap::new(),
        )[0];
        assert_eq!(
            (with.claimed_from, with.claim_to_merge_minutes),
            (Some("tracker"), Some(240.0))
        );
        assert_eq!((with.queue_drops, with.broke_main), (1, 1));
        let without = &outcomes(
            root,
            &[change],
            &[],
            &Default::default(),
            &beads,
            &HashMap::new(),
        )[0];
        assert_eq!(
            (without.claimed_from, without.claim_to_merge_minutes),
            (Some("first_ci_run"), Some(60.0))
        );
    }

    /// A repository where `src/a.rs` grows in a second commit.
    fn grown_repo() -> (std::path::PathBuf, String, String) {
        let dir = std::env::temp_dir().join(format!("fp-outcomes-base-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-q"]);
        std::fs::write(dir.join("src/a.rs"), "pub fn a() -> u32 {\n    1\n}\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "base"]);
        let base = git(&["rev-parse", "HEAD"]);
        let mut grown = String::from("pub fn a() -> u32 {\n    1\n}\n");
        for i in 0..20 {
            grown += &format!(
                "pub fn f{i}(x: u32) -> u32 {{\n    if x > {i} {{ x + {i} }} else {{ x }}\n}}\n"
            );
        }
        std::fs::write(dir.join("src/a.rs"), grown).unwrap();
        git(&["commit", "-qam", "head"]);
        let head = git(&["rev-parse", "HEAD"]);
        (dir, base, head)
    }

    #[test]
    fn metrics_are_those_of_the_base_not_the_head() {
        let _serial = crate::scratch::TEST_SCRATCH_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (dir, base, head) = grown_repo();
        let change = |previous_main: &str, merged: &str| Change {
            branch: "agent/wk-1-x".into(),
            previous_main: previous_main.into(),
            merged: merged.into(),
            files: vec!["src/a.rs".into()],
            ..Change::default()
        };
        // Forward: measured at `base`. Reversed (a change from head back to base): at `head`.
        let forward = base_metrics(&dir, &[change(&base, &head)]);
        let reverse = base_metrics(&dir, &[change(&head, &base)]);
        let _ = std::fs::remove_dir_all(&dir);
        let (f, r) = (&forward[&head].0, &reverse[&base].0);
        assert_eq!(forward[&head].1.keys().collect::<Vec<_>>(), ["src/a.rs"]);
        assert_eq!(
            (f["code_files_changed"], r["code_files_changed"]),
            (1.0, 1.0)
        );
        assert!(
            f["size_max"] > 0.0 && f["size_max"] < r["size_max"],
            "{f:?} {r:?}"
        );
        // Rows carry them, and say why when there are none.
        let rows = outcomes(
            &dir,
            &[change(&base, &head)],
            &[],
            &HashMap::new(),
            &Beads::default(),
            &forward,
        );
        assert_eq!(rows[0].base_metrics.as_ref(), Some(f));
        assert!(rows[0].no_base_metrics.is_none());
        let rows = outcomes(
            &dir,
            &[change(&base, &head)],
            &[],
            &HashMap::new(),
            &Beads::default(),
            &HashMap::new(),
        );
        assert!(rows[0].base_metrics.is_none() && rows[0].no_base_metrics.is_some());
    }

    #[test]
    fn into_db_replaces_rows_rather_than_duplicating() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        let row = |branch: &str, merged: &str, at: &str| Outcome {
            branch: branch.into(),
            merged: merged.into(),
            merged_at: at.into(),
            queue_drops: 1,
            ..Outcome::default()
        };
        let count = |c: &rusqlite::Connection| -> i64 {
            c.query_row("SELECT count(*) FROM outcomes", [], |r| r.get(0))
                .unwrap()
        };
        let week = [
            row("agent/a", "aaa", "2026-12-08T10:00:00Z"),
            row("agent/b", "bbb", "2026-12-09T10:00:00Z"),
        ];
        let other = row("agent/c", "ccc", "2026-12-20T10:00:00Z");
        into_db(
            &mut conn,
            "r",
            &[week[0].clone(), week[1].clone(), other],
            None,
            None,
        )
        .unwrap();
        // The week again, one row gone (rederived differently): its old row goes, others stay.
        for _ in 0..2 {
            into_db(
                &mut conn,
                "r",
                &week[..1],
                Some("2026-12-07"),
                Some("2026-12-14"),
            )
            .unwrap();
            assert_eq!(count(&conn), 2);
        }
        let json: String = conn
            .query_row("SELECT row FROM outcomes WHERE merged = 'aaa'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(json.contains("\"queue_drops\":1"));
        // Another repository's rows are untouched.
        into_db(&mut conn, "other", &week[..1], None, None).unwrap();
        into_db(&mut conn, "r", &[], None, None).unwrap();
        assert_eq!(count(&conn), 1);
    }

    #[test]
    fn diff_settings_and_header_like_lines_do_not_change_what_a_change_measures() {
        let _serial = crate::scratch::TEST_SCRATCH_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let repo = crate::diff_text::scratch::Repo::new("outcomes");
        let change = Change {
            merged: repo.git(&["rev-parse", "HEAD"]),
            previous_main: repo.git(&["rev-parse", "HEAD~"]),
            ..Change::default()
        };
        repo.unusual_settings();
        let got = base_metrics(repo.path(), std::slice::from_ref(&change));
        let values = &got[&change.merged].0;
        assert_eq!(values["patch_files"], 2.0);
        assert_eq!(values["patch_lines"], 7.0);
    }
}
