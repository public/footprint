//! `fp validate`: a walk-forward check that fp's verdicts predict outcomes (fp-7ow.10).
//!
//! The question: on changes fp has not seen, do the ones it says *consider refactoring first*
//! get fixed later more often than the ones it says are *fine*? Each month of the repository's
//! first-parent history is judged with a calibration as of the month's start — only changes
//! before it, and only fixes committed before it, so a fix made in or after the month can never
//! reach the calibration that predicts that month. Every change in the month gets the verdict
//! `fp review --base <parent>` would give it with that calibration (and the default `[decide]`
//! purposes), and its outcome is whether a later fix within the window blamed it, judged with
//! the whole history: the fixes after the month are the label, not an input.
//!
//! Each month is run three ways: the research priors alone, the repository's own history
//! (calibration) alone, and the two combined (today's verdict).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::calibrate::{MIN_CHANGES, Measured, Options as CalOptions, Window};
use crate::overview::Purpose;
use crate::{priors, review};

/// The findings `fp review` reports for a change, which `fp validate` follows.
pub const KINDS: &[&str] = &[
    "swallowed_errors",
    "config_gates",
    "external_io",
    "paired_state",
    "complex_function",
];

/// Fewer changes than this in a month and the report flags it (pooled into the total).
pub const MIN_MONTH_CHANGES: usize = 20;

/// The verdict `fp review` gives a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Consider,
    Fine,
}

impl Verdict {
    pub fn name(self) -> &'static str {
        match self {
            Verdict::Consider => "consider",
            Verdict::Fine => "fine",
        }
    }
}

/// The three ways a month's verdicts are made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// The research priors alone.
    Research,
    /// The repository's own history (calibration) alone.
    Calibration,
    /// The two combined: fp's verdict today.
    Combined,
}

/// A value per mode, in JSON `{"research": …, "calibration": …, "combined": …}`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PerMode<T> {
    pub research: T,
    pub calibration: T,
    pub combined: T,
}

impl<T> PerMode<T> {
    pub fn get(&self, mode: Mode) -> &T {
        match mode {
            Mode::Research => &self.research,
            Mode::Calibration => &self.calibration,
            Mode::Combined => &self.combined,
        }
    }

    pub fn get_mut(&mut self, mode: Mode) -> &mut T {
        match mode {
            Mode::Research => &mut self.research,
            Mode::Calibration => &mut self.calibration,
            Mode::Combined => &mut self.combined,
        }
    }
}

/// What to validate.
#[derive(Clone, Debug)]
pub struct Options {
    /// The first month (`YYYY-MM`) to validate; `None`: the oldest month of the history measured.
    pub from: Option<String>,
    /// The last month (`YYYY-MM`) to validate; `None`: HEAD's month.
    pub to: Option<String>,
    /// How many changes on the default branch to walk (newest first), and the most a month's
    /// calibration may rest on.
    pub max_changes: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            from: None,
            to: None,
            max_changes: 1000,
        }
    }
}

/// One finding that fired on a change, and what each mode made of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FindingRow {
    pub kind: String,
    /// Whether it decided the verdict in each mode.
    pub decides: PerMode<bool>,
    /// The strength each mode gave it that month (`None` where that mode had no number).
    pub strength: PerMode<Option<f64>>,
}

/// One validated change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChangeRow {
    pub change: String,
    pub month: String,
    /// Author time, Unix seconds.
    pub time: i64,
    /// A fix within the month's window blamed one of its commits, judged with the whole history.
    pub fixed_later: bool,
    pub verdict: PerMode<Verdict>,
    /// The findings `fp review` reported for it.
    pub findings: Vec<FindingRow>,
    /// The strength each mode gave each finding kind that month (whether it fired or not): the
    /// score whose AUC the report gives.
    pub strengths: PerMode<BTreeMap<String, Option<f64>>>,
}

/// A group's later-fix rate, with a Wilson 95% interval.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rate {
    pub changes: usize,
    pub fixed: usize,
    pub rate: f64,
    /// Wilson 95% interval.
    pub ci: [f64; 2],
}

impl Rate {
    fn of(pairs: impl IntoIterator<Item = (bool, bool)>) -> Rate {
        let (mut changes, mut fixed) = (0, 0);
        for (in_group, is_fixed) in pairs {
            if in_group {
                changes += 1;
                fixed += usize::from(is_fixed);
            }
        }
        Rate {
            changes,
            fixed,
            rate: if changes == 0 {
                0.0
            } else {
                fixed as f64 / changes as f64
            },
            ci: wilson(fixed, changes),
        }
    }
}

/// Per finding: its later-fix rate where it fired and where it didn't, and the AUC of its
/// strength as a score of being fixed later.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FindingStats {
    /// Changes the finding fired on.
    pub with: Rate,
    /// Changes it didn't fire on.
    pub without: Rate,
    /// The probability that a fixed change scored higher than an unfixed one (ties count half),
    /// a change scoring the finding's strength that month where it fired and 0 where it
    /// didn't; `None` without both kinds of change or with no score.
    pub auc: Option<f64>,
}

/// One mode's verdicts and findings over a period.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModeStats {
    /// Changes the verdict said *consider refactoring first*.
    pub consider: Rate,
    /// Changes it said are fine.
    pub fine: Rate,
    /// CONSIDER's later-fix rate over FINE's (`None` when FINE's is zero or there are none).
    pub ratio: Option<f64>,
    pub findings: BTreeMap<String, FindingStats>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub modes: PerMode<ModeStats>,
}

/// One month validated.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Month {
    /// `YYYY-MM`.
    pub month: String,
    /// The window its calibration chose, in days.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_days: Option<f64>,
    /// Changes and later fixes the month's calibration (before the month started) rested on.
    pub calibration_changes: usize,
    pub calibration_fixed: usize,
    /// Fewer than 20 changes: pooled into the total, flagged here.
    pub flagged: bool,
    pub stats: Stats,
}

/// A month that couldn't be validated.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Skipped {
    pub month: String,
    pub why: String,
}

/// The total over every validated change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Total {
    pub changes: usize,
    /// The months under 20 changes, pooled in here and flagged.
    pub flagged_months: Vec<String>,
    pub stats: Stats,
}

/// The whole walk-forward report.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// The commit the repository's history ended at.
    pub head: String,
    pub months: Vec<Month>,
    pub skipped: Vec<Skipped>,
    pub total: Total,
    /// Every validated change, for redoing the statistics.
    pub changes: Vec<ChangeRow>,
}

/// Walk the repository's first-parent history month by month and validate `fp review`'s
/// verdicts against later fixes, as docs/validate.md (README) says.
pub fn validate(
    repo: &Path,
    options: &Options,
    mut progress: impl FnMut(&str, usize, usize),
) -> Result<Report> {
    let config = crate::config::Config::load(repo, None)?;
    let tests = crate::testcode::TestRules::new(&config.tests)?;
    let purposes = &crate::config::Decide::default().purposes;
    let measured = Measured::load(
        repo,
        options.max_changes,
        CalOptions::default().max_files,
        &mut progress,
    )?;
    let cal_options = CalOptions {
        max_changes: options.max_changes,
        window: Window::Auto,
        ..CalOptions::default()
    };
    // The repository's top-1% branches, as `fp review` takes it today.
    let complex = {
        let project = crate::project::Project::load(
            &[repo.to_path_buf()],
            &crate::project::Options {
                history: false,
                agents_db: None,
                ..crate::project::Options::default()
            },
        )?;
        review::complex_threshold(&project)
    };

    let head_month = month_of(measured.head_time);
    let from = options
        .from
        .clone()
        .or_else(|| measured.changes.first().map(|c| month_of(c.time)))
        .unwrap_or_else(|| head_month.clone());
    let to = options.to.clone().unwrap_or_else(|| head_month.clone());
    for month in [&from, &to] {
        ensure_month(month)?;
    }
    if month_start(&from) > month_start(&to) {
        anyhow::bail!("--from {from} is after --to {to}");
    }

    let mut months = Vec::new();
    let mut skipped = Vec::new();
    let mut changes: Vec<ChangeRow> = Vec::new();
    let mut month_names = Vec::new();
    let mut m = from.clone();
    while month_start(&m) <= month_start(&to) {
        month_names.push(m.clone());
        m = next_month(&m);
    }
    for (i, month) in month_names.iter().enumerate() {
        progress("validating", i + 1, month_names.len());
        let start = month_start(month);
        let end = next_month(month);
        let end = month_start(&end);
        let as_of = measured.as_of(Some(start), &cal_options);
        let Some(cal) = as_of.calibration else {
            skipped.push(Skipped {
                month: month.clone(),
                why: format!(
                    "only {} changes before it to calibrate from (needs {MIN_CHANGES})",
                    as_of.rows.len()
                ),
            });
            continue;
        };
        let window = cal.window_days;
        let mut rows = Vec::new();
        for change in &measured.changes {
            if change.time < start || change.time >= end {
                continue;
            }
            // A change younger than the window hasn't had its time to be fixed.
            if !observed(change.time, measured.head_time, window) {
                continue;
            }
            let changed = changed_files(repo, &change.parent, &change.commit)?;
            let added = review::added_of(repo, &tests, complex, &changed);
            let fixed_later = measured.fixed_within(change, window);
            rows.push(change_row(
                change,
                month,
                &added,
                &cal,
                purposes,
                fixed_later,
            ));
        }
        let row_refs: Vec<&ChangeRow> = rows.iter().collect();
        let stats = stats(&row_refs, KINDS);
        let flagged = rows.len() < MIN_MONTH_CHANGES;
        months.push(Month {
            month: month.clone(),
            window_days: window,
            calibration_changes: cal.changes,
            calibration_fixed: cal.later_fixed,
            flagged,
            stats,
        });
        changes.extend(rows);
    }
    let refs: Vec<&ChangeRow> = changes.iter().collect();
    let total = Total {
        changes: refs.len(),
        flagged_months: months
            .iter()
            .filter(|m| m.flagged)
            .map(|m| m.month.clone())
            .collect(),
        stats: stats(&refs, KINDS),
    };
    Ok(Report {
        head: measured.head,
        months,
        skipped,
        total,
        changes,
    })
}

/// One change's verdict under each mode, and the findings `fp review` reported for it.
fn change_row(
    change: &crate::calibrate::MeasuredChange,
    month: &str,
    added: &[review::Added],
    cal: &crate::calibrate::Calibration,
    purposes: &[Purpose],
    fixed_later: bool,
) -> ChangeRow {
    let decides = |kind: &str, mode: Mode| match mode {
        Mode::Research => priors::decides_in(kind, purposes, None),
        Mode::Calibration => priors::here_confident(kind, Some(cal)),
        Mode::Combined => priors::decides_in(kind, purposes, Some(cal)),
    };
    let strength = |kind: &str, mode: Mode| match mode {
        Mode::Research => priors::purpose_in(kind, Purpose::Rework, None).map(|s| s.mean),
        Mode::Calibration => cal.get(kind).map(|l| l.estimate),
        Mode::Combined => priors::purpose_in(kind, Purpose::Rework, Some(cal)).map(|s| s.mean),
    };
    // The kinds that fired on this change, once each.
    let fired: BTreeSet<&str> = added.iter().map(|a| a.kind).collect();
    let verdict_of = |mode: Mode| {
        if added.iter().any(|a| a.decides && decides(a.kind, mode)) {
            Verdict::Consider
        } else {
            Verdict::Fine
        }
    };
    let mut strengths = PerMode::default();
    for mode in [Mode::Research, Mode::Calibration, Mode::Combined] {
        let per: BTreeMap<String, Option<f64>> = KINDS
            .iter()
            .map(|&kind| (kind.to_owned(), strength(kind, mode)))
            .collect();
        *strengths.get_mut(mode) = per;
    }
    let findings = fired
        .iter()
        .map(|&kind| FindingRow {
            kind: kind.to_owned(),
            decides: PerMode {
                research: decides(kind, Mode::Research),
                calibration: decides(kind, Mode::Calibration),
                combined: decides(kind, Mode::Combined),
            },
            strength: PerMode {
                research: strength(kind, Mode::Research),
                calibration: strength(kind, Mode::Calibration),
                combined: strength(kind, Mode::Combined),
            },
        })
        .collect();
    ChangeRow {
        change: change.commit.clone(),
        month: month.to_owned(),
        time: change.time,
        fixed_later,
        verdict: PerMode {
            research: verdict_of(Mode::Research),
            calibration: verdict_of(Mode::Calibration),
            combined: verdict_of(Mode::Combined),
        },
        findings,
        strengths,
    }
}

/// The verdicts' and findings' statistics over `rows`.
fn stats(rows: &[&ChangeRow], kinds: &[&str]) -> Stats {
    let mode_stats = |mode: Mode| {
        let pairs = |want_consider: bool| {
            rows.iter().map(move |r| {
                (
                    (*r.verdict.get(mode) == Verdict::Consider) == want_consider,
                    r.fixed_later,
                )
            })
        };
        let consider = Rate::of(pairs(true));
        let fine = Rate::of(pairs(false));
        let ratio = (fine.rate > 0.0).then(|| consider.rate / fine.rate);
        let findings = kinds
            .iter()
            .map(|&kind| {
                let has = |r: &&ChangeRow| r.findings.iter().any(|f| f.kind == kind);
                let with = Rate::of(rows.iter().map(|r| (has(r), r.fixed_later)));
                let without = Rate::of(rows.iter().map(|r| (!has(r), r.fixed_later)));
                // A change scored its month's strength for the finding where it fired, 0
                // where it didn't: strength alone is the same for every change of a month.
                let scores: Vec<(f64, bool)> = rows
                    .iter()
                    .filter_map(|r| {
                        let s = r.strengths.get(mode).get(kind).copied().flatten()?;
                        Some((if has(r) { s } else { 0.0 }, r.fixed_later))
                    })
                    .collect();
                (
                    kind.to_owned(),
                    FindingStats {
                        with,
                        without,
                        auc: auc(&scores),
                    },
                )
            })
            .collect();
        ModeStats {
            consider,
            fine,
            ratio,
            findings,
        }
    };
    Stats {
        modes: PerMode {
            research: mode_stats(Mode::Research),
            calibration: mode_stats(Mode::Calibration),
            combined: mode_stats(Mode::Combined),
        },
    }
}

/// Wilson's 95% interval for `fixed` out of `n`.
fn wilson(fixed: usize, n: usize) -> [f64; 2] {
    if n == 0 {
        return [0.0, 0.0];
    }
    let z = 1.96;
    let n = n as f64;
    let p = fixed as f64 / n;
    let denom = 1.0 + z * z / n;
    let centre = (p + z * z / (2.0 * n)) / denom;
    let half = z * (p * (1.0 - p) / n + z * z / (4.0 * n * n)).sqrt() / denom;
    [(centre - half).max(0.0), (centre + half).min(1.0)]
}

/// The probability that a fixed change's score is above an unfixed one's; ties count half.
fn auc(scores: &[(f64, bool)]) -> Option<f64> {
    let fixed: Vec<f64> = scores.iter().filter(|(_, f)| *f).map(|(s, _)| *s).collect();
    let unfixed: Vec<f64> = scores
        .iter()
        .filter(|(_, f)| !*f)
        .map(|(s, _)| *s)
        .collect();
    if fixed.is_empty() || unfixed.is_empty() {
        return None;
    }
    let mut wins = 0.0;
    for a in &fixed {
        for b in &unfixed {
            wins += if a > b {
                1.0
            } else if a == b {
                0.5
            } else {
                0.0
            };
        }
    }
    Some(wins / (fixed.len() as f64 * unfixed.len() as f64))
}

/// A change's changed code files, each as `(name, before, after)` for `fp review`'s rules:
/// `before` at `parent`, `after` at `commit` (`None` when the file isn't there).
fn changed_files(repo: &Path, parent: &str, commit: &str) -> Result<Vec<review::ChangedFile>> {
    let names = git(
        repo,
        &["diff", "--name-only", "--no-renames", parent, commit],
    )?;
    let mut out = Vec::new();
    let names: BTreeSet<String> = String::from_utf8_lossy(&names)
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
    for name in names {
        if crate::lang::Language::of(Path::new(&name)).is_none() {
            continue;
        }
        let before = git(repo, &["show", &format!("{parent}:{name}")]).ok();
        let after = git(repo, &["show", &format!("{commit}:{name}")]).ok();
        out.push((name, before, after));
    }
    Ok(out)
}

fn git(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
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

/// Whether a change made at `time` had the whole window to be fixed by `head_time`.
fn observed(time: i64, head_time: i64, window_days: Option<f64>) -> bool {
    window_days.is_none_or(|w| (head_time - time) as f64 / 86_400.0 >= w)
}

/// `YYYY-MM` for a Unix time.
pub fn month_of(t: i64) -> String {
    let (y, m, _) = civil(t);
    format!("{y:04}-{m:02}")
}

/// Unix seconds at the start of `month` (`YYYY-MM`).
pub fn month_start(month: &str) -> i64 {
    let (y, m) = parse_month(month).unwrap_or((1970, 1));
    days_from_civil(y, m, 1) * 86_400
}

fn next_month(month: &str) -> String {
    let (y, m) = parse_month(month).unwrap_or((1970, 1));
    if m == 12 {
        format!("{:04}-01", y + 1)
    } else {
        format!("{y:04}-{:02}", m + 1)
    }
}

fn parse_month(month: &str) -> Option<(i64, i64)> {
    let (y, m) = month.split_once('-')?;
    let y: i64 = y.parse().ok()?;
    let m: i64 = m.parse().ok()?;
    ((1..=12).contains(&m) && y >= 1970).then_some((y, m))
}

fn ensure_month(month: &str) -> Result<()> {
    if parse_month(month).is_none() {
        anyhow::bail!("{month}: not a month, YYYY-MM");
    }
    Ok(())
}

/// Days from 1970-01-01 to a civil date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date `(year, month, day)` of a Unix time, in UTC.
fn civil(t: i64) -> (i64, i64, i64) {
    let days = t.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + i64::from(m <= 2), m, d)
}

/// The report as text: a short table per month and for the total, then the findings.
pub fn text(r: &Report) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "fp validate: {} months validated, {} changes, {} flagged (*), head {}",
        r.months.len(),
        r.total.changes,
        r.total.flagged_months.len(),
        &r.head[..r.head.len().min(7)]
    );
    if r.total.flagged_months.is_empty() {
        let _ = writeln!(out);
    } else {
        let _ = writeln!(
            out,
            "* fewer than {MIN_MONTH_CHANGES} changes: pooled into the total\n"
        );
    }
    let _ = writeln!(
        out,
        "{:<9} {:>7} {:<12} {:>7} {:>12} {:>12}  {:>10} {:>10}  {:>5}",
        "month", "window", "mode", "changes", "consider", "fine", "consider %", "fine %", "ratio"
    );
    let row =
        |out: &mut String, label: &str, window: &str, stars: &str, changes: usize, s: &Stats| {
            let pct = |r: &Rate| {
                format!(
                    "{:.0}% [{:.0}, {:.0}]",
                    100.0 * r.rate,
                    100.0 * r.ci[0],
                    100.0 * r.ci[1]
                )
            };
            for (i, (name, m)) in [
                ("research", &s.modes.research),
                ("calibration", &s.modes.calibration),
                ("combined", &s.modes.combined),
            ]
            .into_iter()
            .enumerate()
            {
                let _ = writeln!(
                    out,
                    "{:<9} {:>7} {:<12} {:>7} {:>12} {:>12}  {:>10} {:>10}  {:>5}",
                    if i == 0 {
                        format!("{label}{stars}")
                    } else {
                        String::new()
                    },
                    if i == 0 {
                        window.to_owned()
                    } else {
                        String::new()
                    },
                    name,
                    if i == 0 {
                        changes.to_string()
                    } else {
                        String::new()
                    },
                    format!("{}/{}", m.consider.fixed, m.consider.changes),
                    format!("{}/{}", m.fine.fixed, m.fine.changes),
                    pct(&m.consider),
                    pct(&m.fine),
                    m.ratio.map_or("-".to_owned(), |x| format!("{x:.2}")),
                );
            }
        };
    for m in &r.months {
        let window = m.window_days.map_or("-".to_owned(), |w| format!("{w:.1}d"));
        let n: usize =
            m.stats.modes.combined.consider.changes + m.stats.modes.combined.fine.changes;
        row(
            &mut out,
            &m.month,
            &window,
            if m.flagged { "*" } else { "" },
            n,
            &m.stats,
        );
    }
    let _ = writeln!(out);
    row(&mut out, "total", "", "", r.total.changes, &r.total.stats);
    for s in &r.skipped {
        let _ = writeln!(out, "skipped {}: {}", s.month, s.why);
    }
    // Per finding, over the whole total.
    let _ = writeln!(
        out,
        "\nper finding (total): later-fix rate where it fired and where it didn't, AUC of its strength"
    );
    let _ = writeln!(
        out,
        "{:<18} {:<12} {:>12} {:>12} {:>6}",
        "finding", "mode", "with it", "without it", "AUC"
    );
    for kind in KINDS {
        for (i, (name, s)) in [
            ("research", &r.total.stats.modes.research),
            ("calibration", &r.total.stats.modes.calibration),
            ("combined", &r.total.stats.modes.combined),
        ]
        .into_iter()
        .enumerate()
        {
            let Some(f) = s.findings.get(*kind) else {
                continue;
            };
            let rate = |x: &Rate| format!("{}/{} {:.0}%", x.fixed, x.changes, 100.0 * x.rate);
            let _ = writeln!(
                out,
                "{:<18} {:<12} {:>12} {:>12} {:>6}",
                if i == 0 { *kind } else { "" },
                name,
                rate(&f.with),
                rate(&f.without),
                f.auc.map_or("-".to_owned(), |a| format!("{a:.2}")),
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn months_and_times_round_trip() {
        assert_eq!(month_of(0), "1970-01");
        assert_eq!(month_of(1_767_225_600), "2026-01");
        assert_eq!(month_start("1970-01"), 0);
        assert_eq!(month_start("2026-01"), 1_767_225_600);
        assert_eq!(month_start("2026-12"), 1_767_225_600 + 334 * 86_400);
        assert_eq!(next_month("2026-12"), "2027-01");
        assert_eq!(next_month("2026-01"), "2026-02");
        assert_eq!(month_of(month_start("2024-02")), "2024-02");
        assert!(parse_month("2026-13").is_none());
        assert!(parse_month("soon").is_none());
    }

    #[test]
    fn wilson_intervals_bracket_the_rate() {
        let [lo, hi] = wilson(5, 10);
        assert!(lo < 0.5 && hi > 0.5, "{lo} {hi}");
        assert_eq!(wilson(0, 0), [0.0, 0.0]);
        let [lo, hi] = wilson(0, 100);
        assert_eq!(lo, 0.0);
        assert!(hi > 0.0 && hi < 0.05, "{hi}");
    }

    #[test]
    fn auc_is_one_for_a_perfect_score_and_half_for_ties() {
        let perfect = [(0.9, true), (0.8, true), (0.2, false), (0.1, false)];
        assert_eq!(auc(&perfect), Some(1.0));
        let backwards = [(0.1, true), (0.9, false)];
        assert_eq!(auc(&backwards), Some(0.0));
        let ties = [(0.5, true), (0.5, false)];
        assert_eq!(auc(&ties), Some(0.5));
        assert_eq!(auc(&[(0.5, false)]), None);
    }
}
