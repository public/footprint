//! Where agents' turns go within a task, and which files send them round fix loops:
//! `fp mine loops`.
//!
//! From each task's records in order: orientation (everything before the first edit), then
//! editing, and fix loops: after an edit, a check (a test run, a build, a linter) fails, and
//! the files edited from then until a check passes are fixed again. A failed check before
//! any edit reproduces the problem and isn't a loop. A task is confirmed when it ran checks
//! and its last one passed.
//!
//! Per file: the tasks that edited it and the tasks that edited it again in a fix loop; then
//! each metric against the share of a file's editing tasks that looped, beyond the file's
//! size (files edited in at least two tasks). Metrics are the files as they are now.
//!
//! Checks and turns carry no repository of their own: they count for the repository the
//! session ran in, so a session started in one repository working in another credits its
//! checks to the first.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

use anyhow::Result;
use rusqlite::Connection;
use serde::Serialize;

use crate::project::Project;
use crate::stats::{partial_spearman, spearman};

#[derive(Clone, Debug)]
enum Step {
    Read(Option<String>),
    Search,
    Edit(String),
    Check(bool),
    Turn,
}

/// One task's phases.
#[derive(Clone, Debug, Default, Serialize)]
pub struct TaskLoops {
    pub session: String,
    pub task: i64,
    pub turns: usize,
    /// Turns before the first edit, and turns inside fix loops.
    pub orientation_turns: usize,
    pub fix_turns: usize,
    pub checks: usize,
    /// Failed checks that followed an edit: fix loops begun.
    pub loops: usize,
    pub confirmed: bool,
    pub edited: Vec<String>,
    /// Files edited again inside a fix loop.
    pub fixed: Vec<String>,
    /// Edit records, distinct files read, and reads and searches after the first edit.
    pub edits: usize,
    pub files_read: usize,
    pub post_edit_reads: usize,
    /// Modules (manifest directories) the edited files are in.
    pub modules_edited: usize,
}

/// The tasks in `repo` that edited something, their records in order.
fn tasks(conn: &Connection, repo: &str) -> Result<Vec<(String, i64, Vec<Step>)>> {
    let mut stmt = conn.prepare(
        "WITH s AS (SELECT DISTINCT session, source, repo FROM events WHERE kind = 'session')
        SELECT e.session, COALESCE(e.task, 0), e.kind, e.path, e.passed
        FROM events e JOIN s USING (session, source)
        WHERE (COALESCE(e.repo, s.repo) = ?1 OR e.kind IN ('check', 'tokens') AND s.repo = ?1)
          AND e.kind IN ('read', 'search', 'edit', 'check', 'tokens')
          AND (e.kind <> 'tokens' OR e.purpose IS NULL)
          AND (e.kind <> 'edit' OR COALESCE(e.failed, 0) = 0)
        ORDER BY e.session, e.task, e.at IS NULL, e.at, e.id",
    )?;
    let rows = stmt.query_map([repo], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<i64>>(4)?,
        ))
    })?;
    let mut out: Vec<(String, i64, Vec<Step>)> = Vec::new();
    for row in rows {
        let (session, task, kind, path, passed) = row?;
        if out
            .last()
            .is_none_or(|(s, t, _)| *s != session || *t != task)
        {
            out.push((session.clone(), task, Vec::new()));
        }
        let step = match kind.as_str() {
            "read" => Step::Read(path),
            "search" => Step::Search,
            "edit" => match path {
                Some(p) => Step::Edit(p),
                None => continue,
            },
            "check" => Step::Check(passed == Some(1)),
            _ => Step::Turn,
        };
        out.last_mut().expect("pushed").2.push(step);
    }
    out.retain(|(_, _, steps)| steps.iter().any(|s| matches!(s, Step::Edit(_))));
    Ok(out)
}

/// One task's phases from its records in order.
fn phases(session: &str, task: i64, steps: &[Step]) -> TaskLoops {
    let mut t = TaskLoops {
        session: session.to_owned(),
        task,
        ..TaskLoops::default()
    };
    let mut edited: BTreeSet<String> = BTreeSet::new();
    let mut read: BTreeSet<String> = BTreeSet::new();
    let mut fixed: BTreeSet<String> = BTreeSet::new();
    let mut seen_edit = false;
    let mut in_fix = false;
    let mut last_check: Option<bool> = None;
    for s in steps {
        match s {
            Step::Turn => {
                t.turns += 1;
                if !seen_edit {
                    t.orientation_turns += 1;
                } else if in_fix {
                    t.fix_turns += 1;
                }
            }
            Step::Edit(p) => {
                seen_edit = true;
                t.edits += 1;
                edited.insert(p.clone());
                if in_fix {
                    fixed.insert(p.clone());
                }
            }
            Step::Check(passed) => {
                t.checks += 1;
                last_check = Some(*passed);
                if *passed {
                    in_fix = false;
                } else if seen_edit {
                    if !in_fix {
                        t.loops += 1;
                    }
                    in_fix = true;
                }
            }
            Step::Read(p) => {
                if seen_edit {
                    t.post_edit_reads += 1;
                }
                if let Some(p) = p {
                    read.insert(p.clone());
                }
            }
            Step::Search => {
                if seen_edit {
                    t.post_edit_reads += 1;
                }
            }
        }
    }
    t.confirmed = last_check == Some(true);
    t.files_read = read.len();
    t.edited = edited.into_iter().collect();
    t.fixed = fixed.into_iter().collect();
    t
}

type Extract = fn(&crate::measure::FileMetrics, &crate::graph::FileGraph) -> f64;

const METRICS: &[(&str, Extract)] = &[
    ("code_tokens", |m, _| m.code_tokens as f64),
    ("inline_test_tokens", |m, _| m.test_tokens as f64),
    ("functions", |m, _| m.functions.len() as f64),
    ("max_cognitive", |m, _| m.max_cognitive as f64),
    ("max_branches", |m, _| m.max_branches as f64),
    ("max_nesting", |m, _| f64::from(m.max_nesting)),
    ("duplicated_lines", |m, _| m.duplicated_lines as f64),
    ("duplicated_share", |m, _| m.duplicated_share),
    // Unlike agents.rs and report.rs, a missing value reads as 0 here: `Extract` returns a number,
    // not an option, and the loops report always loads the project with the clones, so these two
    // are always there.
    ("repeated_rules", |m, _| {
        m.repeated_rules.unwrap_or(0) as f64
    }),
    ("rule_lines", |m, _| m.rule_lines.unwrap_or(0) as f64),
    // The dead-code measures are left out here: they are missing (not 0) for TypeScript and Go, and
    // these columns cannot say missing.
    ("max_lcom4", |m, _| m.max_lcom4 as f64),
    ("panics", |m, _| f64::from(m.hazards.panics)),
    ("swallowed", |m, _| f64::from(m.hazards.swallowed)),
    ("concurrency", |m, _| f64::from(m.hazards.concurrency)),
    ("time_random", |m, _| f64::from(m.hazards.time_random)),
    ("opaque_types", |m, _| f64::from(m.hazards.opaque_types)),
    ("rule_comments", |m, _| f64::from(m.hazards.rule_comments)),
    ("interface_dof_sum", |m, _| {
        f64::from(m.hazards.interface_dof_sum)
    }),
    ("interface_dof_max", |m, _| {
        f64::from(m.hazards.interface_dof_max)
    }),
    ("bool_params", |m, _| f64::from(m.hazards.bool_params)),
    ("dof_per_export", |m, _| {
        m.hazards.dof_per_export.unwrap_or(0.0)
    }),
    ("comment_density", |m, _| {
        m.hazards.comment_density.unwrap_or(0.0)
    }),
    ("doc_comment_lines", |m, _| {
        f64::from(m.hazards.doc_comment_lines)
    }),
    ("doc_comment_density", |m, _| {
        m.hazards.doc_comment_density.unwrap_or(0.0)
    }),
    ("restating_comments", |m, _| {
        f64::from(m.hazards.restating_comments)
    }),
    ("stale_comments", |m, _| f64::from(m.hazards.stale_comments)),
    ("type_escapes", |m, _| {
        f64::from(m.hazards.typing.type_escapes)
    }),
    ("type_escapes_density", |m, _| {
        m.hazards.typing.type_escapes_density.unwrap_or(0.0)
    }),
    ("type_assertions", |m, _| {
        f64::from(m.hazards.typing.type_assertions)
    }),
    ("type_assertions_density", |m, _| {
        m.hazards.typing.type_assertions_density.unwrap_or(0.0)
    }),
    ("type_suppressions", |m, _| {
        f64::from(m.hazards.typing.type_suppressions)
    }),
    ("type_suppressions_density", |m, _| {
        m.hazards.typing.type_suppressions_density.unwrap_or(0.0)
    }),
    ("exported_items", |_, g| g.exported_items as f64),
    ("used_items", |_, g| g.used_items as f64),
    ("afferent", |_, g| g.afferent as f64),
    ("efferent", |_, g| g.efferent as f64),
    ("reach_code_tokens", |_, g| g.reach_code_tokens as f64),
    ("cycle_size", |_, g| g.cycle_size as f64),
    ("affected_tests", |_, g| g.affected_tests as f64),
];

#[derive(Clone, Debug, Serialize)]
pub struct MetricResult {
    pub metric: &'static str,
    pub with_loop_rate: Option<f64>,
    pub beyond_size: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct LoopsReport {
    pub repo: String,
    /// Do changes spread across more modules cost more turns? Over tasks that edited code.
    pub spread: Vec<(&'static str, Option<f64>)>,
    pub tasks: Vec<TaskLoops>,
    /// Files edited in at least two tasks, with their editing tasks and looping tasks.
    pub files: Vec<(String, usize, usize)>,
    pub metrics: Vec<MetricResult>,
}

pub fn analyse(conn: &Connection, project: &Project) -> Result<LoopsReport> {
    let root = project.repo.clone().unwrap_or_else(|| project.base.clone());
    let root = crate::mine::checkouts::repository(&crate::resolve::normalise(
        &std::path::absolute(&root)?,
    ));
    let mut modules = crate::mine::git::Modules::new(&root);
    let all: Vec<TaskLoops> = tasks(conn, &root.to_string_lossy())?
        .iter()
        .map(|(s, t, steps)| {
            let mut x = phases(s, *t, steps);
            let m: BTreeSet<String> = x.edited.iter().map(|p| modules.of(p)).collect();
            x.modules_edited = m.len();
            x
        })
        .collect();
    let spread = spread_costs(&all);
    let mut per_file: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for t in &all {
        for p in &t.edited {
            let e = per_file.entry(p.clone()).or_default();
            e.0 += 1;
            if t.fixed.contains(p) {
                e.1 += 1;
            }
        }
    }
    let relative = crate::overview::relative_to(&project.base);
    let index: HashMap<String, usize> = project
        .files
        .iter()
        .enumerate()
        .filter_map(|(i, f)| Some((relative(&f.path)?, i)))
        .collect();
    let rows: Vec<(usize, f64)> = per_file
        .iter()
        .filter(|(_, (edited, _))| *edited >= 2)
        .filter_map(|(p, (edited, looped))| {
            let &i = index.get(p)?;
            (!project.files[i].is_test).then_some((i, *looped as f64 / *edited as f64))
        })
        .collect();
    let rate: Vec<f64> = rows.iter().map(|r| r.1).collect();
    let size: Vec<f64> = rows
        .iter()
        .map(|r| project.files[r.0].code_tokens as f64)
        .collect();
    let metrics = METRICS
        .iter()
        .map(|&(name, get)| {
            let x: Vec<f64> = rows
                .iter()
                .map(|r| get(&project.files[r.0], &project.graph.files[r.0]))
                .collect();
            MetricResult {
                metric: name,
                with_loop_rate: spearman(&x, &rate),
                beyond_size: (name != "code_tokens")
                    .then(|| partial_spearman(&x, &rate, &[&size]))
                    .flatten(),
            }
        })
        .collect();
    Ok(LoopsReport {
        spread,
        repo: project.name.clone(),
        files: per_file
            .into_iter()
            .filter(|(_, (e, _))| *e >= 2)
            .map(|(p, (e, l))| (p, e, l))
            .collect(),
        tasks: all,
        metrics,
    })
}

/// The cost of spreading a change: turns and later reading against the modules and files it
/// edited, with the amount of editing held fixed.
fn spread_costs(tasks: &[TaskLoops]) -> Vec<(&'static str, Option<f64>)> {
    let col = |f: fn(&TaskLoops) -> usize| tasks.iter().map(|t| f(t) as f64).collect::<Vec<f64>>();
    let turns = col(|t| t.turns);
    let after = col(|t| t.post_edit_reads);
    let modules = col(|t| t.modules_edited);
    let files = col(|t| t.edited.len());
    let edits = col(|t| t.edits);
    vec![
        (
            "turns ~ modules edited, beyond files edited and edits",
            partial_spearman(&modules, &turns, &[&files, &edits]),
        ),
        (
            "turns ~ files edited, beyond edits",
            partial_spearman(&files, &turns, &[&edits]),
        ),
        (
            "reads after the first edit ~ modules edited, beyond files and edits",
            partial_spearman(&modules, &after, &[&files, &edits]),
        ),
        (
            "reads after the first edit ~ files edited, beyond edits",
            partial_spearman(&files, &after, &[&edits]),
        ),
    ]
}

fn median(mut v: Vec<f64>) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

pub fn text(reports: &[LoopsReport]) -> String {
    let mut out = String::new();
    let f = |v: Option<f64>| v.map_or_else(|| "-".to_owned(), |v| format!("{v:+.2}"));
    for r in reports {
        let t = &r.tasks;
        let checked: Vec<&TaskLoops> = t.iter().filter(|x| x.checks > 0).collect();
        let looped = checked.iter().filter(|x| x.loops > 0).count();
        let confirmed = checked.iter().filter(|x| x.confirmed).count();
        let turns: usize = t.iter().map(|x| x.turns).sum();
        let orient: usize = t.iter().map(|x| x.orientation_turns).sum();
        let fix: usize = t.iter().map(|x| x.fix_turns).sum();
        let share = |a: usize| 100.0 * a as f64 / turns.max(1) as f64;
        let _ = writeln!(
            out,
            "{}: {} tasks that edited code; {} ran checks, {} of those looped, {} confirmed (last check passed)",
            r.repo,
            t.len(),
            checked.len(),
            looped,
            confirmed
        );
        let _ = writeln!(
            out,
            "  turns: {:.0}% orientation (before the first edit), {:.0}% in fix loops, {:.0}% editing; median {} turns, {} checks, {} loops per task that ran checks",
            share(orient),
            share(fix),
            100.0 - share(orient) - share(fix),
            median(checked.iter().map(|x| x.turns as f64).collect()),
            median(checked.iter().map(|x| x.checks as f64).collect()),
            median(checked.iter().map(|x| x.loops as f64).collect())
        );
        let _ = writeln!(
            out,
            "  spreading a change ({} tasks; |ρ| under {:.2} is noise):",
            t.len(),
            2.0 / (t.len().max(1) as f64).sqrt()
        );
        for (what, v) in &r.spread {
            let _ = writeln!(out, "    {what:<70} {}", f(*v));
        }
        let n = r.files.len();
        let _ = writeln!(
            out,
            "  files edited in 2+ tasks: {n}; share of a file's editing tasks that looped on it, against (|ρ| under {:.2} is noise):",
            2.0 / (n.max(1) as f64).sqrt()
        );
        for m in &r.metrics {
            let _ = writeln!(
                out,
                "    {:<20} ~loops {:>6}   beyond size {:>6}",
                m.metric,
                f(m.with_loop_rate),
                f(m.beyond_size)
            );
        }
        let _ = writeln!(out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phases_and_fix_loops() {
        use Step::*;
        let steps = vec![
            Turn,
            Read(None),
            Check(false), // reproduces the bug: no loop
            Turn,
            Edit("a.rs".into()),
            Turn,
            Check(false), // a loop begins
            Turn,
            Edit("a.rs".into()),
            Edit("b.rs".into()),
            Check(false), // still in the same loop
            Turn,
            Edit("b.rs".into()),
            Check(true),
            Turn,
            Edit("c.rs".into()),
        ];
        let t = phases("s", 0, &steps);
        assert_eq!((t.turns, t.orientation_turns, t.fix_turns), (6, 2, 2));
        assert_eq!((t.checks, t.loops, t.confirmed), (4, 1, true));
        assert_eq!(t.edited, ["a.rs", "b.rs", "c.rs"]);
        assert_eq!(t.fixed, ["a.rs", "b.rs"]);
        // Edits, and one read before the first edit (not after it).
        assert_eq!((t.edits, t.post_edit_reads), (5, 0));
        // A task whose last check failed isn't confirmed.
        let t = phases("s", 1, &[Edit("a.rs".into()), Check(false)]);
        assert_eq!((t.loops, t.confirmed), (1, false));
    }

    /// A session whose subagent worked while the main agent read: the subagent's records come
    /// after the main agent's in the transcripts, but the reads are ordered by when they
    /// happened, so a read after the subagent's first edit counts as after it.
    #[test]
    fn a_subagent_interleaved_in_time() {
        let dir = std::env::temp_dir().join(format!("fp-loops-sub-{}", std::process::id()));
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let cwd = repo.to_string_lossy();
        let file = |n: &str| format!("{cwd}/src/{n}");
        let main = [
            serde_json::json!({"type":"user","cwd":cwd,"timestamp":"2026-12-05T10:00:00Z","origin":{"kind":"human"},"message":{"content":"fix it"}}),
            serde_json::json!({"type":"assistant","cwd":cwd,"timestamp":"2026-12-05T10:00:01Z","message":{"id":"m1","usage":{"input_tokens":1,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":1},"content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":file("a.rs")}}]}}),
            serde_json::json!({"type":"user","cwd":cwd,"timestamp":"2026-12-05T10:00:02Z","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"x"}]}}),
            serde_json::json!({"type":"assistant","cwd":cwd,"timestamp":"2026-12-05T10:00:08Z","message":{"id":"m3","usage":{"input_tokens":1,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":1},"content":[{"type":"tool_use","id":"t3","name":"Read","input":{"file_path":file("b.rs")}}]}}),
            serde_json::json!({"type":"user","cwd":cwd,"timestamp":"2026-12-05T10:00:09Z","message":{"content":[{"type":"tool_result","tool_use_id":"t3","content":"x"}]}}),
        ];
        let sub = [
            serde_json::json!({"type":"user","agentId":"a1","cwd":cwd,"timestamp":"2026-12-05T10:00:03Z","message":{"content":"edit a.rs"}}),
            serde_json::json!({"type":"assistant","agentId":"a1","cwd":cwd,"timestamp":"2026-12-05T10:00:04Z","message":{"id":"m2","usage":{"input_tokens":1,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":1},"content":[{"type":"tool_use","id":"t2","name":"Edit","input":{"file_path":file("a.rs")}}]}}),
            serde_json::json!({"type":"user","agentId":"a1","cwd":cwd,"timestamp":"2026-12-05T10:00:05Z","message":{"content":[{"type":"tool_result","tool_use_id":"t2","content":"ok"}]}}),
        ];
        let write = |path: &std::path::Path, lines: &[serde_json::Value]| {
            let text: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text.join("\n")).unwrap();
        };
        let transcript = dir.join("s1.jsonl");
        write(&transcript, &main);
        write(&dir.join("s1/subagents/agent-a1.jsonl"), &sub);
        let events = crate::mine::claude::mine(&transcript).unwrap().unwrap();
        assert!(
            events
                .iter()
                .filter(|e| !matches!(e, crate::events::Event::End { .. }))
                .all(|e| e.at().is_some()),
            "{events:?}"
        );
        let db = dir.join("fp.db");
        let mut conn = crate::db::open(&db, std::time::Duration::from_millis(200)).unwrap();
        crate::db::append(&mut conn, "transcript", &events).unwrap();
        let found = tasks(&conn, &repo.to_string_lossy()).unwrap();
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(found.len(), 1);
        let (session, task, steps) = &found[0];
        let t = phases(session, *task, steps);
        // Read a.rs, then the subagent's edit, then read b.rs: that read is after the edit.
        assert_eq!((t.edits, t.post_edit_reads), (1, 1), "{steps:?}");
    }

    #[test]
    fn a_purpose_call_is_no_turn() {
        let dir = std::env::temp_dir().join(format!("fp-loops-compact-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let conn =
            crate::db::open(&dir.join("fp.db"), std::time::Duration::from_millis(200)).unwrap();
        let row = |kind: &str, path: Option<&str>, purpose: Option<&str>| {
            conn.execute(
                "INSERT INTO events (source, session, kind, task, repo, harness, path, purpose)
                 VALUES ('transcript', 's', ?1, 0, '/r', 'pi', ?2, ?3)",
                rusqlite::params![kind, path, purpose],
            )
            .unwrap();
        };
        conn.execute(
            "INSERT INTO events (source, session, kind, repo, harness)
             VALUES ('transcript', 's', 'session', '/r', 'pi')",
            [],
        )
        .unwrap();
        row("edit", Some("a.rs"), None);
        row("tokens", None, None);
        row("tokens", None, Some("compaction"));
        row("tokens", None, Some("branch_summary"));
        row("tokens", None, Some("cache_warm"));
        row("tokens", None, None);
        let found = tasks(&conn, "/r").unwrap();
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(found.len(), 1);
        let turns = found[0]
            .2
            .iter()
            .filter(|s| matches!(s, Step::Turn))
            .count();
        assert_eq!(turns, 2, "{:?}", found[0].2);
    }
}
