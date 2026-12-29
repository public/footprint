//! Do code metrics predict how many tokens agents spend on a task? `fp mine tokens`.
//!
//! Reading is one way code costs an agent tokens; turns (fix loops, hops between modules),
//! tool output (test runs, large search results) and writing are others, and on every turn the
//! context carries everything read so far. This takes published runs with their token counts
//! (several models, often several runs per task) and asks whether the code a task changes,
//! measured at the task's base commit, predicts what the task cost beyond the task's size.
//!
//! - **Outcomes**, per run: total tokens (input, cache reads and writes, output), turns, output
//!   tokens, and tool output carried forward (each step's output bytes times the turns left
//!   after it: what stays in context). Per task: the median over a model's runs, as a
//!   percentile among the tasks that model ran, averaged over models, so a model's scale and
//!   habits don't weigh.
//! - **Predictors**: the code files the reference patch changes, as the base commit has them:
//!   their size, reach, dependents, two-way neighbours, cycle, affected tests, and how many
//!   directories and modules they span.
//! - **Controls**: the patch's changed lines and files, the task's size as far as the data says.
//!
//! Correlations are Spearman's, raw and with the controls held; anything within ±2/√n (n tasks)
//! is noise. Runs keep only counts and command shapes; no source text is read into them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::process::Stdio;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::snapshot_tree::ReuseTree;
use crate::diff_text::{Line, Reader};
use crate::project::{self, Project};
use crate::scratch::LazyScratch;
use crate::stats::{partial_spearman, spearman};

/// One step of a run, as the runs file gives it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Step {
    pub input_tokens: Option<f64>,
    pub cache_read_tokens: Option<f64>,
    pub output_tokens: Option<f64>,
    pub tool_output_bytes: Option<f64>,
}

/// One run: a model's attempt at a task.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Run {
    pub source: String,
    pub model: String,
    /// The agent's configuration (scaffold, model, effort), when the source has several per
    /// model: runs are compared within one.
    pub agent_config_id: Option<String>,
    pub instance_id: String,
    pub resolved: Option<bool>,
    pub turns: Option<f64>,
    /// Tool calls, for scaffolds that don't count turns.
    pub tool_calls: Option<f64>,
    /// Input tokens, cache reads and writes included.
    pub input_tokens: Option<f64>,
    pub cache_read_tokens: Option<f64>,
    pub cache_write_tokens: Option<f64>,
    pub output_tokens: Option<f64>,
    /// Reasoning ("thinking") tokens, where the source reports them apart.
    pub reasoning_tokens: Option<f64>,
    pub cost_usd: Option<f64>,
    pub steps: Vec<Step>,
}

/// A task: where its repository was, and the reference patch.
#[derive(Clone, Debug, Deserialize)]
pub struct Task {
    pub instance_id: String,
    pub repo: String,
    pub base_commit: String,
    #[serde(default)]
    pub patch: String,
    /// The commit after the patch, when known: the change is measured there (so files it adds
    /// count, and the code it adds is scored), falling back to `base_commit` when none of its
    /// code files exist there.
    #[serde(default)]
    pub head_commit: Option<String>,
}

/// The outcomes measured per run.
pub const OUTCOMES: &[&str] = &[
    "total_tokens",
    "turns",
    "output_tokens",
    "reasoning_tokens",
    "carried_output",
    // Whether the run failed the task (its tests didn't pass): agents' mistakes rather than
    // their cost. Per task, after normalising per agent configuration, the share failing.
    "failed",
];

impl Run {
    fn outcome(&self, name: &str) -> Option<f64> {
        match name {
            // Input counts cache reads and writes already.
            "total_tokens" => match (self.input_tokens, self.output_tokens) {
                (None, None) => None,
                (i, o) => Some(i.unwrap_or(0.0) + o.unwrap_or(0.0)),
            },
            "turns" => self
                .turns
                .or(self.tool_calls)
                .or((!self.steps.is_empty()).then_some(self.steps.len() as f64)),
            "output_tokens" => self.output_tokens,
            "failed" => self.resolved.map(|r| f64::from(!r)),
            "reasoning_tokens" => self.reasoning_tokens,
            "carried_output" => {
                let n = self.steps.len();
                let any = self.steps.iter().any(|s| s.tool_output_bytes.is_some());
                any.then(|| {
                    self.steps
                        .iter()
                        .enumerate()
                        .map(|(k, s)| s.tool_output_bytes.unwrap_or(0.0) * (n - k) as f64)
                        .sum()
                })
            }
            _ => None,
        }
    }
}

/// What the reference patch changes: per file, the lines it changes; and the files and lines in
/// Each changed file's hunks, as (first, last) lines of the old file, from a unified diff.
pub fn patch_hunks(patch: &str) -> BTreeMap<String, Vec<(usize, usize)>> {
    let mut out: BTreeMap<String, Vec<(usize, usize)>> = BTreeMap::new();
    let mut current: Option<String> = None;
    for l in patch.lines() {
        if let Some(rest) = l.strip_prefix("diff --git ") {
            current = crate::gitpath::diff_git_path(rest);
        } else if let Some(h) = l.strip_prefix("@@ -")
            && let Some(p) = &current
        {
            let old = h.split(' ').next().unwrap_or("");
            let (start, len) = old.split_once(',').map_or((old, "1"), |(a, b)| (a, b));
            let (start, len): (usize, usize) =
                (start.parse().unwrap_or(0), len.parse().unwrap_or(1));
            out.entry(p.clone())
                .or_default()
                .push((start, start.saturating_add(len.max(1) - 1)));
        }
    }
    out
}

/// The changed and the added lines of each file in a unified diff.
pub(crate) fn patch_lines_by_file(patch: &str) -> BTreeMap<String, (String, String)> {
    let mut out: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut current: Option<String> = None;
    let mut reader = Reader::default();
    for l in patch.lines() {
        let (added, text) = match reader.read(l) {
            Line::Added(text) => (true, text),
            Line::Removed(text) => (false, text),
            Line::Other(l) => {
                if let Some(rest) = l.strip_prefix("diff --git ") {
                    current = crate::gitpath::diff_git_path(rest);
                }
                continue;
            }
            _ => continue,
        };
        if let Some(p) = &current {
            let e = out.entry(p.clone()).or_default();
            e.0.push_str(text);
            e.0.push('\n');
            if added {
                e.1.push_str(text);
                e.1.push('\n');
            }
        }
    }
    out
}

/// Where a change's edits fall in its code files (hunks, the span from the first to the last,
/// the largest gap between two, and the span against the file's lines) and how many names it
/// involves: distinct identifiers in its changed lines, and those it adds that the file didn't
/// use before.
fn placement_and_symbols(
    p: &Project,
    before: Before,
    task: &Task,
    code: &[usize],
    relative: &dyn Fn(&str) -> Option<String>,
    v: &mut BTreeMap<&'static str, f64>,
) -> Result<(), String> {
    let hunks = patch_hunks(&task.patch);
    let lines = patch_lines_by_file(&task.patch);
    let (mut n, mut span, mut gap, mut rel) = (0usize, 0usize, 0usize, 0.0f64);
    let mut changed = BTreeSet::new();
    let mut new = BTreeSet::new();
    let mut comments = 0usize;
    let mut added_total = 0usize;
    let rules = crate::typing::Rules::new(&p.config.typing).unwrap_or_default();
    let mut typed = (0u32, 0u32, 0u32);
    for &i in code {
        let f = &p.files[i];
        let Some(path) = relative(&f.path) else {
            continue;
        };
        if let Some(hs) = hunks.get(&path) {
            let mut hs = hs.clone();
            hs.sort_unstable();
            n += hs.len();
            if let (Some(first), Some(last)) = (hs.first(), hs.last()) {
                let s = last.1.saturating_sub(first.0);
                span = span.max(s);
                rel = rel.max(s as f64 / f.sloc.max(1) as f64);
            }
            for w in hs.windows(2) {
                gap = gap.max(w[1].0.saturating_sub(w[0].1));
            }
        }
        if let Some((all, added)) = lines.get(&path) {
            changed.extend(crate::symbols::identifiers(f.language, all));
            let known: BTreeSet<String> = before(&path)?
                .map(|t| {
                    crate::symbols::identifiers(f.language, &t)
                        .into_iter()
                        .collect()
                })
                .unwrap_or_default();
            new.extend(
                crate::symbols::identifiers(f.language, added)
                    .into_iter()
                    .filter(|w| !known.contains(w)),
            );
            comments += comments_added(f.language, added);
            added_total += added.lines().count();
            let (e, a, s) = crate::typing::added(&rules, f.language, Path::new(&path), added);
            typed = (typed.0 + e, typed.1 + a, typed.2 + s);
        }
    }
    v.insert("hunks", n as f64);
    v.insert("hunk_span_max", span as f64);
    v.insert("hunk_gap_max", gap as f64);
    v.insert("hunk_span_rel_max", rel);
    v.insert("symbols_changed", changed.len() as f64);
    v.insert("new_symbols", new.len() as f64);
    v.insert("comments_added", comments as f64);
    v.insert("type_escapes_added", f64::from(typed.0));
    v.insert("type_assertions_added", f64::from(typed.1));
    v.insert("type_suppressions_added", f64::from(typed.2));
    if let Some(share) = comment_share(comments, added_total) {
        v.insert("comment_share_added", share);
    }
    Ok(())
}

/// The share of a change's added code lines that are comment-only: `None` when it adds no
/// code lines.
pub(crate) fn comment_share(comments: usize, added: usize) -> Option<f64> {
    (added > 0).then(|| comments as f64 / added as f64)
}

/// Comment-only lines among a change's added lines in one file (`Language::comment_only`,
/// the same test SZZ uses to leave comments out of the lines it blames).
pub(crate) fn comments_added(language: crate::lang::Language, added: &str) -> usize {
    added
        .lines()
        .filter(|l| !l.trim().is_empty() && language.comment_only(l))
        .count()
}

/// all.
pub fn patch_changes(patch: &str) -> BTreeMap<String, usize> {
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    let mut current: Option<String> = None;
    let mut reader = Reader::default();
    for l in patch.lines() {
        match reader.read(l) {
            Line::Other(l) => {
                if let Some(rest) = l.strip_prefix("diff --git ") {
                    current = crate::gitpath::diff_git_path(rest);
                    if let Some(p) = &current {
                        out.entry(p.clone()).or_default();
                    }
                }
            }
            Line::Added(_) | Line::Removed(_) => {
                if let Some(p) = &current {
                    *out.entry(p.clone()).or_default() += 1;
                }
            }
            _ => {}
        }
    }
    out
}

/// The new-side lines the patch changes, per file: added lines, and for a pure deletion the
/// line it leaves in their place.
pub fn patch_new_lines(patch: &str) -> BTreeMap<String, BTreeSet<usize>> {
    let mut out: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    let mut current: Option<String> = None;
    let mut new = 0usize;
    let mut reader = Reader::default();
    for l in patch.lines() {
        match reader.read(l) {
            Line::Other(l) => {
                if let Some(rest) = l.strip_prefix("diff --git ") {
                    current = crate::gitpath::diff_git_path(rest);
                }
            }
            Line::Hunk(hunk) => new = hunk.new_start,
            Line::Added(_) => {
                if let Some(p) = &current {
                    out.entry(p.clone()).or_default().insert(new);
                }
                new = new.saturating_add(1);
            }
            Line::Removed(_) => {
                if let Some(p) = &current {
                    out.entry(p.clone()).or_default().insert(new.max(1));
                }
            }
            Line::Context => new = new.saturating_add(1),
        }
    }
    out
}

/// The old-side lines the patch changes, per file: removed lines, and for a pure insertion the
/// line it follows.
pub fn patch_old_lines(patch: &str) -> BTreeMap<String, BTreeSet<usize>> {
    let mut out: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    let mut current: Option<String> = None;
    let mut old = 0usize;
    let mut reader = Reader::default();
    for l in patch.lines() {
        match reader.read(l) {
            Line::Other(l) => {
                if let Some(rest) = l.strip_prefix("diff --git ") {
                    current = crate::gitpath::diff_git_path(rest);
                }
            }
            Line::Hunk(hunk) => old = hunk.old_start,
            Line::Removed(_) => {
                if let Some(p) = &current {
                    out.entry(p.clone()).or_default().insert(old);
                }
                old = old.saturating_add(1);
            }
            Line::Added(_) => {
                if let Some(p) = &current {
                    out.entry(p.clone())
                        .or_default()
                        .insert(old.saturating_sub(1).max(1));
                }
            }
            Line::Context => old = old.saturating_add(1),
        }
    }
    out
}

/// The predictors and controls for one task, from its repository at the base commit.
#[derive(Clone, Debug, Default, Serialize)]
pub struct TaskCode {
    pub instance_id: String,
    pub values: BTreeMap<&'static str, f64>,
    /// The same file metrics of each changed code file on its own, by path.
    pub files: BTreeMap<String, BTreeMap<&'static str, f64>>,
}

/// Predictors first, then the controls.
pub const PREDICTORS: &[&str] = &[
    // The functions the patch changes (innermost holding a changed line).
    "functions_changed",
    "fn_cognitive_max",
    "fn_cyclomatic_max",
    "fn_nesting_max",
    "fn_params_max",
    "fn_lines_sum",
    "fn_imported_names_max",
    "file_cognitive_max",
    // The files.
    "code_files_changed",
    "size_sum",
    "size_max",
    "reach_sum",
    "reach_max",
    "dependents_max",
    "two_way_partners",
    "cycle_max",
    "affected_tests_max",
    "dirs_spanned",
    "modules_spanned",
    // Where in its files a change's edits fall, and how many names it involves.
    "hunks",
    "hunk_span_max",
    "hunk_gap_max",
    "hunk_span_rel_max",
    "symbols_changed",
    "new_symbols",
    // Comment-only lines the change adds to its code files, and their share of the lines it
    // adds there (left out of a change that adds none of its code files' lines).
    "comments_added",
    "comment_share_added",
    // The type escapes, assertions and suppressions the change adds to its code files
    // (`crate::typing`, read from its added lines).
    "type_escapes_added",
    "type_assertions_added",
    "type_suppressions_added",
];
pub const CONTROLS: &[&str] = &["patch_lines", "patch_files"];
/// Harder controls: the repository's size in code tokens, and the size of what the predictor
/// describes: the changed functions' tokens for function metrics, the changed files' for others.
pub const REPO_CONTROL: &str = "repo_code_tokens";
const FN_SIZE: &str = "fn_tokens_sum";

/// Which snapshot a task's metrics are read from: the commit before the change (every file
/// metric is the old file's, changed functions are found by the patch's old-side lines), or the
/// change's own commit (the new file's, changed functions found by its new-side lines).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Base,
    Head,
}

/// A file's text before the change: the identifiers it already used.
type Before<'a> = &'a mut dyn FnMut(&str) -> Result<Option<String>, String>;

fn measure(
    p: &Project,
    repo_dir: &Path,
    task: &Task,
    side: Side,
    before: Before,
) -> Result<TaskCode, String> {
    let relative = crate::overview::relative_to(&p.base);
    let index: HashMap<String, usize> = p
        .files
        .iter()
        .enumerate()
        .filter_map(|(i, f)| Some((relative(&f.path)?, i)))
        .collect();
    let changes = patch_changes(&task.patch);
    let mut v: BTreeMap<&'static str, f64> = BTreeMap::new();
    v.insert("patch_files", changes.len() as f64);
    v.insert(
        REPO_CONTROL,
        p.files
            .iter()
            .filter(|f| !f.is_test)
            .map(|f| f.code_tokens as f64)
            .sum(),
    );
    v.insert("patch_lines", changes.values().sum::<usize>() as f64);
    let code: Vec<usize> = changes
        .keys()
        .filter_map(|path| index.get(path).copied())
        .filter(|&i| !p.files[i].is_test)
        .collect();
    let g = &p.graph.files;
    let max = |f: &dyn Fn(usize) -> f64| code.iter().map(|&i| f(i)).fold(0.0, f64::max);
    let sum = |f: &dyn Fn(usize) -> f64| code.iter().map(|&i| f(i)).sum::<f64>();
    v.insert("code_files_changed", code.len() as f64);
    // Every file metric fp measures, at its worst over the changed code files (a metric with no
    // value for any of them is left out, and the task out of that metric's row).
    for (name, value) in super::agents::metric_names()
        .into_iter()
        .zip(super::agents::max_over(p, &code))
    {
        if let Some(value) = value {
            v.entry(name).or_insert(value);
        }
    }
    let old_lines = match side {
        Side::Base => patch_old_lines(&task.patch),
        Side::Head => patch_new_lines(&task.patch),
    };
    let mut fns: Vec<&crate::measure::FunctionMetrics> = Vec::new();
    for &i in &code {
        let Some(lines) = relative(&p.files[i].path).and_then(|r| old_lines.get(&r).cloned())
        else {
            continue;
        };
        let funcs: Vec<&crate::measure::FunctionMetrics> =
            p.files[i].functions.iter().filter(|f| !f.is_test).collect();
        let mut hit: BTreeSet<usize> = BTreeSet::new();
        for &line in &lines {
            let innermost = funcs
                .iter()
                .enumerate()
                .filter(|(_, f)| f.start_line <= line && line <= f.end_line)
                .min_by_key(|(_, f)| f.end_line - f.start_line);
            if let Some((k, _)) = innermost {
                hit.insert(k);
            }
        }
        fns.extend(hit.into_iter().map(|k| funcs[k]));
    }
    let fmax = |f: &dyn Fn(&crate::measure::FunctionMetrics) -> f64| {
        fns.iter().map(|x| f(x)).fold(0.0, f64::max)
    };
    v.insert("functions_changed", fns.len() as f64);
    v.insert("fn_cognitive_max", fmax(&|f| f.cognitive as f64));
    v.insert("fn_cyclomatic_max", fmax(&|f| f.cyclomatic as f64));
    v.insert("fn_nesting_max", fmax(&|f| f64::from(f.nesting)));
    v.insert("fn_params_max", fmax(&|f| f.params as f64));
    v.insert("fn_lines_sum", fns.iter().map(|f| f.sloc as f64).sum());
    v.insert("fn_imported_names_max", fmax(&|f| f.imported_names as f64));
    v.insert(
        "fn_comment_density_max",
        fmax(&|f| f.comment_density.unwrap_or(0.0)),
    );
    v.insert(FN_SIZE, fns.iter().map(|f| f.lexical_tokens as f64).sum());
    v.insert(
        "file_cognitive_max",
        max(&|i| p.files[i].max_cognitive as f64),
    );
    v.insert("size_sum", sum(&|i| p.files[i].code_tokens as f64));
    v.insert("size_max", max(&|i| p.files[i].code_tokens as f64));
    v.insert("reach_sum", sum(&|i| g[i].reach_code_tokens as f64));
    v.insert("reach_max", max(&|i| g[i].reach_code_tokens as f64));
    v.insert("dependents_max", max(&|i| g[i].afferent as f64));
    v.insert("cycle_max", max(&|i| g[i].cycle_size as f64));
    v.insert("affected_tests_max", max(&|i| g[i].affected_tests as f64));
    let mut partners: BTreeSet<usize> = BTreeSet::new();
    for &i in &code {
        for &d in &g[i].dependencies {
            if g[d].dependencies.contains(&i) {
                partners.insert(d);
            }
        }
    }
    v.insert("two_way_partners", partners.len() as f64);
    let dirs: BTreeSet<&str> = changes
        .keys()
        .filter(|path| index.get(*path).is_some_and(|&i| !p.files[i].is_test))
        .map(|path| path.rsplit_once('/').map_or("", |(d, _)| d))
        .collect();
    v.insert("dirs_spanned", dirs.len() as f64);
    let mut modules = super::git::Modules::new(repo_dir);
    let mods: BTreeSet<String> = changes
        .keys()
        .filter(|path| index.get(*path).is_some_and(|&i| !p.files[i].is_test))
        .map(|path| modules.of(path))
        .collect();
    v.insert("modules_spanned", mods.len() as f64);
    placement_and_symbols(p, before, task, &code, &relative, &mut v)?;
    let files = code
        .iter()
        .filter_map(|&i| {
            let per_file = super::agents::metric_names()
                .into_iter()
                .zip(super::agents::max_over(p, &[i]))
                .filter_map(|(name, value)| Some((name, value?)))
                .collect();
            Some((relative(&p.files[i].path)?, per_file))
        })
        .collect();
    Ok(TaskCode {
        instance_id: task.instance_id.clone(),
        values: v,
        files,
    })
}

/// Each outcome's per-task score: the median of an agent configuration's runs (a model in a
/// scaffold), as a percentile among that configuration's tasks, averaged over the
/// configurations that ran the task.
pub fn scores(runs: &[Run]) -> BTreeMap<&'static str, HashMap<String, f64>> {
    let mut out = BTreeMap::new();
    for &name in OUTCOMES {
        let mut by_model: BTreeMap<(String, String), BTreeMap<String, Vec<f64>>> = BTreeMap::new();
        for r in runs {
            if let Some(x) = r.outcome(name) {
                let config = r.agent_config_id.clone().unwrap_or_else(|| r.model.clone());
                by_model
                    .entry((r.source.clone(), config))
                    .or_default()
                    .entry(r.instance_id.clone())
                    .or_default()
                    .push(x);
            }
        }
        let mut sums: HashMap<String, (f64, usize)> = HashMap::new();
        for tasks in by_model.values() {
            if tasks.len() < 5 {
                continue;
            }
            let medians: Vec<(String, f64)> = tasks
                .iter()
                .map(|(t, xs)| (t.clone(), median(xs.clone())))
                .collect();
            let values: Vec<f64> = medians.iter().map(|m| m.1).collect();
            let ranks = crate::stats::ranks(&values);
            let n = values.len() as f64;
            for ((t, _), r) in medians.iter().zip(ranks) {
                let e = sums.entry(t.clone()).or_default();
                e.0 += (r - 1.0) / (n - 1.0).max(1.0);
                e.1 += 1;
            }
        }
        out.insert(
            name,
            sums.into_iter()
                .map(|(t, (s, n))| (t, s / n as f64))
                .collect(),
        );
    }
    out
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n == 0 {
        0.0
    } else if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Correlation {
    pub outcome: &'static str,
    pub predictor: &'static str,
    pub n: usize,
    pub raw: Option<f64>,
    pub beyond_task_size: Option<f64>,
    /// Beyond the task's size, the repository's size and (for other predictors) the changed
    /// files' size.
    pub beyond_repo_and_size: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TokensReport {
    pub runs: usize,
    pub models: usize,
    pub tasks_measured: usize,
    pub tasks_skipped: usize,
    pub correlations: Vec<Correlation>,
    pub tasks: Vec<TaskCode>,
}

/// Measure every task's repository at its base commit and correlate.
/// Measure each task's files at its snapshot, `(repo, base commit)` by `(repo, base commit)`:
/// `dir_of` gives a repository's clone. A task with a `head_commit` is measured at that commit
/// instead (so a change that only adds files counts, and the code it adds is what is scored),
/// unless none of its code files exist there; then at its base. Returns the tasks measured and
/// how many were skipped.
pub fn measure_snapshots(
    by_snapshot: &BTreeMap<(String, String), Vec<&Task>>,
    dir_of: impl Fn(&str) -> Result<std::path::PathBuf>,
    progress: &mut impl FnMut(&str, usize, usize),
) -> (Vec<TaskCode>, usize) {
    measure_snapshots_with(by_snapshot, dir_of, progress, SnapshotState::default())
}

fn measure_snapshots_with(
    by_snapshot: &BTreeMap<(String, String), Vec<&Task>>,
    dir_of: impl Fn(&str) -> Result<std::path::PathBuf>,
    progress: &mut impl FnMut(&str, usize, usize),
    mut state: SnapshotState,
) -> (Vec<TaskCode>, usize) {
    // Tasks with a head commit are measured there first, by (repo, head commit).
    let mut by_head: BTreeMap<(String, String), Vec<&Task>> = BTreeMap::new();
    for ((repo, _), ts) in by_snapshot {
        for t in ts {
            if let Some(h) = &t.head_commit {
                by_head
                    .entry((repo.clone(), h.clone()))
                    .or_default()
                    .push(t);
            }
        }
    }
    // Base snapshots that have no task yet are only visited if a head snapshot falls back to
    // them; those with no task at all are not loaded, as nothing would read their measurement.
    let total = by_head.len()
        + by_snapshot
            .values()
            .filter(|ts| ts.iter().any(|t| t.head_commit.is_none()))
            .count();
    let mut measured = Vec::new();
    let mut skipped = 0;
    let mut at_base: BTreeMap<(String, String), Vec<&Task>> = BTreeMap::new();
    // Snapshots are visited oldest first within a repository, so that neighbours share the most
    // and the cache can drop what recent snapshots didn't use; results are put back in key
    // order, so the output does not depend on the visiting order.
    let mut head_out: BTreeMap<(String, String), Vec<(&Task, TaskCode)>> = BTreeMap::new();
    for (done, key) in time_order(by_head.keys(), &dir_of).into_iter().enumerate() {
        progress("measuring", done, total);
        let (ts, (repo, commit)) = (&by_head[&key], &key);
        let mut out = Vec::new();
        skipped += measure_at(
            (repo, commit),
            ts,
            Side::Head,
            &dir_of,
            &mut state,
            &mut out,
        );
        head_out.insert(key, out);
    }
    for out in head_out.into_values() {
        for (t, m) in out {
            if m.values.get("code_files_changed").is_some_and(|&n| n > 0.0) {
                measured.push(m);
            } else {
                at_base
                    .entry((t.repo.clone(), t.base_commit.clone()))
                    .or_default()
                    .push(t);
            }
        }
    }
    for (key, ts) in by_snapshot {
        let rest: Vec<&Task> = ts
            .iter()
            .copied()
            .filter(|t| t.head_commit.is_none())
            .collect();
        if !rest.is_empty() {
            at_base.entry(key.clone()).or_default().extend(rest);
        }
    }
    let mut base_out: BTreeMap<(String, String), Vec<(&Task, TaskCode)>> = BTreeMap::new();
    let base_total = at_base.len();
    for (base_done, key) in time_order(at_base.keys(), &dir_of).into_iter().enumerate() {
        progress("measuring the version before", base_done, base_total);
        let (ts, (repo, commit)) = (&at_base[&key], &key);
        let mut out = Vec::new();
        skipped += measure_at(
            (repo, commit),
            ts,
            Side::Base,
            &dir_of,
            &mut state,
            &mut out,
        );
        base_out.insert(key, out);
    }
    for out in base_out.into_values() {
        measured.extend(out.into_iter().map(|(_, m)| m));
    }
    state.tree.discard();
    drop(state);
    (measured, skipped)
}

/// How many of the latest snapshots' files a repository's cache keeps: a file none of them
/// contained has not been seen for that long, and a later snapshot is unlikely to bring it back.
pub(crate) const CACHE_KEEP_SNAPSHOTS: u64 = 3;

/// `keys` ordered by repository, then commit time (oldest first), then commit id. A commit whose
/// time git can't say comes first among its repository's.
fn time_order<'k>(
    keys: impl Iterator<Item = &'k (String, String)>,
    dir_of: &impl Fn(&str) -> Result<std::path::PathBuf>,
) -> Vec<(String, String)> {
    let keys: Vec<&(String, String)> = keys.collect();
    let mut ordered = Vec::with_capacity(keys.len());
    // Keys come grouped by repository (BTreeMap order).
    for group in keys.chunk_by(|a, b| a.0 == b.0) {
        let times = dir_of(&group[0].0)
            .map(|dir| commit_times(&dir, group.iter().map(|k| k.1.as_str())))
            .unwrap_or_default();
        let mut group: Vec<&(String, String)> = group.to_vec();
        group.sort_by_key(|k| (times.get(&k.1).copied().unwrap_or(i64::MIN), &k.1));
        ordered.extend(group.into_iter().cloned());
    }
    ordered
}

/// The committer times of `commits` in `repo`; empty when git can't say.
fn commit_times<'c>(
    repo: &Path,
    commits: impl Iterator<Item = &'c str>,
) -> std::collections::HashMap<String, i64> {
    use std::io::Write;
    let mut times = std::collections::HashMap::new();
    let Ok(mut child) = crate::diff_text::command(repo)
        .args([
            "log",
            "--no-walk=unsorted",
            "--ignore-missing",
            "--format=%H %ct",
            "--stdin",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return times;
    };
    let ids: Vec<&str> = commits
        .filter(|c| !c.starts_with('-') && !c.contains(['\n', '\0']))
        .collect();
    let Some(mut stdin) = child.stdin.take() else {
        return times;
    };
    // Written from a thread: git answers while it reads, and a long list would fill both pipes.
    let input: String = ids.iter().map(|c| format!("{c}\n")).collect();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let Ok(out) = child.wait_with_output() else {
        return times;
    };
    let _ = writer.join();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if let Some((id, t)) = line.split_once(' ')
            && let Ok(t) = t.parse::<i64>()
        {
            times.insert(id.to_owned(), t);
        }
    }
    times
}

/// What one `measure_snapshots` call carries between snapshots: the file-measurement cache,
/// the repository's reusable tree, its blob reader, and one scratch folder shared by all its
/// snapshots (made when the first one exports).
struct SnapshotState {
    cache: Option<(String, std::sync::Arc<crate::walk::Cache>)>,
    blobs: Option<(String, crate::blob_batch::BlobReader)>,
    tree: ReuseTree,
    scratch: LazyScratch,
}

impl Default for SnapshotState {
    fn default() -> Self {
        Self {
            cache: None,
            blobs: None,
            tree: ReuseTree::default(),
            scratch: LazyScratch::new("fp-tokens"),
        }
    }
}

/// Measure `ts` at one snapshot; returns how many were skipped.
fn measure_at<'a>(
    (repo, commit): (&str, &str),
    ts: &[&'a Task],
    side: Side,
    dir_of: &impl Fn(&str) -> Result<std::path::PathBuf>,
    state: &mut SnapshotState,
    out: &mut Vec<(&'a Task, TaskCode)>,
) -> usize {
    // One repository's snapshots share most of their files: measure each version of a file once.
    if state.cache.as_ref().is_none_or(|(r, _)| r != repo) {
        state.cache = Some((repo.to_owned(), std::sync::Arc::default()));
    }
    let dir = match dir_of(repo) {
        Ok(d) => d,
        Err(e) => {
            crate::sanitize::eprintln(format_args!("\nfp: {repo}: {e:#}"));
            return ts.len();
        }
    };
    if state.blobs.as_ref().is_none_or(|(r, _)| r != repo) {
        state.blobs = Some((repo.to_owned(), crate::blob_batch::BlobReader::new(&dir)));
    }
    let prepared = (|| {
        crate::mine::join::check_revision(commit)?;
        let SnapshotState { tree, scratch, .. } = state;
        tree.prepare_tracked(scratch.get()?.path(), repo, &dir, commit)
    })();
    let (tree, changed) = match prepared {
        Ok(prepared) => (prepared.path, prepared.changed),
        Err(e) => {
            crate::sanitize::eprintln(format_args!("\nfp: {repo} {commit}: {e:#}"));
            return ts.len();
        }
    };
    let shared = state.cache.as_ref().map(|(_, c)| c.clone());
    if let Some(c) = &shared {
        c.begin_snapshot();
        // Only a tree updated in place says which paths changed; an export in full starts
        // afresh, and a changed path is always read rather than served by its path.
        match &changed {
            Some(changed) => c.reuse_paths(changed),
            None => c.start_fresh_paths(),
        }
    }
    let loaded = Project::load(
        std::slice::from_ref(&tree),
        &project::Options {
            history: false,
            agents_db: None,
            cache: shared.clone(),
            clones: false,
            ..project::Options::default()
        },
    );
    if let Some(c) = &shared {
        c.evict_unused(CACHE_KEEP_SNAPSHOTS);
    }
    let p = match loaded {
        Ok(p) => p,
        Err(e) => {
            crate::sanitize::eprintln(format_args!("\nfp: {repo} {commit}: {e:#}"));
            state.tree.discard();
            return ts.len();
        }
    };
    let mut skipped = 0;
    match side {
        Side::Base => {
            for &t in ts {
                let mut before =
                    |path: &str| Ok::<_, String>(std::fs::read_to_string(tree.join(path)).ok());
                match measure(&p, &tree, t, side, &mut before) {
                    Ok(m) => out.push((t, m)),
                    Err(e) => {
                        crate::sanitize::eprintln(format_args!("\nfp: {repo} {commit}: {e}"));
                        skipped += 1;
                    }
                }
            }
        }
        Side::Head => {
            let blobs = &mut state
                .blobs
                .as_mut()
                .expect("blobs set for the repository above")
                .1;
            for &t in ts {
                let base = &t.base_commit;
                let mut before = |path: &str| {
                    blobs
                        .checked_text(&format!("{base}:{path}"))
                        .map_err(|e| e.0)
                };
                match measure(&p, &tree, t, side, &mut before) {
                    Ok(m) => out.push((t, m)),
                    Err(e) => {
                        crate::sanitize::eprintln(format_args!("\nfp: {repo} {commit}: {e}"));
                        skipped += 1;
                    }
                }
            }
        }
    }
    skipped
}

pub fn analyse(
    runs: &[Run],
    tasks: &[Task],
    repos: &Path,
    mut progress: impl FnMut(usize, usize),
) -> Result<TokensReport> {
    let wanted: BTreeSet<&str> = runs.iter().map(|r| r.instance_id.as_str()).collect();
    let mut by_snapshot: BTreeMap<(String, String), Vec<&Task>> = BTreeMap::new();
    for t in tasks
        .iter()
        .filter(|t| wanted.contains(t.instance_id.as_str()))
    {
        by_snapshot
            .entry((t.repo.clone(), t.base_commit.clone()))
            .or_default()
            .push(t);
    }
    let (measured, skipped) = measure_snapshots(
        &by_snapshot,
        |repo| super::shell_eval::checkout(repos, repo),
        &mut |_, done, of| progress(done, of),
    );
    let scores = scores(runs);
    let mut correlations = Vec::new();
    for &outcome in OUTCOMES {
        let s = &scores[outcome];
        let rows: Vec<&TaskCode> = measured
            .iter()
            .filter(|t| s.contains_key(&t.instance_id) && t.values["code_files_changed"] > 0.0)
            .collect();
        let y: Vec<f64> = rows.iter().map(|t| s[&t.instance_id]).collect();
        let col = |name: &str| -> Vec<f64> { rows.iter().map(|t| t.values[name]).collect() };
        let controls: Vec<Vec<f64>> = CONTROLS.iter().map(|c| col(c)).collect();
        let repo = col(REPO_CONTROL);
        let size = col("size_sum");
        let fn_size = col(FN_SIZE);
        for &predictor in PREDICTORS.iter().chain(CONTROLS).chain([&REPO_CONTROL]) {
            let is_control = CONTROLS.contains(&predictor) || predictor == REPO_CONTROL;
            // A predictor a task doesn't define (`comment_share_added` on a change adding no
            // lines) leaves that task out of its row.
            let have: Vec<usize> = (0..rows.len())
                .filter(|&i| is_control || rows[i].values.contains_key(predictor))
                .collect();
            let pick = |v: &[f64]| have.iter().map(|&i| v[i]).collect::<Vec<f64>>();
            let x: Vec<f64> = have.iter().map(|&i| rows[i].values[predictor]).collect();
            let y = pick(&y);
            let ctl: Vec<Vec<f64>> = controls.iter().map(|c| pick(c)).collect();
            let ctl_refs: Vec<&[f64]> = ctl.iter().map(Vec::as_slice).collect();
            let r = pick(&repo);
            let sz = pick(&size);
            let fsz = pick(&fn_size);
            let mut hard: Vec<&[f64]> = ctl_refs.clone();
            hard.push(&r);
            if predictor.starts_with("fn_") && predictor != "fn_lines_sum" {
                hard.push(&fsz);
            } else if !predictor.starts_with("size") && !predictor.starts_with("fn_") {
                hard.push(&sz);
            }
            correlations.push(Correlation {
                outcome,
                predictor,
                n: have.len(),
                raw: spearman(&x, &y),
                beyond_task_size: (!is_control)
                    .then(|| partial_spearman(&x, &y, &ctl_refs))
                    .flatten(),
                beyond_repo_and_size: (!is_control)
                    .then(|| partial_spearman(&x, &y, &hard))
                    .flatten(),
            });
        }
        // The file metrics, each over the tasks where it has a value.
        for name in super::agents::metric_names() {
            if PREDICTORS.contains(&name) {
                continue;
            }
            let have: Vec<usize> = (0..rows.len())
                .filter(|&i| rows[i].values.contains_key(name))
                .collect();
            if have.is_empty() && super::agents::is_clone_metric(name) {
                continue;
            }
            let pick = |v: &[f64]| have.iter().map(|&i| v[i]).collect::<Vec<f64>>();
            let x: Vec<f64> = have.iter().map(|&i| rows[i].values[name]).collect();
            let yy = pick(&y);
            let ctl: Vec<Vec<f64>> = controls.iter().map(|c| pick(c)).collect();
            let ctl_refs: Vec<&[f64]> = ctl.iter().map(Vec::as_slice).collect();
            let (r, sz) = (pick(&repo), pick(&size));
            let mut hard: Vec<&[f64]> = ctl_refs.clone();
            hard.push(&r);
            if name != "code_tokens" {
                hard.push(&sz);
            }
            correlations.push(Correlation {
                outcome,
                predictor: name,
                n: have.len(),
                raw: spearman(&x, &yy),
                beyond_task_size: partial_spearman(&x, &yy, &ctl_refs),
                beyond_repo_and_size: partial_spearman(&x, &yy, &hard),
            });
        }
    }
    let models: BTreeSet<(&str, &str)> = runs
        .iter()
        .map(|r| {
            (
                r.source.as_str(),
                r.agent_config_id.as_deref().unwrap_or(r.model.as_str()),
            )
        })
        .collect();
    Ok(TokensReport {
        runs: runs.len(),
        models: models.len(),
        tasks_measured: measured.len(),
        tasks_skipped: skipped,
        correlations,
        tasks: measured,
    })
}

pub fn text(r: &TokensReport) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{} runs by {} agent configurations; {} tasks measured at their base commit ({} skipped)",
        r.runs, r.models, r.tasks_measured, r.tasks_skipped
    );
    let f = |v: Option<f64>| v.map_or_else(|| "    -".to_owned(), |v| format!("{v:+.2}"));
    for &outcome in OUTCOMES {
        let rows: Vec<&Correlation> = r
            .correlations
            .iter()
            .filter(|c| c.outcome == outcome)
            .collect();
        let n = rows.first().map_or(0, |c| c.n);
        if n == 0 {
            continue;
        }
        let _ = writeln!(
            out,
            "\n{outcome} (per task, model-normalised; n={n}, |ρ| under {:.2} is noise)",
            2.0 / (n as f64).sqrt()
        );
        let _ = writeln!(
            out,
            "  {:<20} {:>6} {:>12} {:>18}",
            "", "raw", "beyond task", "+ repo, file size"
        );
        for c in rows {
            let _ = writeln!(
                out,
                "  {:<20} {:>6} {:>12} {:>18}",
                c.predictor,
                f(c.raw),
                f(c.beyond_task_size),
                f(c.beyond_repo_and_size)
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{Scratch, within};

    #[test]
    fn time_order_visits_oldest_first_and_missing_first() {
        let tmp = std::env::temp_dir().join(format!("fp-time-order-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let git = |args: &[&str], date: Option<&str>, nonce: &str| {
            let mut c = std::process::Command::new("git");
            c.arg("-C").arg(&tmp).args(args);
            if let Some(d) = date {
                c.env("GIT_AUTHOR_DATE", d)
                    .env("GIT_COMMITTER_DATE", d)
                    .env("GIT_AUTHOR_NAME", "t")
                    .env("GIT_AUTHOR_EMAIL", "t@example.com")
                    .env("GIT_COMMITTER_NAME", "t")
                    .env("GIT_COMMITTER_EMAIL", "t@example.com");
            }
            let out = c.output().unwrap();
            assert!(out.status.success(), "{nonce}: {out:?}");
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        git(&["init", "-q"], None, "init");
        git(
            &["commit", "--allow-empty", "-qm", "older"],
            Some("2025-01-01T00:00:00Z"),
            "older",
        );
        let older = git(&["rev-parse", "HEAD"], None, "rev-parse older");
        // Until the newer commit's id sorts before the older one, commit-id order would differ.
        let mut newer = String::new();
        for i in 0..100 {
            let nonce = format!("newer-{i}");
            git(
                &["commit", "--allow-empty", "-qm", nonce.as_str()],
                Some("2025-02-01T00:00:00Z"),
                &nonce,
            );
            newer = git(&["rev-parse", "HEAD"], None, "rev-parse newer");
            if newer < older {
                break;
            }
        }
        assert!(newer < older);
        let missing = "0".repeat(40);
        let keys = [
            ("r".to_owned(), newer.clone()),
            ("r".to_owned(), missing.clone()),
            ("r".to_owned(), older.clone()),
        ];
        let ordered = time_order(keys.iter(), &|_| Ok(std::path::PathBuf::from(&tmp)));
        assert_eq!(
            ordered,
            vec![
                ("r".to_owned(), missing),
                ("r".to_owned(), older),
                ("r".to_owned(), newer),
            ]
        );
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn comments_added_counts_only_comment_lines() {
        let patch = "diff --git a/a.py b/a.py\n--- a/a.py\n+++ b/a.py\n@@ -0,0 +1,4 @@\n+x = 1  # not alone\n+# a note\n+\n+# another\n";
        let lines = patch_lines_by_file(patch);
        let added = &lines["a.py"].1;
        // Two comment lines of four added: the trailing comment is code, the blank line none.
        assert_eq!(added.lines().count(), 4);
        assert_eq!(comments_added(crate::lang::Language::Python, added), 2);
        let patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -0,0 +1,3 @@\n+/// doc\n+let x = 1;\n+/* block */\n";
        let lines = patch_lines_by_file(patch);
        let added = &lines["a.rs"].1;
        assert_eq!(comments_added(crate::lang::Language::Rust, added), 2);
        // The share of added lines that are comments; none for a change adding no lines.
        assert_eq!(comment_share(2, 4), Some(0.5));
        assert_eq!(comment_share(0, 0), None);
    }

    #[test]
    fn type_counts_added_read_the_added_lines() {
        let patch = "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -1,2 +1,5 @@\n let kept: any = 1;\n+let a: any = 2;\n+let b = c as D;\n+// @ts-ignore\n+let e = f as const;\n";
        let lines = patch_lines_by_file(patch);
        let added = &lines["a.ts"].1;
        // The context line isn't added: one escape, one assertion, one suppression.
        let rules = crate::typing::Rules::standard();
        assert_eq!(
            crate::typing::added(
                rules,
                crate::lang::Language::TypeScript,
                Path::new("a.ts"),
                added
            ),
            (1, 1, 1)
        );
    }

    #[test]
    fn hunks_are_old_line_ranges_per_file() {
        let patch = "diff --git a/x.py b/x.py\n--- a/x.py\n+++ b/x.py\n@@ -3,2 +3,3 @@\n a\n-b\n+c\n+d\n@@ -40 +41 @@\n-e\n+f\n";
        let h = patch_hunks(patch);
        assert_eq!(h["x.py"], vec![(3, 4), (40, 40)]);
        let lines = patch_lines_by_file(patch);
        assert_eq!(lines["x.py"].0, "b\nc\nd\ne\nf\n");
        assert_eq!(lines["x.py"].1, "c\nd\nf\n");
    }

    #[test]
    fn patch_paths_keep_non_ascii_and_spaces() {
        let plain = "diff --git a/caf\u{e9}.py b/caf\u{e9}.py\n--- a/caf\u{e9}.py\n+++ b/caf\u{e9}.py\n@@ -0,0 +1 @@\n+x = 1\n";
        let quoted = "diff --git \"a/caf\\303\\251.py\" \"b/caf\\303\\251.py\"\n--- \"a/caf\\303\\251.py\"\n+++ \"b/caf\\303\\251.py\"\n@@ -0,0 +1 @@\n+x = 1\n";
        let spaced = "diff --git a/with space.py b/with space.py\n--- a/with space.py\t\n+++ b/with space.py\t\n@@ -0,0 +1 @@\n+x = 1\n";
        for (patch, path) in [
            (plain, "caf\u{e9}.py"),
            (quoted, "caf\u{e9}.py"),
            (spaced, "with space.py"),
        ] {
            assert_eq!(patch_changes(patch).get(path), Some(&1));
            assert!(patch_lines_by_file(patch).contains_key(path));
            assert!(patch_hunks(patch).contains_key(path));
        }
    }

    #[test]
    fn patch_lines_per_file() {
        let p = "diff --git a/x.py b/x.py\n--- a/x.py\n+++ b/x.py\n@@ -1,2 +1,2 @@\n-a\n+b\n c\ndiff --git a/y.py b/y.py\n--- a/y.py\n+++ b/y.py\n@@ -0,0 +1 @@\n+d\n";
        let c = patch_changes(p);
        assert_eq!(c.get("x.py"), Some(&2));
        assert_eq!(c.get("y.py"), Some(&1));
    }

    #[test]
    fn new_side_lines() {
        let p = "diff --git a/x.py b/x.py\n--- a/x.py\n+++ b/x.py\n@@ -10,3 +10,3 @@\n a\n-b\n+c\n d\n@@ -40,2 +40,3 @@\n e\n+f\n g\n";
        let l = patch_new_lines(p);
        assert_eq!(l["x.py"].iter().copied().collect::<Vec<_>>(), [11, 41]);
    }

    #[test]
    fn old_side_lines() {
        let p = "diff --git a/x.py b/x.py\n--- a/x.py\n+++ b/x.py\n@@ -10,3 +10,3 @@\n a\n-b\n+c\n d\n@@ -40,2 +40,3 @@\n e\n+f\n g\n";
        let l = patch_old_lines(p);
        assert_eq!(l["x.py"].iter().copied().collect::<Vec<_>>(), [11, 40]);
    }

    #[test]
    fn outcomes_and_scores() {
        let run = |model: &str, task: &str, total: f64| Run {
            source: "s".into(),
            model: model.into(),
            instance_id: task.into(),
            input_tokens: Some(total),
            output_tokens: Some(0.0),
            steps: vec![
                Step {
                    tool_output_bytes: Some(10.0),
                    ..Step::default()
                },
                Step {
                    tool_output_bytes: Some(4.0),
                    ..Step::default()
                },
            ],
            ..Run::default()
        };
        let r = run("m", "t", 5.0);
        assert_eq!(r.outcome("total_tokens"), Some(5.0));
        // 10 bytes carried over 2 turns, 4 over 1.
        assert_eq!(r.outcome("carried_output"), Some(24.0));
        assert_eq!(r.outcome("turns"), Some(2.0));
        // A run that solved its task didn't fail; one without a result says nothing.
        let solved = Run {
            resolved: Some(true),
            ..r.clone()
        };
        assert_eq!(solved.outcome("failed"), Some(0.0));
        assert_eq!(r.outcome("failed"), None);
        // Two models ranking five tasks the same way: the scores follow that order.
        let mut runs = Vec::new();
        for m in ["a", "b"] {
            for (i, t) in ["t1", "t2", "t3", "t4", "t5"].iter().enumerate() {
                runs.push(run(
                    m,
                    t,
                    (i as f64 + 1.0) * if m == "a" { 1.0 } else { 100.0 },
                ));
            }
        }
        let s = scores(&runs);
        let total = &s["total_tokens"];
        assert!(total["t1"] < total["t3"] && total["t3"] < total["t5"]);
        assert!((total["t5"] - 1.0).abs() < 1e-9);
    }

    #[test]
    fn lines_that_look_like_headers_are_counted_as_changes() {
        let diff = crate::diff_text::scratch::DIFF;
        let (all, added) = &patch_lines_by_file(diff)["a.py"];
        assert_eq!(all, "-- old dash\n++ new plus\nx8 = 8\n# note\nx8 = 80\n");
        assert_eq!(added, "++ new plus\n# note\nx8 = 80\n");
        assert_eq!(patch_changes(diff)["a.py"], 5);
    }

    #[test]
    fn lines_that_look_like_headers_keep_the_numbers_of_those_after_them() {
        let diff = crate::diff_text::scratch::DIFF;
        assert_eq!(patch_new_lines(diff)["a.py"], BTreeSet::from([2, 8, 9]));
        assert_eq!(patch_old_lines(diff)["a.py"], BTreeSet::from([2, 8]));
        // With context, the line a skipped one would have shifted.
        let diff =
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,4 +1,4 @@\n a\n--- b\n+++ c\n d\n-e\n+f\n";
        assert_eq!(patch_new_lines(diff)["x"], BTreeSet::from([2, 4]));
        assert_eq!(patch_old_lines(diff)["x"], BTreeSet::from([2, 4]));
    }

    #[test]
    fn a_missing_newline_marker_is_no_line() {
        let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -2 +2 @@\n-a\n\\ No newline at end of file\n+b\n\\ No newline at end of file\n";
        assert_eq!(patch_new_lines(diff)["x"], BTreeSet::from([2]));
        assert_eq!(patch_old_lines(diff)["x"], BTreeSet::from([2]));
        // One removed line without a newline, then two added lines: counting the marker as a
        // line would end the hunk and drop the added lines.
        let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -2 +2,2 @@\n-a\n\\ No newline at end of file\n+b\n+c\n";
        assert_eq!(patch_new_lines(diff)["x"], BTreeSet::from([2, 3]));
        assert_eq!(patch_old_lines(diff)["x"], BTreeSet::from([2]));
        assert_eq!(patch_lines_by_file(diff)["x"].1, "b\nc\n");
    }

    #[test]
    fn a_hunk_near_the_top_of_the_number_range_does_not_overflow() {
        let big = usize::MAX;
        let patch =
            format!("diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -{big},1 +{big},1 @@\n-a\n+b\n");
        assert_eq!(patch_hunks(&patch)["x"], [(big, big)]);
        let removed = format!("diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -{big},1 +1,0 @@\n-a\n");
        assert_eq!(patch_old_lines(&removed)["x"], BTreeSet::from([big]));
        let added =
            format!("diff --git a/x b/x\n--- /dev/null\n+++ b/x\n@@ -0,0 +{big},1 @@\n+b\n");
        assert_eq!(patch_new_lines(&added)["x"], BTreeSet::from([big]));
    }

    #[test]
    fn a_task_that_adds_no_line_is_left_out_of_comment_share_alone() {
        let repos = std::env::temp_dir().join(format!("fp-tokens-noadd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repos);
        let repo = repos.join("o__r");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}");
            String::from_utf8(out.stdout).unwrap()
        };
        let commit = |text: &str| {
            std::fs::write(repo.join("m.py"), text).unwrap();
            git(&["add", "m.py"]);
            git(&["commit", "-q", "-m", "c"]);
        };
        git(&["init", "-q"]);
        let mut body = "def f():\n    return 2\n".to_owned();
        commit(&body);
        let (mut tasks, mut runs) = (Vec::new(), Vec::new());
        // Four tasks add a line; the fifth only removes one. A configuration's runs are scored
        // from five tasks up.
        for i in 0..5 {
            body = if i < 4 {
                body.replace("    return", &format!("    a{i} = {i}\n    return"))
            } else {
                body.replace("    a0 = 0\n", "")
            };
            commit(&body);
            tasks.push(Task {
                instance_id: format!("t{i}"),
                repo: "o/r".into(),
                base_commit: git(&["rev-parse", "HEAD~"]).trim().to_owned(),
                patch: git(&["diff", "HEAD~", "HEAD"]),
                head_commit: None,
            });
            runs.push(Run {
                source: "s".into(),
                model: "m".into(),
                instance_id: format!("t{i}"),
                input_tokens: Some(f64::from(10 + i)),
                ..Run::default()
            });
        }
        let report = analyse(&runs, &tasks, &repos, |_, _| {}).unwrap();
        let _ = std::fs::remove_dir_all(&repos);
        let n = |predictor: &str| {
            report
                .correlations
                .iter()
                .find(|c| c.outcome == "total_tokens" && c.predictor == predictor)
                .unwrap()
                .n
        };
        assert_eq!(n("comment_share_added"), 4);
        assert_eq!(n("comments_added"), 5);
        assert_eq!(n("patch_lines"), 5);
    }

    #[test]
    fn changed_file_in_reused_snapshot_is_not_served_from_path_cache() {
        let _serial = crate::scratch::TEST_SCRATCH_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let root =
            std::env::temp_dir().join(format!("fp-tokens-changed-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let _scratch = Scratch::new(root.clone());
        let git = |args: &[&str], date: &str| -> String {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&root)
                .env("GIT_AUTHOR_DATE", date)
                .env("GIT_COMMITTER_DATE", date)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {:?}", out.stderr);
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        git(&["init", "-q"], "2026-01-01T00:00:00Z");
        std::fs::write(root.join("a.py"), "def one():\n    return 1\n").unwrap();
        git(&["add", "a.py"], "2026-01-01T00:00:01Z");
        git(&["commit", "-q", "-m", "c0"], "2026-01-01T00:00:01Z");
        let c0 = git(&["rev-parse", "HEAD"], "2026-01-01T00:00:01Z")
            .trim()
            .to_owned();
        std::fs::write(
            root.join("a.py"),
            "def one():\n    return 1\n\ndef two():\n    return 2\n",
        )
        .unwrap();
        git(&["add", "-A"], "2026-01-01T00:00:02Z");
        git(&["commit", "-q", "-m", "c1"], "2026-01-01T00:00:02Z");
        let c1 = git(&["rev-parse", "HEAD"], "2026-01-01T00:00:02Z")
            .trim()
            .to_owned();
        std::fs::write(
            root.join("a.py"),
            "def one():\n    return 1\n\ndef two():\n    return 2\n\ndef three():\n    return 3\n",
        )
        .unwrap();
        git(&["add", "-A"], "2026-01-01T00:00:03Z");
        git(&["commit", "-q", "-m", "c2"], "2026-01-01T00:00:03Z");
        let c2 = git(&["rev-parse", "HEAD"], "2026-01-01T00:00:03Z")
            .trim()
            .to_owned();
        let p1 = git(&["diff", &c0, &c1], "2026-01-01T00:00:02Z");
        let p2 = git(&["diff", &c1, &c2], "2026-01-01T00:00:03Z");
        let task1 = Task {
            instance_id: "one".into(),
            repo: "r".into(),
            base_commit: c0.clone(),
            head_commit: Some(c1.clone()),
            patch: p1,
        };
        let task2 = Task {
            instance_id: "two".into(),
            repo: "r".into(),
            base_commit: c1.clone(),
            head_commit: Some(c2),
            patch: p2,
        };
        let mut by_snapshot: BTreeMap<(String, String), Vec<&Task>> = BTreeMap::new();
        by_snapshot
            .entry(("r".into(), c0))
            .or_default()
            .push(&task1);
        by_snapshot
            .entry(("r".into(), c1))
            .or_default()
            .push(&task2);
        let repo = root.clone();
        let (measured, skipped) =
            measure_snapshots(&by_snapshot, |_| Ok(repo.clone()), &mut |_, _, _| {});
        assert_eq!(skipped, 0);
        let value = |id: &str, key: &str| {
            measured
                .iter()
                .find(|t| t.instance_id == id)
                .unwrap()
                .values[key]
        };
        // task2 adds `three` at c2. If c1's cached measurement of a.py were served for c2, no
        // function would hold the added lines and functions_changed would be 0.
        assert_eq!(value("one", "functions_changed"), 1.0);
        assert_eq!(value("two", "functions_changed"), 1.0);
        assert!(value("two", "size_sum") > value("one", "size_sum"));
    }

    #[test]
    fn a_directory_at_the_base_is_no_file_text_for_new_symbols() {
        within(
            "a_directory_at_the_base_is_no_file_text_for_new_symbols",
            a_directory_at_the_base_is_no_file_text_for_new_symbols_body,
        );
    }

    fn a_directory_at_the_base_is_no_file_text_for_new_symbols_body() {
        let _serial = crate::scratch::TEST_SCRATCH_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("fp-tokens-nonblob-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let _scratch = Scratch::new(root.clone());
        let git = |repo: &Path, args: &[&str]| -> String {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(repo)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {:?}", out.stderr);
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let make = |name: &str,
                    base: &[(&str, &str)],
                    head: &[(&str, &str)]|
         -> (std::path::PathBuf, String, String, String) {
            let repo = root.join(name);
            std::fs::create_dir_all(&repo).unwrap();
            let write = |files: &[(&str, &str)]| {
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
                git(&repo, &["add", "-A"]);
                git(&repo, &["commit", "-q", "-m", "c"]);
            };
            git(&repo, &["init", "-q"]);
            write(base);
            let base_commit = git(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
            write(head);
            let head_commit = git(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
            let patch = git(&repo, &["diff", base_commit.as_str(), head_commit.as_str()]);
            (repo, base_commit, head_commit, patch)
        };
        let (dir_repo, dir_base, dir_head, dir_patch) = make(
            "dir",
            &[("d.py/inner.py", "q = 1\n"), ("keep.py", "keep = 0\n")],
            &[
                ("d.py", "def inner():\n    return inner_val\n"),
                ("keep.py", "keep = 0\n"),
            ],
        );
        let (abs_repo, abs_base, abs_head, abs_patch) = make(
            "abs",
            &[("keep.py", "keep = 0\n")],
            &[
                ("d.py", "def inner():\n    return inner_val\n"),
                ("keep.py", "keep = 0\n"),
            ],
        );
        let dir_task = Task {
            instance_id: "dir".into(),
            repo: "dir".into(),
            base_commit: dir_base.clone(),
            head_commit: Some(dir_head),
            patch: dir_patch,
        };
        let abs_task = Task {
            instance_id: "abs".into(),
            repo: "abs".into(),
            base_commit: abs_base.clone(),
            head_commit: Some(abs_head),
            patch: abs_patch,
        };
        let mut by_snapshot: BTreeMap<(String, String), Vec<&Task>> = BTreeMap::new();
        by_snapshot
            .entry(("dir".into(), dir_base))
            .or_default()
            .push(&dir_task);
        by_snapshot
            .entry(("abs".into(), abs_base))
            .or_default()
            .push(&abs_task);
        let dir_repo_for = dir_repo.clone();
        let abs_repo_for = abs_repo.clone();
        let (measured, skipped) = measure_snapshots(
            &by_snapshot,
            |repo| {
                Ok(if repo == "dir" {
                    dir_repo_for.clone()
                } else {
                    abs_repo_for.clone()
                })
            },
            &mut |_, _, _| {},
        );
        assert_eq!(skipped, 0);
        assert_eq!(measured.len(), 2);
        let value = |id: &str| {
            measured
                .iter()
                .find(|t| t.instance_id == id)
                .unwrap()
                .values["new_symbols"]
        };
        // A directory is no file text: its listing used to make `inner` look known at base.
        assert_eq!(value("dir"), 2.0);
        assert_eq!(value("dir"), value("abs"));
    }

    #[test]
    fn each_repository_reads_its_own_base_blob_for_new_symbols() {
        let _serial = crate::scratch::TEST_SCRATCH_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("fp-tokens-repos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let _scratch = Scratch::new(root.clone());
        let git = |repo: &Path, args: &[&str]| -> String {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(repo)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {:?}", out.stderr);
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let make =
            |name: &str, base: &str, head: &str| -> (std::path::PathBuf, String, String, String) {
                let repo = root.join(name);
                std::fs::create_dir_all(&repo).unwrap();
                git(&repo, &["init", "-q"]);
                std::fs::write(repo.join("a.py"), base).unwrap();
                git(&repo, &["add", "-A"]);
                git(&repo, &["commit", "-q", "-m", "base"]);
                let base_commit = git(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
                std::fs::write(repo.join("a.py"), head).unwrap();
                git(&repo, &["add", "-A"]);
                git(&repo, &["commit", "-q", "-m", "head"]);
                let head_commit = git(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
                let patch = git(&repo, &["diff", base_commit.as_str(), head_commit.as_str()]);
                (repo, base_commit, head_commit, patch)
            };
        let (a_repo, a_base, a_head, a_patch) = make(
            "a",
            "def f():\n    return kept_a\n",
            "def f():\n    return kept_a + fresh_a\n",
        );
        let (b_repo, b_base, b_head, b_patch) = make(
            "b",
            "def f():\n    return kept_b\n",
            "def f():\n    return kept_b + fresh_b\n",
        );
        let task = |id: &str, repo: &str, base: &str, head: &str, patch: &str| Task {
            instance_id: id.into(),
            repo: repo.into(),
            base_commit: base.into(),
            head_commit: Some(head.into()),
            patch: patch.into(),
        };
        let a = task("a", "a", &a_base, &a_head, &a_patch);
        let b = task("b", "b", &b_base, &b_head, &b_patch);
        let mut by_snapshot: BTreeMap<(String, String), Vec<&Task>> = BTreeMap::new();
        by_snapshot
            .entry(("a".into(), a.base_commit.clone()))
            .or_default()
            .push(&a);
        by_snapshot
            .entry(("b".into(), b.base_commit.clone()))
            .or_default()
            .push(&b);
        let (measured, skipped) = measure_snapshots(
            &by_snapshot,
            |repo| {
                Ok(if repo == "a" {
                    a_repo.clone()
                } else {
                    b_repo.clone()
                })
            },
            &mut |_, _, _| {},
        );
        assert_eq!(skipped, 0);
        assert_eq!(measured.len(), 2);
        let value = |id: &str| {
            measured
                .iter()
                .find(|t| t.instance_id == id)
                .unwrap()
                .values["new_symbols"]
        };
        assert_eq!(value("a"), 1.0);
        assert_eq!(value("b"), 1.0);
    }

    fn tokens_scratch_dirs(base: &Path) -> Vec<std::path::PathBuf> {
        let prefix = format!("fp-tokens-{}-", std::process::id());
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
    fn measure_snapshots_makes_one_scratch_folder_at_the_first_export() {
        let root = std::env::temp_dir().join(format!("fp-tokens-lazy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let _root_guard = Scratch::new(root.clone());
        std::fs::create_dir_all(&root).unwrap();
        let base = std::env::temp_dir().join(format!("fp-tokens-lazy-base-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let _base_guard = Scratch::new(base.clone());
        std::fs::create_dir_all(&base).unwrap();
        let git = |args: &[&str]| -> String {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {:?}", out.stderr);
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        git(&["init", "-q"]);
        std::fs::write(root.join("a.py"), "def f():\n    return 1\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "base"]);
        let base_commit = git(&["rev-parse", "HEAD"]).trim().to_owned();
        std::fs::write(root.join("a.py"), "def f():\n    return 2\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "head"]);
        let head = git(&["rev-parse", "HEAD"]).trim().to_owned();
        let patch = git(&["diff", &base_commit, &head]);
        let task = Task {
            instance_id: "t".into(),
            repo: "r".into(),
            base_commit: base_commit.clone(),
            head_commit: Some(head),
            patch,
        };
        let mut by_snapshot: BTreeMap<(String, String), Vec<&Task>> = BTreeMap::new();
        by_snapshot
            .entry(("r".into(), base_commit))
            .or_default()
            .push(&task);
        let existing = base.join(format!("fp-tokens-{}-0", std::process::id()));
        std::fs::create_dir_all(&existing).unwrap();
        let marker = existing.join("keep.txt");
        std::fs::write(&marker, "x").unwrap();
        let with_marker = tokens_scratch_dirs(&base);
        let state = SnapshotState {
            scratch: LazyScratch::in_dir("fp-tokens", base.clone()),
            ..SnapshotState::default()
        };
        let (measured, skipped) = measure_snapshots_with(
            &by_snapshot,
            |_| {
                assert_eq!(
                    tokens_scratch_dirs(&base),
                    with_marker,
                    "a scratch folder was made before the first export"
                );
                Ok(root.clone())
            },
            &mut |_, _, _| {},
            state,
        );
        assert_eq!(skipped, 0);
        assert_eq!(measured.len(), 1);
        assert_eq!(
            tokens_scratch_dirs(&base),
            with_marker,
            "a scratch folder was left behind or the existing one removed"
        );
        assert!(marker.exists(), "the existing scratch folder was removed");
    }

    #[test]
    fn a_lost_base_blob_leaves_the_head_change_out_as_unmeasured() {
        within(
            "a_lost_base_blob_leaves_the_head_change_out_as_unmeasured",
            a_lost_base_blob_leaves_the_head_change_out_as_unmeasured_body,
        );
    }

    fn a_lost_base_blob_leaves_the_head_change_out_as_unmeasured_body() {
        let _serial = crate::scratch::TEST_SCRATCH_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("fp-tokens-lost-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let _scratch = Scratch::new(root.clone());
        let git = |args: &[&str]| -> String {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {:?}", out.stderr);
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        git(&["init", "-q"]);
        std::fs::write(root.join("a.py"), "def kept():\n    return kept_value\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "base"]);
        let base = git(&["rev-parse", "HEAD"]).trim().to_owned();
        let lost = git(&["rev-parse", &format!("{base}:a.py")])
            .trim()
            .to_owned();
        std::fs::write(
            root.join("a.py"),
            "def kept():\n    return kept_value + fresh_value\n",
        )
        .unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "head"]);
        let head = git(&["rev-parse", "HEAD"]).trim().to_owned();
        let patch = git(&["diff", &base, &head]);
        let object = root
            .join(".git")
            .join("objects")
            .join(&lost[..2])
            .join(&lost[2..]);
        std::fs::remove_file(object).unwrap();
        let task = Task {
            instance_id: "lost".into(),
            repo: "lost".into(),
            base_commit: base.clone(),
            head_commit: Some(head),
            patch,
        };
        let mut by_snapshot: BTreeMap<(String, String), Vec<&Task>> = BTreeMap::new();
        by_snapshot
            .entry(("lost".into(), base))
            .or_default()
            .push(&task);
        let repo = root.clone();
        let (measured, skipped) =
            measure_snapshots(&by_snapshot, |_| Ok(repo.clone()), &mut |_, _, _| {});
        assert_eq!(skipped, 1);
        assert!(
            measured.is_empty(),
            "a change with a lost base blob is left out"
        );
    }
}
