//! `fp validate`: a walk-forward check that fp's verdicts predict outcomes (fp-7ow.10).
//!
//! The question: on changes fp has not seen, do the ones it says *consider refactoring first*
//! get fixed later more often than the ones it says are *fine*? The repository's first-parent
//! history is walked a period at a time (a week, Monday 00:00 UTC to the next Monday, or a
//! calendar month), and each period is judged with a calibration as of its start — only changes
//! before it, and only fixes committed before it, so a fix made in or after the period can never
//! reach the calibration that predicts that period. Every change in the period gets the verdict
//! `fp review --base <parent>` would give it with that calibration (and the default `[decide]`
//! purposes), and its outcome is whether a later fix within the window blamed it, judged with
//! the whole history: the fixes after the period are the label, not an input.
//!
//! Each period is run three ways: the research priors alone, the repository's own history
//! (calibration) alone, and the two combined (today's verdict).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::calibrate::{
    DEFAULT_PER_WEEK, MIN_CHANGES, Measured, Options as CalOptions, Window, civil, days_from_civil,
    parse_day,
};
use crate::overview::Purpose;
use crate::scratch::{LazyScratch, ScratchDir};
use crate::{priors, review};

/// The findings `fp review` reports for a change, which `fp validate` follows.
pub const KINDS: &[&str] = &[
    "swallowed_errors",
    "config_gates",
    "external_io",
    "paired_state",
    "complex_function",
];

/// Fewer changes than this in a period and the report flags it (pooled into the total).
pub const MIN_PERIOD_CHANGES: usize = 20;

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

/// How wide each step of the walk is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Period {
    /// Monday 00:00 UTC to the next Monday; labelled by its Monday, `YYYY-MM-DD`.
    Week,
    /// A calendar month; labelled `YYYY-MM`.
    Month,
}

impl Period {
    pub fn parse(text: &str) -> Result<Period, String> {
        match text.trim() {
            "week" | "weeks" | "w" => Ok(Period::Week),
            "month" | "months" | "m" => Ok(Period::Month),
            other => Err(format!("{other}: a period is week or month")),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Period::Week => "week",
            Period::Month => "month",
        }
    }

    /// The start (Unix seconds) of the period `time` falls in.
    pub fn start_of(self, time: i64) -> i64 {
        match self {
            Period::Week => {
                let days = time.div_euclid(86_400);
                // 1970-01-01 was a Thursday: three days after a Monday.
                (days - (days + 3).rem_euclid(7)) * 86_400
            }
            Period::Month => {
                let (y, m, _) = civil(time);
                days_from_civil(y, m, 1) * 86_400
            }
        }
    }

    /// The start of the period after the one that starts at `start`.
    pub fn next(self, start: i64) -> i64 {
        match self {
            Period::Week => start + 7 * 86_400,
            Period::Month => {
                let (y, m, _) = civil(start);
                let (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
                days_from_civil(y, m, 1) * 86_400
            }
        }
    }

    /// The period's label: its start's date (`YYYY-MM-DD`) for a week, `YYYY-MM` for a month.
    pub fn label(self, start: i64) -> String {
        let (y, m, d) = civil(start);
        match self {
            Period::Week => format!("{y:04}-{m:02}-{d:02}"),
            Period::Month => format!("{y:04}-{m:02}"),
        }
    }

    /// The start of the period a `--from` or `--to` value names: `YYYY-MM-DD`, or `YYYY-MM`
    /// for that month's first day, taken to the start of the period it falls in.
    pub fn bound(self, text: &str) -> Result<i64, String> {
        let text = text.trim();
        let bad = || format!("{text}: not a date (YYYY-MM-DD, or YYYY-MM for a month)");
        let parts: Vec<&str> = text.split('-').collect();
        let num = |s: &str| s.parse::<i64>().map_err(|_| bad());
        let (y, m, d) = match parts.as_slice() {
            [y, m, d] => (num(y)?, num(m)?, num(d)?),
            [y, m] => (num(y)?, num(m)?, 1),
            _ => return Err(bad()),
        };
        if !(1..=12).contains(&m) || !(1..=31).contains(&d) || y < 1970 {
            return Err(bad());
        }
        let time = days_from_civil(y, m, d) * 86_400;
        if civil(time) != (y, m, d) {
            return Err(format!("{text}: no such date"));
        }
        Ok(self.start_of(time))
    }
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
    /// How wide each step of the walk is.
    pub period: Period,
    /// The first period to validate, as `YYYY-MM-DD` or `YYYY-MM`; `None`: the period the
    /// oldest change measured falls in.
    pub from: Option<String>,
    /// The last period to validate, as `YYYY-MM-DD` or `YYYY-MM`; `None`: the period HEAD
    /// falls in.
    pub to: Option<String>,
    /// Measure only the newest N first-parent changes instead of sampling the span per week
    /// (the old behaviour). `None`: sample `--since..HEAD` at `--per-week` changes a week.
    pub max_changes: Option<usize>,
    /// First day of the span to measure, `YYYY-MM-DD`; `None`: far enough back that the
    /// earliest validated period has its window and calibration's `MIN_CHANGES` changes
    /// behind it (all of history when `--from` is not given).
    pub since: Option<String>,
    /// At most this many changes measured per calendar week of the span.
    pub per_week: usize,
    /// Prior sources to leave out of the research and combined verdicts (`--exclude-source`):
    /// a study whose source text contains one of these, ignoring case, is not pooled. For
    /// validating on a project that supplied priors.
    pub exclude_sources: Vec<String>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            period: Period::Week,
            from: None,
            to: None,
            max_changes: None,
            since: None,
            per_week: DEFAULT_PER_WEEK,
            exclude_sources: Vec::new(),
        }
    }
}

/// One finding that fired on a change, and what each mode made of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FindingRow {
    pub kind: String,
    /// Whether it decided the verdict in each mode.
    pub decides: PerMode<bool>,
    /// The strength each mode gave it that period (`None` where that mode had no number).
    pub strength: PerMode<Option<f64>>,
}

/// One validated change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChangeRow {
    pub change: String,
    /// The period's label: a week's Monday (`YYYY-MM-DD`) or a month (`YYYY-MM`).
    pub period: String,
    /// Author time, Unix seconds.
    pub time: i64,
    /// A fix within the period's window blamed one of its commits, judged with the whole
    /// history.
    pub fixed_later: bool,
    pub verdict: PerMode<Verdict>,
    /// The findings `fp review` reported for it.
    pub findings: Vec<FindingRow>,
    /// The strength each mode gave each finding kind that period (whether it fired or not):
    /// the score whose AUC the report gives.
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
    /// a change scoring the finding's strength that period where it fired and 0 where it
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

/// One period validated.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PeriodRow {
    /// A week's Monday (`YYYY-MM-DD`) or a month (`YYYY-MM`).
    pub period: String,
    /// The window its calibration chose, in days.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_days: Option<f64>,
    /// Changes and later fixes the period's calibration (before the period started) rested on.
    pub calibration_changes: usize,
    pub calibration_fixed: usize,
    /// Fewer than 20 changes: pooled into the total, flagged here.
    pub flagged: bool,
    pub stats: Stats,
}

/// A period that couldn't be validated.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Skipped {
    pub period: String,
    pub why: String,
}

/// The total over every validated change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Total {
    pub changes: usize,
    /// The periods under 20 changes, pooled in here and flagged.
    pub flagged_periods: Vec<String>,
    pub stats: Stats,
}

/// The history the walk read: its dates, how many first-parent changes touching code it had
/// and how many of those were measured (at most `--per-week` in each calendar week).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Span {
    /// First day covered, `YYYY-MM-DD`.
    pub from: String,
    /// Day of the commit HEAD was at, `YYYY-MM-DD`.
    pub to: String,
    /// First-parent changes touching code in the span.
    pub changes: usize,
    /// Of those, the ones measured.
    pub measured: usize,
}

/// The whole walk-forward report.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// The commit the repository's history ended at.
    pub head: String,
    /// The step of the walk.
    pub period_kind: Period,
    /// The prior sources left out (`--exclude-source`).
    #[serde(default)]
    pub excluded_sources: Vec<String>,
    /// The span whose changes were measured.
    pub span: Span,
    pub periods: Vec<PeriodRow>,
    pub skipped: Vec<Skipped>,
    /// Changes fp could not measure and left out (not the periods in `skipped`).
    #[serde(default)]
    pub changes_not_measured: usize,
    pub total: Total,
    /// Every validated change, for redoing the statistics.
    pub changes: Vec<ChangeRow>,
}

/// Walk the repository's first-parent history a period at a time (weeks or months) and
/// validate `fp review`'s verdicts against later fixes, as docs/reference/commands.md says.
pub fn validate(
    repo: &Path,
    options: &Options,
    mut progress: impl FnMut(&str, usize, usize),
) -> Result<Report> {
    let config = crate::config::Config::load(repo, None)?;
    let visible = crate::project::visible(repo, &config, &crate::project::Options::default())?;
    let tests = crate::testcode::TestRules::new(&config.tests)?
        .with_typing(&config.typing)?
        .with_clone_tokens(false);
    let purposes = &crate::config::Decide::default().purposes;
    let period = options.period;
    let from_bound = match &options.from {
        Some(text) => Some(period.bound(text).map_err(anyhow::Error::msg)?),
        None => None,
    };
    let since_bound = match &options.since {
        Some(text) => Some(parse_day(text).map_err(anyhow::Error::msg)?),
        None => None,
    };
    if options.per_week == 0 {
        anyhow::bail!("--per-week must be at least 1");
    }
    let unknown = priors::unknown_sources(&options.exclude_sources);
    if !unknown.is_empty() {
        anyhow::bail!(
            "--exclude-source {}: no source in priors.toml has that in its name",
            unknown.join(", ")
        );
    }
    let measured = match options.max_changes {
        Some(max) => Measured::load(repo, max, CalOptions::default().max_files, &mut progress)?,
        None => Measured::load_span(
            repo,
            since_bound,
            options.per_week,
            from_bound,
            CalOptions::default().max_files,
            &mut progress,
        )?,
    };
    let cal_options = CalOptions {
        window: Window::Auto,
        ..CalOptions::default()
    };
    // The repository's top-1% branches, as `fp review` would have had them at each period's
    // start (never today's: that would leak the future into the verdicts).
    let landings = crate::calibrate::first_parent_changes(repo)?;
    let mut thresholds = Thresholds::new();

    let head_start = period.start_of(measured.head_time);
    let from = match from_bound {
        Some(start) => start,
        None => measured
            .changes
            .first()
            .map(|c| period.start_of(c.time))
            .unwrap_or(head_start),
    };
    let to = match &options.to {
        Some(text) => period.bound(text).map_err(anyhow::Error::msg)?,
        None => head_start,
    };
    if from > to {
        anyhow::bail!(
            "--from {} is after --to {}",
            options.from.as_deref().unwrap_or_default(),
            options.to.as_deref().unwrap_or_default()
        );
    }
    let mut starts = Vec::new();
    let mut start = from;
    while start <= to {
        starts.push(start);
        start = period.next(start);
    }

    let mut periods = Vec::new();
    let mut skipped = Vec::new();
    let mut changes: Vec<ChangeRow> = Vec::new();
    let mut unreadable = 0usize;
    let mut blobs = crate::blob_batch::BlobReader::new(repo);
    for (i, &start) in starts.iter().enumerate() {
        progress("validating", i + 1, starts.len());
        let end = period.next(start);
        let label = period.label(start);
        let as_of = measured.as_of(Some(start), &cal_options);
        let Some(cal) = as_of.calibration else {
            let base = if as_of.unobserved > 0 {
                let window = as_of
                    .window_days
                    .map_or("-".to_owned(), |w| format!("{w:.1}-day"));
                format!(
                    "only {} changes old enough before it (needs {MIN_CHANGES}; {} younger than its {window} window)",
                    as_of.rows.len(),
                    as_of.unobserved
                )
            } else {
                format!(
                    "only {} changes before it to calibrate from (needs {MIN_CHANGES})",
                    as_of.rows.len()
                )
            };
            skipped.push(Skipped {
                period: label,
                why: skip_why(base, start, &measured, &as_of, options),
            });
            continue;
        };
        let window = cal.window_days;
        let complex = thresholds.before(repo, &landings, start)?;
        let mut rows = Vec::new();
        for change in &measured.changes {
            if change.time < start || change.time >= end {
                continue;
            }
            // A change younger than the window hasn't had its time to be fixed.
            if !observed(change.time, measured.head_time, window) {
                continue;
            }
            let changed =
                match changed_files(repo, &change.parent, &change.commit, &mut blobs, &visible) {
                    Ok(changed) => changed,
                    Err(e) if e.downcast_ref::<crate::blob_batch::Unreadable>().is_some() => {
                        crate::sanitize::eprintln(format_args!(
                            "\nfp: this {}: {e}",
                            change.commit
                        ));
                        unreadable += 1;
                        continue;
                    }
                    Err(e) => return Err(e),
                };
            let added = review::added_of(repo, &tests, complex, &changed);
            let fixed_later = measured.fixed_within(change, window);
            rows.push(change_row(
                change,
                &label,
                &added,
                &cal,
                purposes,
                &options.exclude_sources,
                fixed_later,
            ));
        }
        let row_refs: Vec<&ChangeRow> = rows.iter().collect();
        let stats = stats(&row_refs, KINDS);
        let flagged = rows.len() < MIN_PERIOD_CHANGES;
        periods.push(PeriodRow {
            period: label,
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
        flagged_periods: periods
            .iter()
            .filter(|p| p.flagged)
            .map(|p| p.period.clone())
            .collect(),
        stats: stats(&refs, KINDS),
    };
    Ok(Report {
        head: measured.head,
        period_kind: period,
        excluded_sources: options.exclude_sources.clone(),
        span: Span {
            from: date_of(measured.span_from),
            to: date_of(measured.head_time),
            changes: measured.span_changes,
            measured: measured.changes.len().saturating_sub(unreadable),
        },
        periods,
        skipped,
        changes_not_measured: measured.not_measured + unreadable,
        total,
        changes,
    })
}

/// The newest first-parent commit that had landed before `start`, from `changes` (newest
/// first, as `calibrate::first_parent_changes` gives them).
fn last_landed_before(changes: &[(String, String, i64)], start: i64) -> Option<&str> {
    changes.iter().find(|c| c.2 < start).map(|c| c.0.as_str())
}

/// The complexity threshold (`review::complex_threshold`) of the code as it was before each
/// period: measured from the tree of the last commit that had landed by then. Trees are
/// exported to a scratch directory, one at a time, and measured with one cache, so a file
/// unchanged between periods is measured once.
struct Thresholds {
    cache: std::sync::Arc<crate::walk::Cache>,
    scratch: LazyScratch,
    done: BTreeMap<String, u64>,
}

impl Thresholds {
    fn with_scratch(scratch: LazyScratch) -> Thresholds {
        Thresholds {
            cache: std::sync::Arc::default(),
            scratch,
            done: BTreeMap::new(),
        }
    }

    fn new() -> Thresholds {
        Self::with_scratch(LazyScratch::new("fp-validate"))
    }

    #[cfg(test)]
    fn new_in(parent: std::path::PathBuf) -> Thresholds {
        Self::with_scratch(LazyScratch::in_dir("fp-validate", parent))
    }

    /// The threshold from the code before `start`; the floor (10) before any code landed.
    fn before(
        &mut self,
        repo: &Path,
        changes: &[(String, String, i64)],
        start: i64,
    ) -> Result<u64> {
        let Some(commit) = last_landed_before(changes, start) else {
            return Ok(review::complex_threshold_of(Vec::new()));
        };
        if let Some(&t) = self.done.get(commit) {
            return Ok(t);
        }
        // Periods are visited oldest first, so the cache keeps what the last few periods used.
        self.cache.begin_snapshot();
        let threshold = (|| {
            crate::mine::join::check_revision(commit)?;
            let tree = crate::mine::join::scratch_tree(self.scratch.get()?.path());
            let tree_guard = ScratchDir::new(tree.clone());
            crate::mine::join::export(repo, commit, &tree)?;
            let project = crate::project::Project::load(
                std::slice::from_ref(&tree),
                &crate::project::Options {
                    history: false,
                    agents_db: None,
                    cache: Some(self.cache.clone()),
                    clones: false,
                    ..crate::project::Options::default()
                },
            )?;
            let threshold = review::complex_threshold(&project);
            drop(tree_guard);
            Ok::<u64, anyhow::Error>(threshold)
        })();
        self.cache
            .evict_unused(crate::mine::tokens::CACHE_KEEP_SNAPSHOTS);
        let threshold = threshold.with_context(|| format!("measuring {commit}"))?;
        self.done.insert(commit.to_owned(), threshold);
        Ok(threshold)
    }
}

/// A skipped period's reason, with which flag would help: an earlier `--since` when the span
/// is shorter than its window (as with `--max-changes` or a late `--since`), or a larger
/// `--per-week` when the span reaches far enough back but the weekly cap left too few changes.
fn skip_why(
    base: String,
    start: i64,
    measured: &Measured,
    as_of: &crate::calibrate::AsOf,
    options: &Options,
) -> String {
    let Some(w) = as_of.window_days else {
        return base;
    };
    let day = 86_400;
    let days = ((measured.head_time - measured.span_from) as f64 / day as f64).max(0.0);
    let window = (w * day as f64).round() as i64;
    let cutoff = start - window;
    let per_week = options.per_week.max(1);
    let weeks = MIN_CHANGES.div_ceil(per_week) as i64;
    let suggested = cutoff - weeks * 7 * day;
    let sampling = options.max_changes.is_none();
    let can_extend = measured.history_from < measured.span_from;
    let mut why = base;
    if !sampling || (can_extend && measured.span_from > suggested) {
        why.push_str(&format!(
            "; history covers {days:.0} days, window {w:.0}: use --since {}",
            date_of(suggested)
        ));
    } else if sampling {
        why.push_str(&format!(
            "; history covers {days:.0} days, window {w:.0}: use a larger --per-week (now {per_week}) or an earlier --since {}",
            date_of(suggested)
        ));
    }
    why
}

/// One change's verdict under each mode, and the findings `fp review` reported for it.
fn change_row(
    change: &crate::calibrate::MeasuredChange,
    period: &str,
    added: &[review::Added],
    cal: &crate::calibrate::Calibration,
    purposes: &[Purpose],
    exclude: &[String],
    fixed_later: bool,
) -> ChangeRow {
    let decides = |kind: &str, mode: Mode| match mode {
        Mode::Research => priors::decides_in_without(kind, purposes, None, exclude),
        Mode::Calibration => priors::here_confident(kind, Some(cal)),
        Mode::Combined => priors::decides_in_without(kind, purposes, Some(cal), exclude),
    };
    let strength = |kind: &str, mode: Mode| match mode {
        Mode::Research => {
            priors::purpose_in_without(kind, Purpose::Rework, None, exclude).map(|s| s.mean)
        }
        Mode::Calibration => cal.get(kind).map(|l| l.estimate),
        Mode::Combined => {
            priors::purpose_in_without(kind, Purpose::Rework, Some(cal), exclude).map(|s| s.mean)
        }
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
        period: period.to_owned(),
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
fn changed_files(
    repo: &Path,
    parent: &str,
    commit: &str,
    blobs: &mut crate::blob_batch::BlobReader,
    visible: &crate::walk::Visible,
) -> Result<Vec<review::ChangedFile>> {
    let names = git(
        repo,
        &["diff", "--name-only", "-z", "--no-renames", parent, commit],
    )?;
    let mut out = Vec::new();
    let names: BTreeSet<String> = crate::gitpath::nul_paths(&names)
        .into_iter()
        .filter(|l| !l.is_empty())
        .collect();
    for name in names {
        if crate::lang::Language::of(Path::new(&name)).is_none() {
            continue;
        }
        let rel = Path::new(&name);
        if visible.keep(rel, Some(Vec::new())).is_none() {
            continue;
        }
        let before = blobs
            .checked_bytes(&format!("{parent}:{name}"))
            .map_err(anyhow::Error::new)?;
        let after = blobs
            .checked_bytes(&format!("{commit}:{name}"))
            .map_err(anyhow::Error::new)?;
        let before = visible.keep(rel, before);
        let after = visible.keep(rel, after);
        if before.is_some() || after.is_some() {
            out.push((name, before, after));
        }
    }
    Ok(out)
}

fn git(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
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

/// Whether a change made at `time` had the whole window to be fixed by `head_time`.
fn observed(time: i64, head_time: i64, window_days: Option<f64>) -> bool {
    window_days.is_none_or(|w| (head_time - time) as f64 / 86_400.0 >= w)
}

/// `YYYY-MM` for a Unix time.
pub fn month_of(t: i64) -> String {
    Period::Month.label(Period::Month.start_of(t))
}

/// Unix seconds at the start of `month` (`YYYY-MM`).
pub fn month_start(month: &str) -> i64 {
    Period::Month.bound(month).unwrap_or(0)
}

/// `YYYY-MM-DD` for a Unix time.
fn date_of(t: i64) -> String {
    let (y, m, d) = civil(t);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The report as text: the total first (all three modes), then a line per period for the
/// combined verdict, then the findings over the total.
pub fn text(r: &Report) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let many = if r.periods.len() == 1 {
        r.period_kind.name().to_owned()
    } else {
        format!("{}s", r.period_kind.name())
    };
    let _ = writeln!(
        out,
        "fp validate: {} {} validated, {} changes, {} flagged (*), head {}",
        r.periods.len(),
        many,
        r.total.changes,
        r.total.flagged_periods.len(),
        &r.head[..r.head.len().min(7)]
    );
    let _ = writeln!(
        out,
        "span {} to {}: {} changes, {} measured",
        r.span.from, r.span.to, r.span.changes, r.span.measured
    );
    if r.changes_not_measured > 0 {
        let _ = writeln!(
            out,
            "{}",
            crate::calibrate::not_measured_line(r.changes_not_measured)
        );
    }
    if !r.excluded_sources.is_empty() {
        let _ = writeln!(
            out,
            "prior sources left out: {}",
            r.excluded_sources.join(", ")
        );
    }
    if r.total.flagged_periods.is_empty() {
        let _ = writeln!(out);
    } else {
        let _ = writeln!(
            out,
            "* fewer than {MIN_PERIOD_CHANGES} changes: pooled into the total\n"
        );
    }
    let _ = writeln!(
        out,
        "{:<10} {:>7} {:<12} {:>7} {:>12} {:>12}  {:>10} {:>10}  {:>5}",
        "period", "window", "mode", "changes", "consider", "fine", "consider %", "fine %", "ratio"
    );
    let pct = |r: &Rate| {
        format!(
            "{:.0}% [{:.0}, {:.0}]",
            100.0 * r.rate,
            100.0 * r.ci[0],
            100.0 * r.ci[1]
        )
    };
    let line =
        |out: &mut String, label: &str, window: &str, name: &str, changes: &str, m: &ModeStats| {
            let _ = writeln!(
                out,
                "{:<10} {:>7} {:<12} {:>7} {:>12} {:>12}  {:>10} {:>10}  {:>5}",
                label,
                window,
                name,
                changes,
                format!("{}/{}", m.consider.fixed, m.consider.changes),
                format!("{}/{}", m.fine.fixed, m.fine.changes),
                pct(&m.consider),
                pct(&m.fine),
                m.ratio.map_or("-".to_owned(), |x| format!("{x:.2}")),
            );
        };
    let total_changes = r.total.changes.to_string();
    for (i, (name, m)) in [
        ("research", &r.total.stats.modes.research),
        ("calibration", &r.total.stats.modes.calibration),
        ("combined", &r.total.stats.modes.combined),
    ]
    .into_iter()
    .enumerate()
    {
        line(
            &mut out,
            if i == 0 { "total" } else { "" },
            "",
            name,
            if i == 0 { &total_changes } else { "" },
            m,
        );
    }
    let _ = writeln!(
        out,
        "\nper period: combined (the verdict fp gives today); research and calibration per period are in --json"
    );
    let _ = writeln!(
        out,
        "{:<10} {:>7} {:<12} {:>7} {:>12} {:>12}  {:>10} {:>10}  {:>5}",
        "period", "window", "mode", "changes", "consider", "fine", "consider %", "fine %", "ratio"
    );
    for p in &r.periods {
        let window = p.window_days.map_or("-".to_owned(), |w| format!("{w:.1}d"));
        let m = &p.stats.modes.combined;
        let n = m.consider.changes + m.fine.changes;
        line(
            &mut out,
            &format!("{}{}", p.period, if p.flagged { "*" } else { "" }),
            &window,
            "combined",
            &n.to_string(),
            m,
        );
    }
    for s in &r.skipped {
        let _ = writeln!(out, "skipped {}: {}", s.period, s.why);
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
    use crate::test_support::{Scratch, within};

    /// `branches` ifs in one Python function.
    fn function(name: &str, branches: usize) -> String {
        let mut code = format!("def {name}(x):\n");
        for i in 0..branches {
            code.push_str(&format!("    if x == {i}:\n        return {i}\n"));
        }
        code.push_str("    return -1\n");
        code
    }

    fn visible(repo: &Path) -> crate::walk::Visible {
        let config = crate::config::Config::load(repo, None).unwrap();
        crate::project::visible(repo, &config, &crate::project::Options::default()).unwrap()
    }

    fn validate_scratch_dirs(base: &Path) -> Vec<std::path::PathBuf> {
        let prefix = format!("fp-validate-{}-", std::process::id());
        let mut dirs: Vec<_> = std::fs::read_dir(base)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(&prefix))
            })
            .collect();
        dirs.sort();
        dirs
    }

    #[test]
    fn the_threshold_is_computed_only_from_commits_before_the_period() {
        let _serial = crate::scratch::TEST_SCRATCH_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("fp-threshold-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let commit = |file: &str, code: String, at: &str| {
            std::fs::write(dir.join(file), code).unwrap();
            for args in [vec!["add", "."], vec!["commit", "-q", "-m", file]] {
                let out = std::process::Command::new("git")
                    .arg("-C")
                    .arg(&dir)
                    .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                    .args(args)
                    .env("GIT_AUTHOR_DATE", at)
                    .env("GIT_COMMITTER_DATE", at)
                    .output()
                    .unwrap();
                assert!(out.status.success());
            }
        };
        let init = std::process::Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(["init", "-q", "-b", "main"])
            .status()
            .unwrap();
        assert!(init.success());
        commit("README", "notes\n".into(), "2025-12-01T12:00:00Z");
        // 2026-01-05: a function of 13 branches. 2026-03-02: one of 41 lands.
        commit("a.py", function("a", 12), "2026-01-05T12:00:00Z");
        commit("b.py", function("b", 40), "2026-03-02T12:00:00Z");
        let landings = crate::calibrate::first_parent_changes(&dir).unwrap();
        let day = |text: &str| parse_day(text).unwrap();
        let mut thresholds = Thresholds::new();
        let mut at = |text: &str| thresholds.before(&dir, &landings, day(text)).unwrap();
        // Before any code: the floor.
        assert_eq!(at("2026-01-05"), 10);
        // The week after the first commit: only `a` was there.
        assert_eq!(at("2026-01-12"), 13);
        // The week of `b`'s commit starts before it landed: still `a` alone.
        assert_eq!(at("2026-03-02"), 13);
        // After it: `b` counts, and today's threshold is no longer the first period's.
        assert_eq!(at("2026-03-09"), 41);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn thresholds_make_the_scratch_folder_only_at_the_first_export() {
        let base =
            std::env::temp_dir().join(format!("fp-validate-lazy-base-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let _base_guard = Scratch::new(base.clone());
        std::fs::create_dir_all(&base).unwrap();
        let before = validate_scratch_dirs(&base);
        let mut thresholds = Thresholds::new_in(base.clone());
        assert_eq!(
            validate_scratch_dirs(&base),
            before,
            "Thresholds::new made a scratch folder"
        );
        assert_eq!(
            thresholds.before(Path::new("."), &[], 0).unwrap(),
            10,
            "no landing gives the floor"
        );
        assert_eq!(validate_scratch_dirs(&base), before);

        let existing = base.join(format!("fp-validate-{}-0", std::process::id()));
        std::fs::create_dir_all(&existing).unwrap();
        let marker = existing.join("keep.txt");
        std::fs::write(&marker, "x").unwrap();
        let with_marker = validate_scratch_dirs(&base);

        let dir = std::env::temp_dir().join(format!("fp-threshold-lazy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _dir_guard = Scratch::new(dir.clone());
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str], date: Option<&str>| {
            let mut command = std::process::Command::new("git");
            command
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args);
            if let Some(date) = date {
                command
                    .env("GIT_AUTHOR_DATE", date)
                    .env("GIT_COMMITTER_DATE", date);
            }
            let out = command.output().unwrap();
            assert!(out.status.success(), "{args:?}: {:?}", out.stderr);
        };
        run(&["init", "-q", "-b", "main"], None);
        std::fs::write(dir.join("a.py"), function("a", 12)).unwrap();
        run(&["add", "-A"], None);
        run(&["commit", "-q", "-m", "a"], Some("2025-12-01T12:00:00Z"));
        let landings = crate::calibrate::first_parent_changes(&dir).unwrap();

        let bad = "-bad".to_owned();
        let err = thresholds
            .before(&dir, &[(bad.clone(), "p".repeat(40), 0)], 1)
            .unwrap_err();
        assert!(format!("{err:#}").contains("refusing revision"), "{err:#}");
        assert_eq!(
            validate_scratch_dirs(&base),
            with_marker,
            "a scratch folder appeared before the revision was refused"
        );
        assert!(
            thresholds
                .before(&dir, &landings, parse_day("2026-01-05").unwrap())
                .is_ok()
        );
        assert!(marker.exists(), "the existing scratch folder was removed");
        drop(thresholds);
        assert_eq!(
            validate_scratch_dirs(&base),
            with_marker,
            "a scratch folder was left behind or the existing one removed"
        );
    }

    #[test]
    fn the_last_commit_before_a_period_is_the_newest_that_had_landed() {
        let changes = vec![
            ("c".to_owned(), "b".to_owned(), 300),
            ("b".to_owned(), "a".to_owned(), 200),
            ("a".to_owned(), "z".to_owned(), 100),
        ];
        assert_eq!(last_landed_before(&changes, 250), Some("b"));
        assert_eq!(last_landed_before(&changes, 200), Some("a"));
        assert_eq!(last_landed_before(&changes, 100), None);
    }

    #[test]
    fn an_unknown_excluded_source_is_refused() {
        let dir = std::env::temp_dir();
        let options = Options {
            exclude_sources: vec!["no such study".into()],
            ..Options::default()
        };
        let err = validate(&dir, &options, |_, _, _| {})
            .unwrap_err()
            .to_string();
        assert!(err.contains("no such study"), "{err}");
    }

    #[test]
    fn months_weeks_and_bounds_round_trip() {
        assert_eq!(month_of(0), "1970-01");
        assert_eq!(month_of(1_767_225_600), "2026-01");
        assert_eq!(month_start("1970-01"), 0);
        assert_eq!(month_start("2026-01"), 1_767_225_600);
        assert_eq!(month_start("2026-12"), 1_767_225_600 + 334 * 86_400);
        assert_eq!(month_of(month_start("2024-02")), "2024-02");
        assert!(Period::Month.bound("2026-13").is_err());
        assert!(Period::Month.bound("soon").is_err());
        assert!(Period::Month.bound("2026-02-31").is_err());

        let week = Period::Week;
        // 1970-01-01 was a Thursday: its week starts on Monday 1969-12-29.
        assert_eq!(week.start_of(0), -3 * 86_400);
        assert_eq!(week.label(week.start_of(0)), "1969-12-29");
        // 2026-01-01 is a Thursday too: its week starts on Monday 2025-12-29.
        let jan1 = 1_767_225_600;
        assert_eq!(week.label(week.start_of(jan1)), "2025-12-29");
        // 2026-01-05 is a Monday: its week starts that day.
        assert_eq!(week.start_of(jan1 + 4 * 86_400), jan1 + 4 * 86_400);
        assert_eq!(week.label(jan1 + 4 * 86_400), "2026-01-05");
        // Sunday 23:59 and the Monday 00:00 after it are a week apart.
        let sunday = jan1 + 3 * 86_400 + 86_400 - 60;
        let monday = sunday + 60;
        assert_ne!(week.start_of(sunday), week.start_of(monday));
        assert_eq!(monday, week.next(week.start_of(sunday)));
        assert_eq!(week.label(week.start_of(monday)), "2026-01-05");
        assert_eq!(week.label(week.next(week.start_of(monday))), "2026-01-12");
        // A YYYY-MM-DD bound is the start of the week it falls in; YYYY-MM is its first day.
        assert_eq!(
            week.bound("2026-01-07"),
            Ok(week.start_of(jan1 + 5 * 86_400 + 3_600))
        );
        assert_eq!(week.bound("2026-01-05"), week.bound("2026-01-11"));
        assert_eq!(week.bound("2026-01"), week.bound("2025-12-29"));
        assert_eq!(
            Period::Month.bound("2026-01-15"),
            Ok(month_start("2026-01"))
        );
        assert_eq!(Period::parse("week").unwrap(), Period::Week);
        assert_eq!(Period::parse("month").unwrap(), Period::Month);
        assert!(Period::parse("year").is_err());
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

    #[test]
    fn a_directory_at_either_side_is_not_file_text_in_changed_files() {
        within(
            "a_directory_at_either_side_is_not_file_text_in_changed_files",
            a_directory_at_either_side_is_not_file_text_in_changed_files_body,
        );
    }

    fn a_directory_at_either_side_is_not_file_text_in_changed_files_body() {
        let repo = std::env::temp_dir().join(format!("fp-validate-nonblob-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repo);
        std::fs::create_dir_all(&repo).unwrap();
        let _scratch = Scratch::new(repo.clone());
        let git = |args: &[&str]| -> String {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {:?}", out.stderr);
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let commit = |files: &[(&str, &str)]| -> String {
            for entry in std::fs::read_dir(&repo).unwrap() {
                let path = entry.unwrap().path();
                if path.file_name().is_some_and(|n| n != ".git") {
                    if path.is_dir() {
                        std::fs::remove_dir_all(&path).unwrap();
                    } else {
                        std::fs::remove_file(&path).unwrap();
                    }
                }
            }
            for (path, body) in files {
                let path = repo.join(path);
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).unwrap();
                }
                std::fs::write(path, body).unwrap();
            }
            git(&["add", "-A"]);
            git(&["commit", "-q", "-m", "c"]);
            git(&["rev-parse", "HEAD"]).trim().to_owned()
        };
        git(&["init", "-q"]);
        let a = commit(&[("d.py/inner.py", "q = 1\n")]);
        let b = commit(&[("d.py", "def inner():\n    return inner_val\n")]);
        let c = commit(&[("d.py/inner.py", "x = 1\n")]);
        let mut blobs = crate::blob_batch::BlobReader::new(&repo);
        let by_name = |files: Vec<review::ChangedFile>| {
            files
                .into_iter()
                .map(|(name, before, after)| (name, (before, after)))
                .collect::<BTreeMap<_, _>>()
        };
        let visible = visible(&repo);
        let dir_to_file = by_name(changed_files(&repo, &a, &b, &mut blobs, &visible).unwrap());
        assert_eq!(
            dir_to_file["d.py"],
            (None, Some(b"def inner():\n    return inner_val\n".to_vec()))
        );
        assert_eq!(
            dir_to_file["d.py/inner.py"],
            (Some(b"q = 1\n".to_vec()), None)
        );
        let file_to_dir = by_name(changed_files(&repo, &b, &c, &mut blobs, &visible).unwrap());
        assert_eq!(
            file_to_dir["d.py"],
            (Some(b"def inner():\n    return inner_val\n".to_vec()), None)
        );
        assert_eq!(
            file_to_dir["d.py/inner.py"],
            (None, Some(b"x = 1\n".to_vec()))
        );
    }

    #[test]
    fn a_lost_blob_on_either_side_is_an_error_in_changed_files() {
        within(
            "a_lost_blob_on_either_side_is_an_error_in_changed_files",
            a_lost_blob_on_either_side_is_an_error_in_changed_files_body,
        );
    }

    fn a_lost_blob_on_either_side_is_an_error_in_changed_files_body() {
        let repo = std::env::temp_dir().join(format!("fp-validate-lost-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repo);
        std::fs::create_dir_all(&repo).unwrap();
        let _scratch = Scratch::new(repo.clone());
        let git = |args: &[&str]| -> String {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {:?}", out.stderr);
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let remove_blob = |oid: &str| {
            let path = repo
                .join(".git")
                .join("objects")
                .join(&oid[..2])
                .join(&oid[2..]);
            std::fs::remove_file(path).unwrap();
        };
        git(&["init", "-q"]);
        std::fs::write(repo.join("old.py"), "x = 1\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "a"]);
        let a = git(&["rev-parse", "HEAD"]).trim().to_owned();
        std::fs::write(repo.join("old.py"), "x = 1\ny = 2\n").unwrap();
        std::fs::write(repo.join("fresh.py"), "z = 3\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "b"]);
        let b = git(&["rev-parse", "HEAD"]).trim().to_owned();
        let old_base = git(&["rev-parse", &format!("{a}:old.py")])
            .trim()
            .to_owned();
        // A file missing at the parent and present at the commit is not an error.
        let empty = git(&["hash-object", "-t", "tree", "/dev/null"])
            .trim()
            .to_owned();
        let mut blobs = crate::blob_batch::BlobReader::new(&repo);
        let visible = visible(&repo);
        let added = changed_files(&repo, &empty, &b, &mut blobs, &visible).unwrap();
        assert!(added.iter().any(|(name, before, after)| {
            name == "fresh.py" && before.is_none() && after.as_deref() == Some(b"z = 3\n")
        }));
        remove_blob(&old_base);
        let mut blobs = crate::blob_batch::BlobReader::new(&repo);
        let err = changed_files(&repo, &a, &b, &mut blobs, &visible).unwrap_err();
        let text = format!("{err:#}");
        assert!(
            text.contains(&format!("git cat-file blob {a}:old.py")),
            "{text}"
        );
        std::fs::write(repo.join("tail.py"), "w = 4\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "c"]);
        let c = git(&["rev-parse", "HEAD"]).trim().to_owned();
        let lost = git(&["rev-parse", &format!("{c}:tail.py")])
            .trim()
            .to_owned();
        remove_blob(&lost);
        let mut blobs = crate::blob_batch::BlobReader::new(&repo);
        let err = changed_files(&repo, &b, &c, &mut blobs, &visible).unwrap_err();
        let text = format!("{err:#}");
        assert!(
            text.contains(&format!("git cat-file blob {c}:tail.py")),
            "{text}"
        );
    }
    #[test]
    fn changed_files_leaves_out_what_the_walk_leaves_out() {
        within(
            "changed_files_leaves_out_what_the_walk_leaves_out",
            changed_files_leaves_out_what_the_walk_leaves_out_body,
        );
    }

    fn changed_files_leaves_out_what_the_walk_leaves_out_body() {
        let repo = std::env::temp_dir().join(format!("fp-validate-visible-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repo);
        std::fs::create_dir_all(&repo).unwrap();
        let _scratch = Scratch::new(repo.clone());
        let git = |args: &[&str]| -> String {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {:?}", out.stderr);
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let write = |path: &str, text: &str| {
            let path = repo.join(path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(path, text).unwrap();
        };
        git(&["init", "-q"]);
        write("own.py", "def own():\n    return 0\n");
        write("gone.py", "def gone():\n    return 0\n");
        write(
            "goneheader.py",
            "# Code generated by a tool. DO NOT EDIT.\ndef gone():\n    return 0\n",
        );
        write("footprint.toml", "[paths]\nexclude = [\"skip/\"]\n");
        write(".gitattributes", "marked/** linguist-generated\n");
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "base"]);
        let a = git(&["rev-parse", "HEAD"]).trim().to_owned();
        write("own.py", "def own():\n    return 1\n");
        for path in ["gone.py", "goneheader.py"] {
            std::fs::remove_file(repo.join(path)).unwrap();
        }
        for path in ["vendor/v.py", "skip/s.py", "marked/m.py"] {
            write(path, "def f():\n    return 1\n");
        }
        write(
            "header.py",
            "# Code generated by a tool. DO NOT EDIT.\ndef g():\n    return 1\n",
        );
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "change"]);
        let b = git(&["rev-parse", "HEAD"]).trim().to_owned();
        let mut blobs = crate::blob_batch::BlobReader::new(&repo);
        let visible = visible(&repo);
        let files = changed_files(&repo, &a, &b, &mut blobs, &visible).unwrap();
        let names: Vec<&str> = files.iter().map(|(name, _, _)| name.as_str()).collect();
        assert_eq!(names, ["gone.py", "own.py"]);
        let gone = files.iter().find(|(name, _, _)| name == "gone.py").unwrap();
        assert!(gone.1.is_some() && gone.2.is_none(), "{gone:?}");
    }
}
