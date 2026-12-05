//! What `fp` prints: a short summary for people, or everything as JSON.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Serialize;

use crate::graph::Graph;
use crate::lang::Language;
use crate::measure::{FileMetrics, FunctionMetrics};
use crate::walk::Skipped;

/// Version of the JSON output's shape. Bump it when a field changes meaning or goes away.
pub const SCHEMA_VERSION: u32 = 4;

#[derive(Serialize)]
pub struct Report<'a> {
    pub schema_version: u32,
    /// The overview: what was measured, the findings in order of attention, the totals.
    #[serde(flatten)]
    pub overview: &'a crate::overview::Overview,
    pub files: &'a [FileMetrics],
    /// The dependency graph; `graph.files[i]` belongs to `files[i]`.
    pub graph: &'a Graph,
    /// Git history per file, same order, when the files are in a git repository.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history: Option<&'a [crate::history::FileHistory]>,
    pub skipped: &'a [Skipped],
}

#[derive(Default)]
struct Totals {
    files: u64,
    sloc: u64,
    tokens: u64,
    test_tokens: u64,
    functions: u64,
    cognitive: u64,
    ratio_sum: f64,
    ratio_count: u64,
}

/// A plain-text summary: totals per language, then the largest files and the most complex functions.
pub fn summary(files: &[FileMetrics], graph: &Graph, skipped: &[Skipped], top: usize) -> String {
    let mut by_lang: BTreeMap<Language, Totals> = BTreeMap::new();
    for f in files {
        let t = by_lang.entry(f.language).or_default();
        t.files += 1;
        t.sloc += f.sloc;
        t.tokens += f.code_tokens;
        t.test_tokens += f.test_tokens;
        t.functions += f.functions.iter().filter(|g| !g.is_test).count() as u64;
        for g in f.functions.iter().filter(|g| !g.is_test) {
            t.cognitive += g.cognitive;
            if let Some(r) = g.external_ratio {
                t.ratio_sum += r;
                t.ratio_count += 1;
            }
        }
    }

    let mut out = String::new();
    let _ = writeln!(
        out,
        "{:<11} {:>7} {:>10} {:>12} {:>12} {:>10} {:>13} {:>10}",
        "language",
        "files",
        "lines",
        "code tokens",
        "test tokens",
        "functions",
        "cognitive/fn",
        "external"
    );
    for (lang, t) in &by_lang {
        let per_fn = if t.functions == 0 {
            0.0
        } else {
            t.cognitive as f64 / t.functions as f64
        };
        let external = if t.ratio_count == 0 {
            0.0
        } else {
            t.ratio_sum / t.ratio_count as f64
        };
        let _ = writeln!(
            out,
            "{:<11} {:>7} {:>10} {:>12} {:>12} {:>10} {:>13.2} {:>10.2}",
            lang.name(),
            t.files,
            t.sloc,
            t.tokens,
            t.test_tokens,
            t.functions,
            per_fn,
            external
        );
    }

    if top > 0 && !files.is_empty() {
        let mut largest: Vec<&FileMetrics> = files.iter().collect();
        largest.sort_by(|a, b| b.code_tokens.cmp(&a.code_tokens).then(a.path.cmp(&b.path)));
        let _ = writeln!(out, "\nlargest files (lexical tokens of code)");
        for f in largest.iter().take(top) {
            let tests = if f.test_tokens > 0 && !f.is_test {
                format!(" (+{} in tests)", f.test_tokens)
            } else {
                String::new()
            };
            let _ = writeln!(out, "{:>10}  {}{}", f.code_tokens, f.path, tests);
        }

        let mut complex: Vec<(&FileMetrics, &FunctionMetrics)> = files
            .iter()
            .flat_map(|f| {
                f.functions
                    .iter()
                    .filter(|g| !g.is_test)
                    .map(move |g| (f, g))
            })
            .collect();
        complex.sort_by(|(fa, a), (fb, b)| {
            b.cognitive
                .cmp(&a.cognitive)
                .then(fa.path.cmp(&fb.path))
                .then(a.start_line.cmp(&b.start_line))
        });
        let mut outward: Vec<&(&FileMetrics, &FunctionMetrics)> = complex
            .iter()
            .filter(|(_, g)| g.imported_names > 0)
            .collect();
        outward.sort_by(|(fa, a), (fb, b)| {
            b.imported_names
                .cmp(&a.imported_names)
                .then(fa.path.cmp(&fb.path))
                .then(a.start_line.cmp(&b.start_line))
        });
        if !outward.is_empty() {
            let _ = writeln!(out, "\ncode functions using the most imported names");
            for (f, g) in outward.iter().take(top) {
                let _ = writeln!(
                    out,
                    "{:>10}  {}:{} {}",
                    g.imported_names, f.path, g.start_line, g.name
                );
            }
        }

        if !complex.is_empty() {
            let _ = writeln!(out, "\nmost complex code functions (cognitive)");
            for (f, g) in complex.iter().take(top) {
                let _ = writeln!(
                    out,
                    "{:>10}  {}:{} {}",
                    g.cognitive, f.path, g.start_line, g.name
                );
            }
        }
    }

    if top > 0 {
        graph_summary(&mut out, files, graph, top);
    }

    if !skipped.is_empty() {
        let _ = writeln!(
            out,
            "\nskipped {} file(s); --json lists them",
            skipped.len()
        );
    }
    out
}

/// The files with the most dependents, the widest reach, cycles and undeclared files.
fn graph_summary(out: &mut String, files: &[FileMetrics], graph: &Graph, top: usize) {
    let ranked = |key: &dyn Fn(usize) -> u64| -> Vec<usize> {
        let mut ids: Vec<usize> = (0..files.len()).filter(|&i| key(i) > 0).collect();
        ids.sort_by(|&a, &b| key(b).cmp(&key(a)).then(files[a].path.cmp(&files[b].path)));
        ids.truncate(top);
        ids
    };

    let depended = ranked(&|i| graph.files[i].afferent as u64);
    if !depended.is_empty() {
        let _ = writeln!(out, "\nmost depended on (code files that import it)");
        for i in depended {
            let _ = writeln!(out, "{:>10}  {}", graph.files[i].afferent, files[i].path);
        }
    }

    let reach = ranked(&|i| graph.files[i].reach_code_tokens);
    if !reach.is_empty() {
        let _ = writeln!(
            out,
            "\nwidest reach (code tokens in files within {} hops)",
            graph.hops
        );
        for i in reach {
            let g = &graph.files[i];
            let _ = writeln!(
                out,
                "{:>10}  {} ({} files)",
                g.reach_code_tokens,
                files[i].path,
                graph.reach(i, graph.hops).len()
            );
        }
    }

    if !graph.cycles.is_empty() {
        let in_cycles: usize = graph.cycles.iter().map(Vec::len).sum();
        let _ = writeln!(
            out,
            "\n{} dependency cycle(s), {} files in them; largest:",
            graph.cycles.len(),
            in_cycles
        );
        for cycle in graph.cycles.iter().take(top.min(3)) {
            let names: Vec<&str> = cycle
                .iter()
                .take(6)
                .map(|&i| files[i].path.as_str())
                .collect();
            let more = cycle.len().saturating_sub(names.len());
            let tail = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            let _ = writeln!(out, "{:>10}  {}{}", cycle.len(), names.join(", "), tail);
        }
    }

    let undeclared: Vec<usize> = (0..files.len())
        .filter(|&i| graph.files[i].undeclared)
        .collect();
    if !undeclared.is_empty() {
        let _ = writeln!(
            out,
            "\n{} file(s) no `mod` declares (dead, unless a build script or include! brings it in):",
            undeclared.len()
        );
        for &i in undeclared.iter().take(top) {
            let _ = writeln!(out, "            {}", files[i].path);
        }
    }
}
