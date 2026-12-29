//! Which metrics predict what changing a file costs an agent: `fp mine agents`.
//!
//! For each code file some task changed, the cost of changing it is what those tasks read in
//! the repository: bytes, and distinct files (the median over the tasks). Each metric is
//! correlated with that cost (Spearman): raw, with the file's size in code tokens controlled,
//! and with size and the number of files the task changed controlled. The controlled columns
//! are the ones that matter: a metric that predicts cost only through size adds nothing to
//! size.
//!
//! The metrics are the files as they are now, not as each task found them, and a task that
//! changed several files counts for each: read the correlations as indications, and
//! anything inside ±2/√n as noise.

use std::collections::HashMap;
use std::fmt::Write as _;

use serde::Serialize;

use crate::db::EditingTask;
use crate::graph::FileGraph;
use crate::history::FileHistory;
use crate::measure::FileMetrics;
use crate::project::Project;
use crate::selection::Selected;
use crate::stats::{partial_spearman, spearman};

/// What one file brings to the analysis.
pub(crate) struct File<'a> {
    pub(crate) m: &'a FileMetrics,
    pub(crate) g: &'a FileGraph,
    pub(crate) h: Option<&'a FileHistory>,
    pub(crate) s: Option<&'a Selected>,
}

type Extract = fn(&File<'_>) -> Option<f64>;

fn mean(values: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    let v: Vec<f64> = values.flatten().collect();
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

/// The metrics tested, by name.
const METRICS: &[(&str, Extract)] = &[
    ("code_tokens", |f| Some(f.m.code_tokens as f64)),
    ("inline_test_tokens", |f| Some(f.m.test_tokens as f64)),
    ("functions", |f| Some(f.m.functions.len() as f64)),
    ("max_cognitive", |f| Some(f.m.max_cognitive as f64)),
    ("max_branches", |f| Some(f.m.max_branches as f64)),
    ("max_nesting", |f| Some(f64::from(f.m.max_nesting))),
    ("duplicated_lines", |f| {
        f.m.clones_run.then_some(f.m.duplicated_lines as f64)
    }),
    ("duplicated_share", |f| {
        f.m.clones_run.then_some(f.m.duplicated_share)
    }),
    ("repeated_rules", |f| f.m.repeated_rules.map(|n| n as f64)),
    ("rule_lines", |f| f.m.rule_lines.map(|n| n as f64)),
    ("dead_definitions", |f| {
        f.m.dead_definitions.map(|n| n as f64)
    }),
    ("dead_density", |f| f.m.dead_density),
    ("dead_high", |f| f.m.dead_high.map(|n| n as f64)),
    ("dead_medium", |f| f.m.dead_medium.map(|n| n as f64)),
    ("dead_low", |f| f.m.dead_low.map(|n| n as f64)),
    ("test_only_definitions", |f| {
        f.m.test_only_definitions.map(|n| n as f64)
    }),
    ("unused_api", |f| f.m.unused_api.map(|n| n as f64)),
    ("max_lcom4", |f| Some(f.m.max_lcom4 as f64)),
    ("sequential_pairs", |f| Some(f.m.sequential_pairs as f64)),
    ("guarded_pairs", |f| Some(f.m.guarded_pairs as f64)),
    ("max_state_flow", |f| Some(f.m.max_state_flow as f64)),
    ("mutating_methods", |f| Some(f.m.mutating_methods as f64)),
    ("paired_operations", |f| Some(f.m.paired_operations as f64)),
    ("global_state", |f| {
        Some(f64::from(f.m.hazards.global_state))
    }),
    ("io_files", |f| Some(f64::from(f.m.hazards.io_files))),
    ("io_network", |f| Some(f64::from(f.m.hazards.io_network))),
    ("io_database", |f| Some(f64::from(f.m.hazards.io_database))),
    ("io_process", |f| Some(f64::from(f.m.hazards.io_process))),
    ("panics", |f| Some(f64::from(f.m.hazards.panics))),
    ("swallowed", |f| Some(f64::from(f.m.hazards.swallowed))),
    ("concurrency", |f| Some(f64::from(f.m.hazards.concurrency))),
    ("time_random", |f| Some(f64::from(f.m.hazards.time_random))),
    ("opaque_types", |f| {
        Some(f64::from(f.m.hazards.opaque_types))
    }),
    ("rule_comments", |f| {
        Some(f64::from(f.m.hazards.rule_comments))
    }),
    ("dynamic_names", |f| {
        Some(f64::from(f.m.hazards.dynamic_names))
    }),
    ("long_lines", |f| Some(f64::from(f.m.hazards.long_lines))),
    ("config_gates", |f| {
        Some(f64::from(f.m.hazards.config_gates))
    }),
    ("repeated_lines", |f| f.m.hazards.repeated_lines),
    ("blobs", |f| Some(f64::from(f.m.hazards.blobs))),
    ("uses_generated", |f| {
        Some(f64::from(u8::from(f.m.hazards.uses_generated)))
    }),
    ("opaque_name_share", |f| f.m.opaque_name_share),
    ("vocabulary", |f| Some(f.m.vocabulary as f64)),
    ("name_diversity", |f| {
        (f.m.name_uses > 0).then(|| 100.0 * f.m.vocabulary as f64 / f.m.name_uses as f64)
    }),
    ("shared_literals", |f| Some(f.g.shared_literals as f64)),
    ("shared_numbers", |f| Some(f.g.shared_numbers as f64)),
    ("ambiguous_names", |f| Some(f.g.ambiguous_names as f64)),
    ("name_ambiguity", |f| f.g.name_ambiguity),
    ("test_distance", |f| f.g.test_distance.map(|d| d as f64)),
    ("narrowest_test_tokens", |f| {
        f.g.narrowest_test_tokens.map(|t| t as f64)
    }),
    ("golden_tests", |f| Some(f.g.golden_tests as f64)),
    ("rebuild_packages", |f| Some(f.g.rebuild_packages as f64)),
    ("foreign_globals", |f| Some(f.g.foreign_globals as f64)),
    ("common_coupled", |f| Some(f.g.common_coupled as f64)),
    ("documented_exports", |f| f.m.hazards.documented_exports),
    ("interface_dof_sum", |f| {
        Some(f64::from(f.m.hazards.interface_dof_sum))
    }),
    ("interface_dof_max", |f| {
        Some(f64::from(f.m.hazards.interface_dof_max))
    }),
    ("bool_params", |f| Some(f64::from(f.m.hazards.bool_params))),
    ("dof_per_export", |f| f.m.hazards.dof_per_export),
    ("comment_density", |f| f.m.hazards.comment_density),
    ("doc_comment_lines", |f| {
        Some(f64::from(f.m.hazards.doc_comment_lines))
    }),
    ("doc_comment_density", |f| f.m.hazards.doc_comment_density),
    ("restating_comments", |f| {
        Some(f64::from(f.m.hazards.restating_comments))
    }),
    ("stale_comments", |f| {
        Some(f64::from(f.m.hazards.stale_comments))
    }),
    ("type_escapes", |f| {
        Some(f64::from(f.m.hazards.typing.type_escapes))
    }),
    ("type_escapes_density", |f| {
        f.m.hazards.typing.type_escapes_density
    }),
    ("type_assertions", |f| {
        Some(f64::from(f.m.hazards.typing.type_assertions))
    }),
    ("type_assertions_density", |f| {
        f.m.hazards.typing.type_assertions_density
    }),
    ("type_suppressions", |f| {
        Some(f64::from(f.m.hazards.typing.type_suppressions))
    }),
    ("type_suppressions_density", |f| {
        f.m.hazards.typing.type_suppressions_density
    }),
    ("name_matches", |f| {
        f.m.hazards.name_matches.map(|b| f64::from(u8::from(b)))
    }),
    ("exported_items", |f| Some(f.g.exported_items as f64)),
    ("used_items", |f| Some(f.g.used_items as f64)),
    ("max_imported_names", |f| {
        f.m.functions
            .iter()
            .filter(|g| !g.is_test)
            .map(|g| g.imported_names as f64)
            .reduce(f64::max)
    }),
    ("mean_external_ratio", |f| {
        mean(f.m.functions.iter().map(|g| g.external_ratio))
    }),
    ("mean_definition_span", |f| {
        mean(f.m.functions.iter().map(|g| g.definition_span))
    }),
    ("afferent", |f| Some(f.g.afferent as f64)),
    ("efferent", |f| Some(f.g.efferent as f64)),
    ("reach_code_tokens", |f| Some(f.g.reach_code_tokens as f64)),
    ("cycle_size", |f| Some(f.g.cycle_size as f64)),
    ("affected_tests", |f| Some(f.g.affected_tests as f64)),
    ("selected_tests", |f| f.s.map(|s| s.tests as f64)),
    ("changes", |f| f.h.map(|h| f64::from(h.changes))),
    ("co_changed", |f| f.h.map(|h| f64::from(h.co_changed))),
    ("co_changed_across_modules", |f| {
        f.h.map(|h| f64::from(h.co_changed_across_modules))
    }),
    ("ripple", |f| f.h.and_then(|h| h.ripple)),
    ("hidden_co_changed", |f| {
        f.h.map(|h| f64::from(h.hidden_co_changed))
    }),
    ("authors", |f| f.h.map(|h| f64::from(h.authors))),
    ("age_days", |f| f.h.and_then(|h| h.age_days)),
    ("idle_days", |f| f.h.and_then(|h| h.idle_days)),
    ("co_change_entropy", |f| {
        f.h.and_then(|h| h.co_change_entropy)
    }),
];

/// What changing one file cost, over the tasks that changed it (medians).
#[derive(Clone, Debug, Serialize)]
pub struct Cost {
    pub tasks: usize,
    pub read_bytes: f64,
    pub files_read: f64,
    pub files_edited: f64,
    /// Bytes of the file the task read again (`db::rereads`).
    pub reread_bytes: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct MetricResult {
    pub metric: &'static str,
    /// Files where the metric is defined.
    pub n: usize,
    pub with_size: Option<f64>,
    pub with_read_bytes: Option<f64>,
    pub read_bytes_beyond_size: Option<f64>,
    pub files_read_beyond_size: Option<f64>,
    pub read_bytes_beyond_size_and_edits: Option<f64>,
    /// With the bytes of the file tasks read again, its size controlled.
    pub rereads_beyond_size: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AgentReport {
    pub repo: String,
    /// Code files some task changed, that fp measures.
    pub files: usize,
    /// (file, task) pairs behind them.
    pub changes: usize,
    pub metrics: Vec<MetricResult>,
}

/// Each file's cost from the tasks that changed it, by path relative to the repository root.
pub fn costs(tasks: &[EditingTask]) -> HashMap<String, Cost> {
    let mut by_path: HashMap<&str, Vec<&EditingTask>> = HashMap::new();
    for t in tasks {
        by_path.entry(t.path.as_str()).or_default().push(t);
    }
    by_path
        .into_iter()
        .map(|(path, ts)| {
            let med = |get: fn(&EditingTask) -> u64| {
                median(&ts.iter().map(|t| get(t) as f64).collect::<Vec<_>>())
            };
            (
                path.to_owned(),
                Cost {
                    tasks: ts.len(),
                    read_bytes: med(|t| t.read_bytes),
                    files_read: med(|t| t.files_read),
                    files_edited: med(|t| t.files_edited),
                    reread_bytes: med(|t| t.reread_bytes),
                },
            )
        })
        .collect()
}

fn median(v: &[f64]) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    match v.len() {
        0 => 0.0,
        n if n % 2 == 1 => v[n / 2],
        n => (v[n / 2 - 1] + v[n / 2]) / 2.0,
    }
}

/// The report for `project`, from the costs of changing its files.
pub fn analyse(project: &Project, costs: &HashMap<String, Cost>) -> AgentReport {
    let relative = crate::overview::relative_to(&project.base);
    let mut rows: Vec<(File<'_>, &Cost)> = Vec::new();
    for (i, m) in project.files.iter().enumerate() {
        if m.is_test {
            continue;
        }
        let Some(cost) = relative(&m.path).and_then(|p| costs.get(&p)) else {
            continue;
        };
        let file = File {
            m,
            g: &project.graph.files[i],
            h: project.history.as_ref().map(|h| &h[i]),
            s: project.selection.as_ref().and_then(|s| s.files[i].as_ref()),
        };
        rows.push((file, cost));
    }
    let changes = rows.iter().map(|(_, c)| c.tasks).sum();
    let rows: Vec<(File<'_>, Cost)> = rows.into_iter().map(|(f, c)| (f, c.clone())).collect();
    let metrics = metric_results(&rows);
    AgentReport {
        repo: project.name.clone(),
        files: rows.len(),
        changes,
        metrics,
    }
}

/// Each metric against the cost in `rows`: raw, beyond size, beyond size and task edits.
pub(crate) fn metric_results(rows: &[(File<'_>, Cost)]) -> Vec<MetricResult> {
    let rows: Vec<((), Cost, Vec<Option<f64>>)> = rows
        .iter()
        .map(|(f, c)| ((), c.clone(), values(f)))
        .collect();
    results_from_values(&rows)
}

/// The names of every file metric, in `METRICS` order: the one list the other studies
/// (`mine::tokens`, `mine::waste`) score too, so a metric added here is tested everywhere.
pub(crate) fn metric_names() -> Vec<&'static str> {
    METRICS.iter().map(|(n, _)| *n).collect()
}

/// Each metric's largest value over `files` (indices into `project`), `None` where no file has
/// a value: what a change or task touching those files met at worst.
pub(crate) fn max_over(project: &crate::project::Project, files: &[usize]) -> Vec<Option<f64>> {
    let mut out: Vec<Option<f64>> = vec![None; METRICS.len()];
    for &i in files {
        let file = File {
            m: &project.files[i],
            g: &project.graph.files[i],
            h: project.history.as_ref().map(|h| &h[i]),
            s: project.selection.as_ref().and_then(|s| s.files[i].as_ref()),
        };
        for (o, v) in out.iter_mut().zip(values(&file)) {
            if let Some(v) = v {
                *o = Some(o.map_or(v, |x: f64| x.max(v)));
            }
        }
    }
    out
}

/// Every metric's value for `file`, in `METRICS` order (the first is size in code tokens).
pub(crate) fn values(file: &File<'_>) -> Vec<Option<f64>> {
    METRICS.iter().map(|(_, get)| get(file)).collect()
}

/// `metric_results` over values taken with `values`, one row per (file, cost).
pub(crate) fn results_from_values<K>(rows: &[(K, Cost, Vec<Option<f64>>)]) -> Vec<MetricResult> {
    METRICS
        .iter()
        .enumerate()
        .filter_map(|(j, &(name, _))| {
            let defined: Vec<(f64, &Cost, f64)> = rows
                .iter()
                .filter_map(|(_, c, v)| Some((v[j]?, c, v[0]?)))
                .collect();
            // Duplication is left out of a study whose project was loaded without looking for
            // copies, instead of listed with no rows.
            (!(defined.is_empty() && is_clone_metric(name))).then(|| correlate(name, &defined))
        })
        .collect()
}

/// Whether `name` is a duplication measure, which has no value when copies weren't looked for.
pub(crate) fn is_clone_metric(name: &str) -> bool {
    matches!(
        name,
        "duplicated_lines"
            | "duplicated_share"
            | "repeated_rules"
            | "rule_lines"
            | "dead_definitions"
            | "dead_density"
            | "dead_high"
            | "dead_medium"
            | "dead_low"
            | "test_only_definitions"
            | "unused_api"
    )
}

/// The correlations for one metric over (value, cost, size) rows.
fn correlate(name: &'static str, defined: &[(f64, &Cost, f64)]) -> MetricResult {
    let x: Vec<f64> = defined.iter().map(|d| d.0).collect();
    let size: Vec<f64> = defined.iter().map(|d| d.2).collect();
    let read: Vec<f64> = defined.iter().map(|d| d.1.read_bytes).collect();
    let files: Vec<f64> = defined.iter().map(|d| d.1.files_read).collect();
    let edits: Vec<f64> = defined.iter().map(|d| d.1.files_edited).collect();
    let again: Vec<f64> = defined.iter().map(|d| d.1.reread_bytes).collect();
    let is_size = name == "code_tokens";
    MetricResult {
        metric: name,
        n: defined.len(),
        with_size: spearman(&x, &size),
        with_read_bytes: spearman(&x, &read),
        read_bytes_beyond_size: (!is_size)
            .then(|| partial_spearman(&x, &read, &[&size]))
            .flatten(),
        files_read_beyond_size: (!is_size)
            .then(|| partial_spearman(&x, &files, &[&size]))
            .flatten(),
        rereads_beyond_size: if is_size {
            spearman(&x, &again)
        } else {
            partial_spearman(&x, &again, &[&size])
        },
        read_bytes_beyond_size_and_edits: if is_size {
            partial_spearman(&x, &read, &[&edits])
        } else {
            partial_spearman(&x, &read, &[&size, &edits])
        },
    }
}

/// The reports as tables, strongest signal beyond size first.
pub fn text(reports: &[AgentReport]) -> String {
    let mut out = String::new();
    let f = |v: Option<f64>| v.map_or_else(|| "    -".to_owned(), |v| format!("{v:+.2}"));
    for r in reports {
        let noise = if r.files > 0 {
            2.0 / (r.files as f64).sqrt()
        } else {
            1.0
        };
        let _ = writeln!(
            out,
            "{}: {} changed code files, {} (file, task) changes; |ρ| under {:.2} is noise",
            r.repo, r.files, r.changes, noise
        );
        let _ = writeln!(
            out,
            "  {:<26} {:>4} {:>6} {:>6} {:>8} {:>8} {:>9} {:>8}",
            "metric",
            "n",
            "~size",
            "~read",
            "read|size",
            "files|size",
            "read|size,edits",
            "again|size"
        );
        let mut metrics: Vec<&MetricResult> = r.metrics.iter().collect();
        metrics.sort_by(|a, b| {
            let key = |m: &MetricResult| m.read_bytes_beyond_size_and_edits.map_or(0.0, f64::abs);
            key(b).total_cmp(&key(a))
        });
        for m in metrics {
            let mark = if m
                .read_bytes_beyond_size_and_edits
                .is_some_and(|v| v.abs() >= noise)
            {
                "*"
            } else {
                " "
            };
            let _ = writeln!(
                out,
                "{mark} {:<26} {:>4} {:>6} {:>6} {:>8} {:>8} {:>9} {:>8}",
                m.metric,
                m.n,
                f(m.with_size),
                f(m.with_read_bytes),
                f(m.read_bytes_beyond_size),
                f(m.files_read_beyond_size),
                f(m.read_bytes_beyond_size_and_edits),
                f(m.rereads_beyond_size)
            );
        }
        let _ = writeln!(out);
    }
    out.push_str(
        "~size, ~read: Spearman with code tokens and with what tasks changing the file read.\n\
         read|size, files|size: with the file's size controlled; read|size,edits: and the\n\
         number of files the task changed; again|size: with the bytes of the file the task\n\
         read again, size controlled. * beyond noise.\n",
    );
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_clone_measures_are_named_not_matched_by_prefix() {
        for n in [
            "duplicated_lines",
            "duplicated_share",
            "repeated_rules",
            "rule_lines",
            "dead_definitions",
            "dead_density",
            "dead_high",
            "dead_medium",
            "dead_low",
            "test_only_definitions",
            "unused_api",
        ] {
            assert!(super::is_clone_metric(n), "{n}");
            assert!(
                super::METRICS.iter().any(|(m, _)| *m == n),
                "{n} is a column"
            );
        }
        // An older hazard measure that has a value whether or not copies were looked for.
        assert!(!super::is_clone_metric("repeated_lines"));
    }

    use super::*;

    #[test]
    fn a_study_without_clones_leaves_out_the_duplication_measures() {
        let cost = Cost {
            tasks: 1,
            read_bytes: 1.0,
            files_read: 1.0,
            files_edited: 1.0,
            reread_bytes: 0.0,
        };
        // Every metric has a value but the duplication ones, as when detection was off.
        let row: Vec<Option<f64>> = METRICS
            .iter()
            .map(|(name, _)| (!is_clone_metric(name)).then_some(1.0))
            .collect();
        let rows = vec![((), cost.clone(), row.clone()), ((), cost.clone(), row)];
        let names: Vec<&str> = results_from_values(&rows)
            .iter()
            .map(|r| r.metric)
            .collect();
        assert!(names.contains(&"code_tokens"));
        assert!(!names.contains(&"duplicated_lines") && !names.contains(&"duplicated_share"));
    }

    #[test]
    fn costs_are_medians_over_the_tasks_that_changed_a_file() {
        let t = |path: &str, read_bytes, files_read, files_edited| EditingTask {
            path: path.into(),
            read_bytes,
            files_read,
            files_edited,
            reread_bytes: 0,
        };
        let c = costs(&[
            t("a.rs", 100, 2, 1),
            t("a.rs", 300, 6, 3),
            t("a.rs", 200, 4, 1),
            t("b.rs", 10, 1, 1),
        ]);
        let a = &c["a.rs"];
        assert_eq!(
            (a.tasks, a.read_bytes, a.files_read, a.files_edited),
            (3, 200.0, 4.0, 1.0)
        );
        assert_eq!(c["b.rs"].tasks, 1);
        assert_eq!(median(&[1.0, 4.0]), 2.5);
    }
}
