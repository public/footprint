//! What a coding agent did in a session, in one format whatever the agent: the files it read
//! and edited, what it searched for, what it ran, and the tokens each step cost.
//!
//! Every adapter (a Claude Code or pi transcript, a live hook, a published trajectory) writes
//! these records, one JSON object per line, so the same analysis runs on all of them. The format
//! holds no source text and no command output: paths, line ranges, sizes and counts, plus the
//! one free-text field a search's pattern. A command keeps only its program name, since a
//! command line can carry secrets. Paths are relative to the repository root; activity outside
//! the repository isn't recorded. See docs/events.md.

use serde::{Deserialize, Serialize};

/// Version of the record shapes. Bump it when a field changes meaning or goes away.
///
/// 2: a `task_end`'s `changed` and `lines` are the task's own changes, not the checkout's
/// whole uncommitted diff.
/// 3: `tokens` records carry the model that served the call, and `tokens`, `read`, `search`
/// and `edit` records the subagent that made them (absent: the session's main agent).
pub const EVENTS_VERSION: u32 = 3;

/// One record. `session` ties records together; `task` numbers the user's prompts within a
/// session from 0, and is absent on the records about the session as a whole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    /// A session began.
    Session {
        version: u32,
        session: String,
        /// Which agent harness produced it (`claude-code`, …).
        harness: String,
        /// The repository's root directory, absolute, if the session ran inside one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo: Option<String>,
        /// The commit checked out when the session began, if known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
        /// Whether the working tree had uncommitted changes then, if known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dirty: Option<bool>,
        /// The model, if recorded.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// When, as RFC 3339, if recorded.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
    },
    /// The user gave a prompt: a new task begins.
    Task {
        session: String,
        task: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
        /// The commit checked out at this point, if known (hooks record it).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
    },
    /// What one model call cost, in tokens.
    Tokens {
        session: String,
        task: usize,
        /// Input not read from the cache.
        input: u64,
        cache_read: u64,
        cache_write: u64,
        output: u64,
        /// The model that served the call, if recorded (it can differ from the session's: a
        /// subagent on another model, a switch mid-session).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// What the call cost, when the harness reports it (pi's `usage.cost.total`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cost: Option<f64>,
        /// Whether the provider reported `cost` itself rather than the harness estimating it
        /// (pi's `cost.totalFromProvider`); absent when there is no cost.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cost_from_provider: Option<bool>,
        /// The subagent that did it (its id), absent for the session's main agent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
    },
    /// The agent read a file, or part of one.
    Read {
        session: String,
        task: usize,
        /// The subagent that did it (its id), absent for the session's main agent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// The repository the path is in, when it isn't the session's (absent: the session's).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo: Option<String>,
        path: String,
        /// First and last lines read, 1-based, when only part of the file was.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start_line: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end_line: Option<usize>,
        /// Bytes that came back into the agent's context, if known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bytes: Option<u64>,
        /// How the read was done: a tool's name (`Read`) or a program (`cat`, `sed`).
        via: String,
    },
    /// The agent searched for text or files.
    Search {
        session: String,
        task: usize,
        /// The subagent that did it (its id), absent for the session's main agent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// The repository the path is in, when it isn't the session's (absent: the session's).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo: Option<String>,
        /// The tool or program (`Grep`, `rg`, `find`).
        via: String,
        /// What it searched for, as given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pattern: Option<String>,
        /// Where it searched, if narrower than the repository.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        /// Bytes that came back, if known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bytes: Option<u64>,
    },
    /// The agent changed a file, or tried to: a failed edit is an edit record with
    /// `failed` true and the kind of error, never its text.
    Edit {
        session: String,
        task: usize,
        /// The subagent that did it (its id), absent for the session's main agent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// The repository the path is in, when it isn't the session's (absent: the session's).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo: Option<String>,
        path: String,
        /// The tool or program (`Edit`, `Write`, `sed -i`).
        via: String,
        /// The lines it changed, as the file was before (first and last), when the tool says
        /// (Claude Code's edit results do).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start_line: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end_line: Option<usize>,
        /// Whether the edit failed (the tool reported an error): it changed nothing.
        #[serde(default, skip_serializing_if = "is_false")]
        failed: bool,
        /// The kind of error a failed edit hit (`old_string not found`, `not unique`, ...),
        /// never the error's text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// The agent ran a command that wasn't a read, search or edit.
    Run {
        session: String,
        task: usize,
        /// The program, without its arguments.
        program: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bytes: Option<u64>,
    },
    /// The agent finished answering a prompt.
    /// A check the agent ran (a test run, a build, a linter) and whether it passed. Only the
    /// kind and the program, never the output.
    Check {
        session: String,
        task: usize,
        /// `test`, `build` or `lint`.
        check: String,
        program: String,
        passed: bool,
    },
    TaskEnd {
        session: String,
        task: usize,
        /// The repository of the checkout it describes, when it isn't the session's (absent:
        /// the session's). A task that touched several checkouts has one record for each.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo: Option<String>,
        /// The commit checked out then, if known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
        /// Files changed since the task began (from `git diff` and untracked files), when known.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        changed: Vec<String>,
        /// The lines changed in each changed tracked file, as `git diff -U0` gives them: line
        /// numbers only, never text.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        lines: Vec<ChangedLines>,
    },
    /// The task changed files in a checkout: which checkout, on which branch. One per task and
    /// checkout, so a task's work ties to the branch (and the change) it went into.
    Checkout {
        session: String,
        task: usize,
        /// The repository the checkout belongs to, when it isn't the session's (absent: the
        /// session's).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo: Option<String>,
        /// The checkout's root directory, absolute (a worktree's, or the repository's own).
        root: String,
        /// The branch checked out there, when known (absent: detached, or not known).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
        /// The commit checked out there, when known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
    },
    /// The session ended.
    End {
        session: String,
        /// The commit checked out at the end, if known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
        /// Files changed since the session began (from `git diff`), when known.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        changed: Vec<String>,
    },
}

impl Event {
    /// Say which subagent made a record that can carry one (`tokens`, `read`, `search`,
    /// `edit`); others are left as they are.
    pub fn set_agent(&mut self, id: Option<&str>) {
        if let Event::Tokens { agent, .. }
        | Event::Read { agent, .. }
        | Event::Search { agent, .. }
        | Event::Edit { agent, .. } = self
        {
            *agent = id.map(str::to_owned);
        }
    }

    /// The subagent that made the record, if it says.
    pub fn agent(&self) -> Option<&str> {
        match self {
            Event::Tokens { agent, .. }
            | Event::Read { agent, .. }
            | Event::Search { agent, .. }
            | Event::Edit { agent, .. } => agent.as_deref(),
            _ => None,
        }
    }

    pub fn session(&self) -> &str {
        match self {
            Event::Session { session, .. }
            | Event::Task { session, .. }
            | Event::Tokens { session, .. }
            | Event::Read { session, .. }
            | Event::Search { session, .. }
            | Event::Edit { session, .. }
            | Event::Run { session, .. }
            | Event::Check { session, .. }
            | Event::TaskEnd { session, .. }
            | Event::Checkout { session, .. }
            | Event::End { session, .. } => session,
        }
    }
}

/// One file's changed lines: blocks of `(start, count)` in the old version (the task's start)
/// and the new one (its end). A count of 0 is a pure insertion or deletion at `start`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedLines {
    pub path: String,
    pub old: Vec<(usize, usize)>,
    pub new: Vec<(usize, usize)>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Read records from JSON lines, skipping blank lines.
pub fn parse(text: &str) -> serde_json::Result<Vec<Event>> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(serde_json::from_str)
        .collect()
}

/// Write records as JSON lines.
pub fn write(events: &[Event], out: &mut impl std::io::Write) -> std::io::Result<()> {
    for e in events {
        serde_json::to_writer(&mut *out, e)?;
        out.write_all(b"\n")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../tests/fixtures/events/sample.jsonl");

    #[test]
    fn the_sample_round_trips() {
        let events = parse(SAMPLE).unwrap();
        assert_eq!(events.len(), 9);
        let mut out = Vec::new();
        write(&events, &mut out).unwrap();
        assert_eq!(parse(std::str::from_utf8(&out).unwrap()).unwrap(), events);
        assert!(events.iter().all(|e| e.session() == "s1"));
    }

    #[test]
    fn optional_fields_stay_out_of_the_output() {
        let e = Event::Read {
            session: "s".into(),
            task: 0,
            agent: None,
            repo: None,
            path: "src/a.rs".into(),
            start_line: None,
            end_line: None,
            bytes: Some(10),
            via: "Read".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert_eq!(
            json,
            r#"{"kind":"read","session":"s","task":0,"path":"src/a.rs","bytes":10,"via":"Read"}"#
        );
    }
}
