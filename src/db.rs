//! The store for agent activity records: one SQLite database, written by `fp hook`, filled by
//! `fp mine sessions --into-db` and `fp db import`, read with SQL or `fp db export`.
//!
//! One table, `events`, holds the records of `crate::events` in the order they arrived, a
//! column per field (unused ones NULL), so an export gives back exactly what went in. Views
//! per kind (`reads`, `searches`, `edits`, `runs`, `tokens`, `tasks`) make queries short.
//! Each row says where it came from (`source`: `hook`, `transcript`, or an import's name), so
//! re-mining a session replaces its earlier rows instead of adding to them.
//!
//! WAL mode lets several sessions' hooks write at once; a short busy timeout keeps a hook
//! from waiting long when another holds the lock.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use rusqlite::{Connection, params};

use crate::events::Event;

/// Version of the table layout, kept in `PRAGMA user_version`.
pub const SCHEMA_VERSION: i64 = 4;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS events (
    id INTEGER PRIMARY KEY,
    source TEXT NOT NULL,
    session TEXT NOT NULL,
    kind TEXT NOT NULL,
    task INTEGER,
    at TEXT,
    path TEXT,
    start_line INTEGER,
    end_line INTEGER,
    bytes INTEGER,
    via TEXT,
    pattern TEXT,
    program TEXT,
    input INTEGER,
    cache_read INTEGER,
    cache_write INTEGER,
    output INTEGER,
    commit_sha TEXT,
    dirty INTEGER,
    harness TEXT,
    repo TEXT,
    model TEXT,
    version INTEGER,
    changed TEXT,
    lines TEXT,
    passed INTEGER
);
CREATE INDEX IF NOT EXISTS events_session ON events (session, source, task);
CREATE INDEX IF NOT EXISTS events_path ON events (path) WHERE path IS NOT NULL;
";

/// The views per kind. Recreated whenever the layout version changes.
const VIEWS: &str = "
DROP VIEW IF EXISTS reads;
DROP VIEW IF EXISTS searches;
DROP VIEW IF EXISTS edits;
DROP VIEW IF EXISTS runs;
DROP VIEW IF EXISTS checks;
DROP VIEW IF EXISTS tokens;
DROP VIEW IF EXISTS tasks;
CREATE VIEW IF NOT EXISTS reads AS
    SELECT id, source, session, task, repo, path, start_line, end_line, bytes, via FROM events WHERE kind = 'read';
CREATE VIEW IF NOT EXISTS searches AS
    SELECT id, source, session, task, repo, via, pattern, path, bytes FROM events WHERE kind = 'search';
CREATE VIEW IF NOT EXISTS edits AS
    SELECT id, source, session, task, repo, path, via FROM events WHERE kind = 'edit';
CREATE VIEW IF NOT EXISTS checks AS
    SELECT id, source, session, task, via AS kind, program, passed FROM events WHERE kind = 'check';
CREATE VIEW IF NOT EXISTS runs AS
    SELECT id, source, session, task, program, bytes FROM events WHERE kind = 'run';
CREATE VIEW IF NOT EXISTS tokens AS
    SELECT id, source, session, task, input, cache_read, cache_write, output FROM events WHERE kind = 'tokens';
CREATE VIEW IF NOT EXISTS tasks AS
    SELECT id, source, session, task, at, commit_sha FROM events WHERE kind = 'task';
";

/// Where the database lives unless told otherwise: `$XDG_DATA_HOME/footprint/footprint.db`,
/// else `~/.local/share/footprint/footprint.db`.
pub fn default_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(base.join("footprint/footprint.db"))
}

/// Open (creating if needed) the database at `path`, waiting at most `busy` for a lock.
pub fn open(path: &Path, busy: Duration) -> Result<Connection> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
    conn.busy_timeout(busy)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version < SCHEMA_VERSION {
        // 0: a new database. 1: the same table; version 2 added `repo` to the views;
        // version 3 added `lines` (a task's changed lines) to the table, version 4 `passed`
        // (a check's outcome).
        let mut add = String::new();
        for (column, kind) in [("lines", "TEXT"), ("passed", "INTEGER")] {
            if version > 0 && !has_column(&conn, column)? {
                add.push_str(&format!("ALTER TABLE events ADD COLUMN {column} {kind};"));
            }
        }
        conn.execute_batch(&format!("BEGIN; {SCHEMA} {add} {VIEWS} COMMIT;"))?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    } else if version != SCHEMA_VERSION {
        anyhow::bail!(
            "{} has table layout {version}; this fp knows {SCHEMA_VERSION}",
            path.display()
        );
    }
    Ok(conn)
}

/// Add records from `source`, in one transaction.
pub fn append(conn: &mut Connection, source: &str, events: &[Event]) -> Result<()> {
    let tx = conn.transaction()?;
    insert_all(&tx, source, events)?;
    tx.commit()?;
    Ok(())
}

/// Replace whatever `source` had recorded for each session in `events` with `events`: for
/// re-mining transcripts, which gives whole sessions again.
pub fn replace_sessions(conn: &mut Connection, source: &str, events: &[Event]) -> Result<()> {
    let tx = conn.transaction()?;
    let mut sessions: Vec<&str> = events.iter().map(Event::session).collect();
    sessions.sort_unstable();
    sessions.dedup();
    for s in sessions {
        tx.execute(
            "DELETE FROM events WHERE source = ?1 AND session = ?2",
            params![source, s],
        )?;
    }
    insert_all(&tx, source, events)?;
    tx.commit()?;
    Ok(())
}

fn insert_all(tx: &rusqlite::Transaction<'_>, source: &str, events: &[Event]) -> Result<()> {
    let mut insert = tx.prepare_cached(
        "INSERT INTO events (source, session, kind, task, at, path, start_line, end_line, bytes,
            via, pattern, program, input, cache_read, cache_write, output, commit_sha, dirty,
            harness, repo, model, version, changed, lines, passed)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18,
            ?19, ?20, ?21, ?22, ?23, ?24, ?25)",
    )?;
    for e in events {
        let r = Row::from(e);
        insert.execute(params![
            source,
            r.session,
            r.kind,
            r.task,
            r.at,
            r.path,
            r.start_line,
            r.end_line,
            r.bytes,
            r.via,
            r.pattern,
            r.program,
            r.input,
            r.cache_read,
            r.cache_write,
            r.output,
            r.commit,
            r.dirty,
            r.harness,
            r.repo,
            r.model,
            r.version,
            r.changed,
            r.lines,
            r.passed,
        ])?;
    }
    Ok(())
}

fn has_column(conn: &Connection, column: &str) -> Result<bool> {
    let mut stmt = conn.prepare("SELECT name FROM pragma_table_info('events')")?;
    let names = stmt.query_map([], |r| r.get::<_, String>(0))?;
    for n in names {
        if n? == column {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Every record, in the order it arrived, optionally only one session's or one source's.
pub fn export(
    conn: &Connection,
    session: Option<&str>,
    source: Option<&str>,
) -> Result<Vec<Event>> {
    let mut stmt = conn.prepare(
        "SELECT session, kind, task, at, path, start_line, end_line, bytes, via, pattern, program,
            input, cache_read, cache_write, output, commit_sha, dirty, harness, repo, model,
            version, changed, lines, passed
         FROM events
         WHERE (?1 IS NULL OR session = ?1) AND (?2 IS NULL OR source = ?2)
         ORDER BY id",
    )?;
    let rows = stmt.query_map(params![session, source], |r| {
        Ok(Row {
            session: r.get(0)?,
            kind: r.get(1)?,
            task: r.get(2)?,
            at: r.get(3)?,
            path: r.get(4)?,
            start_line: r.get(5)?,
            end_line: r.get(6)?,
            bytes: r.get(7)?,
            via: r.get(8)?,
            pattern: r.get(9)?,
            program: r.get(10)?,
            input: r.get(11)?,
            cache_read: r.get(12)?,
            cache_write: r.get(13)?,
            output: r.get(14)?,
            commit: r.get(15)?,
            dirty: r.get(16)?,
            harness: r.get(17)?,
            repo: r.get(18)?,
            model: r.get(19)?,
            version: r.get(20)?,
            changed: r.get(21)?,
            lines: r.get(22)?,
            passed: r.get(23)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        if let Some(e) = row?.into_event() {
            out.push(e);
        }
    }
    Ok(out)
}

/// What agents did to one file of a repository.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct FileActivity {
    /// Reads of it, and the bytes they brought into context.
    pub reads: u64,
    pub read_bytes: u64,
    /// Tasks that edited it: by an edit tool or command, or by the files a task changed.
    pub edited_in: u64,
    /// Tasks that read or edited it.
    pub tasks: u64,
}

/// Agent activity in one repository: how many sessions and tasks touched it, and per file
/// (paths relative to the repository root).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct RepoActivity {
    pub sessions: u64,
    pub tasks: u64,
    #[serde(skip)]
    pub files: std::collections::HashMap<String, FileActivity>,
}

/// What agents did in the repository whose root is `repo`, from every source. A record
/// without its own `repo` belongs to its session's.
pub fn repo_activity(conn: &Connection, repo: &str) -> Result<RepoActivity> {
    const IN_REPO: &str = "
        WITH s AS (SELECT DISTINCT session, source, repo FROM events WHERE kind = 'session'),
        e AS (
            SELECT events.*, COALESCE(events.repo, s.repo) AS in_repo
            FROM events JOIN s USING (session, source)
        )";
    let mut out = RepoActivity::default();
    let (sessions, tasks): (i64, i64) = conn.query_row(
        &format!(
            "{IN_REPO} SELECT COUNT(DISTINCT session), COUNT(DISTINCT session || ':' || task)
             FROM e WHERE in_repo = ?1 AND kind IN ('read', 'edit', 'search', 'task_end')"
        ),
        [repo],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    out.sessions = sessions.max(0) as u64;
    out.tasks = tasks.max(0) as u64;

    let mut stmt = conn.prepare(&format!(
        "{IN_REPO},
        touches AS (
            SELECT path, session, task, kind, bytes FROM e
            WHERE in_repo = ?1 AND kind IN ('read', 'edit') AND path IS NOT NULL
            UNION ALL
            SELECT j.value, e.session, e.task, 'edit', NULL
            FROM e, json_each(e.changed) AS j
            WHERE e.in_repo = ?1 AND e.kind = 'task_end' AND e.changed IS NOT NULL
        )
        SELECT path,
            SUM(kind = 'read'),
            COALESCE(SUM(CASE WHEN kind = 'read' THEN bytes END), 0),
            COUNT(DISTINCT CASE WHEN kind = 'edit' THEN session || ':' || task END),
            COUNT(DISTINCT session || ':' || task)
        FROM touches GROUP BY path"
    ))?;
    let rows = stmt.query_map([repo], |r| {
        Ok((
            r.get::<_, String>(0)?,
            FileActivity {
                reads: r.get::<_, i64>(1)?.max(0) as u64,
                read_bytes: r.get::<_, i64>(2)?.max(0) as u64,
                edited_in: r.get::<_, i64>(3)?.max(0) as u64,
                tasks: r.get::<_, i64>(4)?.max(0) as u64,
            },
        ))
    })?;
    for row in rows {
        let (path, activity) = row?;
        out.files.insert(path, activity);
    }
    Ok(out)
}

/// Counts per source and kind, for a glance at what is stored.
pub fn stats(conn: &Connection) -> Result<Vec<(String, String, i64, i64)>> {
    let mut stmt = conn.prepare(
        "SELECT source, kind, COUNT(*), COUNT(DISTINCT session) FROM events
         GROUP BY source, kind ORDER BY source, kind",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// One record as table columns.
#[derive(Default)]
struct Row {
    session: String,
    kind: String,
    task: Option<i64>,
    at: Option<String>,
    path: Option<String>,
    start_line: Option<i64>,
    end_line: Option<i64>,
    bytes: Option<i64>,
    via: Option<String>,
    pattern: Option<String>,
    program: Option<String>,
    input: Option<i64>,
    cache_read: Option<i64>,
    cache_write: Option<i64>,
    output: Option<i64>,
    commit: Option<String>,
    dirty: Option<bool>,
    harness: Option<String>,
    repo: Option<String>,
    model: Option<String>,
    version: Option<i64>,
    changed: Option<String>,
    lines: Option<String>,
    passed: Option<i64>,
}

fn n(v: usize) -> Option<i64> {
    i64::try_from(v).ok()
}

fn u(v: u64) -> Option<i64> {
    i64::try_from(v).ok()
}

impl From<&Event> for Row {
    fn from(e: &Event) -> Self {
        let mut r = Row {
            session: e.session().to_owned(),
            ..Row::default()
        };
        match e {
            Event::Session {
                version,
                harness,
                repo,
                commit,
                dirty,
                model,
                at,
                ..
            } => {
                r.kind = "session".into();
                r.version = Some(i64::from(*version));
                r.harness = Some(harness.clone());
                r.repo = repo.clone();
                r.commit = commit.clone();
                r.dirty = *dirty;
                r.model = model.clone();
                r.at = at.clone();
            }
            Event::Task {
                task, at, commit, ..
            } => {
                r.kind = "task".into();
                r.task = n(*task);
                r.at = at.clone();
                r.commit = commit.clone();
            }
            Event::Tokens {
                task,
                input,
                cache_read,
                cache_write,
                output,
                ..
            } => {
                r.kind = "tokens".into();
                r.task = n(*task);
                r.input = u(*input);
                r.cache_read = u(*cache_read);
                r.cache_write = u(*cache_write);
                r.output = u(*output);
            }
            Event::Read {
                task,
                repo,
                path,
                start_line,
                end_line,
                bytes,
                via,
                ..
            } => {
                r.kind = "read".into();
                r.repo = repo.clone();
                r.task = n(*task);
                r.path = Some(path.clone());
                r.start_line = start_line.and_then(n);
                r.end_line = end_line.and_then(n);
                r.bytes = bytes.and_then(u);
                r.via = Some(via.clone());
            }
            Event::Search {
                task,
                repo,
                via,
                pattern,
                path,
                bytes,
                ..
            } => {
                r.kind = "search".into();
                r.repo = repo.clone();
                r.task = n(*task);
                r.via = Some(via.clone());
                r.pattern = pattern.clone();
                r.path = path.clone();
                r.bytes = bytes.and_then(u);
            }
            Event::Edit {
                task,
                repo,
                path,
                via,
                ..
            } => {
                r.kind = "edit".into();
                r.repo = repo.clone();
                r.task = n(*task);
                r.path = Some(path.clone());
                r.via = Some(via.clone());
            }
            Event::Run {
                task,
                program,
                bytes,
                ..
            } => {
                r.kind = "run".into();
                r.task = n(*task);
                r.program = Some(program.clone());
                r.bytes = bytes.and_then(u);
            }
            Event::Check {
                task,
                check,
                program,
                passed,
                ..
            } => {
                r.kind = "check".into();
                r.task = n(*task);
                r.via = Some(check.clone());
                r.program = Some(program.clone());
                r.passed = Some(i64::from(*passed));
            }
            Event::TaskEnd {
                task,
                repo,
                commit,
                changed,
                lines,
                ..
            } => {
                r.kind = "task_end".into();
                r.repo = repo.clone();
                r.task = n(*task);
                r.commit = commit.clone();
                r.changed = serde_json::to_string(changed).ok();
                r.lines = (!lines.is_empty())
                    .then(|| serde_json::to_string(lines).ok())
                    .flatten();
            }
            Event::End {
                commit, changed, ..
            } => {
                r.kind = "end".into();
                r.commit = commit.clone();
                r.changed = serde_json::to_string(changed).ok();
            }
        }
        r
    }
}

impl Row {
    fn into_event(self) -> Option<Event> {
        let task = || self.task.and_then(|t| usize::try_from(t).ok()).unwrap_or(0);
        let un = |v: Option<i64>| v.and_then(|x| u64::try_from(x).ok());
        let us = |v: Option<i64>| v.and_then(|x| usize::try_from(x).ok());
        let changed = || -> Vec<String> {
            self.changed
                .as_deref()
                .and_then(|c| serde_json::from_str(c).ok())
                .unwrap_or_default()
        };
        let session = self.session.clone();
        Some(match self.kind.as_str() {
            "session" => Event::Session {
                version: self
                    .version
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(1),
                session,
                harness: self.harness.clone().unwrap_or_default(),
                repo: self.repo.clone(),
                commit: self.commit.clone(),
                dirty: self.dirty,
                model: self.model.clone(),
                at: self.at.clone(),
            },
            "task" => Event::Task {
                session,
                task: task(),
                at: self.at.clone(),
                commit: self.commit.clone(),
            },
            "tokens" => Event::Tokens {
                session,
                task: task(),
                input: un(self.input).unwrap_or(0),
                cache_read: un(self.cache_read).unwrap_or(0),
                cache_write: un(self.cache_write).unwrap_or(0),
                output: un(self.output).unwrap_or(0),
            },
            "read" => Event::Read {
                session,
                task: task(),
                repo: self.repo.clone(),
                path: self.path.clone()?,
                start_line: us(self.start_line),
                end_line: us(self.end_line),
                bytes: un(self.bytes),
                via: self.via.clone().unwrap_or_default(),
            },
            "search" => Event::Search {
                session,
                task: task(),
                repo: self.repo.clone(),
                via: self.via.clone().unwrap_or_default(),
                pattern: self.pattern.clone(),
                path: self.path.clone(),
                bytes: un(self.bytes),
            },
            "edit" => Event::Edit {
                session,
                task: task(),
                repo: self.repo.clone(),
                path: self.path.clone()?,
                via: self.via.clone().unwrap_or_default(),
            },
            "run" => Event::Run {
                session,
                task: task(),
                program: self.program.clone().unwrap_or_default(),
                bytes: un(self.bytes),
            },
            "check" => Event::Check {
                session,
                task: task(),
                check: self.via.clone().unwrap_or_default(),
                program: self.program.clone().unwrap_or_default(),
                passed: self.passed == Some(1),
            },
            "task_end" => Event::TaskEnd {
                session,
                task: task(),
                repo: self.repo.clone(),
                commit: self.commit.clone(),
                changed: changed(),
                lines: self
                    .lines
                    .as_deref()
                    .and_then(|l| serde_json::from_str(l).ok())
                    .unwrap_or_default(),
            },
            "end" => Event::End {
                session,
                commit: self.commit.clone(),
                changed: changed(),
            },
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../tests/fixtures/events/sample.jsonl");

    fn temp_db(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("fp-db-{name}-{}.db", std::process::id()));
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", p.display()));
        }
        p
    }

    #[test]
    fn records_round_trip() {
        let path = temp_db("round");
        let mut conn = open(&path, Duration::from_millis(200)).unwrap();
        let events = crate::events::parse(SAMPLE).unwrap();
        append(&mut conn, "hook", &events).unwrap();
        assert_eq!(export(&conn, None, None).unwrap(), events);
        let reads: i64 = conn
            .query_row("SELECT COUNT(*) FROM reads", [], |r| r.get(0))
            .unwrap();
        assert_eq!(reads, 2);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn re_mining_replaces_instead_of_duplicating() {
        let path = temp_db("replace");
        let mut conn = open(&path, Duration::from_millis(200)).unwrap();
        let events = crate::events::parse(SAMPLE).unwrap();
        replace_sessions(&mut conn, "transcript", &events).unwrap();
        replace_sessions(&mut conn, "transcript", &events).unwrap();
        // Hook rows of the same session are a different source and stay.
        append(&mut conn, "hook", &events[..2]).unwrap();
        let count = |source: &str| -> i64 {
            conn.query_row(
                "SELECT COUNT(*) FROM events WHERE source = ?1",
                [source],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(count("transcript"), events.len() as i64);
        assert_eq!(count("hook"), 2);
        assert_eq!(
            export(&conn, Some("s1"), Some("transcript")).unwrap(),
            events
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn another_repository_round_trips_and_shows_in_the_views() {
        let path = temp_db("repo");
        let mut conn = open(&path, Duration::from_millis(200)).unwrap();
        let e = Event::Read {
            session: "s".into(),
            task: 0,
            repo: Some("/src/other".into()),
            path: "lib.rs".into(),
            start_line: None,
            end_line: None,
            bytes: Some(3),
            via: "cat".into(),
        };
        append(&mut conn, "hook", std::slice::from_ref(&e)).unwrap();
        assert_eq!(export(&conn, None, None).unwrap(), [e]);
        let repo: String = conn
            .query_row("SELECT repo FROM reads", [], |r| r.get(0))
            .unwrap();
        assert_eq!(repo, "/src/other");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_version_1_database_is_upgraded() {
        let path = temp_db("upgrade");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(SCHEMA).unwrap();
            conn.execute_batch(
                "CREATE VIEW reads AS SELECT id, path FROM events WHERE kind = 'read';",
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
        }
        let conn = open(&path, Duration::from_millis(200)).unwrap();
        // The view now has the repo column.
        conn.query_row("SELECT repo FROM reads LIMIT 1", [], |_| Ok(()))
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(()),
                other => Err(other),
            })
            .unwrap();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_version_2_database_gains_the_lines_column() {
        let path = temp_db("upgrade-v2");
        {
            let conn = Connection::open(&path).unwrap();
            // The version 2 table: no `lines`.
            conn.execute_batch(
                &SCHEMA
                    .replace(",\n    lines TEXT", "")
                    .replace(",\n    passed INTEGER", ""),
            )
            .unwrap();
            conn.execute_batch(VIEWS).unwrap();
            conn.pragma_update(None, "user_version", 2).unwrap();
        }
        let mut conn = open(&path, Duration::from_millis(200)).unwrap();
        let end = Event::TaskEnd {
            session: "s".into(),
            task: 0,
            repo: None,
            commit: None,
            changed: vec!["a.rs".into()],
            lines: vec![crate::events::ChangedLines {
                path: "a.rs".into(),
                old: vec![(3, 2)],
                new: vec![(3, 1)],
            }],
        };
        let check = Event::Check {
            session: "s".into(),
            task: 0,
            check: "test".into(),
            program: "cargo".into(),
            passed: false,
        };
        append(&mut conn, "hook", &[end.clone(), check.clone()]).unwrap();
        assert_eq!(export(&conn, None, None).unwrap(), [end, check]);
        let failed: i64 = conn
            .query_row("SELECT COUNT(*) FROM checks WHERE passed = 0", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(failed, 1);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn activity_per_file_in_one_repository() {
        let path = temp_db("activity");
        let mut conn = open(&path, Duration::from_millis(200)).unwrap();
        let events = crate::events::parse(SAMPLE).unwrap();
        append(&mut conn, "t", &events).unwrap();
        let a = repo_activity(&conn, "/home/me/src/app").unwrap();
        assert_eq!((a.sessions, a.tasks), (1, 1));
        let policy = &a.files["crates/cli/src/policy.rs"];
        // Read once (2,100 bytes), edited by a tool and listed as changed: one editing task.
        assert_eq!(
            *policy,
            FileActivity {
                reads: 1,
                read_bytes: 2100,
                edited_in: 1,
                tasks: 1
            }
        );
        assert_eq!(a.files["crates/cli/src/main.rs"].edited_in, 0);
        assert!(repo_activity(&conn, "/elsewhere").unwrap().files.is_empty());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_newer_layout_is_refused() {
        let path = temp_db("version");
        {
            let conn = open(&path, Duration::from_millis(200)).unwrap();
            conn.pragma_update(None, "user_version", 99).unwrap();
        }
        assert!(open(&path, Duration::from_millis(200)).is_err());
        let _ = std::fs::remove_file(&path);
    }
}
