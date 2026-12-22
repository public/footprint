//! Which sessions have been mined, and how far: the table `mined` of the database, so a
//! session counts once however many copies of its transcript turn up (an agent that sleeps and
//! wakes has the same session file in each run's state, each possibly longer; see
//! docs/data-loop.md, section 2).
//!
//! A copy is judged by its complete lines (a last line without its newline is a write in
//! progress and is left for the next, longer copy): the ledger holds how many lines were mined
//! and their SHA-256. A copy that extends what was mined replaces the session's rows; one that
//! equals it changes nothing; a shorter one is older and is skipped; one whose first lines
//! differ is a conflict, kept apart and never merged.

use std::path::Path;

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

/// A transcript's complete lines, read once.
pub struct Copy {
    data: Vec<u8>,
    /// The end of each line in `data`, newline included.
    ends: Vec<usize>,
}

impl Copy {
    pub fn read(path: &Path) -> Result<Copy> {
        Ok(Copy::from_bytes(std::fs::read(path)?))
    }

    pub fn from_bytes(mut data: Vec<u8>) -> Copy {
        data.truncate(data.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1));
        let ends = data
            .iter()
            .enumerate()
            .filter(|(_, b)| **b == b'\n')
            .map(|(i, _)| i + 1)
            .collect();
        Copy { data, ends }
    }

    pub fn lines(&self) -> usize {
        self.ends.len()
    }

    pub fn bytes(&self) -> usize {
        self.data.len()
    }

    /// The SHA-256 of the first `n` lines.
    pub fn prefix_hash(&self, n: usize) -> String {
        let end = if n == 0 { 0 } else { self.ends[n - 1] };
        Sha256::digest(&self.data[..end])
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

/// What to do with a copy of a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Not mined before.
    New,
    /// Longer than what was mined, and starts with it.
    Extends,
    /// What was mined, line for line.
    Unchanged,
    /// Shorter than what was mined: an older copy.
    Older,
    /// The same session id with different content.
    Diverged,
}

pub fn judge(conn: &Connection, source: &str, session: &str, copy: &Copy) -> Result<Verdict> {
    ensure(conn)?;
    let mined: Option<(i64, String)> = conn
        .query_row(
            "SELECT lines, prefix_sha256 FROM mined WHERE source = ?1 AND session = ?2",
            params![source, session],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((lines, hash)) = mined else {
        return Ok(Verdict::New);
    };
    let lines = usize::try_from(lines).unwrap_or(0);
    Ok(match copy.lines().cmp(&lines) {
        std::cmp::Ordering::Less => Verdict::Older,
        std::cmp::Ordering::Equal if copy.prefix_hash(lines) == hash => Verdict::Unchanged,
        std::cmp::Ordering::Greater if copy.prefix_hash(lines) == hash => Verdict::Extends,
        _ => Verdict::Diverged,
    })
}

/// Record that `copy` was mined: in the transaction that replaces the session's rows. The run
/// that first held the session is kept when a longer copy replaces it.
pub fn record(
    tx: &rusqlite::Transaction<'_>,
    source: &str,
    session: &str,
    first_run: Option<&str>,
    copy: &Copy,
) -> Result<()> {
    ensure(tx)?;
    tx.execute(
        "INSERT INTO mined (source, session, first_run, lines, bytes, prefix_sha256, mined_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, datetime('now'))
         ON CONFLICT (source, session) DO UPDATE SET
             lines = excluded.lines, bytes = excluded.bytes,
             prefix_sha256 = excluded.prefix_sha256, mined_at = excluded.mined_at",
        params![
            source,
            session,
            first_run,
            copy.lines() as i64,
            copy.bytes() as i64,
            copy.prefix_hash(copy.lines())
        ],
    )?;
    Ok(())
}

/// The run directory a transcript came from: the name above its `state/`
/// (`runs/<run>/state/pi/sessions/...`).
pub fn run_of(path: &Path) -> Option<String> {
    let parts: Vec<_> = path.components().collect();
    let i = parts.iter().rposition(|c| c.as_os_str() == "state")?;
    parts
        .get(i.checked_sub(1)?)
        .and_then(|c| c.as_os_str().to_str())
        .map(str::to_owned)
}

fn ensure(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS mined (
            source TEXT NOT NULL,
            session TEXT NOT NULL,
            first_run TEXT,
            lines INTEGER NOT NULL,
            bytes INTEGER NOT NULL,
            prefix_sha256 TEXT NOT NULL,
            mined_at TEXT NOT NULL,
            PRIMARY KEY (source, session)
        )",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy(lines: &[&str]) -> Copy {
        Copy::from_bytes(
            lines
                .iter()
                .map(|l| format!("{l}\n"))
                .collect::<String>()
                .into_bytes(),
        )
    }

    fn store(conn: &mut Connection, run: &str, c: &Copy) {
        let tx = conn.transaction().unwrap();
        record(&tx, "box", "s", Some(run), c).unwrap();
        tx.commit().unwrap();
    }

    #[test]
    fn a_partial_last_line_is_not_counted() {
        let c = Copy::from_bytes(b"a\nb\nc".to_vec());
        assert_eq!(c.lines(), 2);
        assert_eq!(c.bytes(), 4);
        assert_eq!(c.prefix_hash(2), copy(&["a", "b"]).prefix_hash(2));
    }

    #[test]
    fn identical_grown_older_and_diverged_copies() {
        let mut conn = Connection::open_in_memory().unwrap();
        let v1 = copy(&["h", "a"]);
        assert_eq!(judge(&conn, "box", "s", &v1).unwrap(), Verdict::New);
        store(&mut conn, "run_1", &v1);
        assert_eq!(judge(&conn, "box", "s", &v1).unwrap(), Verdict::Unchanged);
        // Another source's session of that name is a different session.
        assert_eq!(judge(&conn, "other", "s", &v1).unwrap(), Verdict::New);

        let grown = copy(&["h", "a", "b"]);
        assert_eq!(judge(&conn, "box", "s", &grown).unwrap(), Verdict::Extends);
        store(&mut conn, "run_2", &grown);
        assert_eq!(judge(&conn, "box", "s", &v1).unwrap(), Verdict::Older);

        assert_eq!(
            judge(&conn, "box", "s", &copy(&["h", "x", "b"])).unwrap(),
            Verdict::Diverged
        );
        assert_eq!(
            judge(&conn, "box", "s", &copy(&["h", "x", "b", "c"])).unwrap(),
            Verdict::Diverged
        );
        // A grown copy keeps the run that first held the session.
        let first: String = conn
            .query_row("SELECT first_run FROM mined", [], |r| r.get(0))
            .unwrap();
        assert_eq!(first, "run_1");
    }

    #[test]
    fn the_run_is_named_above_state() {
        let p = Path::new("/var/lib/wicket/runs/run_01x/state/pi/sessions/--w--/t_s.jsonl");
        assert_eq!(run_of(p).as_deref(), Some("run_01x"));
        assert_eq!(run_of(Path::new("/tmp/x.jsonl")), None);
    }
}
