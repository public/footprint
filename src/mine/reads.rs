//! Does fp's graph predict what agents read? `fp mine reads`.
//!
//! For each task that changed files in a repository, the repository is measured at the commit
//! the task started from: the one its record names when the repository has it (a hook's
//! checkout, a benchmark's base commit), else its main branch as it stood when the task
//! started (`git rev-list --first-parent --before`). Then fp's
//! reading list for the files it changed is built: those files, what they depend on within
//! `hops` edges, and what depends on them directly (what `fp show` lists). Then:
//!
//! - **recall**: the share of the code files the task read that the list holds;
//! - **precision**: the share of the list the task read;
//! - **baseline**: the list's share of all code files, the recall reading at random would get;
//!   recall over baseline is the lift.
//!
//! Reads of files fp doesn't measure (docs, configuration) are counted apart. The same
//! snapshots give the cost correlations of `fp mine agents` with each file as the task found
//! it (history metrics excepted: a snapshot has none).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

use anyhow::Result;
use serde::Serialize;

use super::agents::{self, Cost, File, MetricResult};
use crate::db::TaskActivity;
use crate::project::{self, Project};

#[derive(Clone, Debug, Serialize)]
pub struct TaskResult {
    pub session: String,
    pub task: i64,
    pub commit: String,
    /// Code files it changed that the snapshot has.
    pub edited: usize,
    /// Code files it read.
    pub read: usize,
    /// Reads of files fp doesn't measure.
    pub read_other: usize,
    /// Files on the reading list.
    pub listed: usize,
    /// Code files read that the list holds, by part of the list.
    pub hit_edited: usize,
    pub hit_dependencies: usize,
    pub hit_dependents: usize,
    pub recall: Option<f64>,
    pub bytes_recall: Option<f64>,
    pub precision: Option<f64>,
    pub baseline: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReadsReport {
    pub repo: String,
    pub hops: usize,
    pub tasks: Vec<TaskResult>,
    /// Cost correlations with each changed file as the task found it.
    pub metrics: Vec<MetricResult>,
    /// Tasks left out: no commit the repository has and no start time with a commit before
    /// it, or nothing changed that the snapshot measures.
    pub skipped: usize,
    /// Which listed files tasks read, and how well orderings of the list put them first.
    pub ranking: super::ranking::Ranking,
    /// Expected read cost per change against what tasks read and how many turns they took.
    pub expected: Vec<ExpectedResult>,
}

/// One measure of what changing a file should cost, against what the tasks that changed it
/// read and how many turns they took: raw, and with the file's size and the number of files
/// the task changed controlled.
#[derive(Clone, Debug, Serialize)]
pub struct ExpectedResult {
    pub metric: &'static str,
    pub n: usize,
    pub with_read: Option<f64>,
    pub read_beyond_size_and_edits: Option<f64>,
    pub with_turns: Option<f64>,
    pub turns_beyond_size_and_edits: Option<f64>,
}

/// A changed file in one task, with its reading list, for the expected-cost test.
struct Change {
    task: usize,
    size: f64,
    reach: f64,
    read_bytes: f64,
    turns: f64,
    edits: f64,
    list: Vec<super::ranking::Candidate>,
}

/// The commit a task started from: its recorded commit when the repository has it, else
/// where the main branch was when it started.
fn start_commit(repo: &Path, t: &TaskActivity) -> Option<String> {
    if let Some(c) = t.commit.as_deref().filter(|c| has_commit(repo, c)) {
        return Some(c.to_owned());
    }
    t.at.as_deref().and_then(|at| commit_at(repo, at))
}

/// Whether `repo` has the commit `sha` (a full or abbreviated hex id, nothing else).
fn has_commit(repo: &Path, sha: &str) -> bool {
    !sha.is_empty()
        && sha.len() <= 64
        && sha.bytes().all(|b| b.is_ascii_hexdigit())
        && Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["cat-file", "-e"])
            .arg(format!("{sha}^{{commit}}"))
            .output()
            .is_ok_and(|o| o.status.success())
}

/// The commit `branch` (main, else master, else HEAD) was at, at time `at`.
fn commit_at(repo: &Path, at: &str) -> Option<String> {
    for branch in ["main", "master", "HEAD"] {
        let out = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["rev-list", "-1", "--first-parent"])
            .arg(format!("--before={at}"))
            .arg(branch)
            .output()
            .ok()?;
        let sha = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if out.status.success() && !sha.is_empty() {
            return Some(sha);
        }
    }
    None
}

pub fn analyse(
    repo: &Path,
    tasks: &[TaskActivity],
    exclude: &[String],
    hops: usize,
    mut progress: impl FnMut(usize, usize),
) -> Result<ReadsReport> {
    let mut by_commit: BTreeMap<String, Vec<&TaskActivity>> = BTreeMap::new();
    let mut skipped = 0;
    for t in tasks {
        match start_commit(repo, t) {
            Some(c) => by_commit.entry(c).or_default().push(t),
            None => skipped += 1,
        }
    }
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let scratch = std::env::temp_dir().join(format!(
        "fp-reads-{}-{}",
        std::process::id(),
        CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let mut results = Vec::new();
    let mut cost_rows_metrics: Vec<MetricResult> = Vec::new();
    // Rows for the cost correlations: kept per snapshot, since files borrow from it.
    let mut all_rows: Vec<(usize, Cost, Vec<Option<f64>>)> = Vec::new();
    let mut candidates = Vec::new();
    let mut changes: Vec<Change> = Vec::new();
    let total = by_commit.len();
    for (n, (commit, tasks)) in by_commit.iter().enumerate() {
        let tree = super::join::scratch_tree(&scratch);
        super::join::export(repo, commit, &tree)?;
        let loaded = Project::load(
            std::slice::from_ref(&tree),
            &project::Options {
                exclude: exclude.to_vec(),
                hops,
                history: false,
                agents_db: None,
                vendored: false,
                history_days: None,
                config: None,
                test_timings: None,
                cache: None,
                splits: false,
                clones: false,
                clone_tokens: false,
                quiet_unreadable: false,
            },
        );
        let _ = std::fs::remove_dir_all(&tree);
        let p = loaded?;
        let relative = crate::overview::relative_to(&p.base);
        let rel: Vec<String> = p
            .files
            .iter()
            .map(|f| relative(&f.path).unwrap_or_default())
            .collect();
        let index: HashMap<String, usize> = rel
            .iter()
            .enumerate()
            .filter(|(_, r)| !r.is_empty())
            .map(|(i, r)| (r.clone(), i))
            .collect();
        for t in tasks {
            match task_result(&p, &index, commit, t, hops) {
                Some(r) => {
                    // Cost rows: each changed code file, as this snapshot has it.
                    let read_bytes: u64 = t.read.iter().map(|(_, b)| b).sum();
                    let cost = Cost {
                        tasks: 1,
                        read_bytes: read_bytes as f64,
                        files_read: t.read.len() as f64,
                        files_edited: t.edited.len() as f64,
                        // Published runs' reads have no per-file re-read count here.
                        reread_bytes: 0.0,
                    };
                    for path in &t.edited {
                        if let Some(&i) = index.get(path)
                            && !p.files[i].is_test
                        {
                            let file = File {
                                m: &p.files[i],
                                g: &p.graph.files[i],
                                h: None,
                                s: p.selection.as_ref().and_then(|s| s.files[i].as_ref()),
                            };
                            all_rows.push((i, cost.clone(), agents::values(&file)));
                        }
                    }
                    let edited: BTreeSet<usize> = t
                        .edited
                        .iter()
                        .filter_map(|e| index.get(e).copied())
                        .collect();
                    let read: BTreeSet<usize> = t
                        .read
                        .iter()
                        .filter_map(|(r, _)| index.get(r).copied())
                        .collect();
                    for &e in &edited {
                        if p.files[e].is_test {
                            continue;
                        }
                        changes.push(Change {
                            task: results.len(),
                            size: p.files[e].code_tokens as f64,
                            reach: p.graph.files[e].reach_code_tokens as f64,
                            read_bytes: read_bytes as f64,
                            turns: t.turns as f64,
                            edits: t.edited.len() as f64,
                            list: super::ranking::candidates(
                                &p,
                                &rel,
                                results.len(),
                                &BTreeSet::from([e]),
                                &read,
                                hops,
                            ),
                        });
                    }
                    candidates.extend(super::ranking::candidates(
                        &p,
                        &rel,
                        results.len(),
                        &edited,
                        &read,
                        hops,
                    ));
                    results.push(r);
                }
                None => skipped += 1,
            }
        }
        progress(n + 1, total);
    }
    let _ = std::fs::remove_dir_all(&scratch);
    if !all_rows.is_empty() {
        cost_rows_metrics = agents::results_from_values(&all_rows);
    }
    Ok(ReadsReport {
        repo: repo
            .file_name()
            .map_or_else(|| ".".into(), |n| n.to_string_lossy().into_owned()),
        hops,
        tasks: results,
        metrics: cost_rows_metrics,
        skipped,
        ranking: super::ranking::analyse(&candidates),
        expected: expected(&changes, &candidates),
    })
}

/// Expected read cost per change (each listed neighbour's size times its chance of being
/// read, the chance learned from the other tasks), the plain size of the neighbourhood and
/// reach, each against what the tasks read and their turns.
fn expected(changes: &[Change], candidates: &[super::ranking::Candidate]) -> Vec<ExpectedResult> {
    use crate::stats::{partial_spearman, spearman};
    let tasks: BTreeSet<usize> = changes.iter().map(|c| c.task).collect();
    let models: HashMap<usize, super::ranking::Model> = tasks
        .iter()
        .map(|&t| {
            (
                t,
                super::ranking::model(candidates.iter().filter(|c| c.task != t)),
            )
        })
        .collect();
    let expected: Vec<f64> = changes
        .iter()
        .map(|c| {
            c.list
                .iter()
                .map(|n| super::ranking::probability(n, &models[&c.task]) * n.tokens as f64)
                .sum()
        })
        .collect();
    let neighbourhood: Vec<f64> = changes
        .iter()
        .map(|c| {
            c.list
                .iter()
                .filter(|n| !(n.hop == 2 && !n.dependent))
                .map(|n| n.tokens as f64)
                .sum()
        })
        .collect();
    let col = |get: fn(&Change) -> f64| changes.iter().map(get).collect::<Vec<f64>>();
    let (size, reach, read, turns, edits) = (
        col(|c| c.size),
        col(|c| c.reach),
        col(|c| c.read_bytes),
        col(|c| c.turns),
        col(|c| c.edits),
    );
    [
        ("expected_read_tokens", &expected),
        ("neighbourhood_tokens", &neighbourhood),
        ("reach_code_tokens", &reach),
        ("code_tokens (size)", &size),
    ]
    .into_iter()
    .map(|(metric, x)| {
        let controls: Vec<&[f64]> = if metric.starts_with("code_tokens") {
            vec![&edits]
        } else {
            vec![&size, &edits]
        };
        ExpectedResult {
            metric,
            n: x.len(),
            with_read: spearman(x, &read),
            read_beyond_size_and_edits: partial_spearman(x, &read, &controls),
            with_turns: spearman(x, &turns),
            turns_beyond_size_and_edits: partial_spearman(x, &turns, &controls),
        }
    })
    .collect()
}

fn task_result(
    p: &Project,
    index: &HashMap<String, usize>,
    commit: &str,
    t: &TaskActivity,
    hops: usize,
) -> Option<TaskResult> {
    let edited: BTreeSet<usize> = t
        .edited
        .iter()
        .filter_map(|e| index.get(e).copied())
        .collect();
    if edited.is_empty() {
        return None;
    }
    let mut dependencies = BTreeSet::new();
    let mut dependents = BTreeSet::new();
    for &e in &edited {
        dependencies.extend(p.graph.reach(e, hops));
        dependents.extend(p.graph.dependents(e));
    }
    let listed: BTreeSet<usize> = edited
        .iter()
        .chain(&dependencies)
        .chain(&dependents)
        .copied()
        .collect();
    let mut read = BTreeMap::new();
    let mut read_other = 0;
    for (path, bytes) in &t.read {
        match index.get(path) {
            Some(&i) => *read.entry(i).or_insert(0u64) += bytes,
            None => read_other += 1,
        }
    }
    let hit = |set: &BTreeSet<usize>| read.keys().filter(|i| set.contains(i)).count();
    let hits = hit(&listed);
    let bytes: u64 = read.values().sum();
    let hit_bytes: u64 = read
        .iter()
        .filter(|(i, _)| listed.contains(i))
        .map(|(_, b)| b)
        .sum();
    let ratio = |a: usize, b: usize| (b > 0).then(|| a as f64 / b as f64);
    Some(TaskResult {
        session: t.session.clone(),
        task: t.task,
        commit: commit.to_owned(),
        edited: edited.len(),
        read: read.len(),
        read_other,
        listed: listed.len(),
        hit_edited: hit(&edited),
        hit_dependencies: read
            .keys()
            .filter(|i| dependencies.contains(i) && !edited.contains(i))
            .count(),
        hit_dependents: read
            .keys()
            .filter(|i| dependents.contains(i) && !edited.contains(i) && !dependencies.contains(i))
            .count(),
        recall: ratio(hits, read.len()),
        bytes_recall: (bytes > 0).then(|| hit_bytes as f64 / bytes as f64),
        precision: ratio(hits, listed.len()),
        baseline: listed.len() as f64 / p.files.len().max(1) as f64,
    })
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    Some(if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    })
}

pub fn text(reports: &[ReadsReport]) -> String {
    let mut out = String::new();
    let pct = |v: Option<f64>| v.map_or_else(|| "-".to_owned(), |v| format!("{:.0}%", v * 100.0));
    for r in reports {
        let with_reads: Vec<&TaskResult> = r.tasks.iter().filter(|t| t.read > 0).collect();
        let med = |get: fn(&TaskResult) -> Option<f64>| {
            median(with_reads.iter().filter_map(|t| get(t)).collect())
        };
        let sum = |get: fn(&TaskResult) -> usize| with_reads.iter().map(|t| get(t)).sum::<usize>();
        let reads = sum(|t| t.read).max(1) as f64;
        let _ = writeln!(
            out,
            "{}: {} tasks that changed code ({} read code files; {} skipped), reading list = changed files + dependencies within {} hops + direct dependents",
            r.repo,
            r.tasks.len(),
            with_reads.len(),
            r.skipped,
            r.hops
        );
        let _ = writeln!(
            out,
            "  median per task: recall {} (by bytes {}), precision {}, random baseline {}, lift {}",
            pct(med(|t| t.recall)),
            pct(med(|t| t.bytes_recall)),
            pct(med(|t| t.precision)),
            pct(med(|t| Some(t.baseline))),
            med(|t| Some(t.recall? / t.baseline.max(1e-9)))
                .map_or_else(|| "-".to_owned(), |v| format!("{v:.1}x"))
        );
        let _ = writeln!(
            out,
            "  code files read, all tasks: {:.0}% the changed files, {:.0}% their dependencies, {:.0}% their dependents, {:.0}% elsewhere; plus {} reads of files fp doesn't measure",
            100.0 * sum(|t| t.hit_edited) as f64 / reads,
            100.0 * sum(|t| t.hit_dependencies) as f64 / reads,
            100.0 * sum(|t| t.hit_dependents) as f64 / reads,
            100.0
                * (reads
                    - (sum(|t| t.hit_edited)
                        + sum(|t| t.hit_dependencies)
                        + sum(|t| t.hit_dependents)) as f64)
                / reads,
            sum(|t| t.read_other)
        );
        if !r.expected.is_empty() {
            let n = r.expected[0].n;
            let _ = writeln!(
                out,
                "  expected cost per change ({n} changed-file rows; |ρ| under {:.2} is noise)\n    {:<24} {:>6} {:>18} {:>7} {:>19}",
                2.0 / (n.max(1) as f64).sqrt(),
                "measure",
                "~read",
                "read|size,edits",
                "~turns",
                "turns|size,edits"
            );
            let f = |v: Option<f64>| v.map_or_else(|| "-".to_owned(), |v| format!("{v:+.2}"));
            for e in &r.expected {
                let _ = writeln!(
                    out,
                    "    {:<24} {:>6} {:>18} {:>7} {:>19}",
                    e.metric,
                    f(e.with_read),
                    f(e.read_beyond_size_and_edits),
                    f(e.with_turns),
                    f(e.turns_beyond_size_and_edits)
                );
            }
        }
        super::ranking::text(&r.ranking, &mut out);
        if !r.metrics.is_empty() {
            let rows = r.metrics.first().map_or(0, |m| m.n);
            let _ = writeln!(
                out,
                "  cost correlations, each changed file as the task found it ({rows} file-task rows; |ρ| under {:.2} is noise):",
                2.0 / (rows.max(1) as f64).sqrt()
            );
            let mut ms: Vec<&MetricResult> = r.metrics.iter().filter(|m| m.n > 0).collect();
            ms.sort_by(|a, b| {
                let k = |m: &MetricResult| m.read_bytes_beyond_size_and_edits.map_or(0.0, f64::abs);
                k(b).total_cmp(&k(a))
            });
            let f = |v: Option<f64>| v.map_or_else(|| "    -".to_owned(), |v| format!("{v:+.2}"));
            for m in ms.iter().take(8) {
                let _ = writeln!(
                    out,
                    "    {:<26} read|size {}  files|size {}  read|size,edits {}",
                    m.metric,
                    f(m.read_bytes_beyond_size),
                    f(m.files_read_beyond_size),
                    f(m.read_bytes_beyond_size_and_edits)
                );
            }
        }
        let _ = writeln!(out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    #[test]
    fn a_recorded_commit_is_measured_over_the_start_time() {
        let repo = std::env::temp_dir().join(format!("fp-reads-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repo);
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        std::fs::write(repo.join("a.py"), "def a():\n    return 1\n").unwrap();
        std::fs::write(repo.join("b.py"), "from a import a\n").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "1"]);
        let first = git(&repo, &["rev-parse", "HEAD"]);
        std::fs::write(repo.join("c.py"), "x = 1\n").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "2"]);

        let task = |commit: Option<&str>, at: Option<&str>| TaskActivity {
            session: "s".into(),
            task: 0,
            at: at.map(str::to_owned),
            commit: commit.map(str::to_owned),
            edited: vec!["a.py".into()],
            read: vec![("b.py".into(), 10)],
            turns: 0,
        };
        let tasks = [
            // A benchmark's base commit, with no time at all.
            task(Some(&first), None),
            // A commit the repository doesn't have, and no time to fall back on.
            task(Some("0123456789abcdef0123456789abcdef01234567"), None),
            // Not a commit id: never handed to git.
            task(Some("--all"), None),
        ];
        let report = analyse(&repo, &tasks, &[], 2, |_, _| {}).unwrap();
        let _ = std::fs::remove_dir_all(&repo);
        assert_eq!(report.tasks.len(), 1);
        assert_eq!(report.skipped, 2);
        let t = &report.tasks[0];
        assert_eq!(t.commit, first);
        // The snapshot is the first commit's: two files, b.py depending on a.py.
        assert_eq!((t.edited, t.read, t.listed), (1, 1, 2));
        assert_eq!(t.recall, Some(1.0));
        assert_eq!(t.baseline, 1.0);
    }
}
