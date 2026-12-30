//! The overview: what fp has to say about a project, in one place, for people and agents.
//!
//! Every source fp has is brought together per file: size and complexity, tests (as code with
//! their own role), the dependency graph, git history, and what agents actually did. Each
//! notable fact is a *finding*: a statement with its evidence and a suggested action. A file
//! is flagged against the rest of its own repository (its worst few percent), with a floor so
//! a small, tidy project isn't flagged for its least-bad file.
//!
//! Files are ordered by the strength of their evidence: what agents did, then what history
//! shows, then what the code's structure suggests. That follows what the mined data has
//! shown so far (docs/research/01-agent-cost-of-code.md): static structure is the weakest
//! predictor of what changes cost.

pub mod copies;
mod findings;
mod history;
mod model;
mod text;

use std::collections::HashMap;
use std::path::Path;

use crate::db::{FileActivity, RepoActivity};
use crate::graph::Graph;
use crate::history::FileHistory;
use crate::lang::Language;
use crate::measure::FileMetrics;

use findings::Thresholds;
pub use history::{History, Hot};
pub use model::{
    Finding, KINDS, Measured, Overall, Overview, PURPOSES, Purpose, Source, Support, basis,
    outcomes, support,
};
pub use text::{finding_text, text, text_with_history_reason, text_with_unborn};

/// Everything fp has to say. `history` and `agents` are what was available (`None`: not
/// measured); `relative` maps each file to its path relative to the repository root, for
/// matching agent records.
pub fn build(
    repo: &str,
    files: &[FileMetrics],
    graph: &Graph,
    history: Option<&[FileHistory]>,
    commits: Option<usize>,
    agents: Option<&RepoActivity>,
    relative: &dyn Fn(&str) -> Option<String>,
) -> Overview {
    build_calibrated(repo, files, graph, history, commits, agents, relative, None)
}

/// `build` with the thresholds this repository's calibration set (`calibrate::band_threshold`).
#[allow(clippy::too_many_arguments)]
pub fn build_calibrated(
    repo: &str,
    files: &[FileMetrics],
    graph: &Graph,
    history: Option<&[FileHistory]>,
    commits: Option<usize>,
    agents: Option<&RepoActivity>,
    relative: &dyn Fn(&str) -> Option<String>,
    calibration: Option<&crate::calibrate::Calibration>,
) -> Overview {
    let code: Vec<usize> = (0..files.len()).filter(|&i| !files[i].is_test).collect();
    let activity: Vec<Option<&FileActivity>> = files
        .iter()
        .map(|f| agents?.files.get(&relative(&f.path)?))
        .collect();
    let t = Thresholds::new(files, graph, history, &activity, &code, calibration);

    let mut found = Vec::new();
    for (i, f) in files.iter().enumerate() {
        let g = &graph.files[i];
        let h = history.map(|h| &h[i]);
        if let Some(a) = activity[i] {
            findings::agents(f, a, &t, &mut found);
        }
        if let Some(focus) = relative(&f.path).and_then(|r| agents?.focus.get(&r)) {
            findings::unfocused(f, focus, &mut found);
        }
        if let Some(h) = h {
            findings::history(f, g, h, &t, files, &mut found);
        }
        findings::code(f, g, h, &t, &mut found);
        if let Some(cycle) = graph.cycles.iter().find(|c| c.first() == Some(&i)) {
            findings::add(
                &mut found,
                &f.path,
                "cycle",
                Source::Code,
                serde_json::json!({"files": cycle.len()}),
                format!("Starts a dependency cycle of {} files", cycle.len()),
                "break the cycle: these files can't be understood one at a time",
            );
        }
        findings::two_way(i, files, graph, &mut found);
        findings::functions(f, &t, &mut found);
    }
    rank(&mut found);

    Overview {
        repo: repo.to_owned(),
        measured: Measured {
            files: files.len(),
            languages: languages(files),
            commits,
            agent_sessions: agents.map(|a| a.sessions),
            agent_tasks: agents.map(|a| a.tasks),
            agent_summary: agents.and_then(|a| a.summary.clone()),
        },
        overall: overall(files, graph, &code),
        findings: found,
        area_findings: Vec::new(),
        model_by_file: Vec::new(),
        copy_groups: Vec::new(),
        history_summary: history
            .map(|h| history::summary(files, h, &code, commits.unwrap_or(0), relative)),
    }
}

/// Add over-selection findings from the repository's test selection: the files whose
/// changes run the most tests they can't affect (by unneeded tests times changes), at most 2
/// per package and 10 in all; then order the findings again.
pub fn add_over_selection(
    o: &mut Overview,
    files: &[FileMetrics],
    selection: &crate::selection::Selection,
    history: Option<&[FileHistory]>,
) {
    let mut cands: Vec<(usize, &crate::selection::Selected, u64)> = selection
        .files
        .iter()
        .enumerate()
        .filter_map(|(i, s)| Some((i, s.as_ref()?)))
        .filter(|(i, s)| {
            !files[*i].is_test
                && !s.test_code
                // The graph sees what reads Rust files; a script or a page in a crate may be
                // read at build or run time, out of its sight.
                && files[*i].language == crate::lang::Language::Rust
                && !s.everything
                && s.unneeded_tests >= 20
                && s.unneeded_tests * 10 >= s.tests * 3
        })
        .map(|(i, s)| {
            let changes = history.map_or(1, |h| u64::from(h[i].changes));
            (i, s, s.unneeded_tests as u64 * changes)
        })
        .filter(|c| c.2 > 0)
        .collect();
    cands.sort_by_key(|c| std::cmp::Reverse(c.2));
    let mut per_package: HashMap<Option<String>, usize> = HashMap::new();
    let mut shown = 0;
    for (i, s, _) in cands {
        let n = per_package.entry(s.package.clone()).or_default();
        if *n >= 2 || shown >= 10 {
            continue;
        }
        *n += 1;
        shown += 1;
        findings::over_selection(&files[i], s, selection.tool, &mut o.findings);
    }
    rank(&mut o.findings);
}

/// Add modules that change together as findings, on the less changed module's directory.
pub fn add_module_pairs(o: &mut Overview, pairs: &[crate::history::ModulePair]) {
    if let Some(h) = &mut o.history_summary {
        history::set_module_pairs(h, pairs);
    }
    for p in pairs {
        let (small, small_changes, other) = if p.a_changes <= p.b_changes {
            (&p.a, p.a_changes, &p.b)
        } else {
            (&p.b, p.b_changes, &p.a)
        };
        findings::add(
            &mut o.findings,
            small,
            "module_co_change",
            Source::History,
            serde_json::json!({"with": other, "together": p.together, "changes": small_changes}),
            format!(
                "Module {small} changed together with {other} in {} of its {small_changes} commits",
                p.together
            ),
            "merge them, or move what they share into a module of its own with an explicit contract, so a change stays in one",
        );
    }
    rank(&mut o.findings);
}

/// Add split points (see `crate::splits`) as findings, and order the findings again.
pub fn add_splits(
    o: &mut Overview,
    files: &[FileMetrics],
    splits: &[Option<crate::splits::Split>],
) {
    for (i, s) in splits.iter().enumerate() {
        if let Some(s) = s {
            findings::split_point(&files[i], s, &mut o.findings);
        }
    }
    rank(&mut o.findings);
}

/// Add the model findings of the areas where `fp report models` calls a difference between
/// models: one per area, and one for each code file in it (for `fp show`). They are kept apart
/// from the findings, so they never change a file's rank. `base` is the repository root,
/// `relative` maps a file to its path from it.
pub fn add_model_outcomes(
    o: &mut Overview,
    files: &[FileMetrics],
    report: &crate::model_report::ModelReport,
    base: &std::path::Path,
    relative: &dyn Fn(&str) -> Option<String>,
) {
    for a in report.areas.iter().filter(|a| !a.called.is_empty()) {
        findings::model_outcomes(&a.area, a, &mut o.area_findings);
    }
    for f in files.iter().filter(|f| !f.is_test) {
        let Some(rel) = relative(&f.path) else {
            continue;
        };
        let area = crate::mine::outcomes::area(base, &rel);
        if let Some(a) = report.areas.iter().find(|a| a.area == area) {
            findings::model_outcomes(&f.path, a, &mut o.model_by_file);
        }
    }
}

/// Order findings by file, files by their evidence (count of agent, then history, then code
/// findings), and within a file best-supported first.
fn rank(findings: &mut [Finding]) {
    let mut by_file: HashMap<&str, [usize; 3]> = HashMap::new();
    for f in findings.iter() {
        by_file.entry(f.path.as_str()).or_default()[2 - f.source as usize] += 1;
    }
    let mut order: Vec<(&str, [usize; 3])> = by_file.into_iter().collect();
    order.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let rank: HashMap<String, usize> = order
        .iter()
        .enumerate()
        .map(|(n, (p, _))| ((*p).to_owned(), n))
        .collect();
    let prior = |kind: &str| crate::priors::later_fixed(kind).map_or(0.0, |p| p.mean);
    findings.sort_by(|a, b| {
        rank[&a.path]
            .cmp(&rank[&b.path])
            .then(a.support.cmp(&b.support))
            // Equally supported, the stronger in the research first.
            .then(prior(b.kind).total_cmp(&prior(a.kind)))
            .then(a.line.cmp(&b.line))
    });
}

/// Files per language, most first.
fn languages(files: &[FileMetrics]) -> Vec<(Language, usize)> {
    let mut languages: HashMap<Language, usize> = HashMap::new();
    for f in files {
        *languages.entry(f.language).or_default() += 1;
    }
    let mut languages: Vec<(Language, usize)> = languages.into_iter().collect();
    languages.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    languages
}

fn overall(files: &[FileMetrics], graph: &Graph, code: &[usize]) -> Overall {
    Overall {
        code_tokens: files.iter().map(|f| f.code_tokens).sum(),
        test_tokens: files.iter().map(|f| f.test_tokens).sum(),
        inline_test_tokens: files
            .iter()
            .filter(|f| !f.is_test)
            .map(|f| f.test_tokens)
            .sum(),
        code_files: code.len(),
        untested_code_files: code
            .iter()
            .filter(|&&i| {
                let g = &graph.files[i];
                !g.inline_tests && g.tested_by.is_empty() && !files[i].functions.is_empty()
            })
            .count(),
        cycles: graph.cycles.len(),
        largest_cycle: graph.cycles.first().map_or(0, Vec::len),
        duplicated_lines: code.iter().map(|&i| files[i].duplicated_lines).sum(),
        duplicated_share: {
            let sloc: u64 = code.iter().map(|&i| files[i].sloc).sum();
            let dup: u64 = code.iter().map(|&i| files[i].duplicated_lines).sum();
            if sloc == 0 {
                0.0
            } else {
                dup as f64 / sloc as f64
            }
        },
        clone_groups: 0,
        repeat_groups: None,
        rule_lines: None,
        dead_definitions: None,
        dead_density: None,
        dead_high: None,
        dead_medium: None,
        dead_low: None,
        test_only_definitions: None,
        unused_api: None,
    }
}

/// The overview's finding thresholds work on a repository's own distribution; this helps
/// callers map paths to the repository root.
pub fn relative_to(root: &Path) -> impl Fn(&str) -> Option<String> + '_ {
    move |path: &str| {
        let abs = crate::resolve::normalise(&std::path::absolute(path).ok()?);
        Some(abs.strip_prefix(root).ok()?.to_string_lossy().into_owned())
    }
}
