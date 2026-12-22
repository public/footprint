//! The per-repository summary of what agents did, for boxes that have no database
//! (`fp activity export`; docs/data-loop.md, section 4): per file, counts only, over a rolling
//! window of days. No contents, arguments, patterns, errors, session ids or models.

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use rusqlite::Connection;
use serde::Serialize;

use crate::db::IN_REPO;

/// The summary's format name and version. Fields are added within a version, never changed or
/// removed.
pub const FORMAT: &str = "fp-activity";
pub const VERSION: u32 = 1;
/// At most this many files, the most touched first, and this many bytes of JSON.
pub const MAX_FILES: usize = 500;
pub const MAX_BYTES: usize = 128 * 1024;

/// What agents did to one file in the window. Fields in key order (the file is written with
/// sorted keys).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct FileSummary {
    /// Tasks that changed it.
    pub edited_in: u64,
    /// Successful edit records.
    pub edits: u64,
    /// Failed check records (test, build, lint) in tasks that changed it.
    pub failed_checks: u64,
    pub failed_edits: u64,
    pub path: String,
    pub read_bytes: u64,
    pub reads: u64,
    /// Tasks that read or changed it.
    pub tasks: u64,
}

/// The summary file's contents, keys in order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub files: Vec<FileSummary>,
    pub format: &'static str,
    pub from: String,
    pub generated: String,
    pub head: String,
    pub repo: String,
    pub sessions: u64,
    pub tasks: u64,
    pub to: String,
    pub truncated: bool,
    pub version: u32,
}

/// The window: `days` days ending the day before `today` (all dates `YYYY-MM-DD`, UTC).
pub fn window(today: &str, days: u32) -> Result<(String, String)> {
    let conn = Connection::open_in_memory()?;
    let (to, from): (Option<String>, Option<String>) = conn.query_row(
        "SELECT date(?1, '-1 day'), date(?1, ?2)",
        rusqlite::params![today, format!("-{days} days")],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    match (from, to) {
        (Some(from), Some(to)) if days > 0 => Ok((from, to)),
        _ => bail!("not a date or a number of days: {today}, {days}"),
    }
}

/// Counts per file of `repo` (its root as the records name it) over tasks that began in
/// `[from, to]` (dates). `exists` says which paths to keep (those in the repository's current
/// tree). Files are sorted most tasks first, then by path, and cut to the bounds; none when
/// nothing happened.
pub fn summarise(
    conn: &Connection,
    repo: &str,
    name: &str,
    (from, to): (&str, &str),
    today: &str,
    head: &str,
    exists: &dyn Fn(&str) -> bool,
) -> Result<Option<Summary>> {
    let until = conn.query_row("SELECT date(?1, '+1 day')", [to], |r| r.get::<_, String>(0))?;
    let mut files: BTreeMap<String, FileSummary> = BTreeMap::new();
    let with = format!(
        "{IN_REPO},
        win AS (SELECT session, source, task FROM events
                WHERE kind = 'task' AND at >= ?2 AND at < ?3 GROUP BY session, source, task),
        edited AS (
            SELECT session, source, task, path FROM own_edits
            UNION SELECT session, source, task, path FROM changed
        )"
    );
    let range = rusqlite::params![repo, from, until];

    let mut q = conn.prepare(&format!(
        "{with} SELECT e.path, SUM(e.kind = 'read'),
                COALESCE(SUM(CASE WHEN e.kind = 'read' THEN e.bytes END), 0),
                SUM(e.kind = 'edit' AND COALESCE(e.failed, 0) = 0),
                SUM(e.kind = 'edit' AND COALESCE(e.failed, 0) = 1)
         FROM e JOIN win USING (session, source, task)
         WHERE e.in_repo = ?1 AND e.kind IN ('read', 'edit') AND e.path IS NOT NULL
         GROUP BY e.path"
    ))?;
    for row in q.query_map(range, |r| {
        Ok((
            r.get::<_, String>(0)?,
            [r.get::<_, i64>(1)?, r.get(2)?, r.get(3)?, r.get(4)?],
        ))
    })? {
        let (path, n) = row?;
        if let Some(f) = entry(&mut files, exists, path) {
            (f.reads, f.read_bytes, f.edits, f.failed_edits) = (
                n[0].max(0) as u64,
                n[1].max(0) as u64,
                n[2].max(0) as u64,
                n[3].max(0) as u64,
            );
        }
    }

    let mut q = conn.prepare(&format!(
        "{with}, touches AS (
            SELECT e.path, e.session, e.source, e.task, 'r' AS what
            FROM e JOIN win USING (session, source, task)
            WHERE e.in_repo = ?1 AND e.kind = 'read' AND e.path IS NOT NULL
            UNION ALL
            SELECT ed.path, ed.session, ed.source, ed.task, 'e'
            FROM edited ed JOIN win USING (session, source, task)
        )
        SELECT path, COUNT(DISTINCT CASE WHEN what = 'e' THEN session || ':' || source || ':' || task END),
               COUNT(DISTINCT session || ':' || source || ':' || task)
        FROM touches GROUP BY path"
    ))?;
    for row in q.query_map(range, |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })? {
        let (path, edited_in, tasks) = row?;
        if let Some(f) = entry(&mut files, exists, path) {
            (f.edited_in, f.tasks) = (edited_in.max(0) as u64, tasks.max(0) as u64);
        }
    }

    // Checks aren't about a file: this is the failed checks of the tasks that changed it.
    let mut q = conn.prepare(&format!(
        "{with} SELECT ed.path, COUNT(c.id)
         FROM (SELECT DISTINCT * FROM edited) ed JOIN win USING (session, source, task)
         JOIN e c ON c.session = ed.session AND c.source = ed.source AND c.task = ed.task
         WHERE c.in_repo = ?1 AND c.kind = 'check' AND c.passed = 0
         GROUP BY ed.path"
    ))?;
    for row in q.query_map(range, |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
        let (path, n) = row?;
        if let Some(f) = entry(&mut files, exists, path) {
            f.failed_checks = n.max(0) as u64;
        }
    }

    let (sessions, tasks): (i64, i64) = conn.query_row(
        &format!(
            "{with} SELECT COUNT(DISTINCT e.session || ':' || e.source),
                    COUNT(DISTINCT e.session || ':' || e.source || ':' || e.task)
             FROM e JOIN win USING (session, source, task)
             WHERE e.in_repo = ?1 AND (e.kind IN ('read', 'search')
                 OR (e.kind = 'edit' AND COALESCE(e.failed, 0) = 0))"
        ),
        range,
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mut files: Vec<FileSummary> = files.into_values().filter(|f| f.tasks > 0).collect();
    if files.is_empty() {
        return Ok(None);
    }
    files.sort_by(|a, b| b.tasks.cmp(&a.tasks).then_with(|| a.path.cmp(&b.path)));
    let mut summary = Summary {
        files,
        format: FORMAT,
        from: from.to_owned(),
        generated: today.to_owned(),
        head: head.to_owned(),
        repo: name.to_owned(),
        sessions: sessions.max(0) as u64,
        tasks: tasks.max(0) as u64,
        to: to.to_owned(),
        truncated: false,
        version: VERSION,
    };
    summary.bound();
    Ok(Some(summary))
}

/// The file's counts, started when it is in the tree.
fn entry<'a>(
    files: &'a mut BTreeMap<String, FileSummary>,
    exists: &dyn Fn(&str) -> bool,
    path: String,
) -> Option<&'a mut FileSummary> {
    exists(&path).then(|| {
        files.entry(path.clone()).or_insert_with(|| FileSummary {
            path,
            ..FileSummary::default()
        })
    })
}

impl Summary {
    /// Cut the least-touched files until there are at most `MAX_FILES` and the JSON is at most
    /// `MAX_BYTES`.
    fn bound(&mut self) {
        if self.files.len() > MAX_FILES {
            self.files.truncate(MAX_FILES);
            self.truncated = true;
        }
        while self.files.len() > 1 && self.json().len() > MAX_BYTES {
            // Drop in proportion to the excess, then check again.
            let over = self.json().len() - MAX_BYTES;
            let per = self.json().len() / self.files.len() + 1;
            let drop = (over / per).max(1).min(self.files.len() - 1);
            self.files.truncate(self.files.len() - drop);
            self.truncated = true;
        }
    }

    /// The file's text: one line of JSON, keys sorted (the fields are declared in order).
    pub fn json(&self) -> String {
        serde_json::to_string(self).expect("a summary is plain data")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(n: usize, path_len: usize) -> Summary {
        Summary {
            files: (0..n)
                .map(|i| FileSummary {
                    path: format!("{i:05}{}", "d/".repeat(path_len / 2)),
                    tasks: (n - i) as u64,
                    ..FileSummary::default()
                })
                .collect(),
            format: FORMAT,
            from: "2026-09-23".into(),
            generated: "2026-12-22".into(),
            head: "h".into(),
            repo: "r".into(),
            sessions: 1,
            tasks: 1,
            to: "2026-12-21".into(),
            truncated: false,
            version: VERSION,
        }
    }

    #[test]
    fn many_files_are_cut_to_the_most_touched() {
        let mut s = summary(MAX_FILES + 100, 10);
        s.bound();
        assert_eq!(s.files.len(), MAX_FILES);
        assert!(s.truncated);
        assert_eq!(
            s.files[0].tasks,
            (MAX_FILES + 100) as u64,
            "the most touched stays"
        );
    }

    #[test]
    fn long_paths_are_cut_to_the_byte_bound() {
        let mut s = summary(MAX_FILES, 600);
        assert!(s.json().len() > MAX_BYTES);
        s.bound();
        assert!(s.json().len() <= MAX_BYTES, "{}", s.json().len());
        assert!(s.truncated && s.files.len() < MAX_FILES);
        assert_eq!(s.files[0].tasks, MAX_FILES as u64);
    }

    #[test]
    fn a_small_summary_is_whole() {
        let mut s = summary(3, 10);
        s.bound();
        assert!(!s.truncated && s.files.len() == 3);
    }

    #[test]
    fn the_window_ends_yesterday_and_spans_the_days() {
        assert_eq!(
            window("2026-12-22", 90).unwrap(),
            ("2026-09-23".to_owned(), "2026-12-21".to_owned())
        );
        assert!(window("not a date", 90).is_err());
    }
}
