//! The overview's History block: how concentrated change is in the code, which files change
//! most, and how far a change spreads (to dependents, across modules), from the history fp
//! already read for the findings.

use std::fmt::Write as _;

use std::collections::BTreeSet;

use serde::Serialize;

use crate::history::{FileHistory, ModulePair};
use crate::measure::FileMetrics;

/// A file rips when a dependent changed with it in this share of its changes, and only
/// with enough changes to tell: as the `ripple` finding.
const RIPPLE_SHARE: f64 = 0.75;
const RIPPLE_MIN_CHANGES: u32 = 5;
/// Hottest files and module pairs shown.
const HOTTEST: usize = 5;
const PAIRS: usize = 3;

/// What the code's history says as a whole. Every count is of code files (not tests), and a
/// commit that changed n of them is n changes.
#[derive(Clone, Debug, Default, Serialize)]
pub struct History {
    /// Commits read.
    pub commits: usize,
    /// Changes to code files.
    pub code_changes: u64,
    /// Code files measured.
    pub code_files: usize,
    /// The top tenth of code files by changes (at least 1), and their share of
    /// `code_changes` (0 to 1).
    pub top_files: usize,
    pub top_share: f64,
    /// The code files changed most, most first.
    pub hottest: Vec<Hot>,
    /// Of the changes to code files that something depends on, the share that changed a
    /// dependent too; `None` when no such file changed.
    pub ripple: Option<f64>,
    /// Code files a dependent changed with in at least 75% of at least 5 changes.
    pub rippling_files: usize,
    /// Modules that change together (see `history::module_pairs`), at most 3; not a module
    /// of tests alone, since code should change with its tests.
    pub module_pairs: Vec<ModulePair>,
    /// The directories holding code files, relative to the repository root.
    #[serde(skip)]
    code_dirs: BTreeSet<String>,
}

/// One of the most changed files.
#[derive(Clone, Debug, Serialize)]
pub struct Hot {
    pub path: String,
    pub changes: u32,
    /// Files it changed with at least twice.
    pub co_changed: u32,
    /// Of those, the share in another module; `None` when it changed with none.
    pub across_modules: Option<f64>,
    /// The share of its changes a dependent changed with; `None` without dependents.
    pub ripple: Option<f64>,
}

/// The summary of `history` (per file, same order as `files`) over the code files `code`;
/// `relative` gives a file's path relative to the repository root.
pub fn summary(
    files: &[FileMetrics],
    history: &[FileHistory],
    code: &[usize],
    commits: usize,
    relative: &dyn Fn(&str) -> Option<String>,
) -> History {
    let code_dirs = code
        .iter()
        .filter_map(|&i| relative(&files[i].path))
        .flat_map(|p| {
            std::path::Path::new(&p)
                .ancestors()
                .skip(1)
                .map(|d| d.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        })
        .collect();
    let mut by_changes: Vec<usize> = code.to_vec();
    by_changes.sort_by(|&a, &b| {
        history[b]
            .changes
            .cmp(&history[a].changes)
            .then(files[a].path.cmp(&files[b].path))
    });
    let changes =
        |ids: &[usize]| -> u64 { ids.iter().map(|&i| u64::from(history[i].changes)).sum() };
    let code_changes = changes(code);
    let top_files = code.len().div_ceil(10).max(1).min(code.len());
    let share = |part: u64, whole: u64| (whole > 0).then(|| part as f64 / whole as f64);
    let rippled: Vec<usize> = code
        .iter()
        .copied()
        .filter(|&i| history[i].ripple.is_some())
        .collect();
    let rippled_changes: f64 = rippled
        .iter()
        .map(|&i| history[i].ripple.unwrap_or(0.0) * f64::from(history[i].changes))
        .sum();
    let with_dependents = changes(&rippled);
    History {
        commits,
        code_changes,
        code_files: code.len(),
        top_files,
        top_share: share(changes(&by_changes[..top_files]), code_changes).unwrap_or(0.0),
        hottest: by_changes
            .iter()
            .take(HOTTEST)
            .filter(|&&i| history[i].changes > 0)
            .map(|&i| {
                let h = &history[i];
                Hot {
                    path: files[i].path.clone(),
                    changes: h.changes,
                    co_changed: h.co_changed,
                    across_modules: share(
                        u64::from(h.co_changed_across_modules),
                        u64::from(h.co_changed),
                    ),
                    ripple: h.ripple,
                }
            })
            .collect(),
        ripple: (with_dependents > 0).then(|| rippled_changes / with_dependents as f64),
        rippling_files: rippled
            .iter()
            .filter(|&&i| {
                let h = &history[i];
                h.changes >= RIPPLE_MIN_CHANGES && h.ripple.is_some_and(|r| r >= RIPPLE_SHARE)
            })
            .count(),
        module_pairs: Vec::new(),
        code_dirs,
    }
}

/// Keep the modules that change together, most overlapping first.
pub fn set_module_pairs(h: &mut History, pairs: &[ModulePair]) {
    h.module_pairs = pairs
        .iter()
        .filter(|p| h.code_dirs.contains(&p.a) && h.code_dirs.contains(&p.b))
        .take(PAIRS)
        .cloned()
        .collect();
}

/// The block as text: a few lines.
pub fn text(h: &History, out: &mut String) {
    let _ = writeln!(out, "\nHistory");
    if h.code_changes == 0 {
        let _ = writeln!(out, "  {} commits, none changing code files", h.commits);
        return;
    }
    let _ = writeln!(
        out,
        "  {} commits, {} changes to code files: {} in the top 10% of files ({} of {})",
        h.commits,
        h.code_changes,
        percent(h.top_share),
        h.top_files,
        h.code_files
    );
    if let Some(r) = h.ripple {
        let _ = writeln!(
            out,
            "  dependents changed too in {} of changes to files with dependents; {} files ({}+ changes) in {} or more of theirs",
            percent(r),
            h.rippling_files,
            RIPPLE_MIN_CHANGES,
            percent(RIPPLE_SHARE)
        );
    }
    let width = h.hottest.iter().map(|f| f.path.len()).max().unwrap_or(0);
    let _ = writeln!(
        out,
        "  {:<width$}  changes  changes with  in other modules  ripple",
        "hottest",
        width = width + 2
    );
    for f in &h.hottest {
        let _ = writeln!(
            out,
            "    {:<width$}  {:>7}  {:>12}  {:>16}  {:>6}",
            f.path,
            f.changes,
            format!("{} files", f.co_changed),
            f.across_modules.map_or_else(|| "-".to_owned(), percent),
            f.ripple.map_or_else(|| "-".to_owned(), percent),
        );
    }
    if !h.module_pairs.is_empty() {
        let _ = writeln!(out, "  modules changing together");
        for p in &h.module_pairs {
            let _ = writeln!(
                out,
                "    {} and {}: {} of {} commits",
                p.a,
                p.b,
                p.together,
                p.a_changes.min(p.b_changes)
            );
        }
    }
}

fn percent(x: f64) -> String {
    format!("{:.0}%", x * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> FileMetrics {
        FileMetrics {
            path: path.into(),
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
            hazards: Default::default(),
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

    fn changed(changes: u32, ripple: Option<f64>) -> FileHistory {
        FileHistory {
            changes,
            co_changed: 4,
            co_changed_across_modules: 1,
            ripple,
            ..FileHistory::default()
        }
    }

    #[test]
    fn concentration_hottest_and_ripple() {
        // Twenty code files: one changed 30 times, one 10, the rest once; a test file left out.
        let mut files: Vec<FileMetrics> = (0..21).map(|i| file(&format!("f{i:02}.rs"))).collect();
        files[20].is_test = true;
        let mut history: Vec<FileHistory> = (0..21).map(|_| changed(1, None)).collect();
        history[0] = changed(30, Some(0.8));
        history[1] = changed(10, Some(0.2));
        history[20] = changed(100, None);
        let code: Vec<usize> = (0..20).collect();
        let h = summary(&files, &history, &code, 50, &|p| Some(p.to_owned()));
        assert_eq!((h.code_changes, h.top_files, h.code_files), (58, 2, 20));
        assert!((h.top_share - 40.0 / 58.0).abs() < 1e-9);
        assert_eq!(h.hottest.len(), 5);
        assert_eq!(
            (h.hottest[0].path.as_str(), h.hottest[0].changes),
            ("f00.rs", 30)
        );
        assert_eq!(h.hottest[0].across_modules, Some(0.25));
        // (24 + 2) of 40 changes to files with dependents rippled; f00 rips.
        assert!((h.ripple.unwrap() - 26.0 / 40.0).abs() < 1e-9);
        assert_eq!(h.rippling_files, 1);
        let mut out = String::new();
        text(&h, &mut out);
        assert!(
            out.contains(
                "50 commits, 58 changes to code files: 69% in the top 10% of files (2 of 20)"
            ),
            "{out}"
        );
        assert!(
            out.contains("in 65% of changes to files with dependents; 1 files (5+ changes)"),
            "{out}"
        );
    }

    #[test]
    fn no_pairs_with_a_module_of_tests_alone() {
        let mut files = vec![file("a/x.rs"), file("b/z.rs"), file("t/y.rs")];
        files[2].is_test = true;
        let history = vec![FileHistory::default(); 3];
        let mut h = summary(&files, &history, &[0, 1], 9, &|p| Some(p.to_owned()));
        let pair = |a: &str, b: &str| ModulePair {
            a: a.into(),
            b: b.into(),
            together: 5,
            a_changes: 6,
            b_changes: 6,
        };
        set_module_pairs(&mut h, &[pair("a", "t"), pair("a", "b")]);
        assert_eq!(h.module_pairs, [pair("a", "b")]);
    }

    #[test]
    fn no_changes_to_code() {
        let files = vec![file("a.rs")];
        let h = summary(&files, &[FileHistory::default()], &[0], 3, &|p| {
            Some(p.to_owned())
        });
        assert!(h.hottest.is_empty() && h.ripple.is_none());
        let mut out = String::new();
        text(&h, &mut out);
        assert_eq!(out, "\nHistory\n  3 commits, none changing code files\n");
    }
}
