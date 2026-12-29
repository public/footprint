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
pub const SCHEMA_VERSION: i64 = 10;

/// The oldest layout whose fp can still write to a database at this fp's layout (recorded in
/// the database as `min_writer`). A change that only adds columns leaves it alone; raise it to
/// the new layout for any change an older writer would corrupt or misread.
pub const WRITES_FROM: i64 = 8;

/// Open an existing database to read it: the layout is never upgraded, and nothing is created.
/// A layout newer than this fp's is readable (its changes since are added columns or views); an
/// older one is refused, since reading it needs the upgrade a writer does.
pub fn open_read(path: &Path, busy: Duration) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("opening {}", path.display()))?;
    conn.busy_timeout(busy)?;
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version < SCHEMA_VERSION {
        anyhow::bail!(
            "{} has table layout {version}; this fp reads {SCHEMA_VERSION} (a writer upgrades it)",
            path.display()
        );
    }
    Ok(conn)
}

/// The oldest layout that may write to the database, or 0 if it doesn't say.
fn min_writer(conn: &Connection) -> Result<i64> {
    let table: bool = conn.query_row(
        "SELECT count(*) > 0 FROM sqlite_master WHERE type = 'table' AND name = 'layout'",
        [],
        |r| r.get(0),
    )?;
    if !table {
        return Ok(0);
    }
    Ok(conn
        .query_row("SELECT min_writer FROM layout", [], |r| r.get(0))
        .unwrap_or(0))
}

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
    passed INTEGER,
    branch TEXT,
    agent TEXT,
    failed INTEGER,
    error TEXT,
    cost REAL,
    cost_from_provider INTEGER,
    omitted INTEGER,
    purpose TEXT
);
CREATE INDEX IF NOT EXISTS events_session ON events (session, source, task);
CREATE INDEX IF NOT EXISTS events_path ON events (path) WHERE path IS NOT NULL;
CREATE INDEX IF NOT EXISTS events_repo ON events (repo, kind) WHERE repo IS NOT NULL;
";

/// The oldest layout that may write, one row.
const LAYOUT: &str = "
CREATE TABLE IF NOT EXISTS layout (min_writer INTEGER NOT NULL);
INSERT INTO layout SELECT 0 WHERE NOT EXISTS (SELECT 1 FROM layout);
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
DROP VIEW IF EXISTS checkouts;
CREATE VIEW IF NOT EXISTS reads AS
    SELECT id, source, session, task, repo, path, start_line, end_line, bytes, via FROM events WHERE kind = 'read';
CREATE VIEW IF NOT EXISTS searches AS
    SELECT id, source, session, task, repo, via, pattern, path, bytes FROM events WHERE kind = 'search';
CREATE VIEW IF NOT EXISTS edits AS
    SELECT id, source, session, task, repo, path, via, failed, error FROM events WHERE kind = 'edit';
CREATE VIEW IF NOT EXISTS checks AS
    SELECT id, source, session, task, via AS kind, program, passed FROM events WHERE kind = 'check';
CREATE VIEW IF NOT EXISTS runs AS
    SELECT id, source, session, task, program, bytes FROM events WHERE kind = 'run';
CREATE VIEW IF NOT EXISTS tokens AS
    SELECT id, source, session, task, input, cache_read, cache_write, output, cost, cost_from_provider,
           purpose
    FROM events WHERE kind = 'tokens';
CREATE VIEW IF NOT EXISTS checkouts AS
    SELECT id, source, session, task, repo, path AS root, branch, commit_sha FROM events WHERE kind = 'checkout';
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
        // (a check's outcome), version 5 `branch` (a checkout record's branch), version 6
        // `agent` (the subagent that made a record), version 7 `failed` and `error` on an
        // edit (a failed edit attempt and its error's kind), version 8 `cost` and
        // `cost_from_provider` on a token record, version 9 `omitted` on a task end (changed
        // files past its cap) and the index by repo, version 10 `purpose` on a token record
        // (`compaction`, `branch_summary` or `cache_warm`).
        let mut add = String::new();
        for (column, kind) in [
            ("lines", "TEXT"),
            ("passed", "INTEGER"),
            ("branch", "TEXT"),
            ("agent", "TEXT"),
            ("failed", "INTEGER"),
            ("error", "TEXT"),
            ("cost", "REAL"),
            ("cost_from_provider", "INTEGER"),
            ("omitted", "INTEGER"),
            ("purpose", "TEXT"),
        ] {
            if version > 0 && !has_column(&conn, column)? {
                add.push_str(&format!("ALTER TABLE events ADD COLUMN {column} {kind};"));
            }
        }
        conn.execute_batch(&format!(
            "BEGIN; {SCHEMA} {add} {VIEWS} {LAYOUT} \
             UPDATE layout SET min_writer = {WRITES_FROM}; COMMIT;"
        ))?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    } else {
        let oldest = min_writer(&conn)?;
        if version > SCHEMA_VERSION && oldest > SCHEMA_VERSION {
            anyhow::bail!(
                "{} has table layout {version}, which only fp {oldest} or newer can write; this fp knows {SCHEMA_VERSION}",
                path.display()
            );
        }
        if version > SCHEMA_VERSION && oldest == 0 {
            anyhow::bail!(
                "{} has table layout {version}; this fp knows {SCHEMA_VERSION}",
                path.display()
            );
        }
        if version == SCHEMA_VERSION && oldest == 0 {
            // Made by an fp before the record existed.
            conn.execute_batch(&format!(
                "BEGIN; {LAYOUT} UPDATE layout SET min_writer = {WRITES_FROM}; COMMIT;"
            ))?;
        }
    }
    Ok(conn)
}

/// Add records from `source`, in one transaction.
///
/// A session the miner has already recorded from its transcript counts once: the hook's
/// reads, searches, edits, checks and runs of it are dropped (see `MINED_KINDS`).
pub fn append(conn: &mut Connection, source: &str, events: &[Event]) -> Result<()> {
    let tx = conn.transaction()?;
    if source == "hook" {
        let mined = |session: &str| -> Result<bool> {
            Ok(tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM events WHERE session = ?1 AND source = 'transcript')",
                [session],
                |r| r.get(0),
            )?)
        };
        let kept: Vec<Event> = events
            .iter()
            .filter(|e| {
                !(MINED_KINDS.contains(&Row::from(*e).kind.as_str())
                    && mined(e.session()).unwrap_or(false))
            })
            .cloned()
            .collect();
        insert_all(&tx, source, &kept)?;
        tx.commit()?;
        return Ok(());
    }
    insert_all(&tx, source, events)?;
    tx.commit()?;
    Ok(())
}

/// What a transcript records whole, and so what the hook's records of a mined session give
/// way to: a session recorded by the hook and then mined counts once, for every reader.
/// Records only the hook has (task ends, checkouts) stay. A version 1 session's task ends
/// then fall back to the heuristic for files changed, as the edits they matched are gone.
const MINED_KINDS: [&str; 5] = ["read", "search", "edit", "check", "run"];

/// Replace whatever `source` had recorded for each session in `events` with `events`: for
/// re-mining transcripts, which gives whole sessions again.
pub fn replace_sessions(conn: &mut Connection, source: &str, events: &[Event]) -> Result<()> {
    replace_sessions_then(conn, source, events, |_| Ok(()))
}

/// As `replace_sessions`, and `then` runs in the same transaction (a ledger entry that must
/// stand or fall with the rows).
pub fn replace_sessions_then(
    conn: &mut Connection,
    source: &str,
    events: &[Event],
    then: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<()>,
) -> Result<()> {
    let tx = conn.transaction()?;
    let mut sessions: Vec<&str> = events.iter().map(Event::session).collect();
    sessions.sort_unstable();
    sessions.dedup();
    for s in sessions {
        delete_session(&tx, source, s)?;
    }
    insert_all(&tx, source, events)?;
    then(&tx)?;
    tx.commit()?;
    Ok(())
}

fn delete_session(conn: &Connection, source: &str, session: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM events WHERE source = ?1 AND session = ?2",
        params![source, session],
    )?;
    if source == "transcript" {
        for kind in MINED_KINDS {
            conn.execute(
                "DELETE FROM events WHERE source = 'hook' AND session = ?1 AND kind = ?2",
                params![session, kind],
            )?;
        }
    }
    Ok(())
}

const INSERT_EVENT: &str =
    "INSERT INTO events (source, session, kind, task, at, path, start_line, end_line, bytes,
    via, pattern, program, input, cache_read, cache_write, output, commit_sha, dirty,
    harness, repo, model, version, changed, lines, passed, branch, agent, failed, error,
    cost, cost_from_provider, omitted, purpose)
 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18,
    ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32, ?33)";

fn insert_event(insert: &mut rusqlite::Statement<'_>, source: &str, e: &Event) -> Result<()> {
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
        r.branch,
        r.agent,
        r.failed,
        r.error,
        r.cost,
        r.cost_from_provider,
        r.omitted,
        r.purpose,
    ])?;
    Ok(())
}

fn insert_all(tx: &rusqlite::Transaction<'_>, source: &str, events: &[Event]) -> Result<()> {
    let mut insert = tx.prepare_cached(INSERT_EVENT)?;
    for e in events {
        insert_event(&mut insert, source, e)?;
    }
    Ok(())
}

/// Best effort: the error that made the caller roll back is the one worth reporting.
fn rollback(conn: &Connection) {
    if let Err(e) = conn.execute_batch("ROLLBACK") {
        eprintln!("fp: rolling back: {e}");
    }
}

/// A session's rows being replaced one record at a time, in one transaction: for streaming a
/// session's records into the database without holding all of them in memory.
pub struct SessionWriter<'a> {
    conn: &'a Connection,
    stmt: Option<rusqlite::Statement<'a>>,
    source: String,
}

impl<'a> SessionWriter<'a> {
    /// Begin replacing `source`'s rows for `session`; commits on `finish`, rolls back if
    /// dropped before it.
    pub fn start(conn: &'a Connection, source: &str, session: &str) -> Result<SessionWriter<'a>> {
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let started = (|| -> Result<rusqlite::Statement<'a>> {
            delete_session(conn, source, session)?;
            Ok(conn.prepare(INSERT_EVENT)?)
        })();
        match started {
            Ok(stmt) => Ok(SessionWriter {
                conn,
                stmt: Some(stmt),
                source: source.to_owned(),
            }),
            Err(e) => {
                rollback(conn);
                Err(e)
            }
        }
    }

    pub fn insert(&mut self, e: &Event) -> Result<()> {
        let stmt = self.stmt.as_mut().context("session writer is closed")?;
        insert_event(stmt, &self.source, e)
    }

    /// Run `then` in the same transaction, then commit.
    pub fn finish(mut self, then: impl FnOnce(&Connection) -> Result<()>) -> Result<()> {
        drop(self.stmt.take());
        if let Err(e) = then(self.conn) {
            rollback(self.conn);
            return Err(e);
        }
        if let Err(e) = self.conn.execute_batch("COMMIT") {
            rollback(self.conn);
            return Err(e.into());
        }
        Ok(())
    }

    pub fn rollback(mut self) {
        drop(self.stmt.take());
        rollback(self.conn);
    }
}

impl Drop for SessionWriter<'_> {
    fn drop(&mut self) {
        if self.stmt.is_some() {
            drop(self.stmt.take());
            rollback(self.conn);
        }
    }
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
    export_model(conn, session, source, None)
}

/// As `export`, and with `model`, only the sessions whose model's name contains it (a
/// session's model is on its `session` record).
pub fn export_model(
    conn: &Connection,
    session: Option<&str>,
    source: Option<&str>,
    model: Option<&str>,
) -> Result<Vec<Event>> {
    let mut stmt = conn.prepare(
        "SELECT session, kind, task, at, path, start_line, end_line, bytes, via, pattern, program,
            input, cache_read, cache_write, output, commit_sha, dirty, harness, repo, model,
            version, changed, lines, passed, branch, agent, failed, error, cost, cost_from_provider,
            omitted, purpose
         FROM events
         WHERE (?1 IS NULL OR session = ?1) AND (?2 IS NULL OR source = ?2)
           AND (?3 IS NULL OR (session, source) IN (
               SELECT session, source FROM events
               WHERE kind = 'session' AND instr(model, ?3) > 0))
         ORDER BY id",
    )?;
    let rows = stmt.query_map(params![session, source, model], |r| {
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
            branch: r.get(24)?,
            agent: r.get(25)?,
            failed: r.get(26)?,
            error: r.get(27)?,
            cost: r.get(28)?,
            cost_from_provider: r.get(29)?,
            omitted: r.get(30)?,
            purpose: r.get(31)?,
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

/// The start of a query about the repository bound to `?1`: `e`, every record with
/// `in_repo`, its repository (its own `repo`, else its session's); and `changed`, the files
/// each task's `task_end` names as changed there that count as the task's own.
///
/// Sessions of records version 1 (`crate::events::EVENTS_VERSION`) named a checkout's whole
/// uncommitted diff at every task end, so a file left dirty is named by every task that
/// follows. There, a named file counts when the task has its own `edit` record of it, or
/// else when the session's previous task end there didn't name it and it isn't named by
/// most (more than half, of three or more) of the session's task ends from the first that
/// names it. Every file named by a later version counts.
pub(crate) const IN_REPO: &str = "
    WITH s AS (SELECT DISTINCT session, source, repo, version FROM events WHERE kind = 'session'),
    e AS (
        SELECT events.*, COALESCE(events.repo, s.repo) AS in_repo, s.version AS records_version
        FROM events JOIN s USING (session, source)
    ),
    ends AS (
        SELECT DISTINCT e.session, e.source, e.task, j.value AS path,
            COALESCE(e.records_version, 1) >= 2 AS exact
        FROM e, json_each(e.changed) AS j
        WHERE e.in_repo = ?1 AND e.kind = 'task_end' AND e.changed IS NOT NULL
    ),
    end_tasks AS (
        SELECT session, source, task,
            LAG(task) OVER (PARTITION BY session, source ORDER BY task) AS prev,
            COUNT(*) OVER (PARTITION BY session, source) AS n
        FROM (SELECT DISTINCT session, source, task FROM e
              WHERE in_repo = ?1 AND kind = 'task_end')
    ),
    firsts AS (
        SELECT session, source, path, COUNT(*) AS k, MIN(task) AS first
        FROM ends GROUP BY session, source, path
    ),
    named AS (
        SELECT f.*, (SELECT COUNT(*) FROM end_tasks t WHERE t.session = f.session
            AND t.source = f.source AND t.task >= f.first) AS since
        FROM firsts f
    ),
    own_edits AS (
        SELECT DISTINCT session, source, task, path FROM e
        WHERE in_repo = ?1 AND kind = 'edit' AND COALESCE(failed, 0) = 0 AND path IS NOT NULL
    ),
    changed AS (
        SELECT d.session, d.source, d.task, d.path, ?1 AS in_repo FROM ends d
        JOIN end_tasks t USING (session, source, task)
        JOIN named m USING (session, source, path)
        WHERE d.exact OR EXISTS (SELECT 1 FROM own_edits x WHERE x.session = d.session
                AND x.source = d.source AND x.task = d.task AND x.path = d.path)
            OR (NOT EXISTS (SELECT 1 FROM ends p WHERE p.session = d.session
                    AND p.source = d.source AND p.task = t.prev AND p.path = d.path)
                AND NOT (m.since >= 3 AND m.k * 2 > m.since))
    )";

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
    /// Per file, each task that changed it with known lines: the lines it changed there and
    /// the lines it read there (ranged reads, not search hits).
    /// Set when this came from a published summary, not the database.
    #[serde(skip)]
    pub summary: Option<crate::activity_fetch::SummaryInfo>,
    #[serde(skip)]
    pub focus: std::collections::HashMap<String, Vec<TaskFocus>>,
}

/// One task's changed and read lines in one file: `(first, last)` spans.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskFocus {
    pub changed: Vec<(usize, usize)>,
    pub read: Vec<(usize, usize)>,
}

/// One task that changed a file: what the whole task read in the file's repository, and
/// how many files it changed there.
#[derive(Clone, Debug, PartialEq)]
pub struct EditingTask {
    /// The file changed, relative to the repository root.
    pub path: String,
    /// Bytes the task read in the repository.
    pub read_bytes: u64,
    /// Distinct files it read there.
    pub files_read: u64,
    /// Distinct files it changed there.
    pub files_edited: u64,
    /// Bytes of this file the task read again: reads overlapping lines it had already read
    /// there (a whole-file read overlaps everything).
    pub reread_bytes: u64,
}

/// Every (file, task) pair where a task changed a file in `repo`, with what the task read:
/// the cost of the change, as the agent paid it.
pub fn editing_tasks(conn: &Connection, repo: &str) -> Result<Vec<EditingTask>> {
    let mut stmt = conn.prepare(&format!(
        "{IN_REPO},
        edited AS (
            SELECT DISTINCT path, session, task FROM e
            WHERE in_repo = ?1 AND kind = 'edit' AND COALESCE(failed, 0) = 0 AND path IS NOT NULL
            UNION
            SELECT path, session, task FROM changed
        ),
        task_reads AS (
            SELECT session, task, SUM(COALESCE(bytes, 0)) AS b, COUNT(DISTINCT path) AS f
            FROM e WHERE in_repo = ?1 AND kind = 'read' GROUP BY session, task
        ),
        task_edits AS (SELECT session, task, COUNT(DISTINCT path) AS n FROM edited GROUP BY session, task)
        SELECT ed.path, COALESCE(tr.b, 0), COALESCE(tr.f, 0), te.n, ed.session, ed.task
        FROM edited ed
        JOIN task_edits te USING (session, task)
        LEFT JOIN task_reads tr USING (session, task)"
    ))?;
    let again = rereads(conn, repo)?;
    let rows = stmt.query_map([repo], |r| {
        let path: String = r.get(0)?;
        let key = (
            r.get::<_, String>(4)?,
            r.get::<_, Option<i64>>(5)?.unwrap_or(0),
            path.clone(),
        );
        Ok(EditingTask {
            reread_bytes: again.get(&key).copied().unwrap_or(0),
            path,
            read_bytes: r.get::<_, i64>(1)?.max(0) as u64,
            files_read: r.get::<_, i64>(2)?.max(0) as u64,
            files_edited: r.get::<_, i64>(3)?.max(0) as u64,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Per (session, task, file) in `repo`, the bytes read again: each read that overlaps lines
/// the task had already read in that file counts whole (a read without lines is the whole
/// file). Edits in between aren't allowed for, so a read after a change counts too.
pub fn rereads(
    conn: &Connection,
    repo: &str,
) -> Result<std::collections::HashMap<(String, i64, String), u64>> {
    let mut stmt = conn.prepare(&format!(
        "{IN_REPO} SELECT session, COALESCE(task, 0), path, start_line, end_line, COALESCE(bytes, 0)
        FROM e WHERE in_repo = ?1 AND kind = 'read' AND path IS NOT NULL
        ORDER BY session, source, task, path, id"
    ))?;
    let mut rows = stmt.query([repo])?;
    let mut out = std::collections::HashMap::new();
    let mut key: Option<(String, i64, String)> = None;
    let mut seen: Vec<(i64, i64)> = Vec::new();
    while let Some(r) = rows.next()? {
        let k = (
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
        );
        if key.as_ref() != Some(&k) {
            key = Some(k.clone());
            seen.clear();
        }
        let span = match (r.get::<_, Option<i64>>(3)?, r.get::<_, Option<i64>>(4)?) {
            (Some(a), Some(b)) => (a, b),
            (Some(a), None) => (a, i64::MAX),
            _ => (1, i64::MAX),
        };
        if seen.iter().any(|&(a, b)| span.0 <= b && a <= span.1) {
            *out.entry(k).or_insert(0) += r.get::<_, i64>(5)?.max(0) as u64;
        }
        seen.push(span);
    }
    Ok(out)
}

/// Failed edit attempts per file path in `repo`: counts of `edit` records with `failed`
/// true, where the record's repository (its own, else its session's) is `repo`. Paths are
/// relative to the repository root.
pub fn failed_edits(
    conn: &Connection,
    repo: &str,
) -> Result<std::collections::HashMap<String, u64>> {
    let mut stmt = conn.prepare(
        "SELECT e.path, COUNT(*) FROM events e
         JOIN (SELECT DISTINCT session, source, repo FROM events WHERE kind = 'session') s
           ON s.session = e.session AND s.source = e.source
         WHERE COALESCE(e.repo, s.repo) = ?1 AND e.kind = 'edit'
           AND COALESCE(e.failed, 0) = 1 AND e.path IS NOT NULL
         GROUP BY e.path",
    )?;
    let rows = stmt.query_map([repo], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?.max(0) as u64))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Repository roots recorded by sessions in the database, sorted.
pub fn repo_roots(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT repo FROM events WHERE kind = 'session' AND repo IS NOT NULL ORDER BY repo",
    )?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// One task's work in a repository: when it started, the files it changed, and the files it
/// read with the bytes each brought in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaskActivity {
    pub session: String,
    pub task: i64,
    /// When the task started (RFC 3339), if recorded.
    pub at: Option<String>,
    /// The commit checked out when the task started, if recorded.
    pub commit: Option<String>,
    /// Files changed, relative to the repository root.
    pub edited: Vec<String>,
    /// Files read, with their bytes summed over the task's reads.
    pub read: Vec<(String, u64)>,
    /// The agent's turns in the task: its replies, one per token-usage record without a
    /// purpose (compactions, branch summaries and cache warming aren't replies).
    pub turns: u64,
}

/// Every task that changed a file in `repo`, with what it read there.
pub fn task_activity(conn: &Connection, repo: &str) -> Result<Vec<TaskActivity>> {
    let mut stmt = conn.prepare(&format!(
        "{IN_REPO},
        edited AS (
            SELECT DISTINCT session, task, path FROM e
            WHERE in_repo = ?1 AND kind = 'edit' AND COALESCE(failed, 0) = 0 AND path IS NOT NULL
            UNION
            SELECT session, task, path FROM changed
        ),
        starts AS (
            SELECT session, task, MIN(at) AS at, MIN(commit_sha) AS commit_sha
            FROM events WHERE kind = 'task' GROUP BY session, task
        )
        SELECT 'e', ed.session, ed.task, st.at, ed.path, 0, st.commit_sha FROM edited ed
            LEFT JOIN starts st USING (session, task)
        UNION ALL
        SELECT 'r', r.session, r.task, NULL, r.path, SUM(COALESCE(r.bytes, 0)), NULL FROM e r
            WHERE r.in_repo = ?1 AND r.kind = 'read' AND r.path IS NOT NULL
              AND EXISTS (SELECT 1 FROM edited x WHERE x.session = r.session AND x.task = r.task)
            GROUP BY r.session, r.task, r.path"
    ))?;
    let mut tasks: std::collections::BTreeMap<(String, i64), TaskActivity> = Default::default();
    let rows = stmt.query_map([repo], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<i64>>(2)?.unwrap_or(0),
            r.get::<_, Option<String>>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, i64>(5)?.max(0) as u64,
            r.get::<_, Option<String>>(6)?,
        ))
    })?;
    for row in rows {
        let (what, session, task, at, path, bytes, commit) = row?;
        let t = tasks
            .entry((session.clone(), task))
            .or_insert_with(|| TaskActivity {
                session,
                task,
                ..TaskActivity::default()
            });
        if what == "e" {
            if t.at.is_none() {
                t.at = at;
            }
            if t.commit.is_none() {
                t.commit = commit;
            }
            t.edited.push(path);
        } else {
            t.read.push((path, bytes));
        }
    }
    let mut turns = conn.prepare(
        "SELECT session, task, COUNT(*) FROM events WHERE kind = 'tokens'
           AND purpose IS NULL GROUP BY session, task",
    )?;
    let counts = turns.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<i64>>(1)?.unwrap_or(0),
            r.get::<_, i64>(2)?.max(0) as u64,
        ))
    })?;
    for c in counts {
        let (session, task, n) = c?;
        if let Some(t) = tasks.get_mut(&(session, task)) {
            t.turns = n;
        }
    }
    Ok(tasks.into_values().collect())
}

/// What agents did in the repository whose root is `repo`, from every source. A record
/// without its own `repo` belongs to its session's.
pub fn repo_activity(conn: &Connection, repo: &str) -> Result<RepoActivity> {
    let mut out = RepoActivity::default();
    let (sessions, tasks): (i64, i64) = conn.query_row(
        &format!(
            "{IN_REPO} SELECT COUNT(DISTINCT session), COUNT(DISTINCT session || ':' || task)
             FROM e WHERE in_repo = ?1 AND (kind IN ('read', 'search', 'task_end')
                 OR (kind = 'edit' AND COALESCE(failed, 0) = 0))"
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
            WHERE in_repo = ?1
              AND (kind = 'read' OR (kind = 'edit' AND COALESCE(failed, 0) = 0))
              AND path IS NOT NULL
            UNION ALL
            SELECT path, session, task, 'edit', NULL FROM changed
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
    out.focus = focus(conn, repo)?;
    Ok(out)
}

/// Per file, the tasks with known changed lines there: changed spans from edit records with
/// lines and from task ends' `lines` (old side) for the files that count as the task's
/// (`changed` in `IN_REPO`), read spans from ranged reads.
fn focus(
    conn: &Connection,
    repo: &str,
) -> Result<std::collections::HashMap<String, Vec<TaskFocus>>> {
    type Key = (String, String, i64, String);
    let mut by: std::collections::BTreeMap<Key, TaskFocus> = Default::default();
    // A task end's lines come one file per row, for the files that count as the task's.
    let mut stmt = conn.prepare(&format!(
        "{IN_REPO} SELECT session, source, COALESCE(task, 0), kind, path, start_line, end_line, via, NULL
        FROM e WHERE in_repo = ?1 AND (
            (kind = 'edit' AND COALESCE(failed, 0) = 0 AND start_line IS NOT NULL)
            OR (kind = 'read' AND start_line IS NOT NULL AND end_line IS NOT NULL))
        UNION ALL
        SELECT e.session, e.source, e.task, 'task_end', c.path, NULL, NULL, NULL, j.value
        FROM e, json_each(e.lines) AS j
        JOIN changed c ON c.session = e.session AND c.source = e.source AND c.task = e.task
            AND c.path = json_extract(j.value, '$.path')
        WHERE e.in_repo = ?1 AND e.kind = 'task_end' AND e.lines IS NOT NULL"
    ))?;
    let rows = stmt.query_map([repo], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<i64>>(5)?,
            r.get::<_, Option<i64>>(6)?,
            r.get::<_, Option<String>>(7)?,
            r.get::<_, Option<String>>(8)?,
        ))
    })?;
    let span = |a: Option<i64>, b: Option<i64>| -> Option<(usize, usize)> {
        let (a, b) = (usize::try_from(a?).ok()?, usize::try_from(b?).ok()?);
        (a > 0 && b >= a).then_some((a, b))
    };
    let mut reads: Vec<(Key, (usize, usize))> = Vec::new();
    for row in rows {
        let (session, source, task, kind, path, start, end, via, lines) = row?;
        match kind.as_str() {
            "edit" => {
                if let (Some(p), Some(s)) = (path, span(start, end)) {
                    by.entry((session, source, task, p))
                        .or_default()
                        .changed
                        .push(s);
                }
            }
            "task_end" => {
                let file: Option<crate::events::ChangedLines> =
                    lines.as_deref().and_then(|l| serde_json::from_str(l).ok());
                if let Some(f) = file {
                    let entry = by.entry((session, source, task, f.path)).or_default();
                    for (start, count) in f.old {
                        let start = start.max(1);
                        entry
                            .changed
                            .push((start, start.saturating_add(count.max(1) - 1)));
                    }
                }
            }
            _ => {
                let grep = matches!(
                    via.as_deref(),
                    Some("grep" | "egrep" | "fgrep" | "rg" | "ag" | "ack" | "git grep")
                );
                if let (Some(p), Some(s), false) = (path, span(start, end), grep) {
                    reads.push(((session, source, task, p), s));
                }
            }
        }
    }
    for (key, s) in reads {
        if let Some(f) = by.get_mut(&key) {
            f.read.push(s);
        }
    }
    let mut out: std::collections::HashMap<String, Vec<TaskFocus>> = Default::default();
    for ((_, _, _, path), f) in by {
        if !f.changed.is_empty() {
            out.entry(path).or_default().push(f);
        }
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
    branch: Option<String>,
    agent: Option<String>,
    failed: Option<bool>,
    error: Option<String>,
    cost: Option<f64>,
    cost_from_provider: Option<bool>,
    omitted: Option<i64>,
    purpose: Option<String>,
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
            agent: e.agent().map(str::to_owned),
            at: e.at().map(str::to_owned),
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
                model,
                cost,
                cost_from_provider,
                purpose,
                ..
            } => {
                r.kind = "tokens".into();
                r.model = model.clone();
                r.task = n(*task);
                r.input = u(*input);
                r.cache_read = u(*cache_read);
                r.cache_write = u(*cache_write);
                r.output = u(*output);
                r.cost = *cost;
                r.cost_from_provider = *cost_from_provider;
                r.purpose = purpose.clone();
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
                start_line,
                end_line,
                failed,
                error,
                ..
            } => {
                r.kind = "edit".into();
                r.repo = repo.clone();
                r.task = n(*task);
                r.start_line = start_line.and_then(n);
                r.end_line = end_line.and_then(n);
                r.path = Some(path.clone());
                r.via = Some(via.clone());
                r.failed = Some(*failed);
                r.error = error.clone();
            }
            Event::Run {
                task,
                program,
                bytes,
                ..
            } => {
                r.kind = "run".into();
                r.task = n(*task);
                r.program = Some(crate::events::program_name(program));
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
                r.program = Some(crate::events::program_name(program));
                r.passed = Some(i64::from(*passed));
            }
            Event::Checkout {
                task,
                repo,
                root,
                branch,
                commit,
                ..
            } => {
                r.kind = "checkout".into();
                r.task = n(*task);
                r.repo = repo.clone();
                r.path = Some(root.clone());
                r.branch = branch.clone();
                r.commit = commit.clone();
            }
            Event::TaskEnd {
                task,
                repo,
                commit,
                changed,
                omitted,
                lines,
                ..
            } => {
                r.kind = "task_end".into();
                r.omitted = (*omitted > 0).then_some(*omitted as i64);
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
                at: self.at.clone(),
                agent: self.agent.clone(),
                model: self.model.clone(),
                session,
                task: task(),
                input: un(self.input).unwrap_or(0),
                cache_read: un(self.cache_read).unwrap_or(0),
                cache_write: un(self.cache_write).unwrap_or(0),
                output: un(self.output).unwrap_or(0),
                cost: self.cost,
                cost_from_provider: self.cost_from_provider,
                purpose: self.purpose.clone(),
            },
            "read" => Event::Read {
                at: self.at.clone(),
                agent: self.agent.clone(),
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
                at: self.at.clone(),
                agent: self.agent.clone(),
                session,
                task: task(),
                repo: self.repo.clone(),
                via: self.via.clone().unwrap_or_default(),
                pattern: self.pattern.clone(),
                path: self.path.clone(),
                bytes: un(self.bytes),
            },
            "edit" => Event::Edit {
                at: self.at.clone(),
                agent: self.agent.clone(),
                session,
                task: task(),
                repo: self.repo.clone(),
                path: self.path.clone()?,
                via: self.via.clone().unwrap_or_default(),
                start_line: us(self.start_line),
                end_line: us(self.end_line),
                failed: self.failed.unwrap_or(false),
                error: self.error.clone(),
            },
            "run" => Event::Run {
                at: self.at.clone(),
                session,
                task: task(),
                program: self.program.clone().unwrap_or_default(),
                bytes: un(self.bytes),
            },
            "check" => Event::Check {
                at: self.at.clone(),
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
                omitted: self.omitted.unwrap_or(0).max(0) as usize,
                lines: self
                    .lines
                    .as_deref()
                    .and_then(|l| serde_json::from_str(l).ok())
                    .unwrap_or_default(),
            },
            "checkout" => Event::Checkout {
                agent: self.agent.clone(),
                at: self.at.clone(),
                session,
                task: task(),
                repo: self.repo.clone(),
                root: self.path.clone().unwrap_or_default(),
                branch: self.branch.clone(),
                commit: self.commit.clone(),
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
    fn a_session_from_the_hook_and_the_miner_counts_once() {
        let path = temp_db("twice");
        let mut conn = open(&path, Duration::from_millis(200)).unwrap();
        let session = |harness: &str| Event::Session {
            version: crate::events::EVENTS_VERSION,
            session: "s1".into(),
            harness: harness.into(),
            repo: Some("/r".into()),
            commit: None,
            dirty: None,
            model: None,
            at: None,
        };
        let read = Event::Read {
            at: None,
            agent: None,
            session: "s1".into(),
            task: 0,
            repo: None,
            path: "a.rs".into(),
            start_line: None,
            end_line: None,
            bytes: Some(10),
            via: "read".into(),
        };
        let failed = Event::Edit {
            at: None,
            agent: None,
            session: "s1".into(),
            task: 0,
            repo: None,
            path: "a.rs".into(),
            start_line: None,
            end_line: None,
            via: "Edit".into(),
            failed: true,
            error: Some("not unique".into()),
        };
        let hooked = [session("claude-code"), read.clone(), failed.clone()];
        append(&mut conn, "hook", &hooked).unwrap();
        let reads = |conn: &Connection| repo_activity(conn, "/r").unwrap().files["a.rs"].reads;
        assert_eq!(reads(&conn), 1);
        assert_eq!(failed_edits(&conn, "/r").unwrap()["a.rs"], 1);
        replace_sessions(
            &mut conn,
            "transcript",
            &[session("claude-code"), read, failed],
        )
        .unwrap();
        assert_eq!(failed_edits(&conn, "/r").unwrap()["a.rs"], 1);
        assert_eq!(export(&conn, None, Some("hook")).unwrap().len(), 1);
        // Hook calls that arrive after the session was mined add nothing of those kinds.
        append(&mut conn, "hook", &hooked[1..]).unwrap();
        assert_eq!(export(&conn, None, Some("hook")).unwrap().len(), 1);
        assert_eq!(failed_edits(&conn, "/r").unwrap()["a.rs"], 1);
        let activity = repo_activity(&conn, "/r").unwrap();
        assert_eq!(activity.files["a.rs"].reads, 1);
        assert_eq!(activity.files["a.rs"].read_bytes, 10);
        assert_eq!(activity.sessions, 1);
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
            at: None,
            agent: None,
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
    fn a_version_8_database_gains_the_omitted_column_and_the_repo_index() {
        let path = temp_db("v8");
        {
            let conn = Connection::open(&path).unwrap();
            // A version 8 table: no `omitted`, no index by repo.
            conn.execute_batch(
                &SCHEMA
                    .replace(",\n    omitted INTEGER", "")
                    .replace("CREATE INDEX IF NOT EXISTS events_repo ON events (repo, kind) WHERE repo IS NOT NULL;", ""),
            )
            .unwrap();
            conn.execute_batch(VIEWS).unwrap();
            conn.execute(
                "INSERT INTO events (source, session, kind, task, changed) VALUES ('hook', 'old', 'task_end', 0, '[\"a\"]')",
                [],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 8).unwrap();
        }
        let index = |conn: &Connection| -> i64 {
            conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'events_repo'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(index(&Connection::open(&path).unwrap()), 0);
        let mut conn = open(&path, Duration::from_millis(200)).unwrap();
        assert_eq!(index(&conn), 1);
        let end = |session: &str, omitted| Event::TaskEnd {
            session: session.into(),
            task: 1,
            repo: Some("/r".into()),
            commit: None,
            changed: vec!["b".into()],
            omitted,
            lines: vec![],
        };
        append(&mut conn, "hook", &[end("new", 4_000)]).unwrap();
        let all = export(&conn, None, None).unwrap();
        // The old record reads back with nothing omitted, the new one with its count.
        assert_eq!(all.len(), 2);
        assert!(matches!(&all[0], Event::TaskEnd { omitted: 0, .. }));
        assert_eq!(all[1], end("new", 4_000));
        // An older fp (layout 8, min_writer 8) still writes to this database: its insert
        // names no `omitted`, and the record reads back with none omitted.
        conn.execute(
            "INSERT INTO events (source, session, kind, task, commit_sha, changed)
             VALUES ('hook', 'older', 'task_end', 2, NULL, '[\"c\"]')",
            [],
        )
        .unwrap();
        let all = export(&conn, Some("older"), None).unwrap();
        assert!(matches!(&all[0], Event::TaskEnd { omitted: 0, changed, .. } if changed == &["c"]));
        // A query by repo uses the index.
        let plan: String = conn
            .query_row(
                "EXPLAIN QUERY PLAN SELECT * FROM events WHERE repo = '/r' AND kind = 'task_end'",
                [],
                |r| r.get(3),
            )
            .unwrap();
        assert!(plan.contains("events_repo"), "{plan}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn tokens_cost_round_trips_and_version_7_migrates() {
        let path = temp_db("tokens-cost");
        {
            let conn = Connection::open(&path).unwrap();
            // A version 7 table: no cost columns.
            conn.execute_batch(
                &SCHEMA
                    .replace(",\n    cost REAL", "")
                    .replace(",\n    cost_from_provider INTEGER", ""),
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 7).unwrap();
        }
        let mut conn = open(&path, Duration::from_millis(200)).unwrap();
        let tokens = vec![
            Event::Tokens {
                at: None,
                session: "s".into(),
                task: 0,
                input: 10,
                cache_read: 2,
                cache_write: 0,
                output: 5,
                model: Some("opencode-go/deepseek-v4.1-flash".into()),
                cost: Some(0.0123),
                cost_from_provider: Some(true),
                agent: None,
                purpose: None,
            },
            Event::Tokens {
                at: None,
                session: "s".into(),
                task: 0,
                input: 1,
                cache_read: 0,
                cache_write: 0,
                output: 1,
                model: Some("opencode-go/deepseek-v4.1-flash".into()),
                cost: Some(0.5),
                cost_from_provider: Some(false),
                agent: None,
                purpose: None,
            },
            Event::Tokens {
                at: None,
                session: "s".into(),
                task: 0,
                input: 1,
                cache_read: 0,
                cache_write: 0,
                output: 1,
                model: None,
                cost: None,
                cost_from_provider: None,
                agent: None,
                purpose: None,
            },
        ];
        append(&mut conn, "transcript", &tokens).unwrap();
        assert_eq!(export(&conn, None, None).unwrap(), tokens);
        let rows: Vec<(Option<f64>, Option<bool>)> = conn
            .prepare("SELECT cost, cost_from_provider FROM tokens ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            rows,
            [
                (Some(0.0123), Some(true)),
                (Some(0.5), Some(false)),
                (None, None)
            ]
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn purpose_tokens_round_trip_version_9_migrates_and_turns_skip_them() {
        let path = temp_db("purpose");
        {
            let conn = Connection::open(&path).unwrap();
            // A version 9 table: no purpose column.
            conn.execute_batch(&SCHEMA.replace(",\n    purpose TEXT", ""))
                .unwrap();
            conn.pragma_update(None, "user_version", 9).unwrap();
        }
        let mut conn = open(&path, Duration::from_millis(200)).unwrap();
        let token = |purpose: Option<&str>, output: u64| Event::Tokens {
            at: None,
            session: "s".into(),
            task: 0,
            input: 1,
            cache_read: 2,
            cache_write: 3,
            output,
            model: Some("p/m".into()),
            cost: None,
            cost_from_provider: None,
            agent: None,
            purpose: purpose.map(str::to_owned),
        };
        let events = vec![
            Event::Session {
                version: crate::events::EVENTS_VERSION,
                session: "s".into(),
                harness: "pi".into(),
                repo: Some("/r".into()),
                commit: None,
                dirty: None,
                model: Some("p/m".into()),
                at: None,
            },
            Event::Task {
                session: "s".into(),
                task: 0,
                at: None,
                commit: None,
            },
            Event::Edit {
                at: None,
                agent: None,
                session: "s".into(),
                task: 0,
                repo: None,
                path: "a.rs".into(),
                via: "Edit".into(),
                start_line: None,
                end_line: None,
                failed: false,
                error: None,
            },
            token(None, 10),
            token(Some("compaction"), 20),
            token(Some("branch_summary"), 30),
            token(Some("cache_warm"), 40),
        ];
        append(&mut conn, "transcript", &events).unwrap();
        assert_eq!(export(&conn, None, None).unwrap(), events);
        let seen: Vec<(Option<String>, Option<i64>)> = conn
            .prepare("SELECT purpose, output FROM tokens ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            seen,
            [
                (None, Some(10)),
                (Some("compaction".into()), Some(20)),
                (Some("branch_summary".into()), Some(30)),
                (Some("cache_warm".into()), Some(40)),
            ]
        );
        // A task's turns are its replies: a record with a purpose isn't one.
        let tasks = task_activity(&conn, "/r").unwrap();
        assert_eq!(tasks[0].turns, 1);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn failed_edits_upgrade_and_stay_out_of_changed_and_activity() {
        let path = temp_db("failed-edits");
        {
            let conn = Connection::open(&path).unwrap();
            // Version 6 has neither failed nor error.
            conn.execute_batch(
                &SCHEMA
                    .replace(",\n    failed INTEGER", "")
                    .replace(",\n    error TEXT", ""),
            )
            .unwrap();
            conn.execute_batch(VIEWS).unwrap();
            conn.pragma_update(None, "user_version", 6).unwrap();
        }
        let mut conn = open(&path, Duration::from_millis(200)).unwrap();
        let session = Event::Session {
            version: crate::events::EVENTS_VERSION,
            session: "s".into(),
            harness: "claude-code".into(),
            repo: Some("/r".into()),
            commit: None,
            dirty: None,
            model: None,
            at: None,
        };
        let ok = Event::Edit {
            at: None,
            agent: None,
            session: "s".into(),
            task: 0,
            repo: Some("/r".into()),
            path: "a.rs".into(),
            via: "Edit".into(),
            start_line: Some(1),
            end_line: Some(1),
            failed: false,
            error: None,
        };
        let failed = Event::Edit {
            at: None,
            agent: None,
            session: "s".into(),
            task: 0,
            repo: Some("/r".into()),
            path: "b.rs".into(),
            via: "Edit".into(),
            start_line: None,
            end_line: None,
            failed: true,
            error: Some("not unique".into()),
        };
        let other = Event::Edit {
            at: None,
            agent: None,
            session: "t".into(),
            task: 0,
            repo: Some("/other".into()),
            path: "a.rs".into(),
            via: "Edit".into(),
            start_line: None,
            end_line: None,
            failed: true,
            error: Some("not unique".into()),
        };
        let other_session = Event::Session {
            version: crate::events::EVENTS_VERSION,
            session: "t".into(),
            harness: "claude-code".into(),
            repo: Some("/other".into()),
            commit: None,
            dirty: None,
            model: None,
            at: None,
        };
        append(
            &mut conn,
            "hook",
            &[
                session.clone(),
                ok.clone(),
                failed.clone(),
                other_session,
                other,
            ],
        )
        .unwrap();
        assert_eq!(export(&conn, None, None).unwrap().len(), 5);
        let via: Vec<(String, Option<bool>, Option<String>)> = conn
            .prepare("SELECT path, failed, error FROM edits ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            via,
            [
                ("a.rs".into(), Some(false), None),
                ("b.rs".into(), Some(true), Some("not unique".into())),
                ("a.rs".into(), Some(true), Some("not unique".into())),
            ]
        );
        assert_eq!(
            failed_edits(&conn, "/r").unwrap(),
            [("b.rs".to_string(), 1)].into()
        );
        assert_eq!(
            failed_edits(&conn, "/other").unwrap(),
            [("a.rs".to_string(), 1)].into()
        );
        assert_eq!(
            failed_edits(&conn, "/none").unwrap(),
            std::collections::HashMap::new()
        );
        assert_eq!(repo_roots(&conn).unwrap(), ["/other", "/r"]);
        let activity = repo_activity(&conn, "/r").unwrap();
        assert_eq!(activity.files.len(), 1);
        assert!(activity.files.contains_key("a.rs"));
        assert!(!activity.files.contains_key("b.rs"));
        assert_eq!(editing_tasks(&conn, "/r").unwrap().len(), 1);
        // a.rs is edited by a task; b.rs's failed attempt is not a changed file.
        let tasks = task_activity(&conn, "/r").unwrap();
        assert_eq!(tasks[0].edited, ["a.rs".to_string()]);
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
            omitted: 0,
            lines: vec![crate::events::ChangedLines {
                path: "a.rs".into(),
                old: vec![(3, 2)],
                new: vec![(3, 1)],
            }],
        };
        let check = Event::Check {
            at: None,
            session: "s".into(),
            task: 0,
            check: "test".into(),
            program: "cargo".into(),
            passed: false,
        };
        let checkout = Event::Checkout {
            agent: None,
            at: None,
            session: "s".into(),
            task: 0,
            repo: Some("/r/other".into()),
            root: "/w/topic".into(),
            branch: Some("agent/x-topic".into()),
            commit: Some("abc".into()),
        };
        append(
            &mut conn,
            "hook",
            &[end.clone(), check.clone(), checkout.clone()],
        )
        .unwrap();
        assert_eq!(export(&conn, None, None).unwrap(), [end, check, checkout]);
        let branch: String = conn
            .query_row("SELECT branch FROM checkouts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(branch, "agent/x-topic");
        let failed: i64 = conn
            .query_row("SELECT COUNT(*) FROM checks WHERE passed = 0", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(failed, 1);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn focus_pairs_changed_and_read_lines_per_task() {
        let path = temp_db("focus");
        let mut conn = open(&path, Duration::from_millis(200)).unwrap();
        let events = crate::events::parse(
            r#"{"kind":"session","version":1,"session":"s","harness":"x","repo":"/r"}
{"kind":"read","session":"s","task":0,"path":"a.rs","start_line":10,"end_line":20,"via":"sed"}
{"kind":"read","session":"s","task":0,"path":"a.rs","start_line":1,"end_line":90,"via":"rg"}
{"kind":"read","session":"s","task":1,"path":"b.rs","start_line":1,"end_line":5,"via":"sed"}
{"kind":"task_end","session":"s","task":0,"changed":["a.rs"],"lines":[{"path":"a.rs","old":[[12,2],[40,0]],"new":[[12,1],[39,3]]}]}
"#,
        )
        .unwrap();
        append(&mut conn, "hook", &events).unwrap();
        let a = repo_activity(&conn, "/r").unwrap();
        // a.rs: changed lines 12-13 and 40; the ranged read only (search hits aren't reads
        // of a range). b.rs was read but not changed: no focus.
        assert_eq!(
            a.focus["a.rs"],
            [TaskFocus {
                changed: vec![(12, 13), (40, 40)],
                read: vec![(10, 20)],
            }]
        );
        assert!(!a.focus.contains_key("b.rs"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn changed_lines_near_the_top_of_the_number_range_do_not_overflow() {
        let path = temp_db("focus-overflow");
        let mut conn = open(&path, Duration::from_millis(200)).unwrap();
        let json = format!(
            r#"{{"kind":"session","version":1,"session":"s","harness":"x","repo":"/r"}}
{{"kind":"task_end","session":"s","task":0,"changed":["a.rs"],"lines":[{{"path":"a.rs","old":[[{big},1]],"new":[[1,1]]}}]}}
"#,
            big = usize::MAX
        );
        let events = crate::events::parse(&json).unwrap();
        append(&mut conn, "hook", &events).unwrap();
        let a = repo_activity(&conn, "/r").unwrap();
        assert_eq!(
            a.focus["a.rs"],
            [TaskFocus {
                changed: vec![(usize::MAX, usize::MAX)],
                read: vec![],
            }]
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn export_one_model() {
        let path = temp_db("model");
        let mut conn = open(&path, Duration::from_millis(200)).unwrap();
        let events = crate::events::parse(
            r#"{"kind":"session","version":1,"session":"s1","harness":"x","model":"claude-sonnet-5-5"}
{"kind":"task","session":"s1","task":0}
{"kind":"session","version":1,"session":"s2","harness":"x","model":"deepseek-chat"}
{"kind":"task","session":"s2","task":0}
"#,
        )
        .unwrap();
        append(&mut conn, "runs", &events).unwrap();
        let sonnet = export_model(&conn, None, None, Some("sonnet")).unwrap();
        assert_eq!(sonnet.len(), 2);
        assert!(sonnet.iter().all(|e| e.session() == "s1"));
        assert_eq!(export_model(&conn, None, None, None).unwrap().len(), 4);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn reads_again_of_lines_already_read() {
        let path = temp_db("rereads");
        let mut conn = open(&path, Duration::from_millis(200)).unwrap();
        let jsonl = r#"{"kind":"session","version":3,"session":"s","harness":"claude-code","repo":"/r"}
{"kind":"read","session":"s","task":1,"path":"a.rs","start_line":1,"end_line":10,"bytes":100,"via":"Read"}
{"kind":"read","session":"s","task":1,"path":"a.rs","start_line":30,"end_line":40,"bytes":10,"via":"Read"}
{"kind":"read","session":"s","task":1,"path":"a.rs","start_line":5,"end_line":20,"bytes":7,"via":"Read"}
{"kind":"read","session":"s","task":1,"path":"a.rs","bytes":1000,"via":"cat"}
{"kind":"read","session":"s","task":2,"path":"a.rs","start_line":1,"end_line":10,"bytes":100,"via":"Read"}
{"kind":"edit","session":"s","task":1,"path":"a.rs","via":"Edit"}
"#;
        append(&mut conn, "t", &crate::events::parse(jsonl).unwrap()).unwrap();
        let again = rereads(&conn, "/r").unwrap();
        // 5-20 overlaps 1-10, and a whole-file read overlaps everything; 30-40 is new, and
        // task 2's first read of the file is its first.
        assert_eq!(again.get(&("s".into(), 1, "a.rs".into())), Some(&1007));
        assert_eq!(again.get(&("s".into(), 2, "a.rs".into())), None);
        let tasks = editing_tasks(&conn, "/r").unwrap();
        assert_eq!(tasks[0].reread_bytes, 1007);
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

    /// Records from a hook that named the checkout's whole uncommitted diff at every task end:
    /// d.rs, dirty all along, counts for no task; a.rs counts for the task that edited it,
    /// not for the ones after that still name it; n.rs counts for the one task that names it.
    #[test]
    fn a_file_left_dirty_counts_only_for_the_task_that_changed_it() {
        let path = temp_db("stale");
        let mut conn = open(&path, Duration::from_millis(200)).unwrap();
        let lines = r#"[{"path":"d.rs","old":[[1,1]],"new":[[1,1]]},{"path":"a.rs","old":[[5,1]],"new":[[5,1]]}]"#;
        let mut jsonl = String::from(
            r#"{"kind":"session","version":1,"session":"s","harness":"claude-code","repo":"/r"}
{"kind":"edit","session":"s","task":1,"path":"a.rs","via":"Edit","start_line":5,"end_line":5}
"#,
        );
        for (task, changed) in [
            (0, r#"["d.rs"]"#),
            (1, r#"["a.rs","d.rs"]"#),
            (2, r#"["a.rs","d.rs","n.rs"]"#),
            (3, r#"["a.rs","d.rs"]"#),
        ] {
            jsonl.push_str(&format!(
                r#"{{"kind":"task_end","session":"s","task":{task},"changed":{changed},"lines":{lines}}}"#
            ));
            jsonl.push('\n');
        }
        append(&mut conn, "hook", &crate::events::parse(&jsonl).unwrap()).unwrap();
        // The same task ends from a hook that records each task's own changes count as named.
        let exact = jsonl
            .replace(r#""version":1"#, r#""version":2"#)
            .replace(r#""repo":"/r""#, r#""repo":"/x""#);
        append(&mut conn, "hook2", &crate::events::parse(&exact).unwrap()).unwrap();
        let x = repo_activity(&conn, "/x").unwrap();
        assert_eq!(x.files["d.rs"].edited_in, 4);
        let a = repo_activity(&conn, "/r").unwrap();
        let edited = |p: &str| a.files.get(p).map_or(0, |f| f.edited_in);
        assert_eq!((edited("d.rs"), edited("a.rs"), edited("n.rs")), (0, 1, 1));
        // Changed lines too: only task 1's in a.rs, none in d.rs.
        assert!(!a.focus.contains_key("d.rs"));
        assert_eq!(a.focus["a.rs"].len(), 1);
        let tasks = task_activity(&conn, "/r").unwrap();
        let named: Vec<(i64, Vec<String>)> =
            tasks.into_iter().map(|t| (t.task, t.edited)).collect();
        assert_eq!(
            named,
            [(1, vec!["a.rs".to_owned()]), (2, vec!["n.rs".to_owned()])]
        );
        assert_eq!(editing_tasks(&conn, "/r").unwrap().len(), 2);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_newer_layout_is_refused() {
        let path = temp_db("version");
        {
            let conn = open(&path, Duration::from_millis(200)).unwrap();
            conn.pragma_update(None, "user_version", 99).unwrap();
            conn.execute("UPDATE layout SET min_writer = 99", [])
                .unwrap();
        }
        assert!(open(&path, Duration::from_millis(200)).is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_read_only_open_leaves_the_layout_alone() {
        let path = temp_db("readonly");
        {
            let conn = open(&path, Duration::from_millis(200)).unwrap();
            conn.pragma_update(None, "user_version", 10).unwrap();
        }
        let conn = open_read(&path, Duration::from_millis(200)).unwrap();
        let v: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v, 10);
        drop(conn);
        // An older layout is refused, not upgraded.
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "user_version", 6).unwrap();
        }
        assert!(open_read(&path, Duration::from_millis(200)).is_err());
        let conn = Connection::open(&path).unwrap();
        let v: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v, 6);
        assert!(open_read(&path.with_extension("none"), Duration::from_millis(200)).is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn an_older_writer_may_write_where_a_newer_layout_only_added_columns() {
        let path = temp_db("older-writer");
        {
            let conn = open(&path, Duration::from_millis(200)).unwrap();
            conn.execute_batch("ALTER TABLE events ADD COLUMN extra TEXT;")
                .unwrap();
            conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
                .unwrap();
        }
        let mut conn = open(&path, Duration::from_millis(200)).unwrap();
        let event = Event::Task {
            session: "s".into(),
            task: 1,
            at: None,
            commit: None,
        };
        append(&mut conn, "hook", &[event]).unwrap();
        let v: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v, SCHEMA_VERSION + 1);
        drop(conn);
        // A change an older writer would get wrong: the layout names who may write.
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute("UPDATE layout SET min_writer = ?1", [SCHEMA_VERSION + 1])
                .unwrap();
        }
        let err = open(&path, Duration::from_millis(200)).unwrap_err();
        assert!(err.to_string().contains("only fp"), "{err}");
        let _ = std::fs::remove_file(&path);
    }
}
