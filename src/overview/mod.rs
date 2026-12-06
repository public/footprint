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

mod findings;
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
pub use model::{Finding, KINDS, Measured, Overall, Overview, Purpose, Source, Support};
pub use text::{finding_text, text};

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
    let code: Vec<usize> = (0..files.len()).filter(|&i| !files[i].is_test).collect();
    let activity: Vec<Option<&FileActivity>> = files
        .iter()
        .map(|f| agents?.files.get(&relative(&f.path)?))
        .collect();
    let t = Thresholds::new(files, graph, history, &activity, &code);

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
        },
        overall: overall(files, graph, &code),
        findings: found,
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
    findings.sort_by(|a, b| {
        rank[&a.path]
            .cmp(&rank[&b.path])
            .then(a.support.cmp(&b.support))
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
