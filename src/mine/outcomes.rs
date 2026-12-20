//! One row per issue's branch that reached main: `fp mine outcomes`.
//!
//! What fp knows about the work (what agents spent on the branch, on which models) joined with
//! what the forge and the tracker know about how it went (`crate::mine::waste`'s reading of
//! CI, reviews, later bug fixes and reverts; the issue's type, priority and labels). Rows are
//! derived, never hand-written: run it again for the same answer.
//!
//! Not yet: branches that never merged (they need the forge's outcome history, microforge's
//! mf-em5; the command says they're left out); the code's metrics at the branch's base.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use super::waste::Change;
use crate::branches::{BranchActivity, ModelShare};
use crate::config::Beads;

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
    pub ci_failed_minutes: f64,
    pub ci_error_runs: usize,
    pub sent_back: usize,
    pub threads: usize,
    pub threads_dismissed: usize,
    /// Files whose lines it introduced a bug fix later changed.
    pub fixed_later: usize,
    pub reverted: bool,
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
    /// Merged with no CI failure on the code and never sent back.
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

/// A row for each change.
pub fn outcomes(
    root: &Path,
    changes: &[Change],
    activity: &[BranchActivity],
    issues: &HashMap<String, Issue>,
    beads: &Beads,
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
                ci_error_runs: c.ci_error_runs,
                sent_back: c.sent_back,
                threads: c.threads,
                threads_dismissed: c.threads_dismissed,
                fixed_later: c.fixed_later.len(),
                reverted: c.reverted,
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
        let none = outcomes(root, &[change], &[], &issues, &Beads::default());
        assert!(none[0].spend.is_none() && none[0].no_spend.is_some());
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
        let with = &outcomes(root, std::slice::from_ref(&change), &[], &claimed, &beads)[0];
        assert_eq!(
            (with.claimed_from, with.claim_to_merge_minutes),
            (Some("tracker"), Some(240.0))
        );
        assert_eq!((with.queue_drops, with.broke_main), (1, 1));
        let without = &outcomes(root, &[change], &[], &Default::default(), &beads)[0];
        assert_eq!(
            (without.claimed_from, without.claim_to_merge_minutes),
            (Some("first_ci_run"), Some(60.0))
        );
    }
}
