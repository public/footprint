//! The findings from each source about one file: what agents did, what history shows, what
//! the code's structure suggests, and its functions. Each is flagged against thresholds drawn
//! from the repository's own distribution.

use super::model::{Finding, Source};
use crate::db::FileActivity;
use crate::graph::{FileGraph, Graph};
use crate::history::FileHistory;
use crate::measure::{FileMetrics, FunctionMetrics};

/// The value at or above which a value is in the top `fraction` of `values` (0 when empty).
fn top(values: &mut [u64], fraction: f64) -> u64 {
    if values.is_empty() {
        return 0;
    }
    values.sort_unstable();
    let i = ((values.len() as f64) * (1.0 - fraction)).floor() as usize;
    values[i.min(values.len() - 1)]
}

/// Where a value starts to stand out: the top few percent of the repository, with a floor.
pub(super) struct Thresholds {
    large: u64,
    reach: u64,
    hub: u64,
    /// Branches (cyclomatic) that stand out, and the repository's median branches per line:
    /// a function past both has many branches for its length.
    complex: u64,
    branch_density: f64,
    imports: u64,
    /// `u64::MAX` without history.
    churn: u64,
    co_change: u64,
    read_heavy: u64,
    /// State and the outside world (research notes 19-21): paired operations, swallowed
    /// errors, configuration gates, I/O calls.
    paired: u64,
    swallowed: u64,
    gates: u64,
    io: u64,
}

/// A file's calls to the outside world: files, network, databases, processes.
fn io_calls(f: &FileMetrics) -> u64 {
    let h = &f.hazards;
    u64::from(h.io_files + h.io_network + h.io_database + h.io_process)
}

impl Thresholds {
    /// Thresholds over the code files `code` (and every file's functions).
    pub(super) fn new(
        files: &[FileMetrics],
        graph: &Graph,
        history: Option<&[FileHistory]>,
        activity: &[Option<&FileActivity>],
        code: &[usize],
        cal: Option<&crate::calibrate::Calibration>,
    ) -> Self {
        // The share flagged: the top 5% unless this repository's calibration found the band
        // where the finding's strength starts (`calibrate::band_threshold`).
        // A band's cutoff is a metric value, applied to each file as measured; else the share.
        let share = |kind: &str| {
            cal.and_then(|c| c.get(kind)?.threshold.as_ref())
                .map_or((crate::calibrate::DEFAULT_TOP, None), |t| (t.top, t.cutoff))
        };
        let thr = |get: &dyn Fn(usize) -> u64, fraction: f64, floor: u64| {
            let mut v: Vec<u64> = code.iter().map(|&i| get(i)).collect();
            top(&mut v, fraction).max(floor)
        };
        let thr_cal =
            |get: &dyn Fn(usize) -> u64, (fraction, cutoff): (f64, Option<f64>), floor: u64| {
                match cutoff {
                    Some(c) => (c.max(0.0).ceil() as u64).max(floor),
                    None => thr(get, fraction, floor),
                }
            };
        let fn_thr = |tests: bool, get: &dyn Fn(&FunctionMetrics) -> u64, floor: u64| {
            let mut v: Vec<u64> = files
                .iter()
                .filter(|f| tests || !f.is_test)
                .flat_map(|f| &f.functions)
                .filter(|g| g.is_test == tests)
                .map(get)
                .collect();
            top(&mut v, 0.01).max(floor)
        };
        let (churn, co_change) = match history {
            Some(h) => (
                thr(&|i| u64::from(h[i].changes), 0.05, 5),
                thr(&|i| u64::from(h[i].co_changed), 0.05, 8),
            ),
            None => (u64::MAX, u64::MAX),
        };
        Thresholds {
            large: thr(&|i| files[i].code_tokens, 0.05, 3000),
            reach: thr(&|i| graph.files[i].reach_code_tokens, 0.05, 20_000),
            hub: thr(&|i| graph.files[i].afferent as u64, 0.05, 10),
            complex: fn_thr(false, &|f| f.cyclomatic, 10),
            branch_density: {
                let mut d: Vec<f64> = files
                    .iter()
                    .filter(|f| !f.is_test)
                    .flat_map(|f| &f.functions)
                    .filter(|g| !g.is_test && g.sloc >= 5)
                    .map(|g| g.cyclomatic as f64 / g.sloc as f64)
                    .collect();
                d.sort_by(f64::total_cmp);
                d.get(d.len() / 2).copied().unwrap_or(0.0)
            },
            imports: fn_thr(false, &|f| f.imported_names as u64, 15),
            churn,
            co_change,
            read_heavy: thr(&|i| activity[i].map_or(0, |a| a.read_bytes), 0.05, 20_000),
            paired: thr_cal(
                &|i| files[i].paired_operations as u64,
                share("paired_state"),
                2,
            ),
            swallowed: thr_cal(
                &|i| u64::from(files[i].hazards.swallowed),
                share("swallowed_errors"),
                3,
            ),
            gates: thr_cal(
                &|i| u64::from(files[i].hazards.config_gates),
                share("config_gates"),
                3,
            ),
            io: thr_cal(&|i| io_calls(&files[i]), share("external_io"), 5),
        }
    }
}

/// What agents did with a code file.
pub(super) fn agents(f: &FileMetrics, a: &FileActivity, t: &Thresholds, out: &mut Vec<Finding>) {
    if f.is_test || a.read_bytes < t.read_heavy {
        return;
    }
    add(
        out,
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

/// Where `fp report models` calls a difference between models in the file's area: the area's
/// beads by model, with counts and rates, and what to do with the next bead touching it.
pub(super) fn model_outcomes(path: &str, area: &crate::model_report::Area, out: &mut Vec<Finding>) {
    let pct = |r: &crate::model_report::Rate| {
        format!(
            "{}/{} first pass ({:.0}%, {:.0}-{:.0}%)",
            r.n,
            r.of,
            r.rate * 100.0,
            r.low * 100.0,
            r.high * 100.0
        )
    };
    for c in &area.called {
        let split_share = area.assigned_by_split as f64 / area.beads.max(1) as f64;
        add(
            out,
            path,
            "model_outcomes",
            Source::Agents,
            serde_json::json!({
                "area": area.area,
                "higher": c.higher,
                "lower": c.lower,
                "higher_first_pass": c.higher_first_pass,
                "lower_first_pass": c.lower_first_pass,
                "beads": area.beads,
                "assigned_by_split": area.assigned_by_split,
                "assigned_by_choice": area.assigned_by_choice,
            }),
            format!(
                "In {} {} beads merged first time more with {} than with {}: {} against {}",
                area.area,
                area.beads,
                c.higher,
                c.lower,
                pct(&c.higher_first_pass),
                pct(&c.lower_first_pass),
            ),
            &if split_share >= 0.5 {
                format!(
                    "route beads touching {} to {} ({} of {} were assigned by the split rule)",
                    area.area, c.higher, area.assigned_by_split, area.beads
                )
            } else {
                format!(
                    "consider routing beads touching {} to {}; only {} of {} beads were assigned by the split rule, so the harder ones may have gone to {} by choice and the difference may be selection",
                    area.area, c.higher, area.assigned_by_split, area.beads, c.lower
                )
            },
        );
    }
}

/// When agents change the file, how much of what they read in it lies outside the functions
/// they change (the changed lines and 10 around them, for changes outside every function).
/// Flagged from 3 tasks with reads there, 100 lines read, and 60% of them outside.
pub(super) fn unfocused(f: &FileMetrics, focus: &[crate::db::TaskFocus], out: &mut Vec<Finding>) {
    if f.is_test {
        return;
    }
    let (mut tasks, mut read, mut outside) = (0usize, 0usize, 0usize);
    for t in focus.iter().filter(|t| !t.read.is_empty()) {
        let mut inside: Vec<(usize, usize)> = f
            .functions
            .iter()
            .filter(|g| {
                t.changed
                    .iter()
                    .any(|&(a, b)| a <= g.end_line && b >= g.start_line)
            })
            .map(|g| (g.start_line, g.end_line))
            .collect();
        for &(a, b) in &t.changed {
            if !inside.iter().any(|&(s, e)| a >= s && b <= e) {
                inside.push((a.saturating_sub(10).max(1), b + 10));
            }
        }
        let mut lines = std::collections::BTreeSet::new();
        for &(a, b) in &t.read {
            lines.extend(a..=b);
        }
        tasks += 1;
        read += lines.len();
        outside += lines
            .iter()
            .filter(|&&l| !inside.iter().any(|&(s, e)| l >= s && l <= e))
            .count();
    }
    if tasks < 3 || read < 100 || outside * 10 < read * 6 {
        return;
    }
    let share = outside * 100 / read;
    add(
        out,
        &f.path,
        "unfocused_reads",
        Source::Agents,
        serde_json::json!({"tasks": tasks, "lines_read": read, "outside": outside}),
        format!(
            "When agents change it, {share}% of the lines they read in it are outside the code they change ({tasks} tasks)"
        ),
        "the reading here is context for the change: split only where its parts change separately, since a split moves this reading to other files rather than removing it",
    );
}

/// Code files that depend on this one and that it depends on: two-way neighbours, which agents
/// read two to three times as often as one-way ones when changing either. A module and the
/// modules under it (Rust's `mod x;`, at any depth) are left out: a parent re-exporting its
/// children's items while they use its own is how modules are built, not a cycle to cut.
pub(super) fn two_way(i: usize, files: &[FileMetrics], graph: &Graph, out: &mut Vec<Finding>) {
    if files[i].is_test {
        return;
    }
    let mine = &graph.files[i].dependencies;
    let both: Vec<usize> = mine
        .iter()
        .copied()
        .filter(|&j| j != i && !files[j].is_test && graph.files[j].dependencies.contains(&i))
        .filter(|&j| !declares(graph, i, j) && !declares(graph, j, i))
        .collect();
    if both.is_empty() {
        return;
    }
    let names: Vec<&str> = both.iter().map(|&j| files[j].path.as_str()).collect();
    add(
        out,
        &files[i].path,
        "two_way",
        Source::Code,
        serde_json::json!({"with": names}),
        format!("Depends on and is depended on by {}", names.join(", ")),
        &format!(
            "cut one direction (move what {} needs from it into a lower file, or pass it in), or merge them if they change together",
            names[0]
        ),
    );
}

/// Whether `parent` declares `child` as one of its modules, or as a module under one of them.
fn declares(graph: &Graph, parent: usize, child: usize) -> bool {
    let mut seen = vec![parent];
    let mut stack = vec![parent];
    while let Some(m) = stack.pop() {
        for &c in &graph.files[m].modules {
            if c == child {
                return true;
            }
            if !seen.contains(&c) {
                seen.push(c);
                stack.push(c);
            }
        }
    }
    false
}

/// A file whose changes make CI run tests it can't affect, and the packages that cause it.
pub(super) fn over_selection(
    f: &FileMetrics,
    s: &crate::selection::Selected,
    tool: &str,
    out: &mut Vec<Finding>,
) {
    let mut names: Vec<&str> = s
        .unneeded_packages
        .iter()
        .take(4)
        .map(String::as_str)
        .collect();
    if s.unneeded_packages.len() > 4 {
        names.push("…");
    }
    let own = s.package.as_deref().unwrap_or("its package");
    let data = serde_json::json!({
        "tool": tool, "selected_tests": s.tests, "unneeded_tests": s.unneeded_tests,
        "unneeded_packages": s.unneeded_packages, "package": s.package,
        "only_under": s.only_under, "unused_by": s.unused_by, "binary": s.binary,
    });
    if let Some(kind) = s.own_target {
        let article = if kind.starts_with(['a', 'e', 'i', 'o', 'u']) {
            "an"
        } else {
            "a"
        };
        add(
            out,
            &f.path,
            "over_selection",
            Source::Code,
            data,
            format!(
                "A change here makes CI ({tool}) run {} test files, but it is {article} {kind}, a target of its own that no test imports: none can be affected",
                s.tests
            ),
            &format!(
                "add a rule to the test selection so a change to this path marks no package ({tool}: a path rule with no packages to mark); a build check of the {kind} is enough"
            ),
        );
        return;
    }
    if let Some(cfg) = &s.only_under {
        add(
            out,
            &f.path,
            "over_selection",
            Source::Code,
            data,
            format!(
                "A change here makes CI ({tool}) run {} test files, but it is compiled only under cfg({cfg}), which none of their builds sets: none can be affected",
                s.tests
            ),
            &format!(
                "add a rule to the test selection so a change to this path marks no package ({tool}: a path rule with no packages to mark), and let the job that builds cfg({cfg}) run for it"
            ),
        );
        return;
    }
    let mut message = format!(
        "A change here makes CI ({tool}) run {} test files; {} of them, in {}, can't be affected by it",
        s.tests,
        s.unneeded_tests,
        names.join(", ")
    );
    if let (Some(u), Some(t)) = (s.unneeded_seconds, s.seconds)
        && t > 0.0
    {
        message.push_str(&format!(
            " ({u:.0} of the {t:.0} seconds its tests take, by the timings given)"
        ));
    }
    let action = if !s.unused_by.is_empty() {
        let list = s.unused_by.join(", ");
        message.push_str(&format!(
            "; {list} list{} {own} as a dependency but none of {} code uses it",
            if s.unused_by.len() == 1 { "s" } else { "" },
            if s.unused_by.len() == 1 {
                "its"
            } else {
                "their"
            }
        ));
        format!(
            "remove {own} from {list}'s dependencies; then, for the rest, move what they use from {own} into a small package of its own, or move this file out of {own}"
        )
    } else if s.binary {
        "a binary no other package imports: move it into a package of its own, so a change to it runs only its own tests".to_owned()
    } else {
        format!(
            "those packages depend on {own} but don't reach this file: move what they use from {own} into a small package of its own, or move this file out of {own}"
        )
    };
    add(
        out,
        &f.path,
        "over_selection",
        Source::Code,
        data,
        message,
        &action,
    );
}

/// A file whose functions change in separate groups: where it can be split without a change
/// needing both sides.
pub(super) fn split_point(f: &FileMetrics, s: &crate::splits::Split, out: &mut Vec<Finding>) {
    let show = |g: &crate::splits::Group| {
        let mut names: Vec<&str> = g.functions.iter().take(4).map(String::as_str).collect();
        if g.functions.len() > 4 {
            names.push("…");
        }
        format!("{{{}}} ({} commits)", names.join(", "), g.commits)
    };
    let groups: Vec<String> = s.groups.iter().take(3).map(show).collect();
    add(
        out,
        &f.path,
        "split_point",
        Source::History,
        serde_json::json!({"commits": s.commits, "groups": s.groups}),
        format!(
            "Its functions change in {} separate groups that never changed in the same commit (of {} commits read): {}",
            s.groups.len(),
            s.commits,
            groups.join(" and ")
        ),
        "split it between these groups: a change to one group then needs none of the others",
    );
}

/// What a code file's history shows.
pub(super) fn history(
    f: &FileMetrics,
    g: &FileGraph,
    h: &FileHistory,
    t: &Thresholds,
    files: &[FileMetrics],
    out: &mut Vec<Finding>,
) {
    if f.is_test {
        return;
    }
    if u64::from(h.co_changed) >= t.co_change {
        add(
            out,
            &f.path,
            "co_change",
            Source::History,
            serde_json::json!({
                "co_changed": h.co_changed,
                "across_modules": h.co_changed_across_modules,
                "changes": h.changes,
                "partners": h.partners.iter().map(|&(p, n, across)| serde_json::json!({
                    "path": files[p].path, "together": n, "other_module": across
                })).collect::<Vec<_>>(),
            }),
            format!(
                "Changes together with {} other files ({} in other modules); most often with {}",
                h.co_changed,
                h.co_changed_across_modules,
                h.partners
                    .iter()
                    .take(3)
                    .map(|&(p, n, across)| format!(
                        "{} ({n} of its {} changes{})",
                        files[p].path,
                        h.changes,
                        if across { ", another module" } else { "" }
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            &match h.partners.first() {
                Some(&(p, _, true)) => format!(
                    "move what changes with {} next to it, or make the contract between them explicit",
                    files[p].path
                ),
                Some(&(p, _, false)) => format!(
                    "keep what changes with {} together with it, and its interface small",
                    files[p].path
                ),
                None => "make the shared contract explicit, or move the parts that change together"
                    .into(),
            },
        );
    } else if u64::from(h.changes) >= t.churn {
        add(
            out,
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
            out,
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

/// What a code file's size, tests and place in the graph suggest.
pub(super) fn code(
    f: &FileMetrics,
    g: &FileGraph,
    h: Option<&FileHistory>,
    t: &Thresholds,
    out: &mut Vec<Finding>,
) {
    if f.is_test {
        return;
    }
    if g.reach_code_tokens >= t.reach {
        add(
            out,
            &f.path,
            "wide_reach",
            Source::Code,
            serde_json::json!({"reach_code_tokens": g.reach_code_tokens, "dependencies": g.efferent}),
            format!(
                "A change here can pull in {} lexical tokens of code it depends on ({} files directly)",
                g.reach_code_tokens, g.efferent
            ),
            "depend on less: narrower interfaces, or split it so a change needs fewer of its dependencies",
        );
    }
    if f.code_tokens >= t.large {
        add(
            out,
            &f.path,
            "large",
            Source::Code,
            serde_json::json!({"code_tokens": f.code_tokens, "test_tokens": f.test_tokens}),
            format!(
                "Large: {} lexical tokens of code (parser, not LLM tokens)",
                f.code_tokens
            ),
            "split it only where its parts change separately: in larger files agents read more of the file, not more in total",
        );
    }
    if f.test_tokens > f.code_tokens && f.test_tokens >= 2000 {
        add(
            out,
            &f.path,
            "inline_tests",
            Source::Code,
            serde_json::json!({"code_tokens": f.code_tokens, "test_tokens": f.test_tokens}),
            format!(
                "Reading its {} lexical tokens of code means reading {} of inline tests too",
                f.code_tokens, f.test_tokens
            ),
            "move the tests to their own file",
        );
    }
    if g.afferent as u64 >= t.hub {
        add(
            out,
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
    untested(f, g, h, t, out);
    state(f, t, out);
    if g.undeclared {
        add(
            out,
            &f.path,
            "undeclared",
            Source::Code,
            serde_json::json!({}),
            "No `mod` declares it, so it isn't compiled (unless a build script includes it)".into(),
            "declare it or delete it",
        );
    }
}

/// What a code file's state and its dealings with the outside world suggest: across the agent-
/// built projects mined (research notes 19-21), these predicted later fixes beyond a change's
/// size and date.
fn state(f: &FileMetrics, t: &Thresholds, out: &mut Vec<Finding>) {
    if f.paired_operations as u64 >= t.paired {
        add(
            out,
            &f.path,
            "paired_state",
            Source::Code,
            serde_json::json!({"paired_operations": f.paired_operations, "guarded_pairs": f.guarded_pairs, "sequential_pairs": f.sequential_pairs}),
            format!(
                "{} that must be undone in step (open and close, lock and unlock, begin and end)",
                plural(f.paired_operations, "paired operation")
            ),
            "keep each pair in one function or behind a guard that undoes it, so a change can't leave one side out",
        );
    }
    let h = &f.hazards;
    if u64::from(h.swallowed) >= t.swallowed {
        add(
            out,
            &f.path,
            "swallowed_errors",
            Source::Code,
            serde_json::json!({"swallowed": h.swallowed}),
            format!(
                "{} discarded without being handled",
                plural(h.swallowed as usize, "error")
            ),
            "handle or return the errors it drops, so a change that breaks something fails where it breaks",
        );
    }
    if u64::from(h.config_gates) >= t.gates {
        add(
            out,
            &f.path,
            "config_gates",
            Source::Code,
            serde_json::json!({"config_gates": h.config_gates}),
            format!(
                "{}: a change has to hold under each",
                plural(h.config_gates as usize, "configuration or feature gate")
            ),
            "fold gates together or move gated code behind one interface, and test each gated path",
        );
    }
    let io = io_calls(f);
    if io >= t.io {
        let kinds: Vec<&str> = [
            (h.io_database, "database"),
            (h.io_process, "processes"),
            (h.io_network, "network"),
            (h.io_files, "files"),
        ]
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|&(_, k)| k)
        .collect();
        add(
            out,
            &f.path,
            "external_io",
            Source::Code,
            serde_json::json!({"io_database": h.io_database, "io_process": h.io_process, "io_network": h.io_network, "io_files": h.io_files}),
            format!(
                "{} to the outside world ({})",
                plural(io as usize, "call"),
                kinds.join(", ")
            ),
            "keep the I/O at the edges, apart from the logic, so a change can be checked without the outside world",
        );
    }
}

/// A code file no test reaches, that changes often or is large.
fn untested(
    f: &FileMetrics,
    g: &FileGraph,
    h: Option<&FileHistory>,
    t: &Thresholds,
    out: &mut Vec<Finding>,
) {
    // A file compiled only under a tool's cfg (Kani harnesses) is checked by that tool.
    let tested = g.inline_tests || !g.tested_by.is_empty() || g.only_under.is_some() || g.test_only;
    let busy = h.is_some_and(|h| h.changes >= 3) || f.code_tokens >= t.large / 2;
    if tested || !busy || f.functions.is_empty() {
        return;
    }
    let changes = h.map(|h| h.changes);
    add(
        out,
        &f.path,
        "untested",
        Source::Code,
        serde_json::json!({"code_tokens": f.code_tokens, "changes": changes}),
        match changes {
            Some(c) => {
                format!("No test imports it or is named for it, and it changed in {c} commits")
            }
            None => format!(
                "No test imports it or is named for it ({} lexical tokens of code)",
                f.code_tokens
            ),
        },
        "add tests before the next change",
    );
}

/// The file's functions with many branches for their length, and functions that reach into
/// many other files.
pub(super) fn functions(f: &FileMetrics, t: &Thresholds, out: &mut Vec<Finding>) {
    for func in &f.functions {
        let branchy = !func.is_test
            && func.cyclomatic >= t.complex
            && func.cyclomatic as f64 / func.sloc.max(1) as f64 > t.branch_density;
        if branchy {
            out.push(Finding {
                path: f.path.clone(),
                function: Some(func.name.clone()),
                line: Some(func.start_line),
                kind: "complex_function",
                purpose: super::model::basis("complex_function").0,
                support: super::model::support("complex_function"),
                source: Source::Code,
                evidence: serde_json::json!({"branches": func.cyclomatic, "lines": func.sloc, "cognitive": func.cognitive}),
                message: format!(
                    "Function {} (line {}): {} branches in {} lines",
                    func.name, func.start_line, func.cyclomatic, func.sloc
                ),
                action: "name its cases: split the branching into named steps, or a table or match the branches look up".into(),
            });
        }
        if !func.is_test && func.imported_names as u64 >= t.imports {
            out.push(Finding {
                path: f.path.clone(),
                function: Some(func.name.clone()),
                line: Some(func.start_line),
                kind: "imports_function",
                purpose: super::model::basis("imports_function").0,
                support: super::model::support("imports_function"),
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

/// A finding about a whole file.
pub(super) fn add(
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
        purpose: super::model::basis(kind).0,
        support: super::model::support(kind),
        source,
        evidence,
        message,
        action: action.to_owned(),
    });
}

pub(super) fn plural(n: usize, noun: &str) -> String {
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

    fn swallowing(n: u32) -> FileMetrics {
        FileMetrics {
            path: format!("f{n}.rs"),
            language: crate::lang::Language::Rust,
            bytes: 0,
            sloc: 0,
            lexical_tokens: 0,
            code_tokens: 0,
            test_tokens: 0,
            vocabulary: 0,
            name_uses: 0,
            opaque_name_share: None,
            name_scope_weight: 0,
            is_test: false,
            parse_error: None,
            test_regions: Vec::new(),
            max_cognitive: 0,
            max_test_cognitive: 0,
            max_branches: 0,
            max_nesting: 0,
            types: Vec::new(),
            max_lcom4: 0,
            sequential_pairs: 0,
            guarded_pairs: 0,
            max_state_flow: 0,
            mutating_methods: 0,
            paired_operations: 0,
            hazards: crate::hazards::Hazards {
                swallowed: n,
                ..Default::default()
            },
            functions: Vec::new(),
            duplicated_lines: 0,
            duplicated_share: 0.0,
            clones_run: false,
            repeats: Vec::new(),
            repeated_rules: None,
            rule_lines: None,
            repeats_run: false,
            dead_facts: None,
            dead: Vec::new(),
            test_only: Vec::new(),
            dead_definitions: None,
            dead_density: None,
            dead_code_lines: (0, 0),
            dead_high: None,
            dead_medium: None,
            dead_low: None,
            test_only_definitions: None,
            unused_api: None,
            unused_api_items: Vec::new(),
            dead_run: false,
            clone_tokens: Vec::new(),
            facts: Default::default(),
        }
    }

    #[test]
    fn thresholds_use_the_calibrated_share() {
        let files: Vec<FileMetrics> = (1..=40).map(swallowing).collect();
        let graph = Graph {
            hops: 1,
            files: vec![Default::default(); files.len()],
            cycles: Vec::new(),
        };
        let activity: Vec<Option<&FileActivity>> = vec![None; files.len()];
        let code: Vec<usize> = (0..files.len()).collect();
        let swallowed = |cal: Option<&crate::calibrate::Calibration>| {
            Thresholds::new(&files, &graph, None, &activity, &code, cal).swallowed
        };
        let calibration = |top: f64| crate::calibrate::Calibration {
            findings: vec![crate::calibrate::Local {
                kind: "swallowed_errors".into(),
                metric: String::new(),
                estimate: 0.1,
                se: 0.01,
                bands: Vec::new(),
                threshold: Some(crate::calibrate::Threshold {
                    top,
                    cutoff: None,
                    source: "band".into(),
                    why: String::new(),
                }),
            }],
            ..Default::default()
        };

        let default = swallowed(None);
        assert_eq!(swallowed(Some(&calibration(0.05))), default);
        let wider = swallowed(Some(&calibration(0.50)));
        assert!(wider < default, "{wider} should be below {default}");
        // A band's cutoff is a metric value, used as it is rather than as a share of files.
        let mut cut = calibration(0.50);
        cut.findings[0].threshold.as_mut().unwrap().cutoff = Some(7.0);
        assert_eq!(swallowed(Some(&cut)), 7);
        // A calibration with no threshold for the finding keeps the top 5%.
        let mut none = calibration(0.50);
        none.findings[0].threshold = None;
        assert_eq!(swallowed(Some(&none)), default);
    }
}
