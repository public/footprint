//! What agents read around the lines a change touches: `fp mine context`.
//!
//! For each task, the changed lines come from a reference patch (`--gold`, e.g. SWE-bench's
//! fix for the task, independent of what the agent did). The repository is measured as the
//! task found it (its recorded commit), and every line the agent read before its first edit
//! to a file the task started with (not a new script) is placed: in a function the change touches (the target), in other
//! code of a changed file, in inline tests of a changed file, or in other files. Then:
//!
//! - how much of the reading before the first edit was collateral (outside the targets);
//! - whether the changed lines themselves were read before the first edit;
//! - how many reads and searches came before the first edit (navigation);
//! - whether collateral reading in a changed file grows with the file's size and number of
//!   functions once the target functions' size is held fixed, and whether inline test lines
//!   read grow with the inline tests' size: the structural questions (split files, move
//!   tests out).
//!
//! Reads from grep output (a span from the first hit to the last) are counted but not
//! placed; a read without a range (`cat`, a whole-file view) read the whole file. Tasks of one repository aren't independent of each other;
//! correlations are over tasks, one row each.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::Path;

use anyhow::Result;
use rusqlite::Connection;
use serde::Serialize;

use crate::diff_text::{Line, Reader};
use crate::project::{self, Project};
use crate::stats::{partial_spearman, spearman};

/// One event of a task, in order.
#[derive(Clone, Debug)]
enum Step {
    Read {
        path: String,
        range: Option<(usize, usize)>,
        grep: bool,
    },
    Search,
    Edit {
        path: Option<String>,
    },
}

struct Task {
    session: String,
    commit: String,
    steps: Vec<Step>,
}

/// Every task in `repo` with a recorded commit, its events in order.
fn tasks(conn: &Connection, repo: &str) -> Result<Vec<Task>> {
    let mut stmt = conn.prepare(
        "WITH s AS (SELECT DISTINCT session, source, repo FROM events WHERE kind = 'session'),
        t AS (SELECT session, source, task, commit_sha FROM events WHERE kind = 'task' AND commit_sha IS NOT NULL)
        SELECT e.session, t.commit_sha, e.kind, e.path, e.start_line, e.end_line, e.via
        FROM events e JOIN s USING (session, source) JOIN t USING (session, source, task)
        WHERE COALESCE(e.repo, s.repo) = ?1 AND e.kind IN ('read', 'search', 'edit')
          AND (e.kind <> 'edit' OR COALESCE(e.failed, 0) = 0)
        ORDER BY e.session, e.task, e.at IS NULL, e.at, e.id",
    )?;
    let mut out: Vec<Task> = Vec::new();
    let rows = stmt.query_map([repo], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<i64>>(4)?,
            r.get::<_, Option<i64>>(5)?,
            r.get::<_, Option<String>>(6)?,
        ))
    })?;
    for row in rows {
        let (session, commit, kind, path, start, end, via) = row?;
        if out.last().is_none_or(|t| t.session != session) {
            out.push(Task {
                session: session.clone(),
                commit,
                steps: Vec::new(),
            });
        }
        let step = match kind.as_str() {
            "read" => {
                let Some(path) = path else { continue };
                let via = via.unwrap_or_default();
                Step::Read {
                    path,
                    range: match (start, end) {
                        (Some(s), Some(e)) if s > 0 && e >= s => Some((s as usize, e as usize)),
                        _ => None,
                    },
                    grep: matches!(
                        via.as_str(),
                        "grep" | "egrep" | "fgrep" | "rg" | "ag" | "ack" | "git grep"
                    ),
                }
            }
            "search" => Step::Search,
            _ => Step::Edit { path },
        };
        out.last_mut().expect("pushed").steps.push(step);
    }
    Ok(out)
}

/// The old-side changed lines per file of a unified diff (a patch's `-` lines' numbers, and
/// for a pure insertion the line it follows).
pub fn patch_lines(patch: &str) -> BTreeMap<String, BTreeSet<usize>> {
    let mut out: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    let mut file: Option<String> = None;
    let mut line = 0usize;
    // Whether the current run of changed lines removed any: then its `+` lines replace them.
    let mut removed_in_run = false;
    let mut reader = Reader::default();
    for l in patch.lines() {
        match reader.read(l) {
            Line::Other(l) => {
                if let Some(p) = l.strip_prefix("--- a/") {
                    file = Some(p.trim().to_owned());
                } else if l.starts_with("--- ") {
                    file = None;
                }
            }
            Line::Hunk(hunk) => {
                line = hunk.old_start;
                removed_in_run = false;
            }
            Line::Removed(_) => {
                if let Some(f) = &file {
                    out.entry(f.clone()).or_default().insert(line);
                    removed_in_run = true;
                    line = line.saturating_add(1);
                }
            }
            Line::Added(_) => {
                // A pure insertion touches the place it goes in.
                if let Some(f) = &file
                    && !removed_in_run
                {
                    out.entry(f.clone()).or_default().insert(line.max(1));
                }
            }
            Line::Context => {
                removed_in_run = false;
                line = line.saturating_add(1);
            }
        }
    }
    out
}

/// One task's numbers.
#[derive(Clone, Debug, Serialize)]
pub struct TaskContext {
    pub session: String,
    /// Steps before the first edit: reads and searches.
    pub reads_before_edit: usize,
    pub searches_before_edit: usize,
    /// Lines read with a range before the first edit, placed.
    pub target_lines: usize,
    pub same_file_lines: usize,
    pub inline_test_lines: usize,
    pub other_file_lines: usize,
    /// Reads before the first edit that couldn't be placed (grep spans, no range).
    pub unplaced_reads: usize,
    /// Share of the changed lines read before the first edit.
    pub changed_lines_read: Option<f64>,
    /// The changed files: their code lines, functions, inline test lines, and the target
    /// functions' lines (summed over changed files).
    pub file_lines: usize,
    pub file_functions: usize,
    pub file_test_lines: usize,
    pub target_function_lines: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct ContextReport {
    pub repo: String,
    pub tasks: Vec<TaskContext>,
    /// Tasks left out: no reference patch, its files not measured, or no edit.
    pub skipped: usize,
}

/// The report for one repository, changed lines from `gold` (session prefix before `:`, the
/// instance, to patch text).
pub fn analyse(
    conn: &Connection,
    repo: &Path,
    gold: &HashMap<String, String>,
    ranged_only: bool,
    mut progress: impl FnMut(usize, usize),
) -> Result<ContextReport> {
    let all = tasks(conn, &repo.to_string_lossy())?;
    let mut by_commit: BTreeMap<String, Vec<&Task>> = BTreeMap::new();
    for t in &all {
        by_commit.entry(t.commit.clone()).or_default().push(t);
    }
    let scratch = crate::scratch::ScratchDir::create("fp-context")?;
    let mut results = Vec::new();
    let mut skipped = 0;
    let total = by_commit.len();
    for (n, (commit, tasks)) in by_commit.iter().enumerate() {
        let tree = super::join::scratch_tree(scratch.path());
        let tree_guard = crate::scratch::ScratchDir::new(tree.clone());
        if super::join::export(repo, commit, &tree).is_err() {
            skipped += tasks.len();
            continue;
        }
        let loaded = Project::load(
            std::slice::from_ref(&tree),
            &project::Options {
                history: false,
                agents_db: None,
                clones: false,
                ..project::Options::default()
            },
        );
        let p = loaded?;
        let root = crate::resolve::normalise(&std::path::absolute(&tree)?);
        // Each file's line count: a read without a range (`cat`, a whole-file view) read all.
        let line_counts: Vec<usize> = p
            .files
            .iter()
            .map(|f| {
                std::fs::read(&f.path)
                    .map(|b| b.iter().filter(|&&c| c == b'\n').count().max(1))
                    .unwrap_or(0)
            })
            .collect();
        drop(tree_guard);
        let index: HashMap<String, usize> = p
            .files
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                let abs = crate::resolve::normalise(&std::path::absolute(&f.path).ok()?);
                Some((
                    abs.strip_prefix(&root).ok()?.to_string_lossy().into_owned(),
                    i,
                ))
            })
            .collect();
        for t in tasks {
            let instance = t.session.split(':').next().unwrap_or(&t.session);
            match gold.get(instance).and_then(|patch| {
                task_context(
                    &p,
                    &index,
                    &line_counts,
                    t,
                    &patch_lines(patch),
                    ranged_only,
                )
            }) {
                Some(r) => results.push(r),
                None => skipped += 1,
            }
        }
        progress(n + 1, total);
    }
    Ok(ContextReport {
        repo: repo
            .file_name()
            .map_or_else(|| ".".into(), |n| n.to_string_lossy().into_owned()),
        tasks: results,
        skipped,
    })
}

/// A changed file's target function spans and changed lines.
type Changed<'a> = (Vec<(usize, usize)>, &'a BTreeSet<usize>);

fn task_context(
    p: &Project,
    index: &HashMap<String, usize>,
    line_counts: &[usize],
    t: &Task,
    changed: &BTreeMap<String, BTreeSet<usize>>,
    ranged_only: bool,
) -> Option<TaskContext> {
    // The first edit to a file the task started with: a new script (a reproduction, a test)
    // isn't the change.
    let first_edit = t.steps.iter().position(
        |s| matches!(s, Step::Edit { path: Some(p) } if index.contains_key(p.as_str())),
    )?;
    // The changed files fp measures, with their target functions' spans.
    let mut files: HashMap<usize, Changed<'_>> = HashMap::new();
    for (path, lines) in changed {
        let Some(&i) = index.get(path) else { continue };
        if p.files[i].is_test {
            continue;
        }
        let targets: Vec<(usize, usize)> = p.files[i]
            .functions
            .iter()
            .filter(|f| !f.is_test && lines.iter().any(|&l| l >= f.start_line && l <= f.end_line))
            .map(|f| (f.start_line, f.end_line))
            .collect();
        files.insert(i, (targets, lines));
    }
    if files.is_empty() {
        return None;
    }
    let mut r = TaskContext {
        session: t.session.clone(),
        reads_before_edit: 0,
        searches_before_edit: 0,
        target_lines: 0,
        same_file_lines: 0,
        inline_test_lines: 0,
        other_file_lines: 0,
        unplaced_reads: 0,
        changed_lines_read: None,
        file_lines: 0,
        file_functions: 0,
        file_test_lines: 0,
        target_function_lines: 0,
    };
    let mut read_lines: HashMap<usize, BTreeSet<usize>> = HashMap::new();
    for step in &t.steps[..first_edit] {
        match step {
            Step::Search => r.searches_before_edit += 1,
            Step::Edit { .. } => {}
            Step::Read { path, range, grep } => {
                r.reads_before_edit += 1;
                let (false, Some(&i)) =
                    (*grep || (ranged_only && range.is_none()), index.get(path))
                else {
                    r.unplaced_reads += 1;
                    continue;
                };
                // Without a range, the whole file was shown.
                let (a, b) = range.unwrap_or((1, line_counts[i].max(1)));
                read_lines.entry(i).or_default().extend(a..=b);
            }
        }
    }
    let inside = |spans: &[(usize, usize)], l: usize| spans.iter().any(|&(a, b)| l >= a && l <= b);
    let (mut changed_total, mut changed_read) = (0usize, 0usize);
    for (&i, lines) in &read_lines {
        match files.get(&i) {
            Some((targets, _)) => {
                let tests = &p.files[i].test_regions;
                for &l in lines {
                    if inside(targets, l) {
                        r.target_lines += 1;
                    } else if inside(tests, l) {
                        r.inline_test_lines += 1;
                    } else {
                        r.same_file_lines += 1;
                    }
                }
            }
            None if !p.files[i].is_test => r.other_file_lines += lines.len(),
            None => r.other_file_lines += lines.len(),
        }
    }
    for (&i, (targets, changed_here)) in &files {
        let f = &p.files[i];
        r.file_lines += f.sloc as usize;
        r.file_functions += f.functions.iter().filter(|g| !g.is_test).count();
        r.file_test_lines += f.test_regions.iter().map(|(a, b)| b - a + 1).sum::<usize>();
        r.target_function_lines += targets.iter().map(|(a, b)| b - a + 1).sum::<usize>();
        changed_total += changed_here.len();
        changed_read += changed_here
            .iter()
            .filter(|l| read_lines.get(&i).is_some_and(|s| s.contains(l)))
            .count();
    }
    r.changed_lines_read = (changed_total > 0).then(|| changed_read as f64 / changed_total as f64);
    Some(r)
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    Some(if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    })
}

pub fn text(reports: &[ContextReport]) -> String {
    let mut out = String::new();
    let f = |v: Option<f64>| v.map_or_else(|| "-".to_owned(), |v| format!("{v:+.2}"));
    let pct = |v: Option<f64>| v.map_or_else(|| "-".to_owned(), |v| format!("{:.0}%", v * 100.0));
    for r in reports {
        let t = &r.tasks;
        let placed: Vec<&TaskContext> = t
            .iter()
            .filter(|x| {
                x.target_lines + x.same_file_lines + x.inline_test_lines + x.other_file_lines > 0
            })
            .collect();
        let share = |get: fn(&TaskContext) -> usize| {
            median(
                placed
                    .iter()
                    .map(|x| {
                        let all = x.target_lines
                            + x.same_file_lines
                            + x.inline_test_lines
                            + x.other_file_lines;
                        get(x) as f64 / all as f64
                    })
                    .collect(),
            )
        };
        let med = |get: fn(&TaskContext) -> f64| median(t.iter().map(get).collect());
        let _ = writeln!(
            out,
            "{}: {} tasks ({} with placed reads before the first edit; {} skipped)",
            r.repo,
            t.len(),
            placed.len(),
            r.skipped
        );
        let _ = writeln!(
            out,
            "  before the first edit (medians): {} reads, {} searches; changed lines read first {}",
            med(|x| x.reads_before_edit as f64).unwrap_or(0.0),
            med(|x| x.searches_before_edit as f64).unwrap_or(0.0),
            pct(median(
                t.iter().filter_map(|x| x.changed_lines_read).collect()
            ))
        );
        let _ = writeln!(
            out,
            "  where read lines fell (median share per task): target functions {}, rest of the changed files {}, their inline tests {}, other files {}",
            pct(share(|x| x.target_lines)),
            pct(share(|x| x.same_file_lines)),
            pct(share(|x| x.inline_test_lines)),
            pct(share(|x| x.other_file_lines))
        );
        let col =
            |get: fn(&TaskContext) -> f64| placed.iter().map(|x| get(x)).collect::<Vec<f64>>();
        let collateral = col(|x| x.same_file_lines as f64);
        let target = col(|x| x.target_function_lines as f64);
        // Does size add reading, or move it? Total and other-file lines read against file
        // size, beyond the target functions' size.
        let size = col(|x| x.file_lines as f64);
        let total = col(|x| {
            (x.target_lines + x.same_file_lines + x.inline_test_lines + x.other_file_lines) as f64
        });
        let other = col(|x| x.other_file_lines as f64);
        let _ = writeln!(
            out,
            "  beyond target size, file lines ~ total lines read {}, ~ rest of the file {}, ~ other files {} (size adds reading if the total grows; moves it if other files fall)",
            f(partial_spearman(&size, &total, &[&target])),
            f(partial_spearman(&size, &collateral, &[&target])),
            f(partial_spearman(&size, &other, &[&target]))
        );
        let _ = writeln!(
            out,
            "  rest-of-file lines read ~ file lines {} (beyond target size {}), ~ functions {} (beyond {}); inline test lines read ~ inline test size {} (n={})",
            f(spearman(&col(|x| x.file_lines as f64), &collateral)),
            f(partial_spearman(
                &col(|x| x.file_lines as f64),
                &collateral,
                &[&target]
            )),
            f(spearman(&col(|x| x.file_functions as f64), &collateral)),
            f(partial_spearman(
                &col(|x| x.file_functions as f64),
                &collateral,
                &[&target]
            )),
            f(spearman(
                &col(|x| x.file_test_lines as f64),
                &col(|x| x.inline_test_lines as f64)
            )),
            placed.len()
        );
        let _ = writeln!(out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_edits_are_not_task_steps() {
        let path =
            std::env::temp_dir().join(format!("fp-context-failed-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut conn = crate::db::open(&path, std::time::Duration::from_millis(200)).unwrap();
        let session = crate::events::Event::Session {
            version: crate::events::EVENTS_VERSION,
            session: "s".into(),
            harness: "claude-code".into(),
            repo: Some("/r".into()),
            commit: None,
            dirty: None,
            model: None,
            at: None,
        };
        let task = crate::events::Event::Task {
            session: "s".into(),
            task: 0,
            at: None,
            commit: Some("abc".into()),
        };
        let read = crate::events::Event::Read {
            at: None,
            agent: None,
            session: "s".into(),
            task: 0,
            repo: None,
            path: "a.rs".into(),
            start_line: Some(1),
            end_line: Some(2),
            bytes: Some(2),
            via: "Read".into(),
        };
        let edit = |path: &str, failed: bool| crate::events::Event::Edit {
            at: None,
            agent: None,
            session: "s".into(),
            task: 0,
            repo: None,
            path: path.into(),
            via: "Edit".into(),
            start_line: None,
            end_line: None,
            failed,
            error: failed.then(|| "not unique".into()),
        };
        crate::db::append(
            &mut conn,
            "hook",
            &[session, task, read, edit("a.rs", true), edit("b.rs", false)],
        )
        .unwrap();
        let got = tasks(&conn, "/r").unwrap();
        assert_eq!(got.len(), 1);
        let edits: Vec<&str> = got[0]
            .steps
            .iter()
            .filter_map(|s| match s {
                Step::Edit { path: Some(path) } => Some(path.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(edits, ["b.rs"]);
        drop(conn);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn old_side_lines_of_a_patch() {
        let patch = "diff --git a/a.py b/a.py\n--- a/a.py\n+++ b/a.py\n@@ -3,4 +3,4 @@ def f():\n     x = 1\n-    y = 2\n+    y = 3\n     z = 3\n@@ -20,2 +20,3 @@\n     q = 1\n+    r = 2\n     s = 3\ndiff --git a/new.py b/new.py\n--- /dev/null\n+++ b/new.py\n@@ -0,0 +1 @@\n+X = 1\n";
        let got = patch_lines(patch);
        assert_eq!(got.len(), 1);
        assert_eq!(got["a.py"], BTreeSet::from([4, 21]));
    }

    #[test]
    fn a_hunk_near_the_top_of_the_number_range_does_not_overflow() {
        let big = usize::MAX;
        let patch = format!(
            "diff --git a/a.py b/a.py\n--- a/a.py\n+++ b/a.py\n@@ -{big},1 +{big},1 @@\n-a\n+b\n"
        );
        assert_eq!(patch_lines(&patch)["a.py"], BTreeSet::from([big]));
    }

    #[test]
    fn a_removed_line_that_looks_like_a_header_keeps_the_file() {
        let got = patch_lines(crate::diff_text::scratch::DIFF);
        assert_eq!(got["a.py"], BTreeSet::from([2, 8]));
        assert_eq!(got["b.py"], BTreeSet::from([2]));
    }
}
