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

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

use serde::Serialize;

use crate::db::{FileActivity, RepoActivity};
use crate::graph::Graph;
use crate::history::FileHistory;
use crate::lang::Language;
use crate::measure::FileMetrics;

/// Where a finding's evidence comes from, weakest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Code,
    History,
    Agents,
}

/// Every kind of finding, for `fp check --findings`.
pub const KINDS: &[&str] = &[
    "read_heavy",
    "co_change",
    "churn",
    "ripple",
    "large",
    "inline_tests",
    "hub",
    "untested",
    "undeclared",
    "cycle",
    "complex_function",
    "complex_test",
    "imports_function",
];

/// One notable fact about a file or one of its functions.
#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    /// What kind of finding, stable for programs (`large`, `complex_function`, …).
    pub kind: &'static str,
    pub source: Source,
    /// The numbers behind it.
    pub evidence: serde_json::Value,
    pub message: String,
    pub action: String,
}

/// What the overview had to work with.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Measured {
    pub files: usize,
    pub languages: Vec<(Language, usize)>,
    /// Commits of history read, if the path is in a git repository.
    pub commits: Option<usize>,
    /// Agent sessions and tasks recorded for this repository, if any.
    pub agent_sessions: Option<u64>,
    pub agent_tasks: Option<u64>,
}

/// Totals for the whole project.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Overall {
    pub code_tokens: u64,
    pub test_tokens: u64,
    pub inline_test_tokens: u64,
    pub code_files: usize,
    pub untested_code_files: usize,
    pub cycles: usize,
    pub largest_cycle: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct Overview {
    pub repo: String,
    pub measured: Measured,
    pub overall: Overall,
    /// Every finding, files in order of attention (strongest evidence first).
    pub findings: Vec<Finding>,
}

/// The value at or above which a value is in the top `fraction` of `values` (0 when empty).
fn top(values: &mut [u64], fraction: f64) -> u64 {
    if values.is_empty() {
        return 0;
    }
    values.sort_unstable();
    let i = ((values.len() as f64) * (1.0 - fraction)).floor() as usize;
    values[i.min(values.len() - 1)]
}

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
        .map(|f| {
            let rel = relative(&f.path)?;
            agents?.files.get(&rel)
        })
        .collect();

    // Thresholds: the top few percent of the repository, with a floor.
    let thr = |get: &dyn Fn(usize) -> u64, ids: &[usize], fraction: f64, floor: u64| {
        let mut v: Vec<u64> = ids.iter().map(|&i| get(i)).collect();
        top(&mut v, fraction).max(floor)
    };
    let large = thr(&|i| files[i].code_tokens, &code, 0.05, 3000);
    let hub = thr(&|i| graph.files[i].afferent as u64, &code, 0.05, 10);
    let code_fns: Vec<(usize, usize)> = code
        .iter()
        .flat_map(|&i| {
            files[i]
                .functions
                .iter()
                .enumerate()
                .filter(|(_, f)| !f.is_test)
                .map(move |(j, _)| (i, j))
        })
        .collect();
    let test_fns: Vec<(usize, usize)> = files
        .iter()
        .enumerate()
        .flat_map(|(i, f)| {
            f.functions
                .iter()
                .enumerate()
                .filter(|(_, g)| g.is_test)
                .map(move |(j, _)| (i, j))
        })
        .collect();
    let fn_thr = |fns: &[(usize, usize)],
                  get: &dyn Fn(&crate::measure::FunctionMetrics) -> u64,
                  floor: u64| {
        let mut v: Vec<u64> = fns
            .iter()
            .map(|&(i, j)| get(&files[i].functions[j]))
            .collect();
        top(&mut v, 0.01).max(floor)
    };
    let complex = fn_thr(&code_fns, &|f| f.cognitive, 25);
    let imports = fn_thr(&code_fns, &|f| f.imported_names as u64, 15);
    let complex_test = fn_thr(&test_fns, &|f| f.cognitive, 25);
    let (churn, co_change) = match history {
        Some(h) => (
            thr(&|i| u64::from(h[i].changes), &code, 0.05, 5),
            thr(&|i| u64::from(h[i].co_changed), &code, 0.05, 8),
        ),
        None => (u64::MAX, u64::MAX),
    };
    let read_heavy = thr(
        &|i| activity[i].map_or(0, |a| a.read_bytes),
        &code,
        0.05,
        20_000,
    );

    let mut findings = Vec::new();
    for (i, f) in files.iter().enumerate() {
        let g = &graph.files[i];
        let a = activity[i];
        let h = history.map(|h| &h[i]);

        // What agents did.
        if let Some(a) = a
            && !f.is_test
            && a.read_bytes >= read_heavy
        {
            add(
                &mut findings,
                &f.path,
                "read_heavy",
                Source::Agents,
                serde_json::json!({"read_bytes": a.read_bytes, "reads": a.reads, "tasks": a.tasks, "edited_in": a.edited_in}),
                format!(
                    "Agents read {} of it in {} tasks, and edited it in {}",
                    kb(a.read_bytes),
                    a.tasks,
                    a.edited_in
                ),
                if a.edited_in * 3 < a.tasks {
                    "mostly read to understand other code: a clearer interface or a split would cut that reading"
                } else {
                    "read and changed often: keep it small and focused"
                },
            );
        }

        // What history shows.
        if let Some(h) = h
            && !f.is_test
        {
            if u64::from(h.co_changed) >= co_change {
                add(
                    &mut findings,
                    &f.path,
                    "co_change",
                    Source::History,
                    serde_json::json!({"co_changed": h.co_changed, "across_modules": h.co_changed_across_modules, "changes": h.changes}),
                    format!(
                        "Changes together with {} other files ({} in other modules)",
                        h.co_changed, h.co_changed_across_modules
                    ),
                    "a hidden coupling: make the shared contract explicit, or move the parts that change together",
                );
            } else if u64::from(h.changes) >= churn {
                add(
                    &mut findings,
                    &f.path,
                    "churn",
                    Source::History,
                    serde_json::json!({"changes": h.changes}),
                    format!(
                        "Changed in {} commits, among the most in the repository",
                        h.changes
                    ),
                    "a hotspot: worth keeping simple and well tested",
                );
            }
            if let Some(r) = h.ripple
                && r >= 0.75
                && h.changes >= 5
            {
                add(
                    &mut findings,
                    &f.path,
                    "ripple",
                    Source::History,
                    serde_json::json!({"ripple": r, "changes": h.changes, "dependents": g.afferent}),
                    format!(
                        "When it changes, files that depend on it change too ({:.0}% of {} changes)",
                        r * 100.0,
                        h.changes
                    ),
                    "its interface keeps moving: stabilise it, or merge it with what always changes with it",
                );
            }
        }

        // What the code's structure suggests.
        if !f.is_test {
            if f.code_tokens >= large {
                add(
                    &mut findings,
                    &f.path,
                    "large",
                    Source::Code,
                    serde_json::json!({"code_tokens": f.code_tokens, "test_tokens": f.test_tokens}),
                    format!("Large: {} tokens of code", f.code_tokens),
                    "split it by responsibility",
                );
            }
            if f.test_tokens > f.code_tokens && f.test_tokens >= 2000 {
                add(
                    &mut findings,
                    &f.path,
                    "inline_tests",
                    Source::Code,
                    serde_json::json!({"code_tokens": f.code_tokens, "test_tokens": f.test_tokens}),
                    format!(
                        "Reading its {} tokens of code means reading {} of inline tests too",
                        f.code_tokens, f.test_tokens
                    ),
                    "move the tests to their own file",
                );
            }
            if g.afferent as u64 >= hub {
                add(
                    &mut findings,
                    &f.path,
                    "hub",
                    Source::Code,
                    serde_json::json!({"dependents": g.afferent, "test_dependents": g.test_dependents}),
                    format!(
                        "{} and {} depend on it",
                        plural(g.afferent, "code file"),
                        plural(g.test_dependents, "test file")
                    ),
                    "changes to it reach far: keep its interface small and stable",
                );
            }
            let tested = g.inline_tests || !g.tested_by.is_empty();
            let busy = h.is_some_and(|h| h.changes >= 3) || f.code_tokens >= large / 2;
            if !tested && busy && !f.functions.is_empty() {
                let changes = h.map(|h| h.changes);
                add(
                    &mut findings,
                    &f.path,
                    "untested",
                    Source::Code,
                    serde_json::json!({"code_tokens": f.code_tokens, "changes": changes}),
                    match changes {
                        Some(c) => format!("No tests reach it, and it changed in {c} commits"),
                        None => format!("No tests reach its {} tokens of code", f.code_tokens),
                    },
                    "add tests before the next change",
                );
            }
            if g.undeclared {
                add(
                    &mut findings,
                    &f.path,
                    "undeclared",
                    Source::Code,
                    serde_json::json!({}),
                    "No `mod` declares it, so it isn't compiled (unless a build script includes it)".into(),
                    "declare it or delete it",
                );
            }
        }
        if let Some(cycle) = graph.cycles.iter().find(|c| c.first() == Some(&i)) {
            add(
                &mut findings,
                &f.path,
                "cycle",
                Source::Code,
                serde_json::json!({"files": cycle.len()}),
                format!("Starts a dependency cycle of {} files", cycle.len()),
                "break the cycle: these files can't be understood one at a time",
            );
        }
        for func in &f.functions {
            let (limit, kind, action) = if func.is_test {
                (complex_test, "complex_test", "split the test")
            } else {
                (complex, "complex_function", "split it into named steps")
            };
            if func.cognitive >= limit {
                findings.push(Finding {
                    path: f.path.clone(),
                    function: Some(func.name.clone()),
                    line: Some(func.start_line),
                    kind,
                    source: Source::Code,
                    evidence: serde_json::json!({"cognitive": func.cognitive, "lines": func.sloc}),
                    message: format!(
                        "{} {} (line {}): cognitive complexity {}",
                        if func.is_test { "Test" } else { "Function" },
                        func.name,
                        func.start_line,
                        func.cognitive
                    ),
                    action: action.into(),
                });
            }
            if !func.is_test && func.imported_names as u64 >= imports {
                findings.push(Finding {
                    path: f.path.clone(),
                    function: Some(func.name.clone()),
                    line: Some(func.start_line),
                    kind: "imports_function",
                    source: Source::Code,
                    evidence: serde_json::json!({"imported_names": func.imported_names, "local_names": func.local_names}),
                    message: format!(
                        "Function {} (line {}) uses {} names from other files",
                        func.name, func.start_line, func.imported_names
                    ),
                    action: "understanding it means reading those files: narrow what it reaches for"
                        .into(),
                });
            }
        }
    }

    // Order files by their evidence: count of agent, then history, then code findings.
    let mut by_file: HashMap<&str, [usize; 3]> = HashMap::new();
    for f in &findings {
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
            .then(b.source.cmp(&a.source))
            .then(a.line.cmp(&b.line))
    });

    let mut languages: HashMap<Language, usize> = HashMap::new();
    for f in files {
        *languages.entry(f.language).or_default() += 1;
    }
    let mut languages: Vec<(Language, usize)> = languages.into_iter().collect();
    languages.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));

    let overall = Overall {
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
    };
    Overview {
        repo: repo.to_owned(),
        measured: Measured {
            files: files.len(),
            languages,
            commits,
            agent_sessions: agents.map(|a| a.sessions),
            agent_tasks: agents.map(|a| a.tasks),
        },
        overall,
        findings,
    }
}

/// Record a finding about a whole file.
fn add(
    findings: &mut Vec<Finding>,
    path: &str,
    kind: &'static str,
    source: Source,
    evidence: serde_json::Value,
    message: String,
    action: &str,
) {
    findings.push(Finding {
        path: path.to_owned(),
        function: None,
        line: None,
        kind,
        source,
        evidence,
        message,
        action: action.to_owned(),
    });
}

fn plural(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

fn kb(bytes: u64) -> String {
    if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

fn thousands(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 10_000 {
        format!("{}k", n / 1000)
    } else {
        n.to_string()
    }
}

/// The overview as text: what was measured, the files needing attention (at most `files` of
/// them), and the project's totals.
pub fn text(o: &Overview, files: usize) -> String {
    let mut out = String::new();
    let m = &o.measured;
    let langs: Vec<String> = m
        .languages
        .iter()
        .map(|(l, n)| format!("{} {n}", l.name()))
        .collect();
    let mut sources = vec![format!("{} files ({})", m.files, langs.join(", "))];
    if let Some(c) = m.commits {
        sources.push(format!("{c} commits"));
    }
    if let (Some(s), Some(t)) = (m.agent_sessions, m.agent_tasks)
        && s > 0
    {
        sources.push(format!("{s} agent sessions ({t} tasks)"));
    }
    let _ = writeln!(out, "{}: {}", o.repo, sources.join(", "));

    let mut paths: Vec<&str> = Vec::new();
    for f in &o.findings {
        if !paths.contains(&f.path.as_str()) {
            paths.push(&f.path);
        }
    }
    if paths.is_empty() {
        let _ = writeln!(out, "\nNothing stands out.");
    } else {
        let _ = writeln!(out, "\nNeeds attention");
        for path in paths.iter().take(files) {
            let _ = writeln!(out, "  {path}");
            for f in o.findings.iter().filter(|f| f.path == *path) {
                out.push_str(&finding_text(f));
            }
        }
        if paths.len() > files {
            let _ = writeln!(
                out,
                "  … {} more files (--top N to see more, --json for all)",
                paths.len() - files
            );
        }
    }

    let a = &o.overall;
    let total = a.code_tokens + a.test_tokens;
    let share = |x: u64| {
        if total == 0 {
            0.0
        } else {
            x as f64 * 100.0 / total as f64
        }
    };
    let _ = writeln!(out, "\nOverall");
    let _ = writeln!(
        out,
        "  code {} tokens, tests {} ({:.0}%, {:.0}% inline in code files)",
        thousands(a.code_tokens),
        thousands(a.test_tokens),
        share(a.test_tokens),
        share(a.inline_test_tokens)
    );
    let _ = writeln!(
        out,
        "  {} of {} code files have no tests reaching them",
        a.untested_code_files, a.code_files
    );
    if a.cycles > 0 {
        let _ = writeln!(
            out,
            "  {}, the largest of {} files",
            plural(a.cycles, "dependency cycle"),
            a.largest_cycle
        );
    }

    let mut missing = Vec::new();
    if m.commits.is_none() {
        missing.push("git history (not a git repository)");
    }
    if m.agent_sessions.is_none_or(|s| s == 0) {
        missing.push("agent activity (no sessions recorded for this repository)");
    }
    missing.push("duplication");
    let _ = writeln!(out, "\nNot measured: {}.", missing.join("; "));
    out
}

/// One finding as two indented lines: where it came from and what it says, then what to do.
pub fn finding_text(f: &Finding) -> String {
    let tag = match f.source {
        Source::Agents => "agents ",
        Source::History => "history",
        Source::Code => "code   ",
    };
    format!("    {tag}  {}\n             → {}\n", f.message, f.action)
}

/// The overview's finding thresholds work on a repository's own distribution; this helps
/// callers map paths to the repository root.
pub fn relative_to(root: &Path) -> impl Fn(&str) -> Option<String> + '_ {
    move |path: &str| {
        let abs = crate::resolve::normalise(&std::path::absolute(path).ok()?);
        Some(abs.strip_prefix(root).ok()?.to_string_lossy().into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thresholds_are_the_top_of_the_distribution() {
        let mut v: Vec<u64> = (1..=100).collect();
        assert_eq!(top(&mut v, 0.05), 96);
        assert_eq!(top(&mut [], 0.05), 0);
        assert_eq!(top(&mut [7], 0.05), 7);
    }
}
