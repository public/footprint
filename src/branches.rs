//! What agents spent on each branch, from `checkout` records (see docs/reference/events.md): the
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

/// Where one task's agents are working. Each agent (the main one, or a subagent by its id) is
/// charged to its own latest checkout; one that has had none follows the main agent's.
#[derive(Default)]
struct Agents {
    /// Per agent: `None` before its first checkout; `Some(None)` on a checkout of unknown branch.
    at: HashMap<Option<String>, Option<Option<String>>>,
    /// Calls made before any checkout, by agent, in order.
    waiting: Vec<(Option<String>, Call)>,
}

impl Agents {
    /// The branch `agent`'s work is charged to; `None` for no branch yet or an unknown one.
    fn branch(&self, agent: &Option<String>) -> Option<String> {
        let own = self.at.get(agent).or_else(|| self.at.get(&None));
        own.cloned().flatten().flatten()
    }

    fn known(&self, agent: &Option<String>) -> bool {
        self.at.contains_key(agent) || self.at.contains_key(&None)
    }

    fn call(&mut self, t: &mut Tally, agent: Option<String>, c: Call) {
        if !self.known(&agent) {
            self.waiting.push((agent, c));
        } else if let Some(b) = self.branch(&agent) {
            t.call(&b, &c);
        }
    }

    fn checkout(&mut self, t: &mut Tally, agent: Option<String>, branch: Option<String>) {
        let first = !self.known(&agent);
        self.at.insert(agent.clone(), Some(branch.clone()));
        if !first {
            return;
        }
        // The agent's first checkout takes the calls it waited for, charging them only if
        // the branch is known; the main agent's also takes those of agents with no checkout.
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiting)
            .into_iter()
            .partition(|(a, _)| *a == agent || agent.is_none() && !self.at.contains_key(a));
        self.waiting = rest;
        if let Some(b) = branch {
            for (_, c) in mine {
                t.call(&b, &c);
            }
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
         ORDER BY source, session, task, at IS NULL, at, id",
    )?;
    let mut rows = stmt.query([])?;
    let mut t = Tally::default();
    let mut task: Option<(String, i64)> = None;
    let mut agents = Agents::default();
    while let Some(r) = rows.next()? {
        let key = (r.get::<_, String>(0)?, r.get::<_, i64>(1)?);
        if task.as_ref() != Some(&key) {
            if let Some((s, _)) = &task {
                t.end_task(s);
            }
            task = Some(key);
            agents = Agents::default();
        }
        let kind: String = r.get(2)?;
        let agent: Option<String> = r.get(5)?;
        match kind.as_str() {
            "checkout" => agents.checkout(&mut t, agent, r.get(3)?),
            "tokens" => {
                let n = |i: usize| r.get::<_, i64>(i).map(|v| v.max(0) as u64);
                let c = Call {
                    kinds: [n(6)?, n(7)?, n(8)?, n(9)?],
                    model: r.get(4)?,
                    subagent: agent.is_some(),
                };
                agents.call(&mut t, agent, c);
            }
            _ => {
                if let Some(b) = agents.branch(&agent) {
                    t.edit(&b);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::Event;

    /// The main agent works on branch `a`, a subagent on `b`, their calls interleaved in time
    /// though the subagent's records come after the main agent's: each call is charged to its
    /// own agent's branch.
    #[test]
    fn a_subagent_interleaved_in_time() {
        let at = |s: u32| Some(format!("2026-12-05T10:00:{s:02}Z"));
        let checkout = |agent: Option<&str>, branch: &str, s: u32| Event::Checkout {
            at: at(s),
            agent: agent.map(str::to_owned),
            session: "s".into(),
            task: 0,
            repo: None,
            root: format!("/w/{branch}"),
            branch: Some(branch.into()),
            commit: None,
        };
        let call = |agent: Option<&str>, tokens: u64, s: u32| Event::Tokens {
            at: at(s),
            agent: agent.map(str::to_owned),
            session: "s".into(),
            task: 0,
            input: tokens,
            cache_read: 0,
            cache_write: 0,
            output: 0,
            model: None,
            cost: None,
            cost_from_provider: None,
            purpose: None,
        };
        let events = [
            checkout(None, "a", 1),
            call(None, 1, 2),
            call(None, 10, 6),
            call(None, 100, 8),
            // The subagent, after the main agent's records, worked between seconds 3 and 5.
            checkout(Some("a1"), "b", 3),
            call(Some("a1"), 1000, 4),
            call(Some("a1"), 10000, 5),
        ];
        let dir = std::env::temp_dir().join(format!("fp-branches-sub-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut conn =
            crate::db::open(&dir.join("fp.db"), std::time::Duration::from_millis(200)).unwrap();
        crate::db::append(&mut conn, "transcript", &events).unwrap();
        let out = branch_activity(&conn).unwrap();
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
        let tokens = |b: &str| out.iter().find(|a| a.branch == b).map(|a| a.tokens);
        assert_eq!((tokens("a"), tokens("b")), (Some(111), Some(11000)));
    }

    /// A call before a checkout of unknown branch is charged to no branch, even when a later
    /// checkout names one.
    #[test]
    fn calls_before_an_unknown_checkout_stay_uncharged() {
        let dir = std::env::temp_dir().join(format!("fp-branches-unk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let conn =
            crate::db::open(&dir.join("fp.db"), std::time::Duration::from_millis(200)).unwrap();
        let row = |kind: &str, branch: Option<&str>, input: i64| {
            conn.execute(
                "INSERT INTO events (source, session, kind, task, branch, input)
                 VALUES ('transcript', 's', ?1, 0, ?2, ?3)",
                rusqlite::params![kind, branch, input],
            )
            .unwrap();
        };
        row("tokens", None, 1);
        row("checkout", None, 0);
        row("checkout", Some("x"), 0);
        row("tokens", None, 10);
        let out = branch_activity(&conn).unwrap();
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(out.len(), 1);
        assert_eq!((out[0].branch.as_str(), out[0].tokens), ("x", 10));
    }

    /// A compaction has no time (as pi's other records don't): it stays in the order written,
    /// so a compaction after a switch to branch `b` is charged to `b`. Were it timed by its
    /// entry, it would sort before the untimed checkouts and be charged to `a`.
    #[test]
    fn a_compaction_is_charged_to_the_branch_in_force_where_it_happened() {
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!("fp-branches-compact-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(dir.join("wa")).unwrap();
        std::fs::create_dir_all(dir.join("wb")).unwrap();
        let cwd = repo.to_string_lossy().into_owned();
        let assistant = |id: &str, call: &str, name: &str, args: serde_json::Value| {
            json!({"type":"message","id":id,"parentId":null,"timestamp":"2026-12-10T10:00:05.000Z",
                   "message":{"role":"assistant","provider":"p","model":"m","content":[
                       {"type":"toolCall","id":call,"name":name,"arguments":args}]}})
        };
        let result = |id: &str, call: &str, name: &str| {
            json!({"type":"message","id":id,"parentId":null,"timestamp":"2026-12-10T10:00:06.000Z",
                   "message":{"role":"toolResult","toolCallId":call,"toolName":name,
                              "content":[{"type":"text","text":"ok"}],"isError":false}})
        };
        let lines = [
            json!({"type":"session","version":3,"id":"s","timestamp":"2026-12-10T10:00:00.000Z","cwd":cwd}),
            json!({"type":"model_change","id":"m0","timestamp":"2026-12-10T10:00:01.000Z","provider":"p","modelId":"m"}),
            json!({"type":"message","id":"u1","timestamp":"2026-12-10T10:00:02.000Z","message":{"role":"user","content":[{"type":"text","text":"go"}]}}),
            assistant(
                "a0",
                "c0",
                "bash",
                json!({"command":"git worktree add ../wa -b a"}),
            ),
            result("r0", "c0", "bash"),
            assistant("a1", "c1", "edit", json!({"path":"../wa/a.rs"})),
            result("r1", "c1", "edit"),
            assistant(
                "a2",
                "c2",
                "bash",
                json!({"command":"git worktree add ../wb -b b"}),
            ),
            result("r2", "c2", "bash"),
            assistant("a3", "c3", "edit", json!({"path":"../wb/b.rs"})),
            result("r3", "c3", "edit"),
            json!({"type":"compaction","id":"cp1","parentId":"a3","timestamp":"2026-12-10T10:00:07.000Z",
                   "summary":"s","firstKeptEntryId":"x","tokensBefore":100,
                   "usage":{"input":0,"cacheRead":0,"cacheWrite":0,"output":7},"fromHook":false}),
        ];
        let text: Vec<String> = lines.iter().map(serde_json::Value::to_string).collect();
        let transcript = dir.join("s.jsonl");
        std::fs::write(&transcript, text.join("\n") + "\n").unwrap();
        let events = crate::mine::pi::mine(&transcript).unwrap().unwrap();
        let mut conn =
            crate::db::open(&dir.join("fp.db"), std::time::Duration::from_millis(200)).unwrap();
        crate::db::append(&mut conn, "transcript", &events).unwrap();
        let out = branch_activity(&conn).unwrap();
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
        let a = out.iter().find(|a| a.branch == "a").unwrap();
        let b = out.iter().find(|a| a.branch == "b").unwrap();
        assert_eq!((a.tokens, a.calls, a.edits), (0, 0, 1));
        assert_eq!((b.tokens, b.calls, b.edits), (7, 1, 1));
        assert_eq!(b.models[0].model, "p/m");
    }

    /// Rows an older fp wrote have no time: they stay in the order they were written, and
    /// come after rows that have one.
    #[test]
    fn rows_without_a_time_keep_their_order() {
        let dir = std::env::temp_dir().join(format!("fp-branches-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let conn =
            crate::db::open(&dir.join("fp.db"), std::time::Duration::from_millis(200)).unwrap();
        let row = |kind: &str, branch: Option<&str>, input: i64, at: Option<&str>| {
            conn.execute(
                "INSERT INTO events (source, session, kind, task, branch, input, at)
                 VALUES ('transcript', 's', ?1, 0, ?2, ?3, ?4)",
                rusqlite::params![kind, branch, input, at],
            )
            .unwrap();
        };
        // As an older fp wrote them: a call, a checkout, a call, a checkout, a call, none timed.
        row("tokens", None, 1, None);
        row("checkout", Some("a"), 0, None);
        row("tokens", None, 10, None);
        row("checkout", Some("b"), 0, None);
        row("tokens", None, 100, None);
        // A newer fp's, timed, in another session and after all of these in id.
        conn.execute("UPDATE events SET session = 'old'", [])
            .unwrap();
        row("checkout", Some("c"), 0, Some("2026-12-05T10:00:01Z"));
        row("tokens", None, 1000, Some("2026-12-05T10:00:02Z"));
        let out = branch_activity(&conn).unwrap();
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
        let tokens = |b: &str| out.iter().find(|a| a.branch == b).map(|a| a.tokens);
        // The call before the first checkout goes to that checkout's branch, as before.
        assert_eq!(
            (tokens("a"), tokens("b"), tokens("c")),
            (Some(11), Some(100), Some(1000))
        );
    }
}
