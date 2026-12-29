//! What each model did: the model calls it served, and the reads and edits made by the agents it
//! served (a session's main agent, or one of its subagents), from `tokens` records' `model` and
//! the `agent` the records name (see docs/reference/events.md).

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use rusqlite::Connection;
use serde::Serialize;

/// One model, as a session's main agent or as subagents.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ModelActivity {
    /// `unknown` for calls whose model wasn't recorded, and for reads and edits by an agent
    /// none of whose calls had been recorded yet.
    pub model: String,
    pub subagent: bool,
    /// Tokens of every kind (uncached input, cache reads and writes, output).
    pub tokens: u64,
    pub calls: u64,
    pub reads: u64,
    pub edits: u64,
    pub sessions: u64,
}

/// Counts per (model, subagent), and the sessions behind each.
#[derive(Default)]
struct Tally {
    by: HashMap<(String, bool), ModelActivity>,
    sessions: HashMap<(String, bool), HashSet<String>>,
}

impl Tally {
    /// Add `n` (tokens, calls, reads, edits) to `model` as a main agent or a subagent.
    fn add(&mut self, session: &str, model: &str, subagent: bool, n: [u64; 4]) {
        let key = (model.to_owned(), subagent);
        let a = self.by.entry(key.clone()).or_default();
        a.tokens += n[0];
        a.calls += n[1];
        a.reads += n[2];
        a.edits += n[3];
        self.sessions
            .entry(key)
            .or_default()
            .insert(session.to_owned());
    }
}

/// Each model's activity. A read or an edit is credited to the model that served its agent's
/// latest call in the same session and source; records from before any call go to that
/// agent's first model there, else its model in the session's other sources (a hook's records
/// take it from the session's transcript), else `unknown`. Sorted by tokens, most first.
pub fn model_activity(conn: &Connection) -> Result<Vec<ModelActivity>> {
    let mut stmt = conn.prepare(
        "SELECT source || '/' || session, kind, agent, model, session,
                COALESCE(input, 0) + COALESCE(cache_read, 0) + COALESCE(cache_write, 0)
                    + COALESCE(output, 0), purpose
         FROM events WHERE kind IN ('tokens', 'read', 'edit')
                      AND NOT (kind = 'edit' AND COALESCE(failed, 0) = 1)
         ORDER BY source, session, at IS NULL, at, id",
    )?;
    // Each agent's model in each session from any source (most calls last, so kept), for
    // records from a source that has none of its calls: a hook records reads and edits, the
    // session's transcript the calls.
    let mut fallback: HashMap<(String, Option<String>), String> = HashMap::new();
    {
        let mut q = conn.prepare(
            "SELECT session, agent, model FROM events
             WHERE kind = 'tokens' AND model IS NOT NULL AND purpose IS NULL
             GROUP BY session, agent, model ORDER BY COUNT(*)",
        )?;
        let mut r = q.query([])?;
        while let Some(r) = r.next()? {
            fallback.insert((r.get(0)?, r.get(1)?), r.get(2)?);
        }
    }
    let mut rows = stmt.query([])?;
    let mut tally = Tally::default();
    let mut session = String::new();
    // Per agent in this session: its latest model, and reads and edits waiting for its first.
    let mut latest: HashMap<Option<String>, String> = HashMap::new();
    let mut waiting: HashMap<Option<String>, [u64; 4]> = HashMap::new();
    let mut bare = String::new(); // the session id without its source
    let flush = |tally: &mut Tally,
                 session: &str,
                 bare: &str,
                 waiting: &mut HashMap<Option<String>, [u64; 4]>| {
        for (agent, n) in waiting.drain() {
            let sub = agent.is_some();
            let model = fallback
                .get(&(bare.to_owned(), agent))
                .map_or("unknown", String::as_str);
            tally.add(session, model, sub, n);
        }
    };
    while let Some(r) = rows.next()? {
        let id: String = r.get(0)?;
        if id != session {
            flush(&mut tally, &session, &bare, &mut waiting);
            session = id;
            bare = r.get(4)?;
            latest.clear();
        }
        let kind: String = r.get(1)?;
        let agent: Option<String> = r.get(2)?;
        let sub = agent.is_some();
        if kind == "tokens" {
            let model = r
                .get::<_, Option<String>>(3)?
                .unwrap_or_else(|| "unknown".into());
            let tokens = r.get::<_, i64>(5)?.max(0) as u64;
            // A record with a purpose (compaction, branch summary, cache warming) is a model
            // call for the sums and the count, but not the agent's own call: it doesn't take
            // the reads and edits waiting for the agent's first call, nor stand as the model
            // that served its latest call.
            if r.get::<_, Option<String>>(6)?.is_some() {
                tally.add(&session, &model, sub, [tokens, 1, 0, 0]);
                continue;
            }
            if let Some(n) = waiting.remove(&agent) {
                tally.add(&session, &model, sub, n);
            }
            tally.add(&session, &model, sub, [tokens, 1, 0, 0]);
            latest.insert(agent, model);
            continue;
        }
        let n = if kind == "read" {
            [0, 0, 1, 0]
        } else {
            [0, 0, 0, 1]
        };
        match latest.get(&agent) {
            Some(model) => tally.add(&session, model, sub, n),
            None => {
                let w = waiting.entry(agent).or_default();
                for (a, b) in w.iter_mut().zip(n) {
                    *a += b;
                }
            }
        }
    }
    flush(&mut tally, &session, &bare, &mut waiting);
    let Tally { by, sessions } = tally;
    let mut out: Vec<ModelActivity> = by
        .into_iter()
        .map(|((model, subagent), mut a)| {
            a.sessions = sessions
                .get(&(model.clone(), subagent))
                .map_or(0, |s| s.len() as u64);
            a.model = model;
            a.subagent = subagent;
            a
        })
        .collect();
    out.sort_by(|a, b| {
        b.tokens
            .cmp(&a.tokens)
            .then_with(|| a.model.cmp(&b.model))
            .then_with(|| a.subagent.cmp(&b.subagent))
    });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A record with a purpose is a model call under its own model (or `unknown`), but it
    /// doesn't take the reads waiting for the agent's first call, nor set the model their agent
    /// is on, nor feed the fallback model.
    #[test]
    fn a_purpose_call_does_not_take_waiting_reads_nor_set_the_agents_model() {
        let dir = std::env::temp_dir().join(format!("fp-models-compact-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let conn =
            crate::db::open(&dir.join("fp.db"), std::time::Duration::from_millis(200)).unwrap();
        let row = |kind: &str,
                   model: Option<&str>,
                   path: Option<&str>,
                   input: i64,
                   purpose: Option<&str>| {
            conn.execute(
                "INSERT INTO events (source, session, kind, task, model, path, input, purpose)
                 VALUES ('transcript', 's', ?1, 0, ?2, ?3, ?4, ?5)",
                rusqlite::params![kind, model, path, input, purpose],
            )
            .unwrap();
        };
        // A read in another source (the hook's) with no calls there takes the agent's model
        // from the transcript through the fallback, which ordinary calls must still feed.
        conn.execute(
            "INSERT INTO events (source, session, kind, task, path)
             VALUES ('hook', 's', 'read', 0, 'hook.rs')",
            [],
        )
        .unwrap();
        row("read", None, Some("a.rs"), 0, None);
        row("tokens", None, None, 5, Some("compaction"));
        row("tokens", Some("p/b"), None, 3, Some("branch_summary"));
        row("tokens", Some("p/w"), None, 4, Some("cache_warm"));
        row("tokens", Some("p/w"), None, 4, Some("cache_warm"));
        row("tokens", Some("p/m"), None, 10, None);
        row("read", None, Some("b.rs"), 0, None);
        // A later compaction on another model doesn't become the agent's model.
        row("tokens", Some("p/q"), None, 7, Some("compaction"));
        row("read", None, Some("c.rs"), 0, None);
        row("edit", None, Some("d.rs"), 0, None);
        let out = model_activity(&conn).unwrap();
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
        let row = |m: &str| {
            out.iter()
                .find(|a| a.model == m)
                .cloned()
                .unwrap_or_default()
        };
        let known = row("p/m");
        assert_eq!(
            (known.tokens, known.calls, known.reads, known.edits),
            (10, 1, 4, 1)
        );
        let unknown = row("unknown");
        assert_eq!(
            (unknown.tokens, unknown.calls, unknown.reads, unknown.edits),
            (5, 1, 0, 0)
        );
        let other = row("p/q");
        assert_eq!(
            (other.tokens, other.calls, other.reads, other.edits),
            (7, 1, 0, 0)
        );
        let summary = row("p/b");
        assert_eq!(
            (summary.tokens, summary.calls, summary.reads, summary.edits),
            (3, 1, 0, 0)
        );
        let warm = row("p/w");
        assert_eq!(
            (warm.tokens, warm.calls, warm.reads, warm.edits),
            (8, 2, 0, 0)
        );
    }
}
