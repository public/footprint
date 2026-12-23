//! What each model did: the model calls it served, and the reads and edits made by the agents it
//! served (a session's main agent, or one of its subagents), from `tokens` records' `model` and
//! the `agent` the records name (see docs/events.md).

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
                    + COALESCE(output, 0)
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
             WHERE kind = 'tokens' AND model IS NOT NULL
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
            if let Some(n) = waiting.remove(&agent) {
                tally.add(&session, &model, sub, n);
            }
            let tokens = r.get::<_, i64>(5)?.max(0) as u64;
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
