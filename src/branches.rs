//! What agents spent on each branch, from `checkout` records (see docs/events.md): the
//! model calls and edits between a task's checkout records belong to that checkout's branch.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use rusqlite::Connection;
use serde::Serialize;

/// What agents did on one branch: the model calls and edits charged to it, and how many tasks
/// and sessions worked on it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BranchActivity {
    pub branch: String,
    /// Tokens of every kind (uncached input, cache reads and writes, output).
    pub tokens: u64,
    pub calls: u64,
    pub edits: u64,
    pub tasks: u64,
    pub sessions: u64,
}

/// Each branch's activity, from `checkout` records: a task's model calls and edits are charged
/// to the branch of its latest checkout record, and calls before its first checkout to the
/// branch it then edits. A checkout whose branch isn't known (a repository's own checkout read
/// back from a transcript, where its branch then is lost) charges what follows to no branch.
/// So a task that moves between branches, such as a coordinator merging and steering others,
/// splits by where each call happened. Sorted by tokens, most first.
pub fn branch_activity(conn: &Connection) -> Result<Vec<BranchActivity>> {
    let mut stmt = conn.prepare(
        "SELECT session, source, COALESCE(task, 0), kind, branch,
                COALESCE(input, 0) + COALESCE(cache_read, 0) + COALESCE(cache_write, 0)
                    + COALESCE(output, 0)
         FROM events WHERE kind IN ('tokens', 'edit', 'checkout')
         ORDER BY session, source, task, id",
    )?;
    let mut rows = stmt.query([])?;
    let mut by: HashMap<String, BranchActivity> = Default::default();
    let mut sessions: HashMap<String, HashSet<String>> = Default::default();
    let mut task: Option<(String, String, i64)> = None;
    // `None` before the task's first checkout; `Some(None)` on a checkout of unknown branch.
    let mut branch: Option<Option<String>> = None;
    let mut waiting = (0u64, 0u64); // tokens and calls before the first checkout
    let mut charged: HashSet<String> = Default::default();
    let charge = |by: &mut HashMap<String, BranchActivity>,
                  charged: &mut HashSet<String>,
                  b: &str,
                  tokens: u64,
                  calls: u64,
                  edits: u64| {
        let a = by.entry(b.to_owned()).or_default();
        a.tokens += tokens;
        a.calls += calls;
        a.edits += edits;
        charged.insert(b.to_owned());
    };
    let mut finish = |by: &mut HashMap<String, BranchActivity>,
                      charged: &mut HashSet<String>,
                      task: &Option<(String, String, i64)>| {
        for b in charged.drain() {
            by.entry(b.clone()).or_default().tasks += 1;
            if let Some((s, src, _)) = task {
                sessions.entry(b).or_default().insert(format!("{src}/{s}"));
            }
        }
    };
    while let Some(r) = rows.next()? {
        let key = (
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
        );
        if task.as_ref() != Some(&key) {
            finish(&mut by, &mut charged, &task);
            task = Some(key);
            branch = None;
            waiting = (0, 0);
        }
        let kind: String = r.get(3)?;
        match kind.as_str() {
            "checkout" => {
                let b: Option<String> = r.get(4)?;
                if branch.is_none()
                    && let Some(b) = &b
                    && waiting.1 > 0
                {
                    charge(&mut by, &mut charged, b, waiting.0, waiting.1, 0);
                }
                branch = Some(b);
            }
            "tokens" => {
                let tokens = r.get::<_, i64>(5)?.max(0) as u64;
                match &branch {
                    None => {
                        waiting.0 += tokens;
                        waiting.1 += 1;
                    }
                    Some(Some(b)) => charge(&mut by, &mut charged, b, tokens, 1, 0),
                    Some(None) => {}
                }
            }
            _ => {
                if let Some(Some(b)) = &branch {
                    charge(&mut by, &mut charged, b, 0, 0, 1);
                }
            }
        }
    }
    finish(&mut by, &mut charged, &task);
    drop(finish);
    let mut out: Vec<BranchActivity> = by
        .into_iter()
        .map(|(b, mut a)| {
            a.sessions = sessions.get(&b).map_or(0, |s| s.len() as u64);
            a.branch = b;
            a
        })
        .collect();
    out.sort_by(|a, b| {
        b.tokens
            .cmp(&a.tokens)
            .then_with(|| a.branch.cmp(&b.branch))
    });
    Ok(out)
}
