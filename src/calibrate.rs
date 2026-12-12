//! `fp calibrate`: each finding's strength in this repository, from its own history, to tune
//! the research priors (`priors`). The study the research notes ran on other projects, run on
//! this one: past changes on the default branch, the changed files measured at each change's
//! parent, which changes a later fix blamed (SZZ), and each finding's metric against being fixed
//! later beyond the change's code files, packages, lines and date.
//!
//! The result is committed to the repository (`footprint.calibration.json` at its root), so
//! everyone working on it shares it; fp combines it with the priors when it reads it.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::mine::tokens::{self, Task, TaskCode};

/// Where a repository's calibration lives, at its root.
pub const FILE: &str = "footprint.calibration.json";

/// One finding's strength in this repository.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Local {
    pub kind: String,
    /// What was measured, as `priors.toml` names it.
    pub metric: String,
    /// Partial correlation with being fixed later, beyond the controls.
    pub estimate: f64,
    /// Its standard error, about 1/sqrt(changes).
    pub se: f64,
}

/// A repository's calibration, as committed.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Calibration {
    /// The fp that measured it.
    pub fp: String,
    /// The commit its history ends at, and the dates of the first and last change in it.
    pub head: String,
    pub from: String,
    pub to: String,
    /// Changes measured, and how many a later fix blamed.
    pub changes: usize,
    pub later_fixed: usize,
    pub findings: Vec<Local>,
    /// The 75th percentile of new names (identifiers a change's files didn't use) per changed
    /// line, over its changes: what fp review compares a change with (research note 22).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_names_per_line_p75: Option<f64>,
}

impl Calibration {
    pub fn get(&self, kind: &str) -> Option<&Local> {
        self.findings.iter().find(|l| l.kind == kind)
    }
}

/// The calibration committed at `repo`'s root, if there is one fp can read.
pub fn load(repo: &Path) -> Option<Calibration> {
    let text = std::fs::read_to_string(repo.join(FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

/// How a finding's metric is read from a change's measures.
type Metric = fn(&TaskCode) -> f64;

/// A finding's metric, and the measures held besides the date. `wide_change` is the change's own
/// breadth, so its files aren't held.
fn metric_of(kind: &str) -> Option<(Metric, &'static [&'static str])> {
    const SIZE: &[&str] = &["code_files_changed", "modules_spanned", "patch_lines"];
    const NOT_FILES: &[&str] = &["modules_spanned", "patch_lines"];
    fn v(t: &TaskCode, k: &str) -> f64 {
        t.values.get(k).copied().unwrap_or(0.0)
    }
    Some(match kind {
        "swallowed_errors" => (|t| v(t, "swallowed"), SIZE),
        "complex_function" => (|t| v(t, "fn_cyclomatic_max"), SIZE),
        "config_gates" => (|t| v(t, "config_gates"), SIZE),
        "paired_state" => (|t| v(t, "paired_operations"), SIZE),
        "external_io" => (
            |t| v(t, "io_database") + v(t, "io_process") + v(t, "io_network") + v(t, "io_files"),
            SIZE,
        ),
        "wide_change" => (|t| v(t, "code_files_changed"), NOT_FILES),
        _ => return None,
    })
}

fn git(repo: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .context("running git")?;
    if !out.status.success() {
        bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Options for `calibrate`.
pub struct Options {
    /// The most recent changes to measure (older ones are left out).
    pub max_changes: usize,
    /// Changes touching more files than this are left out (sweeping changes).
    pub max_files: usize,
    /// Also write every change's measures, date and outcome here, one JSON line each, for
    /// research on metrics the priors don't cover.
    pub dump: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            max_changes: 1000,
            max_files: 300,
            dump: None,
        }
    }
}

/// The first-parent commits of HEAD, newest first, as (commit, parent, author time): a merge or
/// squash commit is a whole pull request, a commit on a linear history one change.
fn first_parent_changes(repo: &Path) -> Result<Vec<(String, String, i64)>> {
    let log = git(
        repo,
        &["log", "--first-parent", "--format=%H %P %at", "HEAD"],
    )?;
    Ok(log
        .lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.split(' ').collect();
            // A root commit has no parent.
            if parts.len() < 3 || parts[1].is_empty() {
                return None;
            }
            let time = parts.last()?.parse().ok()?;
            Some((parts[0].to_owned(), parts[1].to_owned(), time))
        })
        .collect())
}

/// For each commit a fix blamed (SZZ's most recent inducing commit per fix and file), the fixes.
fn fixes_by_inducing(
    repo: &Path,
    progress: &mut impl FnMut(&str, usize, usize),
) -> Result<BTreeMap<String, HashSet<String>>> {
    progress("reading history", 0, 0);
    let options = crate::mine::git::Options {
        max_files: 50,
        exclude: Vec::new(),
        log_args: Vec::new(),
    };
    let commits = crate::mine::git::mine(repo, &options)?;
    let inducing =
        crate::mine::szz::mine(repo, &commits, |d, of| progress("blaming fixes", d, of))?;
    let mut out: BTreeMap<String, HashSet<String>> = BTreeMap::new();
    for i in inducing.into_iter().filter(|i| i.most_recent) {
        out.entry(i.inducing).or_default().insert(i.fix);
    }
    Ok(out)
}

/// One change to measure: its task (diff at its parent), whether a later fix blamed it, and when.
struct Change {
    task: Task,
    fixed: bool,
    time: f64,
}

/// The change `commit` against `parent`, unless it touches no file fp reads or too many.
fn change(
    repo: &Path,
    (commit, parent, time): &(String, String, i64),
    fixes: &BTreeMap<String, HashSet<String>>,
    max_files: usize,
) -> Result<Option<Change>> {
    let files = git(repo, &["diff", "--name-only", parent, commit])?;
    let n = files.lines().count();
    let reads = |f: &str| crate::lang::Language::of(Path::new(f)).is_some();
    if n == 0 || n > max_files || !files.lines().any(reads) {
        return Ok(None);
    }
    // The change's own commits (one, or a merged branch's): fixed later if a fix outside them
    // blamed one.
    let own: HashSet<String> = git(repo, &["rev-list", &format!("{parent}..{commit}")])?
        .lines()
        .map(str::to_owned)
        .collect();
    let fixed = own.iter().any(|c| {
        fixes
            .get(c)
            .is_some_and(|fs| fs.iter().any(|f| !own.contains(f)))
    });
    Ok(Some(Change {
        task: Task {
            instance_id: commit.clone(),
            repo: "this".into(),
            base_commit: parent.clone(),
            patch: git(repo, &["diff", parent, commit])?,
        },
        fixed,
        time: *time as f64,
    }))
}

/// Each finding's partial correlation with being fixed later (`y`), over changes `rows` made at
/// `when`.
fn strengths(rows: &[&TaskCode], y: &[f64], when: &[f64]) -> Vec<Local> {
    let mut out = Vec::new();
    // Calibration measures this repository against later fixes only. priors.toml also holds
    // tokens, turns and review outcomes, which must not add duplicate rows here.
    for ((kind, outcome), prior) in crate::priors::all() {
        if outcome != "later_fixed" {
            continue;
        }
        let Some((get, controls)) = metric_of(kind) else {
            continue;
        };
        let x: Vec<f64> = rows.iter().map(|t| get(t)).collect();
        let mut held: Vec<Vec<f64>> = controls
            .iter()
            .map(|c| {
                rows.iter()
                    .map(|t| t.values.get(*c).copied().unwrap_or(0.0))
                    .collect()
            })
            .collect();
        held.push(when.to_vec());
        out.push(Local {
            kind: kind.clone(),
            metric: prior.metric.clone(),
            estimate: partial(&x, y, &held),
            se: 1.0 / (rows.len() as f64).sqrt(),
        });
    }
    out
}

/// Calibrate `repo` (its root): measure its recent changes and each finding's strength.
pub fn calibrate(
    repo: &Path,
    options: &Options,
    mut progress: impl FnMut(&str, usize, usize),
) -> Result<Calibration> {
    let head = git(repo, &["rev-parse", "HEAD"])?.trim().to_owned();
    let fixes = fixes_by_inducing(repo, &mut progress)?;
    let mut changes = Vec::new();
    for c in first_parent_changes(repo)? {
        if changes.len() >= options.max_changes {
            break;
        }
        changes.extend(change(repo, &c, &fixes, options.max_files)?);
    }
    let mut by_snapshot: BTreeMap<(String, String), Vec<&Task>> = BTreeMap::new();
    for c in &changes {
        by_snapshot
            .entry((c.task.repo.clone(), c.task.base_commit.clone()))
            .or_default()
            .push(&c.task);
    }
    let here = repo.to_path_buf();
    let (measured, _) = tokens::measure_snapshots(
        &by_snapshot,
        |_| Ok::<PathBuf, anyhow::Error>(here.clone()),
        &mut |d, of| progress("measuring", d, of),
    );
    let by_id: BTreeMap<&str, &Change> = changes
        .iter()
        .map(|c| (c.task.instance_id.as_str(), c))
        .collect();
    let rows: Vec<&TaskCode> = measured
        .iter()
        .filter(|t| t.values.get("code_files_changed").copied().unwrap_or(0.0) > 0.0)
        .collect();
    if rows.len() < 30 {
        bail!(
            "only {} changes with code to calibrate from: too few",
            rows.len()
        );
    }
    if let Some(path) = &options.dump {
        use std::io::Write;
        let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
        for t in &rows {
            let c = by_id[t.instance_id.as_str()];
            let row = serde_json::json!({"change": t.instance_id, "fixed_later": c.fixed, "time": c.time, "values": t.values});
            writeln!(f, "{row}")?;
        }
    }
    let y: Vec<f64> = rows
        .iter()
        .map(|t| f64::from(u8::from(by_id[t.instance_id.as_str()].fixed)))
        .collect();
    let when: Vec<f64> = rows
        .iter()
        .map(|t| by_id[t.instance_id.as_str()].time)
        .collect();
    let (lo, hi) = when
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), &t| (a.min(t), b.max(t)));
    Ok(Calibration {
        fp: env!("CARGO_PKG_VERSION").to_owned(),
        head,
        from: chrono_free_date(lo as i64),
        to: chrono_free_date(hi as i64),
        changes: rows.len(),
        later_fixed: y.iter().filter(|&&v| v > 0.0).count(),
        findings: strengths(&rows, &y, &when),
        new_names_per_line_p75: new_names_p75(&rows),
    })
}

/// The 75th percentile of new names per changed line over `rows`.
fn new_names_p75(rows: &[&TaskCode]) -> Option<f64> {
    let mut r: Vec<f64> = rows
        .iter()
        .filter_map(|t| {
            let lines = t.values.get("patch_lines").copied().filter(|&l| l > 0.0)?;
            Some(t.values.get("new_symbols").copied().unwrap_or(0.0) / lines)
        })
        .collect();
    r.sort_by(f64::total_cmp);
    r.get(r.len() * 3 / 4).copied()
}

/// A Unix time as a UTC date, `YYYY-MM-DD`.
fn chrono_free_date(t: i64) -> String {
    let days = t.div_euclid(86_400);
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", y + i64::from(m <= 2), m, d)
}

/// Ranks of `v` from 0 to 1, ties sharing their mean rank.
fn ranks(v: &[f64]) -> Vec<f64> {
    let mut idx: Vec<usize> = (0..v.len()).collect();
    idx.sort_by(|&a, &b| v[a].total_cmp(&v[b]));
    let mut out = vec![0.0; v.len()];
    let mut i = 0;
    while i < idx.len() {
        let mut j = i;
        while j + 1 < idx.len() && v[idx[j + 1]] == v[idx[i]] {
            j += 1;
        }
        let r = ((i + j) as f64 / 2.0 + 0.5) / v.len() as f64;
        for &k in &idx[i..=j] {
            out[k] = r;
        }
        i = j + 1;
    }
    out
}

/// `y` less its least-squares fit on `xs` (and an intercept).
fn residuals(y: &[f64], xs: &[Vec<f64>]) -> Vec<f64> {
    let n = y.len();
    let k = xs.len() + 1;
    let row = |i: usize| -> Vec<f64> {
        std::iter::once(1.0)
            .chain(xs.iter().map(|x| x[i]))
            .collect()
    };
    let mut a = vec![vec![0.0; k + 1]; k];
    for (i, yi) in y.iter().enumerate() {
        let r = row(i);
        for p in 0..k {
            for (q, rq) in r.iter().enumerate() {
                a[p][q] += r[p] * rq;
            }
            a[p][k] += r[p] * yi;
        }
    }
    // Gaussian elimination with partial pivoting; a column with no variance is left at zero.
    for c in 0..k {
        let p = (c..k)
            .max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))
            .unwrap_or(c);
        a.swap(c, p);
        if a[c][c].abs() < 1e-12 {
            continue;
        }
        for r in 0..k {
            if r != c {
                let f = a[r][c] / a[c][c];
                let pivot = a[c].clone();
                for (q, v) in a[r].iter_mut().enumerate().skip(c) {
                    *v -= f * pivot[q];
                }
            }
        }
    }
    let beta: Vec<f64> = (0..k)
        .map(|i| {
            if a[i][i].abs() < 1e-12 {
                0.0
            } else {
                a[i][k] / a[i][i]
            }
        })
        .collect();
    (0..n)
        .map(|i| y[i] - row(i).iter().zip(&beta).map(|(x, b)| x * b).sum::<f64>())
        .collect()
}

fn correlation(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len() as f64;
    let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
    let cov: f64 = a.iter().zip(b).map(|(x, y)| (x - ma) * (y - mb)).sum();
    let va: f64 = a.iter().map(|x| (x - ma).powi(2)).sum();
    let vb: f64 = b.iter().map(|y| (y - mb).powi(2)).sum();
    if va <= 0.0 || vb <= 0.0 {
        0.0
    } else {
        cov / (va * vb).sqrt()
    }
}

/// The partial rank correlation of `x` with `y` holding `held`: what the research notes report.
pub fn partial(x: &[f64], y: &[f64], held: &[Vec<f64>]) -> f64 {
    let held: Vec<Vec<f64>> = held.iter().map(|h| ranks(h)).collect();
    correlation(&residuals(&ranks(x), &held), &residuals(&ranks(y), &held))
}

/// Write `c` to `repo`'s calibration file.
pub fn write(repo: &Path, c: &Calibration) -> Result<PathBuf> {
    let file = repo.join(FILE);
    std::fs::write(&file, serde_json::to_string_pretty(c)? + "\n")?;
    Ok(file)
}

/// Why `c` no longer describes `repo`, if it doesn't: its commit isn't in HEAD's history any
/// more, or enough changes have landed since (100, or 30% as many as it measured, whichever is
/// more) that its numbers may have moved.
pub fn stale(repo: &Path, c: &Calibration) -> Option<String> {
    let since = git(
        repo,
        &[
            "rev-list",
            "--count",
            "--first-parent",
            &format!("{}..HEAD", c.head),
        ],
    );
    let Ok(since) = since else {
        return Some("its commit isn't in this history; run fp calibrate".into());
    };
    let since: usize = since.trim().parse().ok()?;
    let enough = (c.changes * 3 / 10).max(100);
    (since >= enough).then(|| format!("{since} changes since it was made; run fp calibrate"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_correlation_removes_what_the_controls_explain() {
        // y follows size; x follows size too, and nothing else: no effect beyond size.
        let size: Vec<f64> = (0..200).map(|i| i as f64).collect();
        let x: Vec<f64> = size.iter().map(|s| s * 2.0 + (s * 7.0).sin()).collect();
        let y: Vec<f64> = size.iter().map(|s| s + (s * 13.0).cos() * 3.0).collect();
        assert!(correlation(&ranks(&x), &ranks(&y)) > 0.9);
        assert!(partial(&x, &y, std::slice::from_ref(&size)).abs() < 0.2);
        // x carries something y follows beyond size.
        let extra: Vec<f64> = (0..200).map(|i| ((i * 37) % 11) as f64).collect();
        let y2: Vec<f64> = size.iter().zip(&extra).map(|(s, e)| s + 30.0 * e).collect();
        assert!(partial(&extra, &y2, &[size]) > 0.5);
    }

    #[test]
    fn dates_are_utc_days() {
        assert_eq!(chrono_free_date(0), "1970-01-01");
        assert_eq!(chrono_free_date(1_796_947_200), "2026-12-11");
    }

    #[test]
    fn calibration_uses_later_fixed_priors_only() {
        // Every metric metric_of knows, varying a little, so strengths() can measure each kind.
        let metrics = [
            "code_files_changed",
            "modules_spanned",
            "patch_lines",
            "swallowed",
            "fn_cyclomatic_max",
            "config_gates",
            "paired_operations",
            "io_database",
            "io_process",
            "io_network",
            "io_files",
        ];
        let rows: Vec<TaskCode> = (0..40)
            .map(|i| {
                let values = metrics
                    .iter()
                    .map(|&m| (m, ((i * 7 + m.len()) % 13) as f64))
                    .collect();
                TaskCode {
                    instance_id: i.to_string(),
                    values,
                }
            })
            .collect();
        let refs: Vec<&TaskCode> = rows.iter().collect();
        let y: Vec<f64> = (0..40).map(|i| f64::from(i % 2)).collect();
        let when: Vec<f64> = (0..40).map(|i| i as f64).collect();
        let out = strengths(&refs, &y, &when);

        let mut kinds: Vec<&str> = out.iter().map(|l| l.kind.as_str()).collect();
        let returned = kinds.len();
        kinds.sort_unstable();
        kinds.dedup();
        assert_eq!(returned, kinds.len(), "duplicate finding rows: {kinds:?}");
        let measured = crate::priors::all()
            .keys()
            .filter(|(kind, outcome)| outcome == "later_fixed" && metric_of(kind).is_some())
            .count();
        assert_eq!(returned, measured, "{kinds:?}");
        for local in &out {
            assert!(
                crate::priors::later_fixed(&local.kind).is_some(),
                "{} came from a non-later_fixed prior",
                local.kind
            );
        }
    }
}
