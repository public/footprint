//! `fp show <file>`: one file's footprint, for whoever is about to change it.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::graph::{FileGraph, Graph};
use crate::measure::FileMetrics;

/// One file's metrics, its place in the graph, and the files around it.
#[derive(Serialize)]
pub struct Shown<'a> {
    pub schema_version: u32,
    pub file: std::borrow::Cow<'a, FileMetrics>,
    /// Functions left out of `file.functions` (the rest of the `TOP_FUNCTIONS` most complex).
    #[serde(skip_serializing_if = "is_zero")]
    pub functions_omitted: usize,
    pub graph: &'a FileGraph,
    /// How many edges `reach` follows.
    pub hops: usize,
    /// Files it depends on directly.
    pub dependencies: Vec<Neighbour<'a>>,
    /// Files that depend on it directly.
    pub dependents: Vec<Neighbour<'a>>,
    /// Every file within `hops` edges: what an agent may need to read to change it.
    pub reach: Vec<Neighbour<'a>>,
    /// The other files of its dependency cycle, if it is in one.
    pub cycle: Vec<&'a str>,
    /// Files that embed it (`include_str!` and the like).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub embedded_in: Vec<&'a str>,
    /// Its git history, when it is in a git repository.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history: Option<crate::history::FileHistory>,
    /// The path of its strongest co-change partner that no import links it to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden_with: Option<&'a str>,
    /// What the repository's test selection runs when it changes, and the selection modelled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected: Option<(&'static str, crate::selection::Selected)>,
    /// What to read before changing it, best first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub read_first: Vec<crate::reading::ReadFirst>,
    /// The overview's findings about it.
    pub findings: Vec<&'a crate::overview::Finding>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// The functions `fp show` lists without `--all`.
pub const TOP_FUNCTIONS: usize = 20;

/// The functions of `f`, most complex first (then by position).
fn by_complexity(f: &FileMetrics) -> Vec<&crate::measure::FunctionMetrics> {
    let mut functions: Vec<_> = f.functions.iter().collect();
    functions.sort_by(|a, b| {
        b.cognitive
            .cmp(&a.cognitive)
            .then(a.start_line.cmp(&b.start_line))
    });
    functions
}

impl Shown<'_> {
    /// Keep only the `TOP_FUNCTIONS` most complex functions, most complex first, and count
    /// the rest: a large file's functions are most of what `fp show` prints.
    pub fn limit_functions(&mut self) {
        if self.file.functions.len() <= TOP_FUNCTIONS {
            return;
        }
        let kept: Vec<_> = by_complexity(&self.file)
            .into_iter()
            .take(TOP_FUNCTIONS)
            .cloned()
            .collect();
        let file = self.file.to_mut();
        self.functions_omitted = file.functions.len() - kept.len();
        file.functions = kept;
    }
}

#[derive(Serialize)]
pub struct Neighbour<'a> {
    pub path: &'a str,
    pub lexical_tokens: u64,
}

/// The directory to measure when showing `file`: the nearest one above it holding `.git`,
/// so the files that depend on it are found too; else its own directory. A `..` through a
/// link is read as the kernel reads it.
pub fn root_for(file: &Path) -> PathBuf {
    let file = crate::history::resolved(file);
    let abs = std::path::absolute(&file).unwrap_or(file);
    let start = abs.parent().unwrap_or(Path::new("."));
    start
        .ancestors()
        .find(|d| d.join(".git").exists())
        .unwrap_or(start)
        .to_path_buf()
}

/// The index of `file` among `files`, comparing absolute paths, with `..` through a link read
/// as the kernel reads it.
pub fn find(files: &[FileMetrics], file: &Path) -> Option<usize> {
    let absolute = |p: &Path| -> Option<PathBuf> {
        let p = crate::history::resolved(p);
        Some(crate::resolve::normalise(&std::path::absolute(p).ok()?))
    };
    let want = absolute(file)?;
    files
        .iter()
        .position(|f| absolute(Path::new(&f.path)).as_deref() == Some(&want))
}

pub fn shown<'a>(files: &'a [FileMetrics], graph: &'a Graph, id: usize) -> Shown<'a> {
    let neighbour = |i: usize| Neighbour {
        path: &files[i].path,
        lexical_tokens: files[i].lexical_tokens,
    };
    let cycle = graph
        .cycles
        .iter()
        .find(|c| c.contains(&id))
        .map(|c| {
            c.iter()
                .filter(|&&i| i != id)
                .map(|&i| files[i].path.as_str())
                .collect()
        })
        .unwrap_or_default();
    Shown {
        schema_version: crate::report::SCHEMA_VERSION,
        file: std::borrow::Cow::Borrowed(&files[id]),
        functions_omitted: 0,
        graph: &graph.files[id],
        hops: graph.hops,
        dependencies: graph.files[id]
            .dependencies
            .iter()
            .map(|&i| neighbour(i))
            .collect(),
        dependents: graph.dependents(id).into_iter().map(neighbour).collect(),
        reach: graph
            .reach(id, graph.hops)
            .into_iter()
            .map(neighbour)
            .collect(),
        cycle,
        embedded_in: graph.files[id]
            .included_by
            .iter()
            .map(|&i| files[i].path.as_str())
            .collect(),
        history: None,
        hidden_with: None,
        findings: Vec::new(),
        read_first: Vec::new(),
        selected: None,
    }
}

/// `path` relative to the working directory when it is under it, for reading.
fn display(path: &str) -> &str {
    let Ok(cwd) = std::env::current_dir() else {
        return path;
    };
    let cwd = cwd.to_string_lossy();
    path.strip_prefix(cwd.as_ref())
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(path)
}

/// "Read these first": the files to read before a change, with why.
pub fn read_first_text(list: &[crate::reading::ReadFirst], changing: &[&str]) -> String {
    let mut out = String::new();
    if list.is_empty() {
        return out;
    }
    let names: Vec<&str> = changing.iter().map(|p| display(p)).collect();
    let _ = writeln!(out, "read these first, to change {}:", names.join(", "));
    for r in list {
        let _ = writeln!(
            out,
            "  {:<48} {:>7} tokens  {}",
            display(&r.path),
            r.code_tokens,
            r.why
        );
    }
    out
}

/// The same as text, paths relative to the working directory.
pub fn text(s: &Shown<'_>) -> String {
    let f = &*s.file;
    let g = s.graph;
    let mut out = read_first_text(&s.read_first, &[f.path.as_str()]);
    if !out.is_empty() {
        out.push('\n');
    }
    let _ = writeln!(out, "{} ({})", display(&f.path), f.language.name());
    let _ = writeln!(
        out,
        "  size        {} lines; {} lexical tokens of code, {} of tests; {} functions",
        f.sloc,
        f.code_tokens,
        f.test_tokens,
        f.functions.len() + s.functions_omitted
    );
    if let Some(share) = f.opaque_name_share {
        let _ = writeln!(
            out,
            "  names       {:.1}% of scope-weighted identifier uses are short and non-conventional",
            100.0 * share
        );
    }
    let _ = writeln!(
        out,
        "  complexity  highest cognitive complexity of a function {}, most branches {}, deepest nesting {}",
        f.max_cognitive, f.max_branches, f.max_nesting
    );
    let split: Vec<String> = f
        .types
        .iter()
        .filter(|t| t.groups > 1)
        .map(|t| format!("{} ({} groups of {} methods)", t.name, t.groups, t.methods))
        .collect();
    if !split.is_empty() {
        let _ = writeln!(
            out,
            "  cohesion    methods share nothing across groups: {}",
            split.join(", ")
        );
    }
    if f.duplicated_lines > 0 {
        let copied: Vec<&crate::measure::FunctionMetrics> =
            f.functions.iter().filter(|g| g.copy_count > 0).collect();
        let _ = writeln!(
            out,
            "  duplication {} of {} lines ({:.0}%) match lines of a similar function elsewhere ({})",
            f.duplicated_lines,
            f.sloc,
            f.duplicated_share * 100.0,
            if copied.len() == 1 {
                "1 function".to_owned()
            } else {
                format!("{} functions", copied.len())
            }
        );
    }
    if f.repeated_rules.unwrap_or(0) > 0 {
        let _ = writeln!(
            out,
            "  repeated    {} small rule{} ({} lines) also written in other functions: {}",
            f.repeated_rules.unwrap_or(0),
            if f.repeated_rules == Some(1) { "" } else { "s" },
            f.rule_lines.unwrap_or(0),
            repeat_places(f)
        );
    }
    if !f.dead.is_empty() {
        let list: Vec<String> = f
            .dead
            .iter()
            .take(6)
            .map(|d| {
                let c = format!("{:?}", d.confidence).to_lowercase();
                format!("{} (line {}, {c})", d.name, d.line)
            })
            .collect();
        let _ = writeln!(
            out,
            "  dead code   {} definition{} no root reaches ({:.0}% of the file's code){}: {}{}",
            f.dead_definitions.unwrap_or(0),
            if f.dead_definitions == Some(1) {
                ""
            } else {
                "s"
            },
            f.dead_density.unwrap_or(0.0) * 100.0,
            match f.dead_low.unwrap_or(0) {
                0 => String::new(),
                n => format!(", and {n} more low (a string spells the name; not counted)"),
            },
            list.join(", "),
            if f.dead.len() > 6 { ", ..." } else { "" }
        );
    }
    let _ = writeln!(
        out,
        "  coupling    depends on {}, used by {} code files and {} test files",
        g.efferent, g.afferent, g.test_dependents
    );
    let _ = writeln!(
        out,
        "  interface   exports {} items, {} of them imported by name elsewhere",
        g.exported_items, g.used_items
    );
    if !f.is_test {
        let tests = match (g.inline_tests, g.tested_by.len()) {
            (false, 0) => "none found".to_owned(),
            (true, 0) => "inline only".to_owned(),
            (inline, n) => format!("{n} test files{}", if inline { ", and inline" } else { "" }),
        };
        let _ = writeln!(
            out,
            "  tests       {tests}; a change can affect {} ({} tokens of tests)",
            match g.affected_tests {
                1 => "1 test file".to_owned(),
                n => format!("{n} test files"),
            },
            g.affected_test_tokens
        );
        if let Some(cfg) = &g.only_under {
            let _ = writeln!(
                out,
                "              compiled only under cfg({cfg}), which no plain test build sets"
            );
        }
        if !s.embedded_in.is_empty() {
            let _ = writeln!(
                out,
                "  embedded in {}",
                s.embedded_in
                    .iter()
                    .map(|p| display(p))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }
    let _ = writeln!(
        out,
        "  reach       {} files, {} tokens of code ({} with tests) within {} hops",
        s.reach.len(),
        g.reach_code_tokens,
        g.reach_tokens,
        s.hops
    );
    if let Some((tool, sel)) = &s.selected {
        let _ = writeln!(
            out,
            "  selected    {} runs {} test files in {} packages{} when it changes",
            tool,
            sel.tests,
            sel.packages,
            if sel.everything { " (everything)" } else { "" }
        );
    }
    if let Some(h) = &s.history {
        let ripple = h
            .ripple
            .map_or_else(|| "-".to_owned(), |r| format!("{:.0}%", r * 100.0));
        let _ = writeln!(
            out,
            "  history     {} changes; changes with {} files ({} in other modules); dependents changed too in {}",
            h.changes, h.co_changed, h.co_changed_across_modules, ripple
        );
        if let Some((_, n)) = h.hidden_partner {
            let _ = writeln!(
                out,
                "  hidden      changes with {} code files no import links it to; most with {} ({} commits)",
                h.hidden_co_changed,
                s.hidden_with.map_or("?", display),
                n
            );
        }
        let days = |d: Option<f64>| d.map_or_else(|| "-".to_owned(), |d| format!("{d:.0}"));
        let entropy = h
            .co_change_entropy
            .map_or_else(|| "-".to_owned(), |e| format!("{e:.1}"));
        let _ = writeln!(
            out,
            "  social      {} authors; first changed {} days ago, last {}; co-change spread {} bits",
            h.authors,
            days(h.age_days),
            days(h.idle_days),
            entropy
        );
    }
    if !g.libraries.is_empty() {
        let _ = writeln!(out, "  libraries   {}", g.libraries.join(", "));
    }
    if g.unresolved > 0 {
        let _ = writeln!(out, "  unresolved  {} import(s)", g.unresolved);
    }
    if g.undeclared {
        let _ = writeln!(out, "  undeclared  no `mod` declares it");
    }

    if !s.findings.is_empty() {
        let _ = writeln!(out, "\nneeds attention");
        for finding in &s.findings {
            out.push_str(&crate::overview::finding_text(finding));
        }
    }

    let list = |out: &mut String, title: &str, items: &[Neighbour<'_>]| {
        if items.is_empty() {
            return;
        }
        let _ = writeln!(out, "\n{title}");
        for n in items {
            let _ = writeln!(out, "{:>10}  {}", n.lexical_tokens, display(n.path));
        }
    };
    list(&mut out, "depends on (lexical tokens)", &s.dependencies);
    list(&mut out, "used by (lexical tokens)", &s.dependents);
    let further: Vec<Neighbour<'_>> = s
        .reach
        .iter()
        .filter(|n| !s.dependencies.iter().any(|d| d.path == n.path))
        .map(|n| Neighbour {
            path: n.path,
            lexical_tokens: n.lexical_tokens,
        })
        .collect();
    list(&mut out, &format!("also within {} hops", s.hops), &further);
    if !s.cycle.is_empty() {
        let _ = writeln!(out, "\nin a dependency cycle with");
        for p in &s.cycle {
            let _ = writeln!(out, "            {}", display(p));
        }
    }

    if !f.functions.is_empty() {
        let _ = writeln!(
            out,
            "\n{:>6} {:>6} {:>5} {:>7} {:>9} {:>6} {:>4} {:>5}  function",
            "cog", "cyc", "nest", "tokens", "imp/loc", "span", "dof", "dup"
        );
        for g in by_complexity(f) {
            let span = g
                .definition_span
                .map_or_else(|| "-".to_owned(), |s| format!("{s:.0}"));
            let _ = writeln!(
                out,
                "{:>6} {:>6} {:>5} {:>7} {:>9} {:>6} {:>4} {:>5}  {}:{} {}",
                g.cognitive,
                g.cyclomatic,
                g.nesting,
                g.lexical_tokens,
                format!("{}/{}", g.imported_names, g.local_names),
                span,
                g.interface_dof,
                g.duplicated_lines,
                display(&f.path),
                g.start_line,
                g.name
            );
        }
        if s.functions_omitted > 0 {
            let _ = writeln!(
                out,
                "  … and {} more functions (--all lists them)",
                s.functions_omitted
            );
        }
    }
    out
}

/// The first few places of a file's repeated rules, `function:line (rule in N functions)`.
fn repeat_places(f: &crate::measure::FileMetrics) -> String {
    const SHOWN: usize = 4;
    let mut shown: Vec<String> = f
        .repeats
        .iter()
        .take(SHOWN)
        .map(|p| format!("{}:{} (in {} functions)", p.function, p.line, p.functions))
        .collect();
    if f.repeats.len() > SHOWN {
        shown.push(format!("{} more", f.repeats.len() - SHOWN));
    }
    shown.join(", ")
}
