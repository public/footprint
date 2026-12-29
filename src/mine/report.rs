//! Which metrics say anything beyond size: `fp mine report` over `fp mine join` rows.
//!
//! Per repository (one input file each):
//!
//! 1. each metric's Spearman correlation with the file's size in lines: is it size?
//! 2. pairs of metrics correlated above 0.9: redundant with each other;
//! 3. each metric against how far the change spread (the other code files it changed): raw,
//!    with the change's size in lines controlled, and with that and the file's size
//!    controlled. The last column is the one that matters: signal beyond size.
//!
//! Correlations inside ±2/√n are noise. Rows of one commit share its spread, so they aren't
//! independent: read n as an upper bound on the evidence.

use std::collections::HashMap;
use std::fmt::Write as _;

use serde::Serialize;

use super::join::Row;
use crate::stats::{partial_spearman, spearman};

type Extract = fn(&Row) -> Option<f64>;

/// The metrics reported, by name.
pub const METRICS: &[(&str, Extract)] = &[
    ("lexical_tokens", |r| Some(r.metrics.lexical_tokens as f64)),
    ("code_tokens", |r| Some(r.metrics.code_tokens as f64)),
    ("bytes", |r| Some(r.metrics.bytes as f64)),
    ("test_tokens", |r| Some(r.metrics.test_tokens as f64)),
    ("functions", |r| Some(r.metrics.functions as f64)),
    ("max_cognitive", |r| Some(r.metrics.max_cognitive as f64)),
    ("max_branches", |r| Some(r.metrics.max_branches as f64)),
    ("max_nesting", |r| Some(f64::from(r.metrics.max_nesting))),
    ("duplicated_lines", |r| {
        Some(r.metrics.duplicated_lines as f64)
    }),
    ("duplicated_share", |r| Some(r.metrics.duplicated_share)),
    ("repeated_rules", |r| {
        r.metrics.repeated_rules.map(|n| n as f64)
    }),
    ("rule_lines", |r| r.metrics.rule_lines.map(|n| n as f64)),
    ("dead_definitions", |r| {
        r.metrics.dead_definitions.map(|n| n as f64)
    }),
    ("dead_density", |r| r.metrics.dead_density),
    ("dead_high", |r| r.metrics.dead_high.map(|n| n as f64)),
    ("dead_medium", |r| r.metrics.dead_medium.map(|n| n as f64)),
    ("dead_low", |r| r.metrics.dead_low.map(|n| n as f64)),
    ("test_only_definitions", |r| {
        r.metrics.test_only_definitions.map(|n| n as f64)
    }),
    ("unused_api", |r| r.metrics.unused_api.map(|n| n as f64)),
    ("opaque_name_share", |r| r.metrics.opaque_name_share),
    ("max_lcom4", |r| Some(r.metrics.max_lcom4 as f64)),
    ("panics", |r| Some(f64::from(r.metrics.hazards.panics))),
    ("swallowed", |r| {
        Some(f64::from(r.metrics.hazards.swallowed))
    }),
    ("concurrency", |r| {
        Some(f64::from(r.metrics.hazards.concurrency))
    }),
    ("time_random", |r| {
        Some(f64::from(r.metrics.hazards.time_random))
    }),
    ("opaque_types", |r| {
        Some(f64::from(r.metrics.hazards.opaque_types))
    }),
    ("rule_comments", |r| {
        Some(f64::from(r.metrics.hazards.rule_comments))
    }),
    ("dynamic_names", |r| {
        Some(f64::from(r.metrics.hazards.dynamic_names))
    }),
    ("long_lines", |r| {
        Some(f64::from(r.metrics.hazards.long_lines))
    }),
    ("config_gates", |r| {
        Some(f64::from(r.metrics.hazards.config_gates))
    }),
    ("repeated_lines", |r| r.metrics.hazards.repeated_lines),
    ("blobs", |r| Some(f64::from(r.metrics.hazards.blobs))),
    ("uses_generated", |r| {
        Some(f64::from(u8::from(r.metrics.hazards.uses_generated)))
    }),
    ("documented_exports", |r| {
        r.metrics.hazards.documented_exports
    }),
    ("interface_dof_sum", |r| {
        Some(f64::from(r.metrics.hazards.interface_dof_sum))
    }),
    ("interface_dof_max", |r| {
        Some(f64::from(r.metrics.hazards.interface_dof_max))
    }),
    ("bool_params", |r| {
        Some(f64::from(r.metrics.hazards.bool_params))
    }),
    ("dof_per_export", |r| r.metrics.hazards.dof_per_export),
    ("comment_density", |r| r.metrics.hazards.comment_density),
    ("doc_comment_lines", |r| {
        Some(f64::from(r.metrics.hazards.doc_comment_lines))
    }),
    ("doc_comment_density", |r| {
        r.metrics.hazards.doc_comment_density
    }),
    ("restating_comments", |r| {
        Some(f64::from(r.metrics.hazards.restating_comments))
    }),
    ("stale_comments", |r| {
        Some(f64::from(r.metrics.hazards.stale_comments))
    }),
    ("type_escapes", |r| {
        Some(f64::from(r.metrics.hazards.typing.type_escapes))
    }),
    ("type_escapes_density", |r| {
        r.metrics.hazards.typing.type_escapes_density
    }),
    ("type_assertions", |r| {
        Some(f64::from(r.metrics.hazards.typing.type_assertions))
    }),
    ("type_assertions_density", |r| {
        r.metrics.hazards.typing.type_assertions_density
    }),
    ("type_suppressions", |r| {
        Some(f64::from(r.metrics.hazards.typing.type_suppressions))
    }),
    ("type_suppressions_density", |r| {
        r.metrics.hazards.typing.type_suppressions_density
    }),
    ("exported_items", |r| Some(r.metrics.exported_items as f64)),
    ("used_items", |r| Some(r.metrics.used_items as f64)),
    ("afferent", |r| Some(r.metrics.afferent as f64)),
    ("test_dependents", |r| {
        Some(r.metrics.test_dependents as f64)
    }),
    ("tested", |r| Some(f64::from(u8::from(r.metrics.tested)))),
    ("efferent", |r| Some(r.metrics.efferent as f64)),
    ("reach_tokens", |r| Some(r.metrics.reach_tokens as f64)),
    ("cycle_size", |r| Some(r.metrics.cycle_size as f64)),
    ("max_imported_names", |r| {
        Some(r.metrics.max_imported_names as f64)
    }),
    ("mean_external_ratio", |r| r.metrics.mean_external_ratio),
    ("mean_definition_span", |r| r.metrics.mean_definition_span),
];

#[derive(Clone, Debug, Serialize)]
pub struct MetricResult {
    pub metric: &'static str,
    /// Rows where the metric is defined.
    pub n: usize,
    pub with_size: Option<f64>,
    pub with_spread: Option<f64>,
    pub with_spread_beyond_patch: Option<f64>,
    pub with_spread_beyond_patch_and_size: Option<f64>,
    /// Rows whose rework is known (`fp mine join --szz`), and the metric against it with the
    /// change's lines and the file's size controlled.
    pub rework_n: usize,
    pub with_rework_beyond_patch_and_size: Option<f64>,
    /// Rows the activity database supplied failed-edit counts for (a non-empty map), and
    /// the metric against each file's count, raw and with the file's size controlled.
    pub failed_n: usize,
    pub with_failed: Option<f64>,
    pub with_failed_beyond_size: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct RepoReport {
    pub repo: String,
    pub rows: usize,
    pub changes: usize,
    pub metrics: Vec<MetricResult>,
    /// Metric pairs with |ρ| above 0.9.
    pub redundant: Vec<(&'static str, &'static str, f64)>,
}

/// `failed` maps a file path to its failed-edit count in the activity database; an empty map
/// means there were none to attach.
pub fn analyse(repo: &str, rows: &[Row], failed: &HashMap<String, u64>) -> RepoReport {
    let changes = rows
        .iter()
        .map(|r| r.commit.as_str())
        .collect::<std::collections::HashSet<_>>()
        .len();
    let mut metrics = Vec::new();
    for &(name, get) in METRICS {
        let defined: Vec<&Row> = rows.iter().filter(|r| get(r).is_some()).collect();
        let x: Vec<f64> = defined.iter().map(|r| get(r).unwrap()).collect();
        let size: Vec<f64> = defined.iter().map(|r| r.metrics.sloc as f64).collect();
        let spread: Vec<f64> = defined
            .iter()
            .map(|r| r.code_files_changed.saturating_sub(1) as f64)
            .collect();
        let patch: Vec<f64> = defined.iter().map(|r| r.lines_changed as f64).collect();
        // Rework: only rows whose outcome is known; the file's own lines changed count as
        // the patch here (a fix blames the lines a change wrote).
        let known: Vec<&&Row> = defined.iter().filter(|r| r.reworked.is_some()).collect();
        let rework_n = known.len();
        let with_rework_beyond_patch_and_size = (rework_n > 0)
            .then(|| {
                let col =
                    |f: &dyn Fn(&Row) -> f64| known.iter().map(|r| f(r)).collect::<Vec<f64>>();
                let rx = col(&|r| get(r).unwrap());
                let ry = col(&|r| f64::from(u8::from(r.reworked == Some(true))));
                let rp = col(&|r| r.file_lines_changed as f64);
                let rs = col(&|r| r.metrics.sloc as f64);
                partial_spearman(&rx, &ry, &[&rp, &rs])
            })
            .flatten();
        let failed_n = if failed.is_empty() { 0 } else { defined.len() };
        let failed_counts: Vec<f64> = if failed_n == 0 {
            Vec::new()
        } else {
            defined
                .iter()
                .map(|r| failed.get(&r.path).copied().unwrap_or(0) as f64)
                .collect()
        };
        let with_failed = (failed_n > 0)
            .then(|| spearman(&x, &failed_counts))
            .flatten();
        let with_failed_beyond_size = (failed_n > 0)
            .then(|| partial_spearman(&x, &failed_counts, &[&size]))
            .flatten();
        metrics.push(MetricResult {
            metric: name,
            n: defined.len(),
            with_size: spearman(&x, &size),
            with_spread: spearman(&x, &spread),
            with_spread_beyond_patch: partial_spearman(&x, &spread, &[&patch]),
            with_spread_beyond_patch_and_size: partial_spearman(&x, &spread, &[&patch, &size]),
            rework_n,
            with_rework_beyond_patch_and_size,
            failed_n,
            with_failed,
            with_failed_beyond_size,
        });
    }

    let mut redundant = Vec::new();
    for (i, &(a, ga)) in METRICS.iter().enumerate() {
        for &(b, gb) in &METRICS[i + 1..] {
            let both: Vec<(f64, f64)> =
                rows.iter().filter_map(|r| Some((ga(r)?, gb(r)?))).collect();
            let xs: Vec<f64> = both.iter().map(|p| p.0).collect();
            let ys: Vec<f64> = both.iter().map(|p| p.1).collect();
            if let Some(rho) = spearman(&xs, &ys)
                && rho.abs() > 0.9
            {
                redundant.push((a, b, rho));
            }
        }
    }
    RepoReport {
        repo: repo.to_owned(),
        rows: rows.len(),
        changes,
        metrics,
        redundant,
    }
}

pub fn text(reports: &[RepoReport]) -> String {
    let mut out = String::new();
    let cell = |v: Option<f64>| v.map_or_else(|| "    -".to_owned(), |v| format!("{v:>5.2}"));
    for r in reports {
        let noise = 2.0 / (r.rows as f64).sqrt();
        let _ = writeln!(
            out,
            "{}: {} edited files in {} changes (noise band ±{noise:.2})",
            r.repo, r.rows, r.changes
        );
        let _ = writeln!(
            out,
            "  {:<22} {:>6} {:>6} {:>8} {:>8} {:>8} {:>8} {:>8}",
            "metric", "n", "~size", "~spread", "-patch", "-p,size", "rework", "failed"
        );
        for m in &r.metrics {
            let _ = writeln!(
                out,
                "  {:<22} {:>6} {:>6} {:>8} {:>8} {:>8} {:>8} {:>8}",
                m.metric,
                m.n,
                cell(m.with_size),
                cell(m.with_spread),
                cell(m.with_spread_beyond_patch),
                cell(m.with_spread_beyond_patch_and_size),
                cell(m.with_rework_beyond_patch_and_size),
                cell(m.with_failed_beyond_size)
            );
        }
        if !r.redundant.is_empty() {
            let pairs: Vec<String> = r
                .redundant
                .iter()
                .map(|(a, b, rho)| format!("{a}~{b} {rho:.2}"))
                .collect();
            let _ = writeln!(out, "  redundant (|ρ| > 0.9): {}", pairs.join(", "));
        }
        let _ = writeln!(out);
    }
    let _ = writeln!(
        out,
        "~size: Spearman ρ with the file's lines. ~spread: with the other code files the change\nedited. -patch: the change's lines controlled. -p,size: the change's lines and the file's\nlines controlled, the signal beyond size. rework: with whether a fix later blamed the change to\nthe file (fp mine join --szz), the file's lines changed and its lines controlled. failed: with\nthe file's failed edits from the activity database, the file's lines controlled. Rows of one\nchange aren't independent."
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mine::join::Metrics;

    fn row(commit: &str, spread: usize, sloc: u64, afferent: usize) -> Row {
        Row {
            kind: "change_file".into(),
            commit: commit.into(),
            path: "x.rs".into(),
            language: crate::lang::Language::Rust,
            files_changed: spread + 1,
            code_files_changed: spread + 1,
            modules_changed: 1,
            lines_changed: 10,
            file_lines_changed: 5,
            reworked: None,
            metrics: Metrics {
                sloc,
                lexical_tokens: sloc * 5,
                afferent,
                ..Metrics::default()
            },
        }
    }

    #[test]
    fn a_metric_that_tracks_spread_and_one_that_is_size() {
        // afferent rises with spread; tokens are size exactly.
        let rows: Vec<Row> = (0..40)
            .map(|i| row(&format!("c{i}"), i % 8, 100 + (i * 37 % 50) as u64, i % 8))
            .collect();
        let failed: HashMap<String, u64> = HashMap::new();
        let r = analyse("t", &rows, &failed);
        let get = |name: &str| r.metrics.iter().find(|m| m.metric == name).unwrap().clone();
        assert!(get("afferent").with_spread.unwrap() > 0.99);
        assert!((get("lexical_tokens").with_size.unwrap() - 1.0).abs() < 1e-9);
        assert_eq!(r.changes, 40);
        assert!(text(&[r]).contains("afferent"));
    }

    #[test]
    fn failed_edits_correlate_with_metrics_and_control_size() {
        let mut rows = Vec::new();
        let mut failed = HashMap::new();
        for i in 0..10usize {
            let mut r = row(&format!("c{i}"), 0, 100 + (i % 2) as u64, i);
            r.path = format!("f{i}.rs");
            failed.insert(r.path.clone(), i as u64);
            rows.push(r);
        }
        let r = analyse("t", &rows, &failed);
        let a = r.metrics.iter().find(|m| m.metric == "afferent").unwrap();
        assert_eq!(a.failed_n, 10);
        assert!((a.with_failed.unwrap() - 1.0).abs() < 1e-9);
        assert!(a.with_failed_beyond_size.unwrap() > 0.9);
        let none: HashMap<String, u64> = HashMap::new();
        let r = analyse("t", &rows, &none);
        let a = r.metrics.iter().find(|m| m.metric == "afferent").unwrap();
        assert_eq!(a.failed_n, 0);
        assert_eq!(a.with_failed, None);
        assert_eq!(a.with_failed_beyond_size, None);
    }

    #[test]
    fn rework_marks_changes_a_later_fix_blamed() {
        use crate::mine::git::{CommitRecord, Message};
        use crate::mine::szz::{Inducing, attach};
        let commit = |id: &str, time: i64| CommitRecord {
            kind: "commit",
            commit: id.into(),
            parent: "p".into(),
            time,
            author: String::new(),
            co_authors: Vec::new(),
            skipped: None,
            bot: false,
            message: Message::default(),
            files: Vec::new(),
        };
        let day = 86_400;
        let commits = [
            commit("a", 0),
            commit("b", 0),
            commit("c", 9 * day),
            commit("now", 10 * day),
        ];
        let fixed = |inducing: &str, after: i64, most_recent: bool| Inducing {
            kind: "inducing".into(),
            fix: "f".into(),
            fix_time: after,
            path: "x.rs".into(),
            inducing: inducing.into(),
            inducing_time: 0,
            lines: 1,
            most_recent,
        };
        let mut rows = vec![row("a", 0, 10, 0), row("b", 0, 10, 0), row("c", 0, 10, 0)];
        // a: fixed in 2 days; b: fixed in 30 days (outside the window) and as a lesser candidate.
        let inducing = [
            fixed("a", 2 * day, true),
            fixed("b", 30 * day, true),
            fixed("b", day, false),
        ];
        attach(&mut rows, &inducing, &commits, 7 * day, true);
        let got: Vec<Option<bool>> = rows.iter().map(|r| r.reworked).collect();
        // c is a day old: too recent to tell.
        assert_eq!(got, [Some(true), Some(false), None]);
        attach(&mut rows, &inducing, &commits, 7 * day, false);
        assert_eq!(rows[1].reworked, Some(true));
    }
}
