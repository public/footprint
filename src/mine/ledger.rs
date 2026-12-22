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
//!
//! Reading is line by line, and a copy whose size and mtime are unchanged since it was last
//! judged is not read at all: the ledger also remembers, by path, the size and mtime of the
//! copies it has seen. A modified copy is judged again by streaming its complete lines through
//! SHA-256.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// A transcript's complete lines, read once. Kept for callers that already hold the smallest
/// copies in memory; `mine sessions` streams with `decide` and `Ready` instead.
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
        hex(&Sha256::digest(&self.data[..end]))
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

/// A file's size and modification time, as recorded in the ledger to skip it unread.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    pub size: u64,
    pub mtime: i64,
}

/// A streamed copy's complete-line fingerprint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scan {
    pub lines: usize,
    pub bytes: usize,
    /// SHA-256 of every complete line.
    pub hash: String,
    /// SHA-256 of the first `prefix_lines` complete lines.
    pub prefix: String,
}

/// The complete lines of `path`, hashed without holding more than one line at a time.
/// `prefix_lines` chooses how many leading lines `Scan::prefix` hashes.
pub fn scan(path: &Path, prefix_lines: usize) -> Result<Scan> {
    let file = File::open(path).with_context(|| format!("reading {}", path.display()))?;
    let mut reader = BufReader::new(file);
    let (mut all, mut prefix) = (Sha256::new(), Sha256::new());
    let (mut lines, mut bytes) = (0usize, 0usize);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = reader
            .read_until(b'\n', &mut buf)
            .with_context(|| format!("reading {}", path.display()))?;
        if n == 0 {
            break;
        }
        if buf.last() != Some(&b'\n') {
            break;
        }
        lines += 1;
        bytes += n;
        all.update(&buf);
        if lines <= prefix_lines {
            prefix.update(&buf);
        }
    }
    Ok(Scan {
        lines,
        bytes,
        hash: hex(&all.finalize()),
        prefix: hex(&prefix.finalize()),
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `path`'s size and modification time.
pub fn stamp(path: &Path) -> Result<Stamp> {
    let meta = std::fs::metadata(path).with_context(|| format!("reading {}", path.display()))?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos().min(i64::MAX as u128) as i64)
        .unwrap_or(0);
    Ok(Stamp {
        size: meta.len(),
        mtime,
    })
}

fn path_key(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum CopyState {
    /// This copy has what the ledger holds.
    Current,
    /// This copy is shorter than what the ledger holds.
    Older,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct CopyMeta {
    size: u64,
    mtime: i64,
    state: CopyState,
}

#[derive(Clone, Debug)]
struct MinedRow {
    lines: usize,
    hash: String,
    copies: BTreeMap<String, CopyMeta>,
}

/// A copy judged worth mining, with the complete-line fingerprint and the copy metadata to
/// record in the same transaction as its events.
#[derive(Clone, Debug)]
pub struct Ready {
    scan: Scan,
    stamp: Stamp,
    copies: String,
}

impl Ready {
    /// Whether the file still starts with the copy judged: without a read when its size and
    /// mtime haven't changed, else by streaming its leading complete lines again.
    pub fn still_whole(&self, path: &Path) -> Result<bool> {
        if stamp(path)? == self.stamp {
            return Ok(true);
        }
        let now = scan(path, self.scan.lines)?;
        Ok(now.lines >= self.scan.lines && now.prefix == self.scan.hash)
    }
}

/// What the ledger says about a transcript: mine this copy, or leave it with its verdict.
#[derive(Clone, Debug)]
pub enum Decision {
    Mine(Ready),
    Left(Verdict),
}

/// Judge `transcript` against the ledger, without reading its content when its path, size and
/// mtime were already seen. `remine` ignores what was mined before and always returns a copy
/// to mine.
pub fn decide(
    conn: &Connection,
    source: &str,
    session: &str,
    transcript: &Path,
    remine: bool,
) -> Result<Decision> {
    ensure(conn)?;
    let current = stamp(transcript)?;
    let key = path_key(transcript);
    let existing = if remine {
        None
    } else {
        lookup(conn, source, session)?
    };
    if let Some(verdict) = seen_verdict(existing.as_ref(), &key, current) {
        return Ok(Decision::Left(verdict));
    }
    let prefix_lines = existing.as_ref().map_or(0, |row| row.lines);
    let scanned = scan(transcript, prefix_lines)?;
    let verdict = verdict_of(existing.as_ref(), &scanned);
    let mut copies = existing
        .as_ref()
        .map(|row| row.copies.clone())
        .unwrap_or_default();
    let current_meta = CopyMeta {
        size: current.size,
        mtime: current.mtime,
        state: CopyState::Current,
    };
    match verdict {
        Verdict::New => {
            copies.clear();
            copies.insert(key, current_meta);
            Ok(Decision::Mine(ready(scanned, current, copies)))
        }
        Verdict::Extends => {
            for seen in copies.values_mut() {
                seen.state = CopyState::Older;
            }
            copies.insert(key, current_meta);
            Ok(Decision::Mine(ready(scanned, current, copies)))
        }
        Verdict::Unchanged => {
            copies.insert(key, current_meta);
            save_copies(conn, source, session, &copies)?;
            Ok(Decision::Left(Verdict::Unchanged))
        }
        Verdict::Older => {
            copies.insert(
                key,
                CopyMeta {
                    state: CopyState::Older,
                    ..current_meta
                },
            );
            save_copies(conn, source, session, &copies)?;
            Ok(Decision::Left(Verdict::Older))
        }
        Verdict::Diverged => Ok(Decision::Left(Verdict::Diverged)),
    }
}

/// Judge a transcript for plain `--into-db` mining, where a changed transcript replaces what
/// was mined rather than being compared as a copy of a session: an unchanged path, size and
/// mtime is skipped unread, and a modified file whose content hashes the same is skipped too.
/// Any other content is mined and replaces the session's rows.
pub fn decide_replace(
    conn: &Connection,
    source: &str,
    session: &str,
    transcript: &Path,
) -> Result<Decision> {
    ensure(conn)?;
    let current = stamp(transcript)?;
    let key = path_key(transcript);
    let existing = lookup(conn, source, session)?;
    if let Some(row) = &existing
        && let Some(seen) = row.copies.get(&key)
        && seen.size == current.size
        && seen.mtime == current.mtime
        && seen.state == CopyState::Current
    {
        return Ok(Decision::Left(Verdict::Unchanged));
    }
    let scanned = scan(transcript, 0)?;
    let unchanged = existing
        .as_ref()
        .is_some_and(|row| row.lines == scanned.lines && row.hash == scanned.hash);
    let mut copies = BTreeMap::new();
    copies.insert(
        key,
        CopyMeta {
            size: current.size,
            mtime: current.mtime,
            state: CopyState::Current,
        },
    );
    if unchanged {
        save_copies(conn, source, session, &copies)?;
        Ok(Decision::Left(Verdict::Unchanged))
    } else {
        Ok(Decision::Mine(ready(scanned, current, copies)))
    }
}

/// How `scanned` relates to what the ledger holds for the session.
fn verdict_of(existing: Option<&MinedRow>, scanned: &Scan) -> Verdict {
    let Some(row) = existing else {
        return Verdict::New;
    };
    match scanned.lines.cmp(&row.lines) {
        std::cmp::Ordering::Less => Verdict::Older,
        std::cmp::Ordering::Equal if scanned.prefix == row.hash => Verdict::Unchanged,
        std::cmp::Ordering::Greater if scanned.prefix == row.hash => Verdict::Extends,
        _ => Verdict::Diverged,
    }
}

/// The verdict for a copy whose path, size and mtime the ledger already recorded.
fn seen_verdict(existing: Option<&MinedRow>, key: &str, current: Stamp) -> Option<Verdict> {
    let seen = existing?.copies.get(key)?;
    if seen.size != current.size || seen.mtime != current.mtime {
        return None;
    }
    Some(match seen.state {
        CopyState::Current => Verdict::Unchanged,
        CopyState::Older => Verdict::Older,
    })
}

fn ready(scanned: Scan, stamp: Stamp, copies: BTreeMap<String, CopyMeta>) -> Ready {
    Ready {
        scan: scanned,
        stamp,
        copies: serde_json::to_string(&copies).unwrap_or_else(|_| "{}".into()),
    }
}

/// Record that the ready copy was mined: in the transaction that replaces the session's rows.
/// The run that first held the session is kept when a longer copy replaces it.
pub fn record_ready(
    conn: &Connection,
    source: &str,
    session: &str,
    first_run: Option<&str>,
    ready: &Ready,
) -> Result<()> {
    write_record(
        conn,
        source,
        session,
        first_run,
        ready.scan.lines,
        ready.scan.bytes,
        &ready.scan.hash,
        &ready.copies,
    )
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
    write_record(
        tx,
        source,
        session,
        first_run,
        copy.lines(),
        copy.bytes(),
        &copy.prefix_hash(copy.lines()),
        "{}",
    )
}

#[allow(clippy::too_many_arguments)]
fn write_record(
    conn: &Connection,
    source: &str,
    session: &str,
    first_run: Option<&str>,
    lines: usize,
    bytes: usize,
    hash: &str,
    copies: &str,
) -> Result<()> {
    ensure(conn)?;
    conn.execute(
        "INSERT INTO mined
            (source, session, first_run, lines, bytes, prefix_sha256, mined_at, copies)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, datetime('now'), ?7)
         ON CONFLICT (source, session) DO UPDATE SET
             lines = excluded.lines, bytes = excluded.bytes,
             prefix_sha256 = excluded.prefix_sha256, mined_at = excluded.mined_at,
             copies = excluded.copies",
        params![
            source,
            session,
            first_run,
            lines as i64,
            bytes as i64,
            hash,
            copies
        ],
    )?;
    Ok(())
}

fn lookup(conn: &Connection, source: &str, session: &str) -> Result<Option<MinedRow>> {
    let row: Option<(i64, String, String)> = conn
        .query_row(
            "SELECT lines, prefix_sha256, copies FROM mined WHERE source = ?1 AND session = ?2",
            params![source, session],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(row.map(|(lines, hash, copies)| MinedRow {
        lines: usize::try_from(lines).unwrap_or(0),
        hash,
        copies: serde_json::from_str(&copies).unwrap_or_default(),
    }))
}

fn save_copies(
    conn: &Connection,
    source: &str,
    session: &str,
    copies: &BTreeMap<String, CopyMeta>,
) -> Result<()> {
    let json = serde_json::to_string(copies).unwrap_or_else(|_| "{}".into());
    conn.execute(
        "UPDATE mined SET copies = ?1 WHERE source = ?2 AND session = ?3",
        params![json, source, session],
    )?;
    Ok(())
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
            copies TEXT NOT NULL DEFAULT '{}',
            PRIMARY KEY (source, session)
        )",
    )?;
    let has_copies: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('mined') WHERE name = 'copies')",
        [],
        |r| r.get(0),
    )?;
    if !has_copies {
        conn.execute(
            "ALTER TABLE mined ADD COLUMN copies TEXT NOT NULL DEFAULT '{}'",
            [],
        )?;
    }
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
