//! `fp calibrate`: each finding's strength in this repository, from its own history, to tune
//! the research priors (`priors`). The study the research notes ran on other projects, run on
//! this one: past changes on the default branch, the changed files measured at each change's
//! parent, which changes a later fix blamed (SZZ), and each finding's metric against being fixed
//! later beyond the change's code files, packages, lines and date.
//!
//! The result is committed to the repository (`footprint.calibration.json` at its root), so
//! everyone working on it shares it; fp combines it with the priors when it reads it.
//!
//! A change needs time to be fixed: counting one merged last week as "not fixed later" would
//! say a finding predicts nothing where it simply hasn't been observed yet. So each change gets
//! the same window of `window_days` to be fixed, read from the history's own fix delays (the
//! 75th percentile by default): a change younger than the window is left out of the outcome,
//! and a fix only counts if it came within the window of the change it blamed. That replaces
//! the date control (the change's date held as a covariate), which stays behind
//! `--date-control` for histories where the window doesn't apply.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::thread::JoinHandle;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::diff_text::git_diff;
use crate::mine::tokens::{self, Task, TaskCode};

/// Where a repository's calibration lives, at its root.
pub const FILE: &str = "footprint.calibration.json";

/// One finding's strength in this repository.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Local {
    pub kind: String,
    /// What was measured, as `priors.toml` names it.
    pub metric: String,
    /// Partial correlation with being fixed later, beyond the controls.
    pub estimate: f64,
    /// Its standard error, about 1/sqrt(changes).
    pub se: f64,
    /// Its strength where the metric is at or above each percentile band's start.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bands: Vec<Band>,
    /// Where fp flags the finding, from `bands`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<Threshold>,
}

/// The percentiles of a metric where a band starts: the flag threshold may sit at any of them.
pub const BAND_STARTS: [f64; 4] = [0.50, 0.75, 0.90, 0.95];
/// Fewer changes than this at or above a band's start and its strength says too little to move
/// a threshold.
pub const MIN_BAND_CHANGES: usize = 10;
/// Where a finding is flagged when no band's strength clears zero with enough changes.
pub const DEFAULT_TOP: f64 = 0.05;

/// A finding's strength among the changes whose metric is at or above a percentile.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Band {
    /// The percentile where the band starts (0.90: the top 10%).
    pub from: f64,
    /// The metric's value there.
    pub cutoff: f64,
    /// Changes at or above it.
    pub changes: usize,
    /// Partial correlation of being at or above it with being fixed later, beyond the controls.
    pub estimate: f64,
    pub se: f64,
    /// Whether it has `MIN_BAND_CHANGES` changes above it and some below.
    pub enough: bool,
}

/// How many standard errors a band's strength must clear zero by. Four bands are tried, so the
/// one-sided level is the Bonferroni share 0.05 / 4 (z = 2.24), not a single test's 0.10
/// (`priors::CONFIDENT`): trying each band at 90% moved a threshold in about a quarter of runs
/// with no real effect.
pub const BAND_CONFIDENT: f64 = 2.24;

impl Band {
    /// Whether the strength's interval clears zero, as a deciding finding's must (`priors`).
    pub fn clears(&self) -> bool {
        self.enough && self.estimate - BAND_CONFIDENT * self.se > 0.0
    }
}

/// Where a finding is flagged: the share of the repository's files at the top of its metric.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Threshold {
    /// The top share flagged (0.10 is the top 10%; the floors the overview keeps still apply).
    pub top: f64,
    /// The metric's value a file must reach to be flagged: the band's own `cutoff`, measured over
    /// changes' (worst changed file's) values, so it applies to a file as it was measured. `top`
    /// is the share of changes it was found at, not of files. Absent: the top `top` of files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cutoff: Option<f64>,
    /// Whether a band set it (`band`) or fp keeps the top 5% (`default`).
    pub source: String,
    /// Why, in a sentence.
    pub why: String,
}

/// A finding's strength by percentile band of its metric `x`, and the threshold they give: the
/// first band, from the lowest, whose strength clears zero (`BAND_CONFIDENT`) with enough changes; else the top 5%,
/// saying whether the bands were too thin or none cleared.
pub fn band_threshold(x: &[f64], y: &[f64], held: &[Vec<f64>]) -> (Vec<Band>, Threshold) {
    let n = x.len();
    let mut sorted = x.to_vec();
    sorted.sort_by(f64::total_cmp);
    let out: Vec<Band> = BAND_STARTS
        .iter()
        .map(|&from| {
            let cutoff = if n == 0 {
                0.0
            } else {
                percentile(&sorted, from)
            };
            let above: Vec<f64> = x
                .iter()
                .map(|&v| f64::from(u8::from(v >= cutoff)))
                .collect();
            let changes = above.iter().filter(|&&v| v > 0.0).count();
            let enough = changes >= MIN_BAND_CHANGES && changes < n;
            Band {
                from,
                cutoff,
                changes,
                estimate: if enough {
                    partial(&above, y, held)
                } else {
                    0.0
                },
                se: if n > 0 { 1.0 / (n as f64).sqrt() } else { 0.0 },
                enough,
            }
        })
        .collect();
    let threshold = if let Some(b) = out.iter().find(|b| b.clears()) {
        Threshold {
            top: 1.0 - b.from,
            cutoff: Some(b.cutoff),
            source: "band".into(),
            why: format!(
                "strength first clears zero from the {:.0}th percentile ({} changes)",
                b.from * 100.0,
                b.changes
            ),
        }
    } else if out.iter().all(|b| !b.enough) {
        Threshold {
            top: DEFAULT_TOP,
            cutoff: None,
            source: "default".into(),
            why: format!(
                "too few changes in every band (under {MIN_BAND_CHANGES} above its start, or no spread in the metric): keeps the top 5%"
            ),
        }
    } else {
        Threshold {
            top: DEFAULT_TOP,
            cutoff: None,
            source: "default".into(),
            why: "no band's strength clears zero: keeps the top 5%".into(),
        }
    };
    (out, threshold)
}

/// How a change's window was chosen: recorded in the calibration file so a reader knows what
/// `window_days` means.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowChoice {
    /// The 75th percentile of the history's fix delays.
    Auto,
    /// Auto with fewer than `MIN_FIX_PAIRS` fix pairs: `AUTO_FALLBACK_DAYS`.
    Fallback,
    /// `--window DAYS`.
    Given,
}

/// The delays between an inducing change and the fix that blamed it, in days.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct FixDelays {
    /// (inducing change, fix) pairs.
    pub count: usize,
    pub median_days: f64,
    pub p75_days: f64,
    pub p90_days: f64,
}

impl FixDelays {
    /// The distribution of `delays`, in days.
    pub fn of(delays: &[f64]) -> FixDelays {
        let mut d = delays.to_vec();
        d.sort_by(f64::total_cmp);
        if d.is_empty() {
            return FixDelays::default();
        }
        FixDelays {
            count: d.len(),
            median_days: percentile(&d, 0.5),
            p75_days: percentile(&d, 0.75),
            p90_days: percentile(&d, 0.9),
        }
    }
}

/// Fewer fix pairs than this and `--window auto` falls back to `AUTO_FALLBACK_DAYS`: too few to
/// read a percentile from.
pub const MIN_FIX_PAIRS: usize = 20;
/// What `--window auto` uses with fewer than `MIN_FIX_PAIRS` fix pairs.
pub const AUTO_FALLBACK_DAYS: f64 = 60.0;
/// Fewer changes than this after the window and fp says so: the research weighs more here.
pub const MIN_LOCAL_CHANGES: usize = 100;

/// How long a change has to be fixed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Window {
    /// The 75th percentile of the fix delays, or `AUTO_FALLBACK_DAYS` with fewer than
    /// `MIN_FIX_PAIRS` pairs. A median window would drop half of all fixes as too late.
    Auto,
    /// A given number of days.
    Days(f64),
    /// No window: every change counts, and the date control holds by default.
    None,
}

impl Window {
    /// `"auto"` (the default), `"none"`, or a number of days.
    pub fn parse(s: &str) -> Result<Window, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Window::Auto),
            "none" | "off" => Ok(Window::None),
            other => other
                .parse::<f64>()
                .ok()
                .filter(|d| d.is_finite() && *d >= 0.0)
                .map(Window::Days)
                .ok_or_else(|| format!("{s}: not \"auto\", \"none\" or a number of days")),
        }
    }
}

/// A repository's calibration, as committed.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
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
    /// Days each change had to be fixed; `None` when no window was applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_days: Option<f64>,
    /// How `window_days` was chosen; `None` with no window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowChoice>,
    /// The history's fix delays, when calibration saw any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix_delays: Option<FixDelays>,
    /// Changes the window left out because they were younger than it: not counted as unfixed.
    #[serde(default)]
    pub unobserved: usize,
    /// Changes with no code file left to measure (only tests or files fp leaves out, or code
    /// moved to one of those): left out.
    #[serde(default)]
    pub without_code: usize,
    /// Changes fp could not measure and left out; never written to footprint.calibration.json.
    #[serde(skip)]
    pub not_measured: usize,
    /// Whether the change's date was held as a control.
    #[serde(default)]
    pub date_control: bool,
    /// What each outcome costs an agent in turns: the research's, with later fixes' base rate
    /// measured here (docs/research/27).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub costs: Vec<crate::priors::OutcomeCost>,
    /// Each configured guidance block's outcome ratio over these changes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guidance: Vec<BlockRatio>,
}

/// How much more often changes that fire a guidance block were fixed later than other changes
/// of their size.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct BlockRatio {
    pub title: String,
    /// Changes that fire the block, and how many of them were fixed later.
    pub fired: usize,
    pub fired_fixed: usize,
    /// The others, and how many of them were fixed later.
    pub others: usize,
    pub others_fixed: usize,
    /// Mantel-Haenszel risk ratio over strata of change size (lines changed, quartiles), with
    /// its 95% interval; `None` when no stratum has both a firing and a quiet change, or no
    /// change in them was fixed.
    pub ratio: Option<f64>,
    pub lo: Option<f64>,
    pub hi: Option<f64>,
    /// An always-on block fires for every change, so it has nothing to compare with.
    #[serde(default)]
    pub always: bool,
}

/// The research's cost of each outcome in turns, with the later-fix base rate this repository's
/// own `changes` and `later_fixed` give (what `fp calibrate` measured), and its source said so.
fn outcome_costs(changes: usize, later_fixed: usize) -> Vec<crate::priors::OutcomeCost> {
    crate::priors::costs()
        .iter()
        .cloned()
        .map(|mut c| {
            if c.outcome == "later_fixed" && changes > 0 {
                c.base_rate = later_fixed as f64 / changes as f64;
                c.base_n = changes as u32;
                let turns = c.source.split("; base rate").next().unwrap_or(&c.source);
                c.source = format!("{turns}; base rate measured here");
            }
            c
        })
        .collect()
}

impl Calibration {
    pub fn get(&self, kind: &str) -> Option<&Local> {
        self.findings.iter().find(|l| l.kind == kind)
    }
}

/// Fails when a calibration is committed and may not be read: every finding it decides would be
/// decided as if there were none.
pub fn require_readable(repo: &Path) -> anyhow::Result<()> {
    let file = repo.join(FILE);
    match std::fs::File::open(&file) {
        Err(e) if !crate::config::is_missing(&e) => {
            Err(e).with_context(|| format!("reading {}", file.display()))
        }
        _ => Ok(()),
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
    let out = crate::diff_text::command(repo)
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
    /// The most recent changes to measure (older ones are left out), when `--since`/`--per-week`
    /// are not sampling a span.
    pub max_changes: usize,
    /// Changes touching more files than this are left out (sweeping changes).
    pub max_files: usize,
    /// Also write every change's measures, date and outcome here, one JSON line each, for
    /// research on metrics the priors don't cover.
    pub dump: Option<PathBuf>,
    /// How long a change has to be fixed (`--window`).
    pub window: Window,
    /// Hold the change's date as a control; `None` holds it only when no window applies (the
    /// window replaces it).
    pub date_control: Option<bool>,
    /// First day of the span to measure (`YYYY-MM-DD`), sampling it at `per_week` changes a
    /// week instead of measuring the newest `max_changes` changes.
    pub since: Option<String>,
    /// At most this many changes measured per calendar week of the sampled span; `None` measures
    /// the newest `max_changes` changes unless `since` is given.
    pub per_week: Option<usize>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            max_changes: 1000,
            max_files: 300,
            dump: None,
            window: Window::Auto,
            date_control: None,
            since: None,
            per_week: None,
        }
    }
}

/// The first-parent commits of HEAD, newest first, as (commit, parent, landing time): a merge or
/// squash commit is a whole pull request, a commit on a linear history one change. Its time is
/// when it landed on the branch (committer time), not when its code was written: a fix written
/// before a cutoff and merged after it was not known at the cutoff.
pub(crate) fn first_parent_changes(repo: &Path) -> Result<Vec<(String, String, i64)>> {
    Ok(first_parent_changes_detailed(repo)?
        .into_iter()
        .map(|c| (c.commit, c.parent, c.time))
        .collect())
}

/// One first-parent change as loading needs it: its first parent and whether it is a merge
/// (more than one parent).
#[derive(Clone, Debug)]
struct Change {
    commit: String,
    parent: String,
    time: i64,
    merge: bool,
}

fn first_parent_changes_detailed(repo: &Path) -> Result<Vec<Change>> {
    let log = git(
        repo,
        &["log", "--first-parent", "--format=%H %P %ct", "HEAD"],
    )?;
    let mut out = Vec::new();
    for line in log.lines() {
        let parts: Vec<&str> = line.split(' ').collect();
        // A root commit has no parent.
        if parts.len() < 3 || parts[1].is_empty() {
            continue;
        }
        let Some(time) = parts.last().and_then(|t| t.parse().ok()) else {
            continue;
        };
        let parents = &parts[1..parts.len() - 1];
        out.push(Change {
            commit: parts[0].to_owned(),
            parent: parents[0].to_owned(),
            time,
            merge: parents.len() > 1,
        });
    }
    Ok(out)
}

impl Change {
    /// The commits in `parent..commit`: just `commit` for a single-parent change, and
    /// `rev-list` for a merge.
    fn own_commits(&self, repo: &Path) -> Result<Vec<String>> {
        if !self.merge {
            return Ok(vec![self.commit.clone()]);
        }
        Ok(git(
            repo,
            &["rev-list", &format!("{}..{}", self.parent, self.commit)],
        )?
        .lines()
        .map(str::to_owned)
        .collect())
    }
}

/// A stdin line that is not an object id. `git diff-tree --stdin` echoes such a line to stdout
/// and flushes it at once (builtin/diff-tree.c, checked in v2.10.0, v2.20.0 and v2.39.5);
/// `log_tree_commit` flushes each commit's diff before the next line is read (log-tree.c). So
/// this line ends one response without needing `--always`. The echoed line is a whole line:
/// it is the whole answer when the change has no output, or comes straight after the stream's
/// separator (`\n` after a patch, NUL after the last name). It cannot be a path (paths have no
/// empty component), and no patch line starts with `//end`: content lines start with a space,
/// `+`, `-` or `\`, and headers start with `diff`, `index`, `---`, `+++` or `@@`. So a changed
/// line ending in `//end` is not the mark.
const END_MARK: &[u8] = b"//end\n";

/// One long-lived `git diff-tree --stdin` process. Each request is a `COMMIT PARENT` line and
/// the end mark, written before the response is read; a git whose stdout fills the pipe is
/// drained concurrently, and stderr is drained by its own thread, so neither side can block
/// the other. A git that dies or ends before its end mark is an error with its stderr text.
struct StdinDiff {
    what: &'static str,
    /// The byte that ends the stream's non-mark output: `\n` for patches, NUL for names.
    separator: u8,
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    stderr: Option<JoinHandle<io::Result<Vec<u8>>>>,
}

impl StdinDiff {
    fn start(mut cmd: Command, what: &'static str, separator: u8) -> Result<StdinDiff> {
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().with_context(|| format!("starting {what}"))?;
        let stdin = child
            .stdin
            .take()
            .with_context(|| format!("{what}: no stdin"))?;
        let stdout = child
            .stdout
            .take()
            .with_context(|| format!("{what}: no stdout"))?;
        let mut stderr = child
            .stderr
            .take()
            .with_context(|| format!("{what}: no stderr"))?;
        let stderr = std::thread::spawn(move || {
            let mut text = Vec::new();
            stderr.read_to_end(&mut text).map(|_| text)
        });
        Ok(StdinDiff {
            what,
            separator,
            child,
            stdin: Some(stdin),
            stdout: BufReader::new(stdout),
            stderr: Some(stderr),
        })
    }

    fn request(&mut self, commit: &str, parent: &str) -> Result<Vec<u8>> {
        let mut line = Vec::with_capacity(commit.len() + parent.len() + END_MARK.len() + 2);
        line.extend_from_slice(commit.as_bytes());
        line.push(b' ');
        line.extend_from_slice(parent.as_bytes());
        line.push(b'\n');
        line.extend_from_slice(END_MARK);
        let wrote = self
            .stdin
            .as_mut()
            .context("diff-tree stdin closed")
            .and_then(|stdin| {
                stdin
                    .write_all(&line)
                    .and_then(|_| stdin.flush())
                    .map_err(anyhow::Error::from)
            });
        if let Err(err) = wrote {
            return Err(self.failure(format!("writing request: {err}")));
        }
        match read_until_mark(&mut self.stdout, END_MARK, self.separator) {
            Ok(Some(bytes)) => Ok(bytes),
            Ok(None) => Err(self.failure("output ended before its end mark".to_owned())),
            Err(err) => Err(self.failure(format!("reading output: {err}"))),
        }
    }

    fn failure(&mut self, why: String) -> anyhow::Error {
        let _ = self.stdin.take();
        let status = self.child.wait();
        let text = self
            .stderr
            .take()
            .and_then(|handle| handle.join().ok())
            .and_then(|read| read.ok())
            .unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        let text = text.trim();
        let mut message = format!("{}: {why}", self.what);
        match (&status, text.is_empty()) {
            (Ok(status), true) if !status.success() => {
                message.push_str(&format!(" ({status})"));
            }
            (Err(err), _) => message.push_str(&format!(" (wait: {err})")),
            _ => {}
        }
        if !text.is_empty() {
            message.push_str(": ");
            message.push_str(text);
        }
        anyhow::anyhow!(message)
    }

    fn finish(&mut self) -> Result<()> {
        let _ = self.stdin.take();
        let status = self
            .child
            .wait()
            .with_context(|| format!("waiting for {}", self.what))?;
        let text = self
            .stderr
            .take()
            .map(|handle| {
                handle
                    .join()
                    .map_err(|_| anyhow::anyhow!("{}: stderr thread panicked", self.what))?
                    .with_context(|| format!("{}: reading stderr", self.what))
            })
            .transpose()?
            .unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        let text = text.trim();
        if !status.success() {
            if text.is_empty() {
                bail!("{} exited with {status}", self.what);
            }
            bail!("{}: {text}", self.what);
        }
        Ok(())
    }
}

impl Drop for StdinDiff {
    fn drop(&mut self) {
        let _ = self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(handle) = self.stderr.take() {
            let _ = handle.join();
        }
    }
}

/// Read stdout until `mark`, returning the bytes before it and leaving nothing after it (one
/// request is in flight at a time, so nothing follows the echoed end mark). The mark counts
/// only at the very start of the answer or straight after `separator`, the stream's own last
/// byte (`\n` for patches, NUL for names). `out` keeps every byte, so the byte before a mark
/// that starts in a later read is still there to check.
fn read_until_mark(
    reader: &mut impl BufRead,
    mark: &[u8],
    separator: u8,
) -> io::Result<Option<Vec<u8>>> {
    let mut out = Vec::new();
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return Ok(None);
        }
        let old = out.len();
        let n = buf.len();
        out.extend_from_slice(buf);
        reader.consume(n);
        if out.len() >= mark.len() {
            let from = old.saturating_sub(mark.len().saturating_sub(1));
            let last = out.len() - mark.len();
            for start in from..=last {
                if out[start..start + mark.len()] == *mark
                    && (start == 0 || out[start - 1] == separator)
                {
                    out.truncate(start);
                    return Ok(Some(out));
                }
            }
        }
    }
}

/// One `git diff-tree --stdin` for names and one for patches, started on first use.
struct ChangeLoader<'a> {
    repo: &'a Path,
    visible: crate::walk::Visible,
    blobs: crate::blob_batch::BlobReader,
    names: Option<StdinDiff>,
    patches: Option<StdinDiff>,
}

impl<'a> ChangeLoader<'a> {
    fn new(repo: &'a Path) -> Result<ChangeLoader<'a>> {
        let config = crate::config::Config::load(repo, None)?;
        let visible = crate::project::visible(repo, &config, &crate::project::Options::default())?;
        Ok(ChangeLoader {
            repo,
            visible,
            blobs: crate::blob_batch::BlobReader::new(repo),
            names: None,
            patches: None,
        })
    }

    fn read_names(&mut self, change: &Change) -> Result<Vec<String>> {
        if self.names.is_none() {
            self.names = Some(StdinDiff::start(
                crate::diff_text::names_stdin_command(self.repo),
                "git diff-tree --stdin --name-only",
                b'\0',
            )?);
        }
        let bytes = self
            .names
            .as_mut()
            .expect("names stream started")
            .request(&change.commit, &change.parent)?;
        if bytes.is_empty() {
            return Ok(Vec::new());
        }
        let mut header = Vec::with_capacity(change.commit.len() + 1);
        header.extend_from_slice(change.commit.as_bytes());
        header.push(0);
        let rest = bytes
            .as_slice()
            .strip_prefix(header.as_slice())
            .with_context(|| {
                format!(
                    "git diff-tree --stdin --name-only: unexpected header for {}",
                    change.commit
                )
            })?;
        Ok(crate::gitpath::nul_paths(rest))
    }

    /// Whether a change touches at least one file fp reads, and no more than `max_files`.
    fn reads_change(&mut self, change: &Change, max_files: usize) -> Result<bool> {
        let files = self.read_names(change)?;
        let n = files.len();
        let visible = &self.visible;
        let blobs = &mut self.blobs;
        let mut reads = |f: &str| {
            let rel = Path::new(f);
            if crate::lang::Language::of(rel).is_none()
                || visible.keep(rel, Some(Vec::new())).is_none()
            {
                return false;
            }
            match blobs.checked_bytes(&format!("{}:{f}", change.commit)) {
                Ok(Some(bytes)) => visible.keep(rel, Some(bytes)).is_some(),
                // A deleted file is judged by its parent's bytes; an unreadable one is still
                // read here, and later measuring says what happened to it.
                Ok(None) => match blobs.checked_bytes(&format!("{}:{f}", change.parent)) {
                    Ok(Some(bytes)) => visible.keep(rel, Some(bytes)).is_some(),
                    _ => true,
                },
                Err(_) => true,
            }
        };
        Ok(n > 0 && n <= max_files && files.iter().any(|f| reads(f)))
    }

    fn read_patch(&mut self, change: &Change) -> Result<String> {
        if self.patches.is_none() {
            self.patches = Some(StdinDiff::start(
                crate::diff_text::patches_stdin_command(self.repo),
                "git diff-tree --stdin -p",
                b'\n',
            )?);
        }
        let bytes = self
            .patches
            .as_mut()
            .expect("patches stream started")
            .request(&change.commit, &change.parent)?;
        if bytes.is_empty() {
            return Ok(String::new());
        }
        let mut header = Vec::with_capacity(change.commit.len() + 1);
        header.extend_from_slice(change.commit.as_bytes());
        header.push(b'\n');
        let rest = bytes
            .as_slice()
            .strip_prefix(header.as_slice())
            .with_context(|| {
                format!(
                    "git diff-tree --stdin -p: unexpected header for {}",
                    change.commit
                )
            })?;
        Ok(String::from_utf8_lossy(rest).into_owned())
    }

    /// The change as a task to measure at its parent, and its own commits; the caller already
    /// knows it touches code fp reads.
    fn task_for_code(&mut self, change: &Change) -> Result<(Task, Vec<String>, i64)> {
        let own = change.own_commits(self.repo)?;
        let patch = self.read_patch(change)?;
        Ok((
            Task {
                instance_id: change.commit.clone(),
                repo: "this".into(),
                base_commit: change.parent.clone(),
                patch,
                head_commit: Some(change.commit.clone()),
            },
            own,
            change.time,
        ))
    }

    fn change_task(
        &mut self,
        change: &Change,
        max_files: usize,
    ) -> Result<Option<(Task, Vec<String>, i64)>> {
        if !self.reads_change(change, max_files)? {
            return Ok(None);
        }
        self.task_for_code(change).map(Some)
    }

    fn finish(&mut self) -> Result<()> {
        let mut first = Ok(());
        if let Some(mut names) = self.names.take()
            && let Err(err) = names.finish()
        {
            first = Err(err);
        }
        if let Some(mut patches) = self.patches.take()
            && let Err(err) = patches.finish()
            && first.is_ok()
        {
            first = Err(err);
        }
        first
    }
}

/// The names and patches `ChangeLoader` streams for every first-parent change of `repo`, for
/// settings tests (not measurement).
#[cfg(test)]
pub(crate) fn stream_readings(repo: &Path) -> Result<Vec<String>> {
    let mut loader = ChangeLoader::new(repo)?;
    let mut out = Vec::new();
    for change in &first_parent_changes_detailed(repo)? {
        let names = loader.read_names(change)?;
        let (task, _, _) = loader.task_for_code(change)?;
        out.push(format!("{names:?}\n{}", task.patch));
    }
    loader.finish()?;
    Ok(out)
}

/// When each commit reachable from HEAD landed on its first-parent history: a first-parent
/// commit at its own committer time, a commit of a merged branch at the merge's. A commit's
/// author time says when it was written, which can be long before anyone had it. Commits not
/// reachable from HEAD are not in the map.
pub(crate) fn landing_times(repo: &Path) -> Result<HashMap<String, i64>> {
    let all = git(repo, &["log", "--format=%H %ct %P", "HEAD"])?;
    let mut parents: HashMap<&str, (i64, Vec<&str>)> = HashMap::new();
    for line in all.lines() {
        let mut parts = line.split(' ');
        let (Some(commit), Some(time)) = (parts.next(), parts.next()) else {
            continue;
        };
        parents.insert(commit, (time.parse().unwrap_or(0), parts.collect()));
    }
    let first = git(repo, &["rev-list", "--first-parent", "HEAD"])?;
    let mut landed: HashMap<String, i64> = HashMap::new();
    // Oldest first: a commit belongs to the earliest first-parent commit that reaches it.
    for tip in first.lines().rev() {
        let Some(&(time, _)) = parents.get(tip) else {
            continue;
        };
        let mut stack = vec![tip];
        while let Some(commit) = stack.pop() {
            if landed.contains_key(commit) {
                continue;
            }
            landed.insert(commit.to_owned(), time);
            if let Some((_, ps)) = parents.get(commit) {
                stack.extend(ps.iter().copied());
            }
        }
    }
    Ok(landed)
}

/// One (inducing change, fix) pair SZZ found, with when each landed (Unix seconds).
#[derive(Clone, Debug)]
pub struct FixPair {
    pub inducing: String,
    pub inducing_time: i64,
    pub fix: String,
    pub fix_time: i64,
}

impl FixPair {
    /// Days from the inducing change to the fix (never negative: clock skew).
    fn delay_days(&self) -> f64 {
        (self.fix_time - self.inducing_time).max(0) as f64 / 86_400.0
    }

    /// Whether the fix came within `window_days` of the change it blamed (`None`: no window,
    /// every fix counts).
    fn within(&self, window_days: Option<f64>) -> bool {
        window_days.is_none_or(|w| self.delay_days() <= w)
    }
}

/// Every (inducing change, fix) pair a fix blamed (SZZ's most recent inducing commit per fix
/// and file), once per pair.
fn fix_pairs(repo: &Path, progress: &mut impl FnMut(&str, usize, usize)) -> Result<Vec<FixPair>> {
    progress("reading history", 0, 0);
    let options = crate::mine::git::Options {
        max_files: 50,
        exclude: Vec::new(),
        log_args: Vec::new(),
    };
    let commits = crate::mine::git::mine(repo, &options)?;
    let found = crate::mine::szz::mine(repo, &commits, |d, of| {
        progress(
            "tracing removed or changed lines in fixes to earlier commits, fix",
            d,
            of,
        )
    })?;
    if let Some(warning) = found.warning() {
        crate::sanitize::eprintln(format_args!("\n{warning}"));
    }
    // When each side landed, not when it was written.
    let landed = landing_times(repo)?;
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut out = Vec::new();
    for i in found.inducing.into_iter().filter(|i| i.most_recent) {
        if seen.insert((i.inducing.clone(), i.fix.clone())) {
            out.push(FixPair {
                inducing_time: landed.get(&i.inducing).copied().unwrap_or(i.inducing_time),
                fix_time: landed.get(&i.fix).copied().unwrap_or(i.fix_time),
                inducing: i.inducing,
                fix: i.fix,
            });
        }
    }
    Ok(out)
}

/// The window to apply and how it was chosen, from the history's fix delays: `Auto` takes the
/// 75th percentile, falling back to `AUTO_FALLBACK_DAYS` with fewer than `MIN_FIX_PAIRS` pairs.
fn choose_window(window: Window, delays: &FixDelays) -> (Option<f64>, Option<WindowChoice>) {
    match window {
        Window::None => (None, None),
        Window::Days(days) => (Some(days), Some(WindowChoice::Given)),
        Window::Auto if delays.count < MIN_FIX_PAIRS => {
            (Some(AUTO_FALLBACK_DAYS), Some(WindowChoice::Fallback))
        }
        Window::Auto => (Some(delays.p75_days), Some(WindowChoice::Auto)),
    }
}

/// Whether a change made at `time` had the whole window to be fixed by `head_time`: a change
/// younger than `window_days` hasn't, so it is left out of the later-fix outcome rather than
/// counted as unfixed.
fn observed(time: i64, head_time: i64, window_days: Option<f64>) -> bool {
    window_days.is_none_or(|w| (head_time - time) as f64 / 86_400.0 >= w)
}

/// The `p`-quantile of sorted `v` (nearest rank).
fn percentile(v: &[f64], p: f64) -> f64 {
    let i = ((v.len() - 1) as f64 * p).round() as usize;
    v[i]
}

/// Fewer changes with code than this and a calibration has too little to say anything.
pub const MIN_CHANGES: usize = 30;

/// How many changes a calendar week may measure when `fp validate` samples a span.
pub const DEFAULT_PER_WEEK: usize = 25;

/// The line calibrate and validate print, and too-few errors append, for changes fp could not
/// measure and left out.
pub fn not_measured_line(n: usize) -> String {
    let change = if n == 1 { "change" } else { "changes" };
    format!("left out: {n} more {change} fp couldn't measure (the reasons are printed above)")
}

/// One first-parent change, measuring at its parent (see `Measured`).
#[derive(Clone, Debug)]
pub struct MeasuredChange {
    pub commit: String,
    pub parent: String,
    /// Landing time (committer time of the first-parent commit), Unix seconds.
    pub time: i64,
    /// Its own commits: itself, or a merged branch's.
    pub own: Vec<String>,
    /// What fp measured of it at its parent.
    pub values: TaskCode,
}

/// A repository's first-parent changes, measured once, and the (inducing change, fix) pairs SZZ
/// found: what a calibration as of any date needs, so `fp validate` measures each change once
/// and reuses it for every month and mode.
#[derive(Clone, Debug)]
pub struct Measured {
    pub head: String,
    pub head_time: i64,
    /// The earliest first-parent change in the history, measured or not.
    pub history_from: i64,
    /// The start of the span the measured changes were drawn from: the `--since` bound when
    /// sampling, or the oldest change measured by the newest-first load.
    pub span_from: i64,
    /// First-parent changes touching code in the span, before sampling (a week's cap).
    pub span_changes: usize,
    /// Changes fp could not measure (a bad config or failed snapshot) and left out.
    pub not_measured: usize,
    /// Oldest first; only changes touching code that fp reads.
    pub changes: Vec<MeasuredChange>,
    pub pairs: Vec<FixPair>,
}

/// A calibration as of a date, with the changes it rested on.
pub struct AsOf<'a> {
    pub calibration: Option<Calibration>,
    /// Oldest first, each with whether a fix before the cutoff blamed it.
    pub rows: Vec<(&'a MeasuredChange, bool)>,
    /// Changes the window left out.
    pub unobserved: usize,
    /// The window this cutoff's pairs chose, in days.
    pub window_days: Option<f64>,
}

/// Index fix pairs by the commit they blame.
fn index<'a>(pairs: &[&'a FixPair]) -> BTreeMap<&'a str, Vec<&'a FixPair>> {
    let mut by_inducing: BTreeMap<&str, Vec<&FixPair>> = BTreeMap::new();
    for pair in pairs {
        by_inducing
            .entry(pair.inducing.as_str())
            .or_default()
            .push(pair);
    }
    by_inducing
}

/// The Monday 00:00 UTC of the week `time` falls in.
fn week_start(time: i64) -> i64 {
    let days = time.div_euclid(86_400);
    (days - (days + 3).rem_euclid(7)) * 86_400
}

/// At most `per_week` indices out of `n`, evenly spaced through commit order (deterministic,
/// no RNG).
fn sample_indices(n: usize, per_week: usize) -> Vec<usize> {
    if per_week == 0 || n <= per_week {
        return (0..n).collect();
    }
    (0..per_week)
        .map(|i| ((2 * i + 1) * n) / (2 * per_week))
        .collect()
}

/// The week to start a span at so that the period starting at `anchor` has its window and
/// `MIN_CHANGES` sampled changes behind it: the Monday of the earliest week that brings the
/// sampled old-enough count to `MIN_CHANGES`; without enough old-enough changes in the history,
/// the history's earliest change.
fn default_since(
    loader: &mut ChangeLoader<'_>,
    changes: &[Change],
    reads: &mut [Option<bool>],
    anchor: i64,
    window_days: f64,
    per_week: usize,
    max_files: usize,
) -> Result<i64> {
    let cutoff = anchor as f64 - window_days * 86_400.0;
    let cutoff_week = week_start(cutoff.floor() as i64);
    // Candidate changes by week, oldest first inside each week's list.
    let mut weeks: BTreeMap<i64, Vec<Change>> = BTreeMap::new();
    for (i, c) in changes.iter().enumerate().rev() {
        let w = week_start(c.time);
        if w > cutoff_week {
            continue;
        }
        // Only the cutoff's week can hold changes after the cutoff; earlier weeks are wholly
        // old enough.
        if reads_cached(loader, changes, reads, i, max_files)? {
            weeks.entry(w).or_default().push(c.clone());
        }
    }
    let mut enough = 0usize;
    let mut since = None;
    for (&w, list) in weeks.iter().rev() {
        let selected = sample_indices(list.len(), per_week);
        let old_enough = selected
            .iter()
            .filter(|&&i| (anchor - list[i].time) as f64 / 86_400.0 >= window_days)
            .count();
        enough += old_enough;
        since = Some(w);
        if enough >= MIN_CHANGES {
            break;
        }
    }
    Ok(since.unwrap_or_else(|| {
        changes
            .last()
            .map(|c| c.time)
            .unwrap_or_else(|| week_start(anchor))
    }))
}

/// `reads_change` for the change at index `i`, asked once per load.
fn reads_cached(
    loader: &mut ChangeLoader<'_>,
    changes: &[Change],
    reads: &mut [Option<bool>],
    i: usize,
    max_files: usize,
) -> Result<bool> {
    if let Some(answer) = reads[i] {
        return Ok(answer);
    }
    let answer = loader.reads_change(&changes[i], max_files)?;
    reads[i] = Some(answer);
    Ok(answer)
}

/// Measure `tasks` at their own commits (at their parents when none of a change's code files
/// exist there), returning the changes oldest first and how many tasks could not be measured.
fn measure_tasks(
    repo: &Path,
    tasks: &[(Task, Vec<String>, i64)],
    progress: &mut impl FnMut(&str, usize, usize),
) -> Result<(Vec<MeasuredChange>, usize)> {
    let mut by_commit: BTreeMap<&str, (&[String], i64, &str)> = BTreeMap::new();
    let mut by_snapshot: BTreeMap<(String, String), Vec<&Task>> = BTreeMap::new();
    for (task, own, time) in tasks {
        by_commit.insert(
            task.instance_id.as_str(),
            (own, *time, task.base_commit.as_str()),
        );
        by_snapshot
            .entry((task.repo.clone(), task.base_commit.clone()))
            .or_default()
            .push(task);
    }
    let here = repo.to_path_buf();
    let (measured, not_measured) = tokens::measure_snapshots(
        &by_snapshot,
        |_| Ok::<PathBuf, anyhow::Error>(here.clone()),
        &mut |what, d, of| progress(what, d, of),
    );
    let mut changes: Vec<MeasuredChange> = measured
        .into_iter()
        .filter_map(|values| {
            let (own, time, parent) = by_commit.get(values.instance_id.as_str())?;
            Some(MeasuredChange {
                commit: values.instance_id.clone(),
                parent: (*parent).to_owned(),
                time: *time,
                own: (*own).to_vec(),
                values,
            })
        })
        .collect();
    changes.sort_by(|a, b| a.time.cmp(&b.time).then(a.commit.cmp(&b.commit)));
    Ok((changes, not_measured))
}

impl Measured {
    /// Measure `repo`'s first-parent changes touching code (the newest `max_changes` of them,
    /// skipping changes touching more than `max_files`) at their parents, and SZZ's fix pairs.
    pub fn load(
        repo: &Path,
        max_changes: usize,
        max_files: usize,
        progress: &mut impl FnMut(&str, usize, usize),
    ) -> Result<Measured> {
        let head = git(repo, &["rev-parse", "HEAD"])?.trim().to_owned();
        let head_time: i64 = git(repo, &["log", "-1", "--format=%ct", "HEAD"])?
            .trim()
            .parse()
            .context("reading HEAD's date")?;
        let pairs = fix_pairs(repo, progress)?;
        let all = first_parent_changes_detailed(repo)?;
        let history_from = all.last().map_or(head_time, |c| c.time);
        let mut loader = ChangeLoader::new(repo)?;
        let mut tasks: Vec<(Task, Vec<String>, i64)> = Vec::new();
        let mut span_from = head_time;
        for c in &all {
            if tasks.len() >= max_changes {
                break;
            }
            if let Some(t) = loader.change_task(c, max_files)? {
                span_from = c.time;
                tasks.push(t);
            }
        }
        loader.finish()?;
        let span_changes = tasks.len();
        let (changes, not_measured) = measure_tasks(repo, &tasks, progress)?;
        Ok(Measured {
            head,
            head_time,
            history_from,
            span_from: if span_changes > 0 {
                span_from
            } else {
                head_time
            },
            span_changes,
            not_measured,
            changes,
            pairs,
        })
    }

    /// Measure a span of `repo`'s first-parent history, at most `per_week` changes per calendar
    /// week, chosen evenly by commit order within the week (deterministic, no RNG). With
    /// `since` None, the span starts far enough back for `anchor` (the earliest validated
    /// period's start) to have its window and `MIN_CHANGES` sampled changes behind it — or at
    /// the start of history when `anchor` is None. SZZ's fix pairs still come from every commit
    /// in the history, so a sampled change's `fixed_later` is the same as without sampling.
    pub fn load_span(
        repo: &Path,
        since: Option<i64>,
        per_week: usize,
        anchor: Option<i64>,
        max_files: usize,
        progress: &mut impl FnMut(&str, usize, usize),
    ) -> Result<Measured> {
        if per_week == 0 {
            bail!("--per-week must be at least 1");
        }
        let head = git(repo, &["rev-parse", "HEAD"])?.trim().to_owned();
        let head_time: i64 = git(repo, &["log", "-1", "--format=%ct", "HEAD"])?
            .trim()
            .parse()
            .context("reading HEAD's date")?;
        let pairs = fix_pairs(repo, progress)?;
        let all = first_parent_changes_detailed(repo)?;
        let history_from = all.last().map_or(head_time, |c| c.time);
        let mut loader = ChangeLoader::new(repo)?;
        let mut reads: Vec<Option<bool>> = vec![None; all.len()];
        let since = match since {
            Some(t) => t,
            None => match anchor {
                Some(anchor) => {
                    // The window the calibration as of `anchor` will choose: only the fixes
                    // committed before it.
                    let delays: Vec<f64> = pairs
                        .iter()
                        .filter(|p| p.fix_time < anchor)
                        .map(|p| p.delay_days())
                        .collect();
                    let fix_delays = FixDelays::of(&delays);
                    let window = choose_window(Window::Auto, &fix_delays)
                        .0
                        .unwrap_or(AUTO_FALLBACK_DAYS);
                    default_since(
                        &mut loader,
                        &all,
                        &mut reads,
                        anchor,
                        window,
                        per_week,
                        max_files,
                    )?
                }
                None => history_from,
            },
        };
        // Candidate changes in the span, grouped by calendar week, commit order oldest first.
        let mut weeks: BTreeMap<i64, Vec<Change>> = BTreeMap::new();
        for (i, c) in all.iter().enumerate().rev() {
            if c.time < since {
                continue;
            }
            if reads_cached(&mut loader, &all, &mut reads, i, max_files)? {
                weeks.entry(week_start(c.time)).or_default().push(c.clone());
            }
        }
        let mut span_changes = 0usize;
        let mut selected: Vec<Change> = Vec::new();
        for list in weeks.values() {
            span_changes += list.len();
            for i in sample_indices(list.len(), per_week) {
                selected.push(list[i].clone());
            }
        }
        let mut tasks = Vec::new();
        for c in &selected {
            tasks.push(loader.task_for_code(c)?);
        }
        loader.finish()?;
        let (changes, not_measured) = measure_tasks(repo, &tasks, progress)?;
        Ok(Measured {
            head,
            head_time,
            history_from,
            span_from: since,
            span_changes,
            not_measured,
            changes,
            pairs,
        })
    }

    /// Whether a fix in `by_inducing` blamed one of `change`'s own commits, within `window_days`.
    fn fixed(
        change: &MeasuredChange,
        by_inducing: &BTreeMap<&str, Vec<&FixPair>>,
        window_days: Option<f64>,
    ) -> bool {
        change.own.iter().any(|c| {
            by_inducing.get(c.as_str()).is_some_and(|fs| {
                fs.iter()
                    .any(|f| !change.own.contains(&f.fix) && f.within(window_days))
            })
        })
    }

    /// The calibration as of `cutoff` (Unix seconds), with the rows it rested on: only changes
    /// made before `cutoff` and only fixes committed before it, so a fix made at or after
    /// `cutoff` can never reach it. `None` is as of HEAD: every change and every fix. The
    /// window is chosen from the pairs before `cutoff` too, and changes younger than it
    /// (relative to `cutoff`) are left out rather than counted as unfixed.
    pub fn as_of<'a>(&'a self, cutoff: Option<i64>, options: &Options) -> AsOf<'a> {
        let head_time = cutoff.unwrap_or(self.head_time);
        let pairs: Vec<&FixPair> = self
            .pairs
            .iter()
            .filter(|p| cutoff.is_none_or(|c| p.fix_time < c))
            .collect();
        let delays: Vec<f64> = pairs.iter().map(|p| p.delay_days()).collect();
        let fix_delays = FixDelays::of(&delays);
        let (window_days, window) = choose_window(options.window, &fix_delays);
        let date_control = options.date_control.unwrap_or(window.is_none());
        let by_inducing = index(&pairs);
        let mut rows: Vec<(&MeasuredChange, bool)> = Vec::new();
        let mut unobserved = 0;
        let mut without_code = 0;
        for c in &self.changes {
            if cutoff.is_some_and(|t| c.time >= t) {
                continue;
            }
            if c.values
                .values
                .get("code_files_changed")
                .copied()
                .unwrap_or(0.0)
                <= 0.0
            {
                without_code += 1;
                continue;
            }
            if !observed(c.time, head_time, window_days) {
                unobserved += 1;
                continue;
            }
            rows.push((c, Self::fixed(c, &by_inducing, window_days)));
        }
        let calibration = (rows.len() >= MIN_CHANGES).then(|| {
            let values: Vec<&TaskCode> = rows.iter().map(|(c, _)| &c.values).collect();
            let y: Vec<f64> = rows.iter().map(|(_, f)| f64::from(u8::from(*f))).collect();
            let when: Vec<f64> = rows.iter().map(|(c, _)| c.time as f64).collect();
            let (lo, hi) = when
                .iter()
                .fold((f64::MAX, f64::MIN), |(a, b), &t| (a.min(t), b.max(t)));
            Calibration {
                fp: env!("CARGO_PKG_VERSION").to_owned(),
                head: self.head.clone(),
                from: chrono_free_date(lo as i64),
                to: chrono_free_date(hi as i64),
                changes: rows.len(),
                later_fixed: y.iter().filter(|&&v| v > 0.0).count(),
                findings: strengths(&values, &y, &when, date_control),
                new_names_per_line_p75: new_names_p75(&values),
                window_days,
                window,
                fix_delays: Some(fix_delays),
                unobserved,
                without_code,
                not_measured: self.not_measured,
                date_control,
                costs: outcome_costs(rows.len(), y.iter().filter(|&&v| v > 0.0).count()),
                guidance: Vec::new(),
            }
        });
        AsOf {
            calibration,
            rows,
            unobserved,
            window_days,
        }
    }

    /// The calibration as of `cutoff`, or `None` with fewer than `MIN_CHANGES` changes.
    pub fn calibration_as_of(&self, cutoff: Option<i64>, options: &Options) -> Option<Calibration> {
        self.as_of(cutoff, options).calibration
    }

    /// Whether a later fix blamed one of `change`'s commits within `window_days`, judged with
    /// every fix in the history: the outcome `fp validate` predicts, never an input to it.
    pub fn fixed_within(&self, change: &MeasuredChange, window_days: Option<f64>) -> bool {
        let by_inducing = index(&self.pairs.iter().collect::<Vec<_>>());
        Self::fixed(change, &by_inducing, window_days)
    }
}

/// Each finding's partial correlation with being fixed later (`y`), over changes `rows` made at
/// `when`; `when` is held as a control only when `date_control` says so (a window replaces it).
fn strengths(rows: &[&TaskCode], y: &[f64], when: &[f64], date_control: bool) -> Vec<Local> {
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
        if date_control {
            held.push(when.to_vec());
        }
        let (bands, threshold) = band_threshold(&x, y, &held);
        out.push(Local {
            kind: kind.clone(),
            metric: prior.metric.clone(),
            estimate: partial(&x, y, &held),
            se: 1.0 / (rows.len() as f64).sqrt(),
            bands,
            threshold: Some(threshold),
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
    let measured = if options.per_week.is_some() || options.since.is_some() {
        let per_week = options.per_week.unwrap_or(DEFAULT_PER_WEEK);
        let since = match &options.since {
            Some(text) => Some(parse_day(text).map_err(anyhow::Error::msg)?),
            None => None,
        };
        Measured::load_span(
            repo,
            since,
            per_week,
            None,
            options.max_files,
            &mut progress,
        )?
    } else {
        Measured::load(repo, options.max_changes, options.max_files, &mut progress)?
    };
    let as_of = measured.as_of(None, options);
    if let Some(path) = &options.dump {
        write_dump(repo, path, &measured, &as_of, options, &mut progress)?;
        if as_of.rows.is_empty() {
            let why = match as_of.window_days {
                Some(w) => format!(
                    "none of the {} measured changes is a code change at least {w:.1} days old; use an earlier --since or a shorter --window",
                    measured.changes.len()
                ),
                None => format!(
                    "none of the {} measured changes changes code",
                    measured.changes.len()
                ),
            };
            let suffix = if measured.not_measured > 0 {
                format!("; {}", not_measured_line(measured.not_measured))
            } else {
                String::new()
            };
            bail!(
                "dump {} has zero judged changes: {why}{suffix}",
                path.display()
            );
        }
    }
    if as_of.rows.len() < MIN_CHANGES {
        let suffix = if measured.not_measured > 0 {
            format!("; {}", not_measured_line(measured.not_measured))
        } else {
            String::new()
        };
        bail!(
            "only {} changes with code to calibrate from: too few{suffix}",
            as_of.rows.len()
        );
    }
    let mut calibration = as_of.calibration.expect("enough rows checked");
    let config = crate::config::Config::load(repo, None)?;
    let rules = crate::guidance::Rules::load(&config.guidance, repo)?;
    calibration.guidance = guidance_ratios(repo, &rules, &as_of.rows)?;
    Ok(calibration)
}

/// Each guidance block's outcome ratio over `rows` (the changes calibration used, with whether a
/// later fix blamed each): a change fires a block as `fp review` would, from the paths it
/// touched and the lines it added; the ratio compares fired changes with the others of their
/// size. Blocks are told apart by title, so two with one title are counted as one.
pub fn guidance_ratios(
    repo: &Path,
    rules: &crate::guidance::Rules,
    rows: &[(&MeasuredChange, bool)],
) -> Result<Vec<BlockRatio>> {
    if rules.is_empty() {
        return Ok(Vec::new());
    }
    let mut firing: Vec<Vec<crate::guidance::Fired>> = Vec::new();
    for (c, _) in rows {
        let patch = git_diff(repo, &["-U0", "-M", &c.parent, &c.commit])?;
        let by_file = tokens::patch_lines_by_file(&patch);
        let paths: Vec<String> = by_file.keys().cloned().collect();
        let added: Vec<String> = by_file
            .values()
            .flat_map(|(_, added)| added.lines().map(str::to_owned))
            .collect();
        firing.push(rules.fired(&paths, &added));
    }
    let size: Vec<f64> = rows
        .iter()
        .map(|(c, _)| c.values.values.get("patch_lines").copied().unwrap_or(0.0))
        .collect();
    let strata = quartiles_of(&size);
    let mut titles: Vec<(String, bool)> = Vec::new();
    for f in firing.iter().flatten() {
        if !titles.iter().any(|(t, _)| *t == f.title) {
            titles.push((f.title.clone(), f.always));
        }
    }
    // Blocks that never fire still get a row, from the rules themselves.
    for f in rules.titles() {
        if !titles.iter().any(|(t, _)| *t == f.0) {
            titles.push(f);
        }
    }
    Ok(titles
        .into_iter()
        .map(|(title, always)| {
            let fires: Vec<bool> = firing
                .iter()
                .map(|fs| fs.iter().any(|f| f.title == title))
                .collect();
            let fixed: Vec<bool> = rows.iter().map(|(_, f)| *f).collect();
            let count = |on: bool, want_fixed: Option<bool>| {
                (0..rows.len())
                    .filter(|&i| fires[i] == on && want_fixed.is_none_or(|w| fixed[i] == w))
                    .count()
            };
            let (ratio, lo, hi) = if always {
                (None, None, None)
            } else {
                mantel_haenszel(&strata, &fires, &fixed)
                    .map_or((None, None, None), |(r, l, h)| (Some(r), Some(l), Some(h)))
            };
            BlockRatio {
                title,
                fired: count(true, None),
                fired_fixed: count(true, Some(true)),
                others: count(false, None),
                others_fixed: count(false, Some(true)),
                ratio,
                lo,
                hi,
                always,
            }
        })
        .collect())
}

/// The quartile (0 to 3) of each value among `v`, ties sharing one.
fn quartiles_of(v: &[f64]) -> Vec<usize> {
    let r = ranks(v);
    r.iter().map(|&x| ((x * 4.0) as usize).min(3)).collect()
}

/// The Mantel-Haenszel risk ratio of `exposed` against not, for `fixed`, over `strata`, with
/// its 95% interval (Greenland and Robins' variance of the log ratio); `None` when no stratum
/// holds both groups or nothing in them was fixed.
fn mantel_haenszel(strata: &[usize], exposed: &[bool], fixed: &[bool]) -> Option<(f64, f64, f64)> {
    let (mut r, mut s, mut p) = (0.0, 0.0, 0.0);
    for k in 0..4 {
        let (mut a, mut n1, mut c, mut n0) = (0.0, 0.0, 0.0, 0.0);
        for i in (0..strata.len()).filter(|&i| strata[i] == k) {
            let f = f64::from(u8::from(fixed[i]));
            if exposed[i] {
                n1 += 1.0;
                a += f;
            } else {
                n0 += 1.0;
                c += f;
            }
        }
        let n = n1 + n0;
        if n1 == 0.0 || n0 == 0.0 {
            continue;
        }
        r += a * n0 / n;
        s += c * n1 / n;
        p += (n1 * n0 * (a + c) - a * c * n) / (n * n);
    }
    if r <= 0.0 || s <= 0.0 {
        return None;
    }
    let ratio = r / s;
    let half = 1.96 * (p / (r * s)).max(0.0).sqrt();
    Some((ratio, ratio * (-half).exp(), ratio * half.exp()))
}

/// Every change with code, for research: `fixed_later` under the window calibration uses (null
/// while the change is still inside it, so not yet observed) and `fixed_ever`, whether any fix
/// so far touched it. Studies of other outcomes, such as reviews, keep the recent changes
/// calibration leaves out; the dump is written even when they are too few to calibrate from.
///
/// Each row also has `change_measures` (`change` is the commit): what the change did to duplication and dead code
/// (`crate::change`), read from the repository's history for this dump only; `null` when it
/// could not be measured (said on stderr). `clone_history` holds the events of the pairs of
/// copies the dump's changes left out (`crate::clones::history`).
fn write_dump(
    repo: &Path,
    path: &Path,
    measured: &Measured,
    as_of: &AsOf,
    options: &Options,
    progress: &mut impl FnMut(&str, usize, usize),
) -> Result<()> {
    use std::io::Write;
    let ever = measured.as_of(
        None,
        &Options {
            window: Window::None,
            dump: None,
            since: None,
            per_week: None,
            ..*options
        },
    );
    let observed: BTreeMap<&str, bool> = as_of
        .rows
        .iter()
        .map(|(c, fixed)| (c.commit.as_str(), *fixed))
        .collect();
    let pairs: Vec<(String, String)> = ever
        .rows
        .iter()
        .map(|(c, _)| (c.commit.clone(), c.parent.clone()))
        .collect();
    let mut changes = crate::change_rows::measure_changes(repo, &pairs, |i, n| {
        progress("measuring changes", i, n);
    })
    .into_iter();
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    for (c, fixed_ever) in &ever.rows {
        let (change, clone_history) = match changes.next() {
            Some(Ok(row)) => (Some(row.change), row.clone_history),
            Some(Err(e)) => {
                crate::sanitize::eprintln(format_args!(
                    "fp: change measures of {}: {e:#}",
                    c.commit
                ));
                (None, Vec::new())
            }
            None => (None, Vec::new()),
        };
        let fixed_later = observed.get(c.commit.as_str()).copied();
        let row = serde_json::json!({
            "change": c.commit,
            "fixed_later": fixed_later,
            "fixed_ever": fixed_ever,
            "observed": fixed_later.is_some(),
            "time": c.time,
            "values": c.values.values,
            "change_measures": change,
            "clone_history": clone_history,
        });
        writeln!(f, "{row}")?;
    }
    Ok(())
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

/// The start of the UTC day `YYYY-MM-DD`, in Unix seconds.
pub fn parse_day(text: &str) -> Result<i64, String> {
    let text = text.trim();
    let bad = || format!("{text}: not a date (YYYY-MM-DD)");
    let parts: Vec<&str> = text.split('-').collect();
    let [y, m, d] = parts.as_slice() else {
        return Err(bad());
    };
    let num = |s: &str| s.parse::<i64>().map_err(|_| bad());
    let (y, m, d) = (num(y)?, num(m)?, num(d)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || y < 1970 {
        return Err(bad());
    }
    let time = days_from_civil(y, m, d) * 86_400;
    if civil(time) != (y, m, d) {
        return Err(format!("{text}: no such date"));
    }
    Ok(time)
}

/// Days from 1970-01-01 to a civil date (Howard Hinnant's algorithm).
pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date `(year, month, day)` of a Unix time, in UTC.
pub(crate) fn civil(t: i64) -> (i64, i64, i64) {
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
    use crate::test_support::within;

    #[test]
    fn mantel_haenszel_compares_within_size_strata() {
        // Two changes of each kind per stratum; exposed fixed 1,1,2,2 of 2, others 0,0,1,1.
        let strata: Vec<usize> = (0..16).map(|i| i / 4).collect();
        let exposed: Vec<bool> = (0..16).map(|i| i % 4 < 2).collect();
        let fixed_n = [1, 0, 1, 0, 2, 1, 2, 1];
        let fixed: Vec<bool> = (0..16)
            .map(|i| {
                let slot = i / 2; // (stratum, kind)
                i % 2 < fixed_n[slot]
            })
            .collect();
        let (r, lo, hi) = mantel_haenszel(&strata, &exposed, &fixed).unwrap();
        assert!((r - 3.0).abs() < 1e-9, "{r}");
        assert!(lo < r && r < hi);
        // Nothing fixed: no ratio. One group only: no ratio.
        assert!(mantel_haenszel(&strata, &exposed, &[false; 16]).is_none());
        assert!(mantel_haenszel(&strata, &[true; 16], &fixed).is_none());
    }

    /// pi-lens's history isn't reachable from a developer box, so this runs triggers written the
    /// way its docs/defect-shapes.md writes them (`<!-- trigger: {json} -->` over a heading) on a
    /// small fixture repository: a path trigger, a diff trigger, one that never fires, and an
    /// always-on block.
    #[test]
    fn each_guidance_blocks_ratio_is_counted_over_the_changes_that_fire_it() {
        let dir = std::env::temp_dir().join(format!("fp-guidance-ratio-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| {
            git(
                &dir,
                &[&["-c", "user.name=t", "-c", "user.email=t@t"], args].concat(),
            )
            .unwrap()
        };
        run(&["init", "-q"]);
        std::fs::write(dir.join("base.py"), "x = 1\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "base"]);
        std::fs::write(
            dir.join("shapes.md"),
            "# Shapes\n\n## Bare except\n<!-- trigger: {\"diff\": \"^\\\\s*except:\"} -->\nName the error.\n\n\
             ## Migrations\n<!-- trigger: {\"paths\": [\"db/migrations/\"]} -->\nMigrate both ways.\n\n\
             ## Never\n<!-- trigger: {\"paths\": [\"nothing/here/\"]} -->\nUnused.\n\n\
             ## Always\n<!-- trigger: {\"always\": true} -->\nAlways read.\n",
        )
        .unwrap();
        let rules = crate::guidance::Rules::load(
            &crate::config::Guidance {
                files: vec!["shapes.md".into()],
                blocks: Vec::new(),
            },
            &dir,
        )
        .unwrap();
        // Sixteen changes: four sizes, each with two that add a bare `except:` and two that
        // don't; later fixed as the Mantel-Haenszel test above (ratio 3).
        let fixed_n = [1, 0, 1, 0, 2, 1, 2, 1];
        let mut changes = Vec::new();
        for i in 0..16usize {
            let parent = run(&["rev-parse", "HEAD"]).trim().to_owned();
            let bare = i % 4 < 2;
            let body = if bare {
                format!("try:\n    pass\nexcept:\n    pass  # {i}\n")
            } else {
                format!("y = {i}\n")
            };
            std::fs::write(dir.join(format!("c{i}.py")), body).unwrap();
            run(&["add", "."]);
            run(&["commit", "-q", "-m", &format!("change {i}")]);
            let commit = run(&["rev-parse", "HEAD"]).trim().to_owned();
            let mut values = TaskCode {
                instance_id: commit.clone(),
                ..TaskCode::default()
            };
            values.values.insert("patch_lines", (i / 4 + 1) as f64);
            changes.push((
                MeasuredChange {
                    commit,
                    parent,
                    time: i as i64,
                    own: Vec::new(),
                    values,
                },
                i % 2 < fixed_n[i / 2],
            ));
        }
        let rows: Vec<(&MeasuredChange, bool)> = changes.iter().map(|(c, f)| (c, *f)).collect();
        let ratios = guidance_ratios(&dir, &rules, &rows).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let by = |t: &str| ratios.iter().find(|b| b.title == t).unwrap();
        let bare = by("Bare except");
        assert_eq!((bare.fired, bare.fired_fixed), (8, 6));
        assert_eq!((bare.others, bare.others_fixed), (8, 2));
        assert!((bare.ratio.unwrap() - 3.0).abs() < 1e-9, "{:?}", bare.ratio);
        // Lists a block that never fired, with no ratio; flags the always-on one.
        let never = by("Never");
        assert_eq!((never.fired, never.others, never.ratio), (0, 16, None));
        let always = by("Always");
        assert!(always.always && always.ratio.is_none());
        assert_eq!(by("Migrations").fired, 0);
        assert_eq!(ratios.len(), 4);
    }

    /// A repository with a side branch whose commit was written (authored) in 2020 and merged
    /// in 2021: (repo, the side commit, the merge).
    fn repo_with_late_merge(name: &str) -> (PathBuf, String, String) {
        let dir = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str], at: &str| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .env("GIT_AUTHOR_DATE", at)
                .env("GIT_COMMITTER_DATE", at)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}");
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        run(&["init", "-q", "-b", "main"], "2020-01-01T00:00:00Z");
        std::fs::write(dir.join("a.py"), "def a():\n    return 1\n").unwrap();
        run(&["add", "."], "2020-01-01T00:00:00Z");
        run(&["commit", "-q", "-m", "base"], "2020-01-01T00:00:00Z");
        run(&["checkout", "-q", "-b", "side"], "2020-01-02T00:00:00Z");
        std::fs::write(dir.join("b.py"), "def b():\n    return 2\n").unwrap();
        run(&["add", "."], "2020-01-02T00:00:00Z");
        run(&["commit", "-q", "-m", "side"], "2020-01-02T00:00:00Z");
        let side = run(&["rev-parse", "HEAD"], "2020-01-02T00:00:00Z");
        run(&["checkout", "-q", "main"], "2020-01-03T00:00:00Z");
        std::fs::write(dir.join("c.py"), "def c():\n    return 3\n").unwrap();
        run(&["add", "."], "2020-01-03T00:00:00Z");
        run(&["commit", "-q", "-m", "main"], "2020-01-03T00:00:00Z");
        run(
            &["merge", "-q", "--no-ff", "-m", "merge side", "side"],
            "2021-06-01T00:00:00Z",
        );
        let merge = run(&["rev-parse", "HEAD"], "2021-06-01T00:00:00Z");
        (dir, side, merge)
    }

    #[test]
    fn a_commit_lands_when_its_branch_was_merged_not_when_it_was_written() {
        let (dir, side, merge) = repo_with_late_merge("fp-landing");
        let landed = landing_times(&dir).unwrap();
        let changes = first_parent_changes(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let merged_at = 1_622_505_600; // 2021-06-01T00:00:00Z
        assert_eq!(landed[&side], merged_at);
        assert_eq!(landed[&merge], merged_at);
        // The first-parent change that merged it is dated by the merge, too.
        assert_eq!(changes[0].0, merge);
        assert_eq!(changes[0].2, merged_at);
        // A commit on the first-parent line lands at its own time.
        assert_eq!(changes[1].2, 1_578_009_600); // 2020-01-03
    }

    #[test]
    fn a_fix_written_before_the_cutoff_but_landed_after_it_is_unknown_at_the_cutoff() {
        let change = |commit: &str, time: i64| {
            let mut values = TaskCode::default();
            values.values.insert("code_files_changed", 1.0);
            MeasuredChange {
                commit: commit.to_owned(),
                parent: String::new(),
                time,
                own: vec![commit.to_owned()],
                values,
            }
        };
        // The fix was authored at 50 (before the cutoff, 100) and landed at 150; pairs carry
        // the landing time.
        let measured = Measured {
            head: String::new(),
            head_time: 1_000 * 86_400,
            history_from: 0,
            span_from: 0,
            span_changes: 1,
            not_measured: 0,
            changes: vec![change("bad", 0)],
            pairs: vec![FixPair {
                inducing: "bad".into(),
                inducing_time: 0,
                fix: "fix".into(),
                fix_time: 150 * 86_400,
            }],
        };
        let options = Options {
            window: Window::None,
            ..Options::default()
        };
        let at = |day: i64| {
            let as_of = measured.as_of(Some(day * 86_400), &options);
            as_of.rows.iter().map(|(_, f)| *f).collect::<Vec<_>>()
        };
        assert_eq!(at(100), vec![false], "landed after the cutoff: not known");
        assert_eq!(at(200), vec![true]);
    }

    #[test]
    fn a_change_that_only_adds_files_is_measured_at_its_own_commit() {
        let _serial = crate::scratch::TEST_SCRATCH_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("fp-own-commit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| {
            git(
                &dir,
                &[&["-c", "user.name=t", "-c", "user.email=t@t"], args].concat(),
            )
            .unwrap()
        };
        run(&["init", "-q"]);
        std::fs::write(dir.join("a.py"), "def a():\n    return 1\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "one"]);
        // Adds a file and touches nothing else; then edits an existing file.
        std::fs::write(
            dir.join("b.py"),
            "def b(x):\n    if x:\n        return 2\n    return 3\n",
        )
        .unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "two"]);
        std::fs::write(
            dir.join("a.py"),
            "def a():\n    return 1\n\n\ndef c(y):\n    return y\n",
        )
        .unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "three"]);
        let all = first_parent_changes_detailed(&dir).unwrap();
        let mut loader = ChangeLoader::new(&dir).unwrap();
        let tasks: Vec<_> = all
            .iter()
            .map(|c| loader.task_for_code(c).unwrap())
            .collect();
        loader.finish().unwrap();
        let (changes, not_measured) = measure_tasks(&dir, &tasks, &mut |_, _, _| {}).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(not_measured, 0);
        assert_eq!(changes.len(), 2, "both changes are measured");
        let get = |i: usize, k: &str| changes[i].values.values.get(k).copied();
        // The new file's own code: one function, at the commit that adds it.
        assert_eq!(get(0, "code_files_changed"), Some(1.0));
        assert_eq!(get(0, "functions_changed"), Some(1.0));
        assert_eq!(get(0, "fn_params_max"), Some(1.0));
        // The edit is scored by the code it adds: the new function `c`, not the old file.
        assert_eq!(get(1, "functions_changed"), Some(1.0));
        assert_eq!(get(1, "fn_params_max"), Some(1.0));
        // As of HEAD the added-file change counts as a row's input: code files > 0.
        assert!(
            changes
                .iter()
                .all(|c| c.values.values["code_files_changed"] > 0.0)
        );
    }

    #[test]
    fn measured_load_counts_changes_it_could_not_measure() {
        let _serial = crate::scratch::TEST_SCRATCH_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("fp-not-measured-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| {
            git(
                &dir,
                &[&["-c", "user.name=t", "-c", "user.email=t@t"], args].concat(),
            )
            .unwrap()
        };
        run(&["init", "-q"]);
        std::fs::write(dir.join("a.py"), "def a():\n    return 0\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "root"]);
        std::fs::write(dir.join("a.py"), "def a():\n    return 1\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "good one"]);
        std::fs::write(dir.join("a.py"), "def a():\n    return 2\n").unwrap();
        std::fs::write(dir.join("footprint.toml"), "[tests]\nmax_step = 2\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "bad config"]);
        std::fs::write(dir.join("a.py"), "def a():\n    return 3\n").unwrap();
        std::fs::remove_file(dir.join("footprint.toml")).unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "good two"]);
        let measured = Measured::load(&dir, 100, 50, &mut |_, _, _| {}).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(measured.not_measured, 1);
        assert_eq!(measured.changes.len(), 2);
    }

    #[test]
    fn non_ascii_and_space_names_are_measured_from_their_own_commits() {
        let _serial = crate::scratch::TEST_SCRATCH_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("fp-odd-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| {
            git(
                &dir,
                &[&["-c", "user.name=t", "-c", "user.email=t@t"], args].concat(),
            )
            .unwrap()
        };
        run(&["init", "-q"]);
        std::fs::write(dir.join("caf\u{e9}.py"), "def a():\n    return 1\n").unwrap();
        std::fs::write(dir.join("with space.py"), "def b():\n    return 2\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "one"]);
        std::fs::write(
            dir.join("caf\u{e9}.py"),
            "def a():\n    return 1\n\n\ndef c(x):\n    return x\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("with space.py"),
            "def b():\n    return 2\n\n\ndef d(y):\n    return y\n",
        )
        .unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "two"]);
        let all = first_parent_changes_detailed(&dir).unwrap();
        let mut loader = ChangeLoader::new(&dir).unwrap();
        let tasks: Vec<_> = all
            .iter()
            .map(|c| loader.task_for_code(c).unwrap())
            .collect();
        loader.finish().unwrap();
        let (changes, not_measured) = measure_tasks(&dir, &tasks, &mut |_, _, _| {}).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(not_measured, 0);
        assert_eq!(changes.len(), 1);
        let change = &changes[0];
        assert_eq!(change.values.values.get("code_files_changed"), Some(&2.0));
        let mut files: Vec<&str> = change.values.files.keys().map(String::as_str).collect();
        files.sort();
        assert_eq!(files, ["caf\u{e9}.py", "with space.py"]);
    }

    #[test]
    fn a_band_that_clears_zero_sets_the_threshold_and_thin_bands_keep_the_top_5_percent() {
        // 200 changes; the metric is 0..200 and the fixed ones are those past the 75th percentile.
        let x: Vec<f64> = (0..200).map(f64::from).collect();
        let y: Vec<f64> = x.iter().map(|&v| f64::from(u8::from(v >= 150.0))).collect();
        let (bands, t) = band_threshold(&x, &y, &[]);
        assert_eq!(bands.len(), BAND_STARTS.len());
        assert!(bands.iter().all(|b| b.enough));
        assert_eq!(t.source, "band");
        // The lowest band that clears is taken: here the top half already does.
        let first = bands.iter().find(|b| b.clears()).unwrap();
        assert!((t.top - (1.0 - first.from)).abs() < 1e-9, "{t:?}");
        // The same metric over 30 changes: the top 5% holds 2 changes, the top 10% 3, the top
        // quarter 8, the top half 15 (enough): a band still sets it.
        let x: Vec<f64> = (0..30).map(f64::from).collect();
        let y: Vec<f64> = x.iter().map(|&v| f64::from(u8::from(v >= 15.0))).collect();
        let (b, _) = band_threshold(&x, &y, &[]);
        assert!(!b[3].enough && !b[2].enough && !b[1].enough && b[0].enough);
        // 12 changes: every band is thin, so the top 5% stays, and it says so.
        let x: Vec<f64> = (0..12).map(f64::from).collect();
        let y: Vec<f64> = x.iter().map(|&v| f64::from(u8::from(v >= 6.0))).collect();
        let (b, t) = band_threshold(&x, &y, &[]);
        assert!(b.iter().all(|b| !b.enough && !b.clears()));
        assert_eq!(t.source, "default");
        assert!((t.top - DEFAULT_TOP).abs() < 1e-9);
        assert!(t.why.contains("too few changes"), "{}", t.why);
        // Enough changes but the strength never clears zero: the top 5%, said differently.
        let x: Vec<f64> = (0..200).map(f64::from).collect();
        let y: Vec<f64> = (0..200).map(|i| f64::from(i % 2)).collect();
        let (_, t) = band_threshold(&x, &y, &[]);
        assert_eq!(t.source, "default");
        assert!(t.why.contains("no band"), "{}", t.why);
    }

    /// A small seeded generator (SplitMix64), so the null simulation is the same on every run.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    #[test]
    fn with_no_real_effect_thresholds_move_in_at_most_5_percent_of_runs() {
        // The metric and being fixed later are independent: nothing to find. The metric is a
        // skewed count (many zeros) and a size control is held, as `strengths` holds one.
        let mut rng = Rng(20_261_223);
        let runs = 400;
        let mut moved = 0;
        for _ in 0..runs {
            let n = 150;
            let size: Vec<f64> = (0..n).map(|_| 1.0 + (rng.next() * 6.0).floor()).collect();
            let x: Vec<f64> = (0..n)
                .map(|_| (-(1.0 - rng.next()).ln() * 1.5).floor())
                .collect();
            let y: Vec<f64> = (0..n)
                .map(|_| f64::from(u8::from(rng.next() < 0.25)))
                .collect();
            let (_, t) = band_threshold(&x, &y, &[size]);
            moved += usize::from(t.source == "band");
        }
        let rate = moved as f64 / runs as f64;
        assert!(rate <= 0.06, "moved in {moved} of {runs} runs ({rate:.3})");
    }

    #[test]
    fn a_band_threshold_carries_the_value_it_was_measured_at() {
        let x: Vec<f64> = (0..200).map(f64::from).collect();
        let y: Vec<f64> = x.iter().map(|&v| f64::from(u8::from(v >= 150.0))).collect();
        let (bands, t) = band_threshold(&x, &y, &[]);
        let first = bands.iter().find(|b| b.clears()).unwrap();
        assert_eq!(t.cutoff, Some(first.cutoff));
        let (_, none) = band_threshold(&x, &vec![0.0; 200], &[]);
        assert_eq!(none.cutoff, None);
    }

    #[test]
    fn thresholds_and_bands_survive_the_calibration_file() {
        let x: Vec<f64> = (0..100).map(f64::from).collect();
        let y: Vec<f64> = x.iter().map(|&v| f64::from(u8::from(v >= 90.0))).collect();
        let (bands, threshold) = band_threshold(&x, &y, &[]);
        let local = Local {
            kind: "swallowed_errors".into(),
            metric: "swallowed".into(),
            estimate: 0.1,
            se: 0.1,
            bands,
            threshold: Some(threshold),
        };
        let back: Local = serde_json::from_str(&serde_json::to_string(&local).unwrap()).unwrap();
        assert_eq!(back, local);
        // A file written before bands existed still loads.
        let old: Local = serde_json::from_str(
            r#"{"kind":"swallowed_errors","metric":"swallowed","estimate":0.1,"se":0.1}"#,
        )
        .unwrap();
        assert!(old.bands.is_empty() && old.threshold.is_none());
    }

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
    fn a_change_younger_than_the_window_is_left_out() {
        let day = 86_400;
        let head = 100 * day;
        // 30 days old, with a 30-day window: it has had its time.
        assert!(observed(head - 30 * day, head, Some(30.0)));
        // 29 days old: not yet.
        assert!(!observed(head - 29 * day, head, Some(30.0)));
        // HEAD itself is never observed without a window...
        assert!(!observed(head, head, Some(60.0)));
        // ...but with no window every change counts.
        assert!(observed(head, head, None));
    }

    #[test]
    fn a_fix_after_the_window_does_not_count() {
        let day = 86_400;
        let pair = |days: i64| FixPair {
            inducing: "a".into(),
            inducing_time: 0,
            fix: "b".into(),
            fix_time: days * day,
        };
        assert!(pair(30).within(Some(30.0)));
        assert!(!pair(31).within(Some(30.0)));
        assert!(!pair(1).within(Some(0.0)));
        // With no window, any fix counts.
        assert!(pair(1000).within(None));
        // A fix before its inducing change (clock skew) counts as no delay.
        assert_eq!(pair(-5).delay_days(), 0.0);
    }

    #[test]
    fn auto_takes_the_75th_percentile_and_falls_back_under_20_pairs() {
        // 21 pairs, 1..=21 days: the 75th percentile is 16 (index 15 of 0..20).
        let delays: Vec<f64> = (1..=21).map(f64::from).collect();
        let d = FixDelays::of(&delays);
        assert_eq!(d.count, 21);
        assert_eq!(d.median_days, 11.0);
        assert_eq!(d.p75_days, 16.0);
        assert_eq!(d.p90_days, 19.0);
        let (days, choice) = choose_window(Window::Auto, &d);
        assert_eq!(days, Some(16.0));
        assert_eq!(choice, Some(WindowChoice::Auto));
        // 19 pairs: too few to read a percentile, so 60 days and it says why.
        let few = FixDelays::of(&delays[..19]);
        let (days, choice) = choose_window(Window::Auto, &few);
        assert_eq!(days, Some(AUTO_FALLBACK_DAYS));
        assert_eq!(choice, Some(WindowChoice::Fallback));
        // A given window is used as given; none applies no window.
        assert_eq!(
            choose_window(Window::Days(14.0), &d),
            (Some(14.0), Some(WindowChoice::Given))
        );
        assert_eq!(choose_window(Window::None, &d), (None, None));
        assert_eq!(Window::parse("auto").unwrap(), Window::Auto);
        assert_eq!(Window::parse(" none ").unwrap(), Window::None);
        assert_eq!(Window::parse("14").unwrap(), Window::Days(14.0));
        assert!(Window::parse("-1").is_err());
        assert!(Window::parse("soon").is_err());
    }

    #[test]
    fn the_calibration_file_round_trips_the_window_fields() {
        let c = Calibration {
            fp: "0.1.0".into(),
            head: "abc".into(),
            from: "2026-01-01".into(),
            to: "2026-12-01".into(),
            changes: 80,
            later_fixed: 10,
            findings: vec![Local {
                kind: "swallowed_errors".into(),
                metric: "swallowed".into(),
                estimate: 0.1,
                se: 0.1,
                bands: Vec::new(),
                threshold: None,
            }],
            new_names_per_line_p75: Some(0.5),
            window_days: Some(16.0),
            window: Some(WindowChoice::Auto),
            fix_delays: Some(FixDelays {
                count: 21,
                median_days: 11.0,
                p75_days: 16.0,
                p90_days: 19.0,
            }),
            unobserved: 12,
            without_code: 3,
            not_measured: 7,
            date_control: false,
            costs: outcome_costs(80, 10),
            guidance: Vec::new(),
        };
        let text = serde_json::to_string(&c).unwrap();
        assert!(!text.contains("not_measured"), "{text}");
        let back: Calibration = serde_json::from_str(&text).unwrap();
        assert_eq!(back.not_measured, 0);
        assert_eq!(back.window_days, Some(16.0));
        assert_eq!(back.window, Some(WindowChoice::Auto));
        let d = back.fix_delays.unwrap();
        assert_eq!(
            (d.count, d.median_days, d.p75_days, d.p90_days),
            (21, 11.0, 16.0, 19.0)
        );
        assert_eq!(back.unobserved, 12);
        assert_eq!(back.without_code, 3);
        assert!(!back.date_control);
        // Costs: the research's turns, with the later-fix base rate measured here (10 of 80).
        let fixed = back
            .costs
            .iter()
            .find(|c| c.outcome == "later_fixed")
            .unwrap();
        assert_eq!((fixed.base_rate, fixed.base_n), (0.125, 80));
        assert!(fixed.source.ends_with("base rate measured here"));
        assert_eq!(back.costs.len(), 3);
        assert_eq!(back.costs[1], crate::priors::costs()[1]);
        assert_eq!(back.changes, 80);
    }

    #[test]
    fn an_old_calibration_file_without_the_window_fields_still_loads() {
        // An older file: no window, no delays, no unobserved count.
        let old = r#"{
            "fp": "0.1.0",
            "head": "31a3cc25943c3dce2795fb00d82fbe314f842193",
            "from": "2026-12-05",
            "to": "2026-12-12",
            "changes": 110,
            "later_fixed": 20,
            "findings": [{"kind": "config_gates", "metric": "config_gates", "estimate": -0.02, "se": 0.095}]
        }"#;
        let c: Calibration = serde_json::from_str(old).unwrap();
        assert_eq!(c.changes, 110);
        assert_eq!(c.findings.len(), 1);
        assert_eq!(c.window_days, None);
        assert_eq!(c.window, None);
        assert!(c.fix_delays.is_none());
        assert_eq!(c.unobserved, 0);
        assert_eq!(c.without_code, 0);
        assert!(!c.date_control);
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
                    ..TaskCode::default()
                }
            })
            .collect();
        let refs: Vec<&TaskCode> = rows.iter().collect();
        let y: Vec<f64> = (0..40).map(|i| f64::from(i % 2)).collect();
        let when: Vec<f64> = (0..40).map(|i| i as f64).collect();
        let out = strengths(&refs, &y, &when, true);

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

    #[test]
    fn diff_settings_do_not_change_a_tasks_patch() {
        let repo = crate::diff_text::scratch::Repo::new("task");
        let head = repo.git(&["rev-parse", "HEAD"]);
        let base = repo.git(&["rev-parse", "HEAD~"]);
        let change = Change {
            commit: head,
            parent: base,
            time: 0,
            merge: false,
        };
        let patch = || {
            let mut loader = ChangeLoader::new(repo.path()).unwrap();
            let patch = loader.task_for_code(&change).unwrap().0.patch;
            loader.finish().unwrap();
            patch
        };
        let plain = patch();
        repo.unusual_settings();
        assert_eq!(patch(), plain);
        assert!(plain.contains("diff --git a/a.py b/a.py"), "{plain}");
    }

    /// Root, merge, rename, a name with a line break, a submodule pointer, an empty change
    /// between two others and one over max_files all read the way the old per-change commands
    /// read them, from one long-lived names stream and one patches stream.
    #[test]
    fn streams_read_each_shape_of_change_once() {
        within(
            "streams_read_each_shape_of_change_once",
            streams_read_each_shape_of_change_once_body,
        );
    }

    fn streams_read_each_shape_of_change_once_body() {
        let dir = std::env::temp_dir().join(format!("fp-stream-shapes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| {
            git(
                &dir,
                &[&["-c", "user.name=t", "-c", "user.email=t@t"], args].concat(),
            )
            .unwrap()
            .trim()
            .to_owned()
        };
        let run_stdin = |args: &[&str], input: &str| -> String {
            use std::io::Write as _;
            use std::process::Stdio;
            let mut child = crate::diff_text::command(&dir)
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(input.as_bytes())
                .unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(
                out.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        let commit = |message: &str| {
            run(&["add", "-A"]);
            run(&["commit", "-q", "-m", message]);
            run(&["rev-parse", "HEAD"])
        };
        run(&["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("root.py"), "a = 1\n").unwrap();
        std::fs::write(dir.join("old.py"), "def old():\n    return 1\n").unwrap();
        let root = commit("root");
        std::fs::write(dir.join("root.py"), "a = 1\nb = 2\n").unwrap();
        let edit = commit("edit");
        run(&["commit", "-q", "--allow-empty", "-m", "empty"]);
        let empty = run(&["rev-parse", "HEAD"]);
        std::fs::write(dir.join("next.py"), "c = 3\n").unwrap();
        let next = commit("next");
        run(&["mv", "old.py", "renamed.py"]);
        let renamed = commit("rename");
        run(&["checkout", "-q", "-b", "side"]);
        std::fs::write(dir.join("side.py"), "e = 5\n").unwrap();
        let side = commit("side");
        run(&["checkout", "-q", "main"]);
        std::fs::write(dir.join("main.py"), "f = 6\n").unwrap();
        let main_extra = commit("main extra");
        run(&["merge", "-q", "--no-ff", "-m", "merge side", "side"]);
        let merge = run(&["rev-parse", "HEAD"]);
        for name in ["m1.py", "m2.py", "m3.py"] {
            std::fs::write(dir.join(name), "g = 7\n").unwrap();
        }
        let many = commit("many");
        // A name with a line break is put into git only, never on disk: a file with such a
        // name can't be saved with the box if the test is stopped.
        let blob = run_stdin(&["hash-object", "-w", "--stdin"], "d = 4\n");
        run(&[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("100644,{blob},line\nbreak.py"),
        ]);
        run(&["commit", "-q", "-m", "newline name"]);
        let newline_name = run(&["rev-parse", "HEAD"]);
        run(&[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{root},sub"),
        ]);
        run(&["commit", "-q", "-m", "submodule"]);
        let submodule = run(&["rev-parse", "HEAD"]);

        let all = first_parent_changes_detailed(&dir).unwrap();
        assert!(!all.iter().any(|c| c.commit == root));
        let change = |sha: &str| all.iter().find(|c| c.commit == sha).unwrap().clone();
        let mut loader = ChangeLoader::new(&dir).unwrap();
        let edit_change = change(&edit);
        assert_eq!(edit_change.own_commits(&dir).unwrap(), vec![edit.clone()]);
        assert!(loader.reads_change(&edit_change, 100).unwrap());
        let (edit_task, own, _) = loader.task_for_code(&edit_change).unwrap();
        assert_eq!(own, vec![edit.clone()]);
        assert!(
            edit_task.patch.contains("diff --git a/root.py b/root.py"),
            "{}",
            edit_task.patch
        );
        let empty_change = change(&empty);
        assert!(loader.read_names(&empty_change).unwrap().is_empty());
        assert!(!loader.reads_change(&empty_change, 100).unwrap());
        assert_eq!(loader.task_for_code(&empty_change).unwrap().0.patch, "");
        let next_change = change(&next);
        let (next_task, _, _) = loader.task_for_code(&next_change).unwrap();
        assert!(
            next_task.patch.contains("diff --git a/next.py b/next.py"),
            "{}",
            next_task.patch
        );
        let renamed_change = change(&renamed);
        assert_eq!(
            loader.read_names(&renamed_change).unwrap(),
            vec!["renamed.py"]
        );
        assert!(loader.reads_change(&renamed_change, 100).unwrap());
        let (rename_task, _, _) = loader.task_for_code(&renamed_change).unwrap();
        assert!(
            rename_task.patch.contains("rename to renamed.py"),
            "{}",
            rename_task.patch
        );
        let newline_change = change(&newline_name);
        assert_eq!(
            loader.read_names(&newline_change).unwrap(),
            vec!["line\nbreak.py"]
        );
        assert!(loader.reads_change(&newline_change, 100).unwrap());
        let (newline_task, _, _) = loader.task_for_code(&newline_change).unwrap();
        assert!(
            newline_task.patch.contains("break.py"),
            "{}",
            newline_task.patch
        );
        let submodule_change = change(&submodule);
        assert_eq!(loader.read_names(&submodule_change).unwrap(), vec!["sub"]);
        assert!(!loader.reads_change(&submodule_change, 100).unwrap());
        let (submodule_task, _, _) = loader.task_for_code(&submodule_change).unwrap();
        assert!(
            submodule_task.patch.contains("Subproject commit"),
            "{}",
            submodule_task.patch
        );
        let merge_change = change(&merge);
        assert!(merge_change.merge);
        assert_eq!(merge_change.parent, main_extra);
        let own = merge_change.own_commits(&dir).unwrap();
        assert!(own.contains(&merge) && own.contains(&side), "{own:?}");
        assert_eq!(loader.read_names(&merge_change).unwrap(), vec!["side.py"]);
        let (merge_task, own, _) = loader.task_for_code(&merge_change).unwrap();
        assert_eq!(merge_task.base_commit, main_extra);
        assert!(own.contains(&merge) && own.contains(&side), "{own:?}");
        assert!(
            merge_task.patch.contains("diff --git a/side.py b/side.py"),
            "{}",
            merge_task.patch
        );
        let many_change = change(&many);
        assert_eq!(loader.read_names(&many_change).unwrap().len(), 3);
        assert!(!loader.reads_change(&many_change, 2).unwrap());
        assert!(loader.reads_change(&many_change, 3).unwrap());
        loader.finish().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn end_mark_repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fp-end-mark-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        end_mark_git(&dir, &["init", "-q", "-b", "main"]);
        dir
    }

    fn end_mark_git(dir: &Path, args: &[&str]) -> String {
        git(
            dir,
            &[&["-c", "user.name=t", "-c", "user.email=t@t"], args].concat(),
        )
        .unwrap()
    }

    fn end_mark_commit(dir: &Path, message: &str) -> String {
        end_mark_git(dir, &["add", "-A"]);
        end_mark_git(dir, &["commit", "-q", "-m", message]);
        end_mark_git(dir, &["rev-parse", "HEAD"]).trim().to_owned()
    }

    fn end_mark_change(dir: &Path, commit: &str) -> Change {
        first_parent_changes_detailed(dir)
            .unwrap()
            .into_iter()
            .find(|c| c.commit == commit)
            .unwrap()
    }

    fn expected_patch(dir: &Path, change: &Change) -> String {
        end_mark_git(
            dir,
            &["diff", "--unified=3", "-M", &change.parent, &change.commit],
        )
    }

    /// A changed line ending in `//end`, followed by more changed lines and a second file,
    /// stays in the patch, and the next change still reads.
    #[test]
    fn stream_patch_keeps_a_line_ending_in_end_more_changes_and_a_second_file() {
        within(
            "stream_patch_keeps_a_line_ending_in_end_more_changes_and_a_second_file",
            stream_patch_keeps_a_line_ending_in_end_more_changes_and_a_second_file_body,
        );
    }

    fn stream_patch_keeps_a_line_ending_in_end_more_changes_and_a_second_file_body() {
        let dir = end_mark_repo("ending");
        std::fs::write(dir.join("a.py"), "start = 0\ncontext = 1 //end\nend = 0\n").unwrap();
        std::fs::write(dir.join("b.py"), "b = 0\n").unwrap();
        end_mark_commit(&dir, "base");
        std::fs::write(
            dir.join("a.py"),
            "start = 0\ncontext = 1 //end\nvalue = 2 //end\nmore = 3\nend = 0\n",
        )
        .unwrap();
        std::fs::write(dir.join("b.py"), "b = 1\n").unwrap();
        let change = end_mark_commit(&dir, "lookalike");
        std::fs::write(dir.join("next.py"), "n = 1\n").unwrap();
        let next = end_mark_commit(&dir, "next");
        let change = end_mark_change(&dir, &change);
        let next_change = end_mark_change(&dir, &next);
        let mut loader = ChangeLoader::new(&dir).unwrap();
        let patch = loader.read_patch(&change).unwrap();
        assert!(patch.contains("context = 1 //end"), "{patch}");
        assert!(patch.contains("value = 2 //end"), "{patch}");
        assert!(patch.contains("diff --git a/b.py b/b.py"), "{patch}");
        assert_eq!(patch, expected_patch(&dir, &change));
        let next_patch = loader.read_patch(&next_change).unwrap();
        assert_eq!(next_patch, expected_patch(&dir, &next_change));
        loader.finish().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A changed line that is exactly `//end` stays in the patch, and the next change reads.
    #[test]
    fn stream_patch_keeps_a_line_that_is_only_end() {
        within(
            "stream_patch_keeps_a_line_that_is_only_end",
            stream_patch_keeps_a_line_that_is_only_end_body,
        );
    }

    fn stream_patch_keeps_a_line_that_is_only_end_body() {
        let dir = end_mark_repo("only");
        std::fs::write(dir.join("only.py"), "value = 0\n").unwrap();
        end_mark_commit(&dir, "base");
        std::fs::write(dir.join("only.py"), "value = 0\n//end\nmore = 1\n").unwrap();
        let change = end_mark_commit(&dir, "only end");
        std::fs::write(dir.join("next.py"), "n = 1\n").unwrap();
        let next = end_mark_commit(&dir, "next");
        let change = end_mark_change(&dir, &change);
        let next_change = end_mark_change(&dir, &next);
        let mut loader = ChangeLoader::new(&dir).unwrap();
        let patch = loader.read_patch(&change).unwrap();
        assert!(patch.contains("+//end"), "{patch}");
        assert!(patch.contains("+more = 1"), "{patch}");
        assert_eq!(patch, expected_patch(&dir, &change));
        assert_eq!(
            loader.read_patch(&next_change).unwrap(),
            expected_patch(&dir, &next_change)
        );
        loader.finish().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `//end` as the last line of the last file, with a newline at the end, stays in the
    /// patch, and the next change reads.
    #[test]
    fn stream_patch_keeps_end_as_the_last_line_with_a_final_newline() {
        within(
            "stream_patch_keeps_end_as_the_last_line_with_a_final_newline",
            stream_patch_keeps_end_as_the_last_line_with_a_final_newline_body,
        );
    }

    fn stream_patch_keeps_end_as_the_last_line_with_a_final_newline_body() {
        let dir = end_mark_repo("last-newline");
        std::fs::write(dir.join("last.py"), "value = 0\n").unwrap();
        end_mark_commit(&dir, "base");
        std::fs::write(dir.join("last.py"), "value = 1\n//end\n").unwrap();
        let change = end_mark_commit(&dir, "last end newline");
        std::fs::write(dir.join("next.py"), "n = 1\n").unwrap();
        let next = end_mark_commit(&dir, "next");
        let change = end_mark_change(&dir, &change);
        let next_change = end_mark_change(&dir, &next);
        let mut loader = ChangeLoader::new(&dir).unwrap();
        let patch = loader.read_patch(&change).unwrap();
        assert!(patch.ends_with("+//end\n"), "{patch:?}");
        assert_eq!(patch, expected_patch(&dir, &change));
        assert_eq!(
            loader.read_patch(&next_change).unwrap(),
            expected_patch(&dir, &next_change)
        );
        loader.finish().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `//end` as the last line of the last file, without a newline at the end, stays in the
    /// patch, and the next change reads.
    #[test]
    fn stream_patch_keeps_end_as_the_last_line_without_a_final_newline() {
        within(
            "stream_patch_keeps_end_as_the_last_line_without_a_final_newline",
            stream_patch_keeps_end_as_the_last_line_without_a_final_newline_body,
        );
    }

    fn stream_patch_keeps_end_as_the_last_line_without_a_final_newline_body() {
        let dir = end_mark_repo("last-no-newline");
        std::fs::write(dir.join("last.py"), "value = 0\n").unwrap();
        end_mark_commit(&dir, "base");
        std::fs::write(dir.join("last.py"), "value = 1\n//end").unwrap();
        let change = end_mark_commit(&dir, "last end without newline");
        std::fs::write(dir.join("next.py"), "n = 1\n").unwrap();
        let next = end_mark_commit(&dir, "next");
        let change = end_mark_change(&dir, &change);
        let next_change = end_mark_change(&dir, &next);
        let mut loader = ChangeLoader::new(&dir).unwrap();
        let patch = loader.read_patch(&change).unwrap();
        assert!(patch.contains("+//end\n"), "{patch:?}");
        assert!(patch.contains("No newline at end of file"), "{patch:?}");
        assert_eq!(patch, expected_patch(&dir, &change));
        assert_eq!(
            loader.read_patch(&next_change).unwrap(),
            expected_patch(&dir, &next_change)
        );
        loader.finish().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A patch over the 64 KiB pipe buffer, whose look-alike end mark is in an earlier read
    /// than the real mark, stays whole, and the next change reads.
    #[test]
    fn stream_patch_keeps_a_huge_patch_with_a_lookalike_end_mark() {
        within(
            "stream_patch_keeps_a_huge_patch_with_a_lookalike_end_mark",
            stream_patch_keeps_a_huge_patch_with_a_lookalike_end_mark_body,
        );
    }

    fn stream_patch_keeps_a_huge_patch_with_a_lookalike_end_mark_body() {
        let dir = end_mark_repo("huge");
        std::fs::write(dir.join("base.py"), "base = 0\n").unwrap();
        end_mark_commit(&dir, "base");
        let mut big = String::from("value = 1 //end\n");
        for i in 0..8_000 {
            big.push_str(&format!("line_{i:04} = 1\n"));
        }
        assert!(big.len() > 64 * 1024, "{}", big.len());
        std::fs::write(dir.join("huge.py"), big).unwrap();
        let change = end_mark_commit(&dir, "huge");
        std::fs::write(dir.join("next.py"), "n = 1\n").unwrap();
        let next = end_mark_commit(&dir, "next");
        let change = end_mark_change(&dir, &change);
        let next_change = end_mark_change(&dir, &next);
        let expected = expected_patch(&dir, &change);
        assert!(expected.len() > 64 * 1024, "{}", expected.len());
        let mut loader = ChangeLoader::new(&dir).unwrap();
        let patch = loader.read_patch(&change).unwrap();
        assert_eq!(patch, expected);
        assert_eq!(
            loader.read_patch(&next_change).unwrap(),
            expected_patch(&dir, &next_change)
        );
        loader.finish().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    struct OneByteReader {
        bytes: Vec<u8>,
        pos: usize,
    }

    impl Read for OneByteReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let Some(byte) = self.bytes.get(self.pos) else {
                return Ok(0);
            };
            buf[0] = *byte;
            self.pos += 1;
            Ok(1)
        }
    }

    impl BufRead for OneByteReader {
        fn fill_buf(&mut self) -> io::Result<&[u8]> {
            if self.pos < self.bytes.len() {
                Ok(&self.bytes[self.pos..self.pos + 1])
            } else {
                Ok(&[])
            }
        }

        fn consume(&mut self, amount: usize) {
            self.pos += amount;
        }
    }

    /// `read_until_mark` counts a mark only at the start of the answer or straight after a
    /// separator, looking one byte back even when every read returns one byte.
    #[test]
    fn read_until_mark_counts_only_at_start_or_after_a_separator_one_byte_at_a_time() {
        let one = |bytes: &[u8]| OneByteReader {
            bytes: bytes.to_vec(),
            pos: 0,
        };
        let mut r = one(b"//end\n");
        assert_eq!(
            read_until_mark(&mut r, END_MARK, b'\n').unwrap(),
            Some(Vec::new())
        );
        let mut r = one(b"line //end\nstill\n//end\n");
        assert_eq!(
            read_until_mark(&mut r, END_MARK, b'\n').unwrap(),
            Some(b"line //end\nstill\n".to_vec())
        );
        let mut r = one(b"path\0//end\nmore\n//end\n");
        assert_eq!(
            read_until_mark(&mut r, END_MARK, b'\n').unwrap(),
            Some(b"path\0//end\nmore\n".to_vec())
        );
        let mut r = one(b"path\0//end\nmore\n//end\n");
        assert_eq!(
            read_until_mark(&mut r, END_MARK, b'\0').unwrap(),
            Some(b"path\0".to_vec())
        );
        let mut r = one(b"line //end\nonly\n");
        assert_eq!(read_until_mark(&mut r, END_MARK, b'\n').unwrap(), None);
    }

    /// A child that writes far more than a pipe buffer to stderr before its answer must not
    /// block the request: StdinDiff drains stderr in its own thread.
    #[test]
    fn a_child_writing_a_lot_of_stderr_before_answering_does_not_block_the_request() {
        within(
            "a_child_writing_a_lot_of_stderr_before_answering_does_not_block_the_request",
            || {
                let mut cmd = Command::new("sh");
                cmd.args([
                    "-c",
                    "head -c 400000 /dev/zero | tr '\\000' x >&2; read line; printf '//end\\n'",
                ]);
                let mut stream = StdinDiff::start(cmd, "fake diff-tree", b'\n').unwrap();
                let head = "a".repeat(40);
                let parent = "b".repeat(40);
                assert_eq!(stream.request(&head, &parent).unwrap(), Vec::<u8>::new());
                stream.finish().unwrap();
            },
        );
    }

    #[test]
    fn a_stream_ending_early_reports_gits_text() {
        within(
            "a_stream_ending_early_reports_gits_text",
            a_stream_ending_early_reports_gits_text_body,
        );
    }

    fn a_stream_ending_early_reports_gits_text_body() {
        let mut cmd = Command::new("sh");
        cmd.args([
            "-c",
            "read line; printf 'partial'; printf 'fatal: fake diff-tree died\\n' >&2; exit 7",
        ]);
        let mut stream = StdinDiff::start(cmd, "fake diff-tree", b'\n').unwrap();
        let head = "a".repeat(40);
        let parent = "b".repeat(40);
        let err = stream.request(&head, &parent).unwrap_err().to_string();
        assert!(err.contains("ended before its end mark"), "{err}");
        assert!(err.contains("fatal: fake diff-tree died"), "{err}");
    }

    #[test]
    fn a_guidance_trigger_sees_an_added_line_that_looks_like_a_header() {
        let repo = crate::diff_text::scratch::Repo::new("trigger");
        std::fs::write(
            repo.path().join("shapes.md"),
            "## Plus\n<!-- trigger: {\"diff\": \"^\\\\+\\\\+ new\"} -->\nLook.\n",
        )
        .unwrap();
        let guidance = crate::config::Guidance {
            files: vec!["shapes.md".into()],
            blocks: Vec::new(),
        };
        let rules = crate::guidance::Rules::load(&guidance, repo.path()).unwrap();
        repo.unusual_settings();
        let change = MeasuredChange {
            commit: repo.git(&["rev-parse", "HEAD"]),
            parent: repo.git(&["rev-parse", "HEAD~"]),
            time: 0,
            own: Vec::new(),
            values: TaskCode::default(),
        };
        let ratios = guidance_ratios(repo.path(), &rules, &[(&change, false)]).unwrap();
        assert_eq!(ratios[0].fired, 1);
    }
    #[test]
    fn sampled_changes_leave_out_files_the_walk_leaves_out() {
        let _serial = crate::scratch::TEST_SCRATCH_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("fp-calibrate-visible-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| {
            git(
                &dir,
                &[&["-c", "user.name=t", "-c", "user.email=t@t"], args].concat(),
            )
            .unwrap()
        };
        let write = |path: &str, text: &str| {
            let path = dir.join(path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(path, text).unwrap();
        };
        let commit = |path: &str, text: &str, message: &str| {
            write(path, text);
            run(&["add", "-A"]);
            run(&["commit", "-q", "-m", message]);
            run(&["rev-parse", "HEAD"]).trim().to_owned()
        };
        run(&["init", "-q"]);
        write("own.py", "def own():\n    return 0\n");
        write("gone.py", "def gone():\n    return 0\n");
        write("footprint.toml", "[paths]\nexclude = [\"skip/\"]\n");
        write(".gitattributes", "marked/** linguist-generated\n");
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "base"]);
        let own = commit("own.py", "def own():\n    return 1\n", "own change");
        commit("vendor/v.py", "def vend():\n    return 1\n", "vendor only");
        commit("skip/s.py", "def skip():\n    return 1\n", "excluded only");
        commit(
            "marked/m.py",
            "def marked():\n    return 1\n",
            "marked only",
        );
        commit(
            "header.py",
            "# Code generated by a tool. DO NOT EDIT.\ndef h():\n    return 1\n",
            "generated header only",
        );
        std::fs::remove_file(dir.join("header.py")).unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "generated header deletion"]);
        std::fs::remove_file(dir.join("gone.py")).unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "normal deletion"]);
        let gone = run(&["rev-parse", "HEAD"]).trim().to_owned();
        let measured = Measured::load(&dir, 100, 50, &mut |_, _, _| {}).unwrap();
        let commits: Vec<&str> = measured.changes.iter().map(|c| c.commit.as_str()).collect();
        assert_eq!(commits.len(), 2, "{commits:?}");
        assert!(commits.contains(&own.as_str()), "{commits:?}");
        assert!(commits.contains(&gone.as_str()), "{commits:?}");
        assert_eq!(measured.span_changes, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
