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
    /// Tokens of every kind, and each kind: uncached input, cache reads, cache writes, output.
    pub tokens: u64,
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
    pub calls: u64,
    pub edits: u64,
    pub tasks: u64,
    pub sessions: u64,
    /// Each model that served calls charged to the branch, as main agent or subagent, most
    /// tokens first.
    pub models: Vec<ModelShare>,
}

/// One model's part of a branch's calls.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ModelShare {
    /// `unknown` when the calls didn't record it.
    pub model: String,
    pub subagent: bool,
    pub tokens: u64,
    pub calls: u64,
}

/// One model call, as charged.
#[derive(Clone)]
struct Call {
    kinds: [u64; 4],
    model: Option<String>,
    subagent: bool,
}

#[derive(Default)]
struct Tally {
    by: HashMap<String, BranchActivity>,
    models: HashMap<(String, String, bool), (u64, u64)>,
    sessions: HashMap<String, HashSet<String>>,
    /// Branches charged in the current task.
    charged: HashSet<String>,
}

impl Tally {
    fn call(&mut self, branch: &str, c: &Call) {
        let a = self.by.entry(branch.to_owned()).or_default();
        let [i, r, w, o] = c.kinds;
        a.input += i;
        a.cache_read += r;
        a.cache_write += w;
        a.output += o;
        a.tokens += i + r + w + o;
        a.calls += 1;
        let model = c.model.clone().unwrap_or_else(|| "unknown".into());
        let m = self
            .models
            .entry((branch.to_owned(), model, c.subagent))
            .or_default();
        m.0 += i + r + w + o;
        m.1 += 1;
        self.charged.insert(branch.to_owned());
    }

    fn edit(&mut self, branch: &str) {
        self.by.entry(branch.to_owned()).or_default().edits += 1;
        self.charged.insert(branch.to_owned());
    }

    /// The task ended: count it, and its session, for each branch it was charged to.
    fn end_task(&mut self, session: &str) {
        for b in self.charged.drain() {
            self.by.entry(b.clone()).or_default().tasks += 1;
            self.sessions
                .entry(b)
                .or_default()
                .insert(session.to_owned());
        }
    }
}

/// Each branch's activity, from `checkout` records: a task's model calls and edits are charged
/// to the branch of its latest checkout record, and calls before its first checkout to the
/// branch it then edits. A checkout whose branch isn't known (a repository's own checkout read
/// back from a transcript, where its branch then is lost) charges what follows to no branch.
/// So a task that moves between branches, such as a coordinator merging and steering others,
/// splits by where each call happened. Sorted by tokens, most first.
pub fn branch_activity(conn: &Connection) -> Result<Vec<BranchActivity>> {
    let mut stmt = conn.prepare(
        "SELECT source || '/' || session, COALESCE(task, 0), kind, branch, model, agent,
                COALESCE(input, 0), COALESCE(cache_read, 0), COALESCE(cache_write, 0),
                COALESCE(output, 0)
         FROM events WHERE kind IN ('tokens', 'edit', 'checkout')
                      AND NOT (kind = 'edit' AND COALESCE(failed, 0) = 1)
         ORDER BY source, session, task, id",
    )?;
    let mut rows = stmt.query([])?;
    let mut t = Tally::default();
    let mut task: Option<(String, i64)> = None;
    // `None` before the task's first checkout; `Some(None)` on a checkout of unknown branch.
    let mut branch: Option<Option<String>> = None;
    let mut waiting: Vec<Call> = Vec::new(); // calls before the first checkout
    while let Some(r) = rows.next()? {
        let key = (r.get::<_, String>(0)?, r.get::<_, i64>(1)?);
        if task.as_ref() != Some(&key) {
            if let Some((s, _)) = &task {
                t.end_task(s);
            }
            task = Some(key);
            branch = None;
            waiting.clear();
        }
        let kind: String = r.get(2)?;
        match kind.as_str() {
            "checkout" => {
                let b: Option<String> = r.get(3)?;
                if branch.is_none()
                    && let Some(b) = &b
                {
                    for c in waiting.drain(..) {
                        t.call(b, &c);
                    }
                }
                branch = Some(b);
            }
            "tokens" => {
                let n = |i: usize| r.get::<_, i64>(i).map(|v| v.max(0) as u64);
                let c = Call {
                    kinds: [n(6)?, n(7)?, n(8)?, n(9)?],
                    model: r.get(4)?,
                    subagent: r.get::<_, Option<String>>(5)?.is_some(),
                };
                match &branch {
                    None => waiting.push(c),
                    Some(Some(b)) => t.call(b, &c),
                    Some(None) => {}
                }
            }
            _ => {
                if let Some(Some(b)) = &branch {
                    t.edit(b);
                }
            }
        }
    }
    if let Some((s, _)) = &task {
        t.end_task(s);
    }
    let Tally {
        by,
        models,
        sessions,
        ..
    } = t;
    let mut shares: HashMap<String, Vec<ModelShare>> = HashMap::new();
    for ((b, model, subagent), (tokens, calls)) in models {
        shares.entry(b).or_default().push(ModelShare {
            model,
            subagent,
            tokens,
            calls,
        });
    }
    let mut out: Vec<BranchActivity> = by
        .into_iter()
        .map(|(b, mut a)| {
            a.sessions = sessions.get(&b).map_or(0, |s| s.len() as u64);
            let mut m = shares.remove(&b).unwrap_or_default();
            m.sort_by(|x, y| y.tokens.cmp(&x.tokens).then_with(|| x.model.cmp(&y.model)));
            a.models = m;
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
