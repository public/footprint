//! `fp hook`: Claude Code hooks to activity records, as they happen.
//!
//! Configured for `SessionStart`, `UserPromptSubmit`, `PostToolUse`, `Stop` and `SessionEnd`,
//! it reads the hook's JSON on standard input and adds records to the database in `<dir>`
//! (`footprint.db`, see `crate::db`), as source `hook`. When the database is busy for more
//! than a moment, or can't be written, the records go to a `<dir>/spill.*.jsonl` file instead, and the
//! next call that reaches the database moves them in. It records what transcripts don't: the commit and dirty state when
//! the session and each task began, and the files each task changed, in the session's
//! checkout and in every other checkout the task's tool calls touched. A task's changed files
//! are those that differ from the checkout as the task found it: `git diff` against the
//! task's starting commit plus untracked files, less the files that were already dirty then
//! and still have the same content (each dirty file's blob hash is kept between calls, never
//! its content), plus dirty files the task put back. Tool calls go through the same mapping as
//! the transcript adapter, with the exact size of each result.
//!
//! It must never get in the agent's way: it writes nothing to standard output (some hooks'
//! output reaches the agent), and the caller exits 0 whatever happens.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::checkouts::Checkouts;
use super::claude::{check_event, repo_root, tool_events, tool_paths};
use crate::diff_text::{Line, Reader, git_diff};
use crate::events::{EVENTS_VERSION, Event};

/// What `fp hook` remembers between calls in one session.
#[derive(Default, Serialize, Deserialize)]
struct State {
    repo: Option<String>,
    /// The current task, or -1 before the first prompt.
    task: i64,
    task_commit: Option<String>,
    /// The session checkout's dirty files when the task began: path to blob hash (`""` for
    /// a deleted file). `None` when unknown (a state from before it was kept, or too many
    /// files): then every file the diff names counts as changed.
    #[serde(default)]
    task_dirty: Option<Dirty>,
    /// Checkouts other than the session's that the current task touched, in the order it
    /// first did.
    #[serde(default)]
    touched: Vec<Touched>,
    /// The checkout the current task last edited in: a `checkout` record is written only when
    /// its edits move to another.
    #[serde(default)]
    edited_in: Option<String>,
}

/// A checkout a task touched, and the commit and dirty files there when it first did.
#[derive(Serialize, Deserialize)]
struct Touched {
    root: String,
    commit: Option<String>,
    #[serde(default)]
    dirty: Option<Dirty>,
}

/// Dirty files and their blob hashes, `""` for a deleted file.
type Dirty = std::collections::BTreeMap<String, String>;

/// More dirty files than this aren't hashed at each prompt: the task's changes are then the
/// whole diff, as when no state was kept.
const MAX_DIRTY: usize = 5_000;
/// The most changed files without changed lines a task end names (see `cap_changed`).
const MAX_UNLINED: usize = 100;
/// A dirty file larger than this is known by its size and modification time, not hashed.
const MAX_HASHED: u64 = 8 << 20;

/// footprint's data directory unless told otherwise: the database's, `$XDG_DATA_HOME/footprint`
/// or `~/.local/share/footprint`.
pub fn default_dir() -> Option<PathBuf> {
    crate::db::default_path().and_then(|p| p.parent().map(Path::to_path_buf))
}

/// How long a hook waits for the database before spilling.
const BUSY: std::time::Duration = std::time::Duration::from_millis(200);

/// Handle one hook call: `input` is the hook's JSON.
pub fn handle(input: &str, dir: &Path) -> Result<()> {
    let hook: Value = serde_json::from_str(input).context("hook input")?;
    let s = |k: &str| hook.get(k).and_then(Value::as_str);
    let Some(session) = s("session_id").map(safe_name) else {
        return Ok(());
    };
    let cwd = PathBuf::from(s("cwd").unwrap_or("."));
    std::fs::create_dir_all(dir.join("state"))?;
    let state_path = dir.join("state").join(format!("{session}.state"));
    // Parallel tool calls of one session run their hooks at once: one at a time reads and
    // writes the session's state, or a call would read another's half-written file and start
    // over. The lock is released when the call ends.
    let _lock = lock_state(&state_path)?;
    let mut state: State = std::fs::read_to_string(&state_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(State {
            task: -1,
            ..State::default()
        });

    let mut out = Vec::new();
    let event = s("hook_event_name").unwrap_or("");
    // Learn the repository on the first call, whichever hook it is (fp hook may be installed
    // mid-session).
    if state.repo.is_none() {
        let Some(repo) = repo_root(&cwd) else {
            return Ok(());
        };
        state.repo = Some(repo.to_string_lossy().into_owned());
        out.push(Event::Session {
            version: EVENTS_VERSION,
            session: session.clone(),
            harness: "claude-code".into(),
            repo: state.repo.clone(),
            commit: head(&repo),
            dirty: dirty(&repo),
            model: None,
            at: Some(now()),
        });
    }
    let repo = PathBuf::from(state.repo.clone().unwrap_or_default());
    let task = state.task.max(0) as usize;

    match event {
        "UserPromptSubmit" => {
            state.task += 1;
            state.task_commit = head(&repo);
            state.task_dirty = dirty_files(&repo, state.task_commit.as_deref());
            state.touched.clear();
            state.edited_in = None;
            out.push(Event::Task {
                session: session.clone(),
                task: state.task as usize,
                at: Some(now()),
                commit: state.task_commit.clone(),
            });
        }
        "PostToolUseFailure" => {
            // A failed tool call: whether a check failed, and failed edits with their error
            // kind (never its text).
            let name = s("tool_name").unwrap_or("");
            let input = hook.get("tool_input").cloned().unwrap_or(Value::Null);
            let error = hook.get("error").and_then(Value::as_str);
            if super::claude::is_edit_tool(name) {
                super::claude::failed_edit_event(
                    &session,
                    &repo,
                    &Checkouts::live(),
                    task,
                    name,
                    &input,
                    &cwd,
                    error,
                    &mut out,
                );
            }
            out.extend(check_event(&session, task, name, &input, true, None));
        }
        "PostToolUse" => {
            let name = s("tool_name").unwrap_or("");
            let input = hook.get("tool_input").cloned().unwrap_or(Value::Null);
            let output = ["stdout", "stderr"]
                .iter()
                .filter_map(|k| {
                    hook.pointer(&format!("/tool_response/{k}"))
                        .and_then(Value::as_str)
                })
                .collect::<Vec<_>>()
                .join("\n");
            out.extend(check_event(
                &session,
                task,
                name,
                &input,
                false,
                Some(&output),
            ));
            let bytes = hook.get("tool_response").map_or(0, response_bytes);
            touch(&mut state, &repo, &cwd, name, &input);
            tool_events(
                &session,
                &repo,
                &Checkouts::live(),
                task,
                name,
                &input,
                &cwd,
                bytes,
                hook.pointer("/tool_response/stdout")
                    .and_then(Value::as_str),
                &mut out,
            );
            super::claude::add_edit_span(&mut out, name, hook.get("tool_response"));
            out.retain(|e| match e {
                Event::Checkout { root, .. } => {
                    let moved = state.edited_in.as_ref() != Some(root);
                    state.edited_in = Some(root.clone());
                    moved
                }
                _ => true,
            });
        }
        "Stop" => {
            let (changed, lines) = task_changes(
                &repo,
                state.task_commit.as_deref(),
                state.task_dirty.as_ref(),
            );
            let (changed, omitted) = cap_changed(changed, &lines);
            out.push(Event::TaskEnd {
                session: session.clone(),
                task,
                repo: None,
                commit: head(&repo),
                changed,
                omitted,
                lines,
            });
            out.push(Event::Checkout {
                agent: None,
                at: None,
                session: session.clone(),
                task,
                repo: None,
                root: repo.to_string_lossy().into_owned(),
                branch: super::claude::current_branch(&repo),
                commit: head(&repo),
            });
            out.extend(other_task_ends(&state, &session, task));
        }
        "SessionEnd" => out.push(Event::End {
            session: session.clone(),
            commit: head(&repo),
            changed: Vec::new(),
        }),
        _ => {}
    }

    // A tool call a subagent made: its records name it (the hook's `agent_id`, which its
    // transcript calls `agentId`).
    if let Some(id) = s("agent_id") {
        for e in &mut out {
            e.set_agent(Some(id));
        }
    }
    write_state(&state_path, &state)?;
    store(dir, &out)
}

/// Take the session's state lock, waiting for a call that holds it. It is held as long as the
/// returned file is open.
fn lock_state(state_path: &Path) -> Result<std::fs::File> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(state_path.with_extension("lock"))?;
    file.lock()?;
    Ok(file)
}

/// Replace the state file whole: a reader never sees half of one.
fn write_state(state_path: &Path, state: &State) -> Result<()> {
    let tmp = state_path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string(state)?)?;
    std::fs::rename(&tmp, state_path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(())
}

/// Remember the checkouts a tool call touched, other than the session's, with the commit
/// checked out in each and its dirty files the first time. The hook runs after the call, so
/// the files the call itself names aren't taken as dirty before the task: it may have
/// changed them.
fn touch(state: &mut State, session_root: &Path, cwd: &Path, name: &str, input: &Value) {
    let checkouts = Checkouts::default();
    let places: Vec<_> = tool_paths(name, input)
        .iter()
        .filter_map(|path| checkouts.locate(cwd, path))
        .collect();
    for place in &places {
        let root = place.root.to_string_lossy().into_owned();
        if place.root == session_root || state.touched.iter().any(|t| t.root == root) {
            continue;
        }
        let commit = head(&place.root);
        let dirty = dirty_files(&place.root, commit.as_deref()).map(|mut d| {
            d.retain(|path, _| {
                !places
                    .iter()
                    .any(|p| p.root == place.root && p.rel == *path)
            });
            d
        });
        state.touched.push(Touched {
            commit,
            dirty,
            root,
        });
    }
}

/// A `task_end` and a `checkout` for each other checkout the task touched that is still there:
/// its commit and branch, and the files changed since the task first touched it.
fn other_task_ends(state: &State, session: &str, task: usize) -> Vec<Event> {
    // As for reads and edits: absent when it is the session's own.
    let session_repo = state.repo.as_deref().map(Path::new);
    state
        .touched
        .iter()
        .filter_map(|t| {
            let root = Path::new(&t.root);
            let place = Checkouts::default().locate(root, ".")?;
            (place.root == root).then_some(())?;
            let (changed, lines) = task_changes(root, t.commit.as_deref(), t.dirty.as_ref());
            let (changed, omitted) = cap_changed(changed, &lines);
            let repo = (Some(place.repo.as_path()) != session_repo)
                .then(|| place.repo.to_string_lossy().into_owned());
            let commit = head(root);
            Some([
                Event::TaskEnd {
                    session: session.to_owned(),
                    task,
                    repo: repo.clone(),
                    commit: commit.clone(),
                    changed,
                    omitted,
                    lines,
                },
                Event::Checkout {
                    agent: None,
                    at: None,
                    session: session.to_owned(),
                    task,
                    repo,
                    root: t.root.clone(),
                    branch: super::claude::current_branch(root),
                    commit,
                },
            ])
        })
        .flatten()
        .collect()
}

/// Add records to the database, or to the spill file if it can't be reached; and move any
/// spilled records in once it can.
fn store(dir: &Path, events: &[Event]) -> Result<()> {
    let db = dir.join("footprint.db");
    let stored = crate::db::open(&db, BUSY).and_then(|mut conn| {
        crate::db::append(&mut conn, "hook", events)?;
        // These records are in: a spill that can't be moved in now waits for the next call,
        // and must not make them spill too (they would be recorded twice).
        let _ = import_spilled(dir, &mut conn);
        Ok(())
    });
    if stored.is_err() {
        spill_events(dir, events)?;
    }
    Ok(())
}

/// Write records to a spill file of their own, complete before anyone can list it: written
/// under a name the listing ignores, then renamed. No call ever appends to a spill file or
/// writes one in view, so an import can never read half of one or lose what is added to it.
fn spill_events(dir: &Path, events: &[Event]) -> Result<()> {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let unique = format!(
        "{}.{nanos}.{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let writing = dir.join(format!("spill.{unique}.tmp"));
    let mut buf = Vec::new();
    crate::events::write(events, &mut buf)?;
    std::fs::write(&writing, buf)?;
    std::fs::rename(&writing, dir.join(format!("spill.{unique}.jsonl")))?;
    Ok(())
}

/// Take the lock for moving spilled records in, held as long as the returned file is open:
/// `None` when another call holds it (it takes every spilled file, so this one needn't wait).
fn import_lock(dir: &Path) -> Result<Option<std::fs::File>> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("spill.lock"))?;
    Ok(file.try_lock().is_ok().then_some(file))
}

/// The files holding records that couldn't be stored: `spill.<pid>.<time>.<n>.jsonl` (one per
/// call that spilled; `spill.jsonl` and `spill.<pid>.jsonl` are older fp's names). `spill.bad.jsonl` is not among them.
fn spill_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                n == "spill.jsonl"
                    || n.strip_prefix("spill.")
                        .and_then(|r| r.strip_suffix(".jsonl"))
                        .is_some_and(|id| {
                            id.split('.')
                                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
                        })
            })
        })
        .collect();
    files.sort();
    files
}

/// Move every spilled record into the database. A line that isn't a record is kept in
/// `spill.bad.jsonl`, with a note line before it saying where it came from, and the good
/// lines go in regardless. The spill file goes only once its good lines are in; a failed
/// import leaves it for the next call.
fn import_spilled(dir: &Path, conn: &mut rusqlite::Connection) -> Result<()> {
    // Another call is importing: it takes them all. Only one call at a time reads a spill
    // file and removes it, so no record goes in twice.
    let Some(_lock) = import_lock(dir)? else {
        return Ok(());
    };
    for file in spill_files(dir) {
        let imported = (|| -> Result<()> {
            let text = String::from_utf8_lossy(&std::fs::read(&file)?).into_owned();
            let mut good = Vec::new();
            let mut bad = Vec::new();
            for line in text.lines().filter(|l| !l.trim().is_empty()) {
                match serde_json::from_str::<Event>(line) {
                    Ok(e) => good.push(e),
                    Err(e) => bad.push((line, e.to_string())),
                }
            }
            crate::db::append(conn, "hook", &good)?;
            if !bad.is_empty() {
                let mut aside = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(dir.join("spill.bad.jsonl"))?;
                writeln!(
                    aside,
                    "# {} line(s) of {} that are not records, set aside {}",
                    bad.len(),
                    file.file_name().and_then(|n| n.to_str()).unwrap_or("spill"),
                    now()
                )?;
                for (line, why) in bad {
                    writeln!(aside, "# {why}")?;
                    writeln!(aside, "{line}")?;
                }
            }
            Ok(())
        })();
        match imported {
            Ok(()) => std::fs::remove_file(&file)?,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Records waiting in spill files, and since when (the earliest record's time, else the
/// oldest file's modification). `None` when nothing is spilled.
pub fn spill_report(dir: &Path) -> Option<(usize, String)> {
    let mut records = 0;
    let mut since: Option<String> = None;
    for file in spill_files(dir) {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let mut file_since = None;
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            records += 1;
            if file_since.is_none() {
                file_since = serde_json::from_str::<Value>(line)
                    .ok()
                    .and_then(|v| v.get("at").and_then(Value::as_str).map(str::to_owned));
            }
        }
        if file_since.is_none() {
            file_since = std::fs::metadata(&file)
                .and_then(|m| m.modified())
                .ok()
                .map(|t| {
                    let secs = t
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs());
                    date_of(secs)
                });
        }
        if let Some(f) = file_since
            && since.as_ref().is_none_or(|s| f < *s)
        {
            since = Some(f);
        }
    }
    (records > 0).then(|| (records, since.unwrap_or_default()))
}

/// A session id usable as a file name.
fn safe_name(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The size of a tool's response: its text when it has one, else its JSON.
fn response_bytes(response: &Value) -> u64 {
    match response {
        Value::String(s) => s.len() as u64,
        Value::Object(m) => ["content", "stdout", "output", "text"]
            .iter()
            .find_map(|k| m.get(*k))
            .map_or_else(|| response.to_string().len() as u64, response_bytes),
        Value::Array(items) => items.iter().map(response_bytes).sum(),
        other => other.to_string().len() as u64,
    }
}

/// A `git -C repo` command for the hook. Every git the hook runs goes through here: with
/// `GIT_OPTIONAL_LOCKS=0` they never take the index lock for an opportunistic refresh, so
/// they can't make the agent's own `git commit` fail on a held lock.
fn git_command(repo: &Path) -> Command {
    let mut cmd = crate::diff_text::command(repo);
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    cmd
}

fn git(repo: &Path, args: &[&str]) -> Option<String> {
    let out = git_command(repo).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn head(repo: &Path) -> Option<String> {
    git(repo, &["rev-parse", "HEAD"]).map(|s| s.trim().to_owned())
}

fn dirty(repo: &Path) -> Option<bool> {
    git(repo, &["status", "--porcelain", "--untracked-files=no"]).map(|s| !s.trim().is_empty())
}

/// Files changed since `commit` in the working tree, plus untracked files.
pub(crate) fn changed_since(repo: &Path, commit: Option<&str>) -> Vec<String> {
    let Some(commit) = commit else {
        return Vec::new();
    };
    // NUL-separated, so a name with spaces, quotes or non-ASCII characters is kept as it is.
    let mut files: Vec<String> = git(repo, &["diff", "--name-only", "-z", commit])
        .into_iter()
        .chain(git(
            repo,
            &["ls-files", "--others", "--exclude-standard", "-z"],
        ))
        .flat_map(|s| crate::gitpath::nul_text(&s))
        .collect();
    files.sort();
    files.dedup();
    files
}

/// The files a task changed in the checkout at `repo`, and their changed lines: the files
/// changed since `commit`, less those dirty at the task's start (`before`) whose content is
/// the same, plus those dirty then whose content isn't (put back, or deleted). Lines only
/// for files that weren't dirty at the start.
fn task_changes(
    repo: &Path,
    commit: Option<&str>,
    before: Option<&Dirty>,
) -> (Vec<String>, Vec<crate::events::ChangedLines>) {
    let mut changed = changed_since(repo, commit);
    let mut lines = changed_lines(repo, commit);
    let Some(before) = before.filter(|b| !b.is_empty()) else {
        return (changed, lines);
    };
    let now = hashes(repo, before.keys().cloned().collect());
    let same = |path: &String| before.get(path).is_some_and(|h| now.get(path) == Some(h));
    changed.extend(before.keys().cloned());
    changed.sort();
    changed.dedup();
    changed.retain(|path| !same(path));
    // A file dirty before the task has earlier changes in its diff too: no lines for it.
    lines.retain(|f| !before.contains_key(&f.path));
    (changed, lines)
}

/// A task end names every changed file that has changed lines, and no more than
/// `MAX_UNLINED` of the others (untracked, deleted or binary files): a task that makes
/// thousands of files (a build's output) would otherwise fill the database with their names.
/// The sample is the first in path order; the count of those left out goes in `omitted`.
fn cap_changed(
    changed: Vec<String>,
    lines: &[crate::events::ChangedLines],
) -> (Vec<String>, usize) {
    let with_lines: std::collections::HashSet<&str> =
        lines.iter().map(|l| l.path.as_str()).collect();
    let mut unlined = 0;
    let mut kept = Vec::with_capacity(changed.len().min(MAX_UNLINED + lines.len()));
    for path in changed {
        if with_lines.contains(path.as_str()) {
            kept.push(path);
        } else if unlined < MAX_UNLINED {
            unlined += 1;
            kept.push(path);
        } else {
            unlined += 1;
        }
    }
    let omitted = unlined.saturating_sub(MAX_UNLINED);
    (kept, omitted)
}

/// The checkout's dirty files (changed since `commit`, and untracked) with their blob
/// hashes; `None` without a commit or past `MAX_DIRTY` files.
fn dirty_files(repo: &Path, commit: Option<&str>) -> Option<Dirty> {
    commit?;
    let paths = changed_since(repo, commit);
    (paths.len() <= MAX_DIRTY).then(|| hashes(repo, paths))
}

/// Each path's blob hash, as git would store the file now, from one `git hash-object` call:
/// `""` for a missing file, and size and modification time instead for a file past
/// `MAX_HASHED` bytes.
fn hashes(repo: &Path, paths: Vec<String>) -> Dirty {
    let mut out = Dirty::new();
    let mut present = Vec::new();
    for p in paths {
        match repo.join(&p).symlink_metadata() {
            Ok(m) if m.is_file() && m.len() > MAX_HASHED => {
                let modified = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
                let stamp = format!("{} {}", m.len(), modified.map_or(0, |d| d.as_nanos()));
                out.insert(p, stamp);
            }
            Ok(m) if m.is_file() => present.push(p),
            _ => {
                out.insert(p, String::new());
            }
        }
    }
    if present.is_empty() {
        return out;
    }
    let hashed = (|| {
        let mut child = git_command(repo)
            .args(["hash-object", "--stdin-paths"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;
        let mut stdin = child.stdin.take()?;
        let list = present.join("\n") + "\n";
        // Write from another thread, so a full pipe either way can't stall the hook.
        let writer = std::thread::spawn(move || stdin.write_all(list.as_bytes()));
        let output = child.wait_with_output().ok()?;
        writer.join().ok()?.ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    })();
    let lines: Vec<String> = hashed
        .map(|h| h.lines().map(str::to_owned).collect())
        .unwrap_or_default();
    // Unhashed (git failed): an empty hash, so the file counts as changed if it differs.
    let n = lines.len();
    for (i, p) in present.into_iter().enumerate() {
        let h = if n > i {
            lines[i].clone()
        } else {
            String::new()
        };
        out.insert(p, h);
    }
    out
}

/// The lines changed in each tracked file since `commit` (the working tree against it):
/// numbers only.
fn changed_lines(repo: &Path, commit: Option<&str>) -> Vec<crate::events::ChangedLines> {
    let Some(commit) = commit else {
        return Vec::new();
    };
    git_diff(repo, &["-U0", "-M", commit])
        .map(|d| parse_changed_lines(&d))
        .unwrap_or_default()
}

/// Blocks of changed lines per file from a `-U0` diff.
fn parse_changed_lines(diff: &str) -> Vec<crate::events::ChangedLines> {
    let mut out: Vec<crate::events::ChangedLines> = Vec::new();
    let mut reader = Reader::default();
    for line in diff.lines() {
        match reader.read(line) {
            Line::Other(line) => {
                if let Some(rest) = line.strip_prefix("+++ ") {
                    // A deleted file (`/dev/null`) has no new side: its hunks are dropped
                    // below.
                    out.push(crate::events::ChangedLines {
                        path: crate::gitpath::header_path(rest, 'b').unwrap_or_default(),
                        ..Default::default()
                    });
                }
            }
            Line::Hunk(hunk) => {
                if let Some(file) = out.last_mut() {
                    file.old.push((hunk.old_start, hunk.old_len));
                    file.new.push((hunk.new_start, hunk.new_len));
                }
            }
            _ => {}
        }
    }
    out.retain(|f| !f.old.is_empty() && !f.path.is_empty());
    out
}

/// The current time as RFC 3339 UTC, second precision.
fn now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    date_of(secs)
}

/// A time as `YYYY-MM-DDTHH:MM:SSZ`.
fn date_of(secs: u64) -> String {
    let secs = secs as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_in(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok);
    }

    #[test]
    fn a_task_from_prompt_to_stop() {
        let root = std::env::temp_dir().join(format!("fp-hook-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("repo");
        let events = root.join("events");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        git_in(&repo, &["init", "-q"]);
        std::fs::write(repo.join("src/a.rs"), "fn a() {}\n").unwrap();
        git_in(&repo, &["add", "-A"]);
        git_in(&repo, &["commit", "-q", "-m", "1"]);

        let cwd = repo.to_string_lossy().into_owned();
        let call = |v: serde_json::Value| handle(&v.to_string(), &events).unwrap();
        call(serde_json::json!({"session_id":"s/1","cwd":cwd,"hook_event_name":"SessionStart"}));
        call(
            serde_json::json!({"session_id":"s/1","cwd":cwd,"hook_event_name":"UserPromptSubmit","prompt":"x"}),
        );
        call(
            serde_json::json!({"session_id":"s/1","cwd":cwd,"hook_event_name":"PostToolUse","tool_name":"Read",
            "tool_input":{"file_path":format!("{cwd}/src/a.rs")},"tool_response":{"content":"fn a() {}"}}),
        );
        // A search's hits, from its standard output.
        call(
            serde_json::json!({"session_id":"s/1","cwd":cwd,"hook_event_name":"PostToolUse","tool_name":"Bash",
            "tool_input":{"command":"grep -rn fn src"},"tool_response":{"stdout":"src/a.rs:1:x\n","stderr":""}}),
        );
        std::fs::write(repo.join("src/a.rs"), "fn a() { 1; }\n").unwrap();
        std::fs::write(repo.join("src/b.rs"), "fn b() {}\n").unwrap();
        call(serde_json::json!({"session_id":"s/1","cwd":cwd,"hook_event_name":"Stop"}));

        let conn = crate::db::open(&events.join("footprint.db"), BUSY).unwrap();
        let records = crate::db::export(&conn, Some("s_1"), Some("hook")).unwrap();
        drop(conn);
        let _ = std::fs::remove_dir_all(&root);
        assert!(matches!(
            records[0],
            Event::Session {
                dirty: Some(false),
                ..
            }
        ));
        assert!(matches!(
            &records[1],
            Event::Task {
                task: 0,
                commit: Some(_),
                ..
            }
        ));
        assert!(
            matches!(&records[2], Event::Read { path, bytes: Some(9), .. } if path == "src/a.rs")
        );
        assert!(matches!(&records[3], Event::Search { bytes: Some(0), .. }));
        assert_eq!(
            records[4],
            Event::Read {
                at: None,
                agent: None,
                session: "s_1".into(),
                task: 0,
                repo: None,
                path: "src/a.rs".into(),
                start_line: Some(1),
                end_line: Some(1),
                bytes: Some(13),
                via: "grep".into(),
            }
        );
        match &records[5] {
            Event::TaskEnd {
                task,
                changed,
                lines,
                ..
            } => {
                assert_eq!(*task, 0);
                assert_eq!(changed, &["src/a.rs".to_owned(), "src/b.rs".to_owned()]);
                // a.rs's one line changed; b.rs is untracked, so it has no lines.
                assert_eq!(
                    lines,
                    &[crate::events::ChangedLines {
                        path: "src/a.rs".into(),
                        old: vec![(1, 1)],
                        new: vec![(1, 1)],
                    }]
                );
            }
            other => panic!("{other:?}"),
        }
    }

    /// A task that reads in a worktree of another repository, edits in a worktree of its own
    /// and builds in the other repository:
    /// one `task_end` for each checkout, with the files changed there. A checkout changed but
    /// never touched isn't diffed, and the next task starts with none touched.
    #[test]
    fn edits_are_charged_to_the_branch_of_the_checkout_they_land_in() {
        let root = std::env::temp_dir().join(format!("fp-hook-branches-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let events = root.join("events");
        let own = root.join("own");
        std::fs::create_dir_all(own.join("src")).unwrap();
        git_in(&own, &["init", "-q"]);
        std::fs::write(own.join("src/a.rs"), "fn a() {}\n").unwrap();
        git_in(&own, &["add", "-A"]);
        git_in(&own, &["commit", "-q", "-m", "1"]);
        git_in(&own, &["checkout", "-q", "-b", "trunk"]);
        let tree = root.join("work/topic");
        git_in(
            &own,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "topic",
                &tree.to_string_lossy(),
            ],
        );

        let cwd = own.to_string_lossy().into_owned();
        let call = |v: serde_json::Value| handle(&v.to_string(), &events).unwrap();
        let edit = |path: PathBuf| {
            call(
                serde_json::json!({"session_id":"s3","cwd":cwd,"hook_event_name":"PostToolUse",
                "tool_name":"Edit","tool_input":{"file_path":path},"tool_response":{"content":"x"}}),
            )
        };
        call(serde_json::json!({"session_id":"s3","cwd":cwd,"hook_event_name":"SessionStart"}));
        call(
            serde_json::json!({"session_id":"s3","cwd":cwd,"hook_event_name":"UserPromptSubmit","prompt":"x"}),
        );
        // Back and forth between the session's checkout and a worktree, two edits in each.
        edit(own.join("src/a.rs"));
        edit(tree.join("src/a.rs"));
        edit(tree.join("src/a.rs"));
        edit(own.join("src/a.rs"));
        // A subagent's tool call: the hook names it.
        call(
            serde_json::json!({"session_id":"s3","cwd":cwd,"hook_event_name":"PostToolUse","agent_id":"a7",
            "tool_name":"Read","tool_input":{"file_path":own.join("src/a.rs")},"tool_response":{"content":"x"}}),
        );

        let conn = crate::db::open(&events.join("footprint.db"), BUSY).unwrap();
        let records = crate::db::export(&conn, Some("s3"), Some("hook")).unwrap();
        let activity = crate::branches::branch_activity(&conn).unwrap();
        drop(conn);
        let _ = std::fs::remove_dir_all(&root);
        let read = records
            .iter()
            .find(|e| matches!(e, Event::Read { .. }))
            .unwrap();
        assert_eq!(read.agent(), Some("a7"));
        let checkouts: Vec<Option<String>> = records
            .into_iter()
            .filter_map(|e| match e {
                Event::Checkout { branch, .. } => Some(branch),
                _ => None,
            })
            .collect();
        // One record each time the edits move, with the session checkout's branch read live.
        let b = |s: &str| Some(s.to_string());
        assert_eq!(checkouts, vec![b("trunk"), b("topic"), b("trunk")]);
        let edits: Vec<(&str, u64)> = activity
            .iter()
            .map(|a| (a.branch.as_str(), a.edits))
            .collect();
        assert!(
            edits.contains(&("trunk", 2)) && edits.contains(&("topic", 2)),
            "{edits:?}"
        );
    }

    #[test]
    fn a_task_end_for_each_checkout_touched() {
        let root = std::env::temp_dir().join(format!("fp-hook-trees-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let events = root.join("events");
        let commit_one = |repo: &Path| {
            std::fs::create_dir_all(repo.join("src")).unwrap();
            git_in(repo, &["init", "-q"]);
            std::fs::write(repo.join("src/a.rs"), "fn a() {}\n").unwrap();
            git_in(repo, &["add", "-A"]);
            git_in(repo, &["commit", "-q", "-m", "1"]);
        };
        let (own, other, untouched) = (root.join("own"), root.join("other"), root.join("idle"));
        commit_one(&own);
        commit_one(&other);
        commit_one(&untouched);
        let tree = root.join("work/topic");
        // A worktree of the session's own repository is another checkout too.
        let own_tree = root.join("work/own-topic");
        git_in(
            &own,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "own",
                &own_tree.to_string_lossy(),
            ],
        );
        git_in(
            &other,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "topic",
                &tree.to_string_lossy(),
            ],
        );

        let cwd = own.to_string_lossy().into_owned();
        let call = |v: serde_json::Value| handle(&v.to_string(), &events).unwrap();
        let prompt = || {
            call(
                serde_json::json!({"session_id":"s2","cwd":cwd,"hook_event_name":"UserPromptSubmit","prompt":"x"}),
            )
        };
        let tool = |name: &str, input: serde_json::Value| {
            call(
                serde_json::json!({"session_id":"s2","cwd":cwd,"hook_event_name":"PostToolUse",
                "tool_name":name,"tool_input":input,"tool_response":{"content":"x"}}),
            )
        };
        let stop =
            || call(serde_json::json!({"session_id":"s2","cwd":cwd,"hook_event_name":"Stop"}));
        call(serde_json::json!({"session_id":"s2","cwd":cwd,"hook_event_name":"SessionStart"}));
        prompt();
        tool(
            "Read",
            serde_json::json!({"file_path":tree.join("src/a.rs")}),
        );
        tool(
            "Edit",
            serde_json::json!({"file_path":own_tree.join("src/a.rs")}),
        );
        tool(
            "Bash",
            serde_json::json!({"command":format!("cd {} && cargo build", other.display())}),
        );
        std::fs::write(tree.join("src/a.rs"), "fn a() { 1; }\n").unwrap();
        std::fs::write(other.join("src/b.rs"), "fn b() {}\n").unwrap();
        std::fs::write(own_tree.join("src/d.rs"), "fn d() {}\n").unwrap();
        std::fs::write(untouched.join("src/c.rs"), "fn c() {}\n").unwrap();
        stop();
        prompt();
        stop();

        let conn = crate::db::open(&events.join("footprint.db"), BUSY).unwrap();
        let records = crate::db::export(&conn, Some("s2"), Some("hook")).unwrap();
        drop(conn);
        let _ = std::fs::remove_dir_all(&root);
        let ends: Vec<(usize, Option<String>, Vec<String>)> = records
            .into_iter()
            .filter_map(|e| match e {
                Event::TaskEnd {
                    task,
                    repo,
                    changed,
                    ..
                } => Some((task, repo, changed)),
                _ => None,
            })
            .collect();
        let other = Some(other.to_string_lossy().into_owned());
        assert_eq!(
            ends,
            [
                (0, None, vec![]),
                (0, other.clone(), vec!["src/a.rs".to_owned()]),
                (0, None, vec!["src/d.rs".to_owned()]),
                (0, other, vec!["src/b.rs".to_owned()]),
                (1, None, vec![]),
            ]
        );
    }

    /// A checkout already dirty when the session starts (one file changed, one untracked, one
    /// deleted): each task's `task_end` names only what changed during it, a dirty file the
    /// task changed again, and a dirty file it put back; never the files it left as they were.
    /// In another checkout, a file the first touching call edits counts, though it was dirty
    /// by the time the hook saw it.
    #[test]
    fn a_dirty_checkout_is_not_credited_to_every_task() {
        let root = std::env::temp_dir().join(format!("fp-hook-dirty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let events = root.join("events");
        let commit_files = |repo: &Path| {
            std::fs::create_dir_all(repo.join("src")).unwrap();
            git_in(repo, &["init", "-q"]);
            for f in ["a", "b", "c", "gone"] {
                std::fs::write(repo.join(format!("src/{f}.rs")), "fn x() {}\n").unwrap();
            }
            git_in(repo, &["add", "-A"]);
            git_in(repo, &["commit", "-q", "-m", "1"]);
        };
        let (repo, other) = (root.join("repo"), root.join("other"));
        commit_files(&repo);
        commit_files(&other);
        // Left dirty by someone else before the session.
        std::fs::write(repo.join("src/a.rs"), "fn x() { 1; }\n").unwrap();
        std::fs::write(repo.join("src/new.rs"), "fn n() {}\n").unwrap();
        std::fs::remove_file(repo.join("src/gone.rs")).unwrap();
        std::fs::write(other.join("src/a.rs"), "fn x() { 1; }\n").unwrap();

        let cwd = repo.to_string_lossy().into_owned();
        let call = |v: serde_json::Value| handle(&v.to_string(), &events).unwrap();
        let prompt = || {
            call(
                serde_json::json!({"session_id":"s3","cwd":cwd,"hook_event_name":"UserPromptSubmit","prompt":"x"}),
            )
        };
        let stop =
            || call(serde_json::json!({"session_id":"s3","cwd":cwd,"hook_event_name":"Stop"}));
        call(serde_json::json!({"session_id":"s3","cwd":cwd,"hook_event_name":"SessionStart"}));
        // Task 0 changes b.rs here, and edits b.rs in the other checkout (the hook sees the
        // edit after it is made).
        prompt();
        std::fs::write(repo.join("src/b.rs"), "fn x() { 2; }\n").unwrap();
        std::fs::write(other.join("src/b.rs"), "fn x() { 2; }\n").unwrap();
        call(
            serde_json::json!({"session_id":"s3","cwd":cwd,"hook_event_name":"PostToolUse",
            "tool_name":"Edit","tool_input":{"file_path":other.join("src/b.rs")},"tool_response":{"content":"x"}}),
        );
        stop();
        // Task 1 changes the dirty a.rs again and puts the deleted gone.rs back.
        prompt();
        std::fs::write(repo.join("src/a.rs"), "fn x() { 3; }\n").unwrap();
        std::fs::write(repo.join("src/gone.rs"), "fn x() {}\n").unwrap();
        stop();
        // Task 2 changes nothing.
        prompt();
        stop();

        let conn = crate::db::open(&events.join("footprint.db"), BUSY).unwrap();
        let records = crate::db::export(&conn, Some("s3"), Some("hook")).unwrap();
        drop(conn);
        let _ = std::fs::remove_dir_all(&root);
        let ends: Vec<(usize, bool, Vec<String>, Vec<String>)> = records
            .into_iter()
            .filter_map(|e| match e {
                Event::TaskEnd {
                    task,
                    repo,
                    changed,
                    lines,
                    ..
                } => Some((
                    task,
                    repo.is_some(),
                    changed,
                    lines.into_iter().map(|l| l.path).collect(),
                )),
                _ => None,
            })
            .collect();
        let v = |s: &[&str]| s.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            ends,
            [
                (0, false, v(&["src/b.rs"]), v(&["src/b.rs"])),
                (0, true, v(&["src/b.rs"]), v(&["src/b.rs"])),
                (1, false, v(&["src/a.rs", "src/gone.rs"]), v(&[])),
                (2, false, v(&[]), v(&[])),
            ]
        );
    }

    #[test]
    fn a_locked_database_spills_and_the_spill_is_moved_in_later() {
        let dir = std::env::temp_dir().join(format!("fp-hook-spill-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sample =
            crate::events::parse(include_str!("../../tests/fixtures/events/sample.jsonl")).unwrap();
        // Another writer holds the database.
        let db = dir.join("footprint.db");
        let holder = crate::db::open(&db, BUSY).unwrap();
        holder.execute_batch("BEGIN IMMEDIATE").unwrap();
        let started = std::time::Instant::now();
        store(&dir, &sample[..3]).unwrap();
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        assert_eq!(spill_files(&dir).len(), 1);
        holder.execute_batch("ROLLBACK").unwrap();
        drop(holder);
        // The next write reaches the database and brings the spilled records with it.
        store(&dir, &sample[3..]).unwrap();
        assert!(spill_files(&dir).is_empty());
        let conn = crate::db::open(&db, BUSY).unwrap();
        let all = crate::db::export(&conn, None, None).unwrap();
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(all.len(), sample.len());
    }

    #[test]
    fn parallel_calls_of_two_sessions_are_recorded_for_their_own_task() {
        let root = std::env::temp_dir().join(format!("fp-hook-par-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("repo");
        let events = root.join("events");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        git_in(&repo, &["init", "-q"]);
        std::fs::write(repo.join("src/a.rs"), "fn a() {}\n").unwrap();
        git_in(&repo, &["add", "-A"]);
        git_in(&repo, &["commit", "-q", "-m", "1"]);
        let cwd = repo.to_string_lossy().into_owned();
        let call = |v: serde_json::Value| handle(&v.to_string(), &events).unwrap();
        // Session "a" is in its second task (1), "b" in its first (0).
        for (session, prompts) in [("a", 2), ("b", 1)] {
            for _ in 0..prompts {
                call(serde_json::json!({"session_id":session,"cwd":cwd,
                    "hook_event_name":"UserPromptSubmit","prompt":"x"}));
            }
        }
        const N: usize = 20;
        std::thread::scope(|scope| {
            for i in 0..N {
                for session in ["a", "b"] {
                    let (cwd, events) = (&cwd, &events);
                    scope.spawn(move || {
                        let v = serde_json::json!({"session_id":session,"cwd":cwd,
                            "hook_event_name":"PostToolUse","tool_name":"Read",
                            "tool_input":{"file_path":format!("{cwd}/src/a.rs"),"i":i},
                            "tool_response":{"content":"fn a() {}"}});
                        handle(&v.to_string(), events).unwrap();
                    });
                }
            }
        });
        // A call that found the database busy spilled its records: bring them in.
        store(&events, &[]).unwrap();
        let conn = crate::db::open(
            &events.join("footprint.db"),
            std::time::Duration::from_secs(5),
        )
        .unwrap();
        let mut reads = std::collections::HashMap::<String, Vec<usize>>::new();
        for e in crate::db::export(&conn, None, None).unwrap() {
            if let Event::Read { session, task, .. } = e {
                reads.entry(session).or_default().push(task);
            }
        }
        drop(conn);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(reads["a"], vec![1; N]);
        assert_eq!(reads["b"], vec![0; N]);
    }

    #[test]
    fn the_hooks_git_commands_do_not_take_optional_locks() {
        let cmd = git_command(Path::new("."));
        let env: Vec<_> = cmd.get_envs().collect();
        assert!(env.contains(&(
            std::ffi::OsStr::new("GIT_OPTIONAL_LOCKS"),
            Some(std::ffi::OsStr::new("0"))
        )));
        // The one helper is the only place the hook starts git outside tests (its diffs'
        // text comes from `git_diff`, which takes no locks either).
        let source = include_str!("hook.rs");
        let code = source.split("#[cfg(test)]").next().unwrap();
        assert_eq!(code.matches("Command::new(\"git\")").count(), 0);
        assert_eq!(code.matches("diff_text::command(").count(), 1);
    }

    #[test]
    fn a_spill_is_imported_by_one_call_at_a_time_and_only_once() {
        let dir = std::env::temp_dir().join(format!("fp-hook-once-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sample =
            crate::events::parse(include_str!("../../tests/fixtures/events/sample.jsonl")).unwrap();
        spill_events(&dir, &sample[..3]).unwrap();
        spill_events(&dir, &sample[3..5]).unwrap();
        assert_eq!(spill_files(&dir).len(), 2);
        // Another call is importing: this one stores its own records and leaves the spill.
        let importing = import_lock(&dir).unwrap().unwrap();
        store(&dir, &sample[5..6]).unwrap();
        assert_eq!(spill_files(&dir).len(), 2);
        drop(importing);
        // Calls racing to import: every record goes in once.
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| store(&dir, &[]).unwrap());
            }
        });
        let conn = crate::db::open(&dir.join("footprint.db"), BUSY).unwrap();
        let all = crate::db::export(&conn, None, None).unwrap();
        drop(conn);
        let left = spill_files(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(all.len(), 6);
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn a_large_untracked_list_is_stored_capped_with_its_count() {
        let lined = |p: &str| crate::events::ChangedLines {
            path: p.into(),
            old: vec![(1, 1)],
            new: vec![(1, 1)],
        };
        let mut changed: Vec<String> = (0..5_000).map(|i| format!("out/f{i:05}")).collect();
        changed.push("src/a.rs".into());
        changed.sort();
        let (kept, omitted) = cap_changed(changed, &[lined("src/a.rs")]);
        assert_eq!(kept.len(), MAX_UNLINED + 1);
        assert_eq!(omitted, 5_000 - MAX_UNLINED);
        assert!(kept.contains(&"src/a.rs".to_owned()));
        // A small list is kept whole.
        let few = vec!["a".to_owned(), "b".to_owned()];
        assert_eq!(cap_changed(few.clone(), &[]), (few, 0));

        // Through the hook: the database holds the sample and the count.
        let root = std::env::temp_dir().join(format!("fp-hook-cap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("repo");
        let events = root.join("events");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        git_in(&repo, &["init", "-q"]);
        std::fs::write(repo.join("src/a.rs"), "fn a() {}\n").unwrap();
        git_in(&repo, &["add", "-A"]);
        git_in(&repo, &["commit", "-q", "-m", "1"]);
        let cwd = repo.to_string_lossy().into_owned();
        let call = |name: &str| {
            let v = serde_json::json!({"session_id":"c","cwd":cwd,"hook_event_name":name});
            handle(&v.to_string(), &events).unwrap();
        };
        call("UserPromptSubmit");
        std::fs::create_dir_all(repo.join("out")).unwrap();
        for i in 0..250 {
            std::fs::write(repo.join(format!("out/f{i:03}")), "x").unwrap();
        }
        call("Stop");
        let conn = crate::db::open(&events.join("footprint.db"), BUSY).unwrap();
        let ends: Vec<(usize, usize)> = crate::db::export(&conn, Some("c"), None)
            .unwrap()
            .into_iter()
            .filter_map(|e| match e {
                Event::TaskEnd {
                    changed, omitted, ..
                } => Some((changed.len(), omitted)),
                _ => None,
            })
            .collect();
        drop(conn);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(ends, [(MAX_UNLINED, 250 - MAX_UNLINED)]);
    }

    #[test]
    fn non_ascii_and_spaced_names_are_recorded_as_they_are() {
        let root = std::env::temp_dir().join(format!("fp-hook-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("repo");
        let events = root.join("events");
        std::fs::create_dir_all(&repo).unwrap();
        git_in(&repo, &["init", "-q"]);
        for f in ["caf\u{e9}.rs", "with space.rs", "q\"uote.rs"] {
            std::fs::write(repo.join(f), "a\nb\n").unwrap();
        }
        git_in(&repo, &["add", "-A"]);
        git_in(&repo, &["commit", "-q", "-m", "1"]);
        let cwd = repo.to_string_lossy().into_owned();
        let call = |name: &str| {
            let v = serde_json::json!({"session_id":"n","cwd":cwd,"hook_event_name":name});
            handle(&v.to_string(), &events).unwrap();
        };
        call("UserPromptSubmit");
        for f in ["caf\u{e9}.rs", "with space.rs", "q\"uote.rs"] {
            std::fs::write(repo.join(f), "a\nc\n").unwrap();
        }
        std::fs::write(repo.join("na\u{ef}ve new.rs"), "x\n").unwrap();
        call("Stop");
        let conn = crate::db::open(&events.join("footprint.db"), BUSY).unwrap();
        let ends: Vec<(Vec<String>, Vec<String>)> = crate::db::export(&conn, Some("n"), None)
            .unwrap()
            .into_iter()
            .filter_map(|e| match e {
                Event::TaskEnd { changed, lines, .. } => {
                    Some((changed, lines.into_iter().map(|l| l.path).collect()))
                }
                _ => None,
            })
            .collect();
        drop(conn);
        let _ = std::fs::remove_dir_all(&root);
        let v = |s: &[&str]| s.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            ends,
            [(
                v(&[
                    "caf\u{e9}.rs",
                    "na\u{ef}ve new.rs",
                    "q\"uote.rs",
                    "with space.rs"
                ]),
                v(&["caf\u{e9}.rs", "q\"uote.rs", "with space.rs"])
            )]
        );
    }

    #[test]
    fn dates() {
        // The format, not the clock.
        let t = now();
        assert_eq!(t.len(), 20);
        assert!(t.ends_with('Z'));
    }

    #[test]
    fn changed_lines_from_a_diff() {
        let diff = "diff --git a/x.rs b/x.rs\nindex 1..2 100644\n--- a/x.rs\n+++ b/x.rs\n@@ -3,2 +3 @@ fn a() {\n-a\n-b\n+c\n@@ -10,0 +10,4 @@\n+d\ndiff --git a/old.rs b/new.rs\nsimilarity index 90%\nrename from old.rs\nrename to new.rs\n--- a/old.rs\n+++ b/new.rs\n@@ -1 +1 @@\n-x\n+y\n";
        let got = parse_changed_lines(diff);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].path, "x.rs");
        assert_eq!(got[0].old, [(3, 2), (10, 0)]);
        assert_eq!(got[0].new, [(3, 1), (10, 4)]);
        assert_eq!((got[1].path.as_str(), got[1].old[0]), ("new.rs", (1, 1)));
    }
    /// PostToolUseFailure records failed edits with the error's kind, and they don't count
    /// as files the task changed.
    #[test]
    fn failed_edits_from_post_tool_use_failure_are_recorded() {
        let root = std::env::temp_dir().join(format!("fp-hook-failed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("repo");
        let events = root.join("events");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        git_in(&repo, &["init", "-q"]);
        std::fs::write(repo.join("src/a.rs"), "f();\n").unwrap();
        std::fs::write(repo.join("src/b.rs"), "fn b() {}\n").unwrap();
        git_in(&repo, &["add", "-A"]);
        git_in(&repo, &["commit", "-q", "-m", "1"]);
        let text = include_str!("../../tests/fixtures/hook/failed-edit.jsonl")
            .replace("/work/repo", &repo.to_string_lossy());
        for line in text.lines() {
            handle(line, &events).unwrap();
        }
        let conn = crate::db::open(&events.join("footprint.db"), BUSY).unwrap();
        let records = crate::db::export(&conn, Some("s1"), Some("hook")).unwrap();
        let edits: Vec<(bool, Option<&str>, &str, &str)> = records
            .iter()
            .filter_map(|e| match e {
                Event::Edit {
                    failed,
                    error,
                    path,
                    via,
                    ..
                } => Some((*failed, error.as_deref(), path.as_str(), via.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(
            edits,
            [
                (true, Some("not unique"), "src/a.rs", "Edit"),
                (true, Some("old_string not found"), "src/b.rs", "MultiEdit"),
            ]
        );
        assert!(
            crate::db::editing_tasks(&conn, &repo.to_string_lossy())
                .unwrap()
                .is_empty()
        );
        drop(conn);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn task_line(session: &str, at: &str) -> String {
        format!("{{\"kind\":\"task\",\"session\":\"{session}\",\"task\":1,\"at\":\"{at}\"}}")
    }

    #[test]
    fn a_malformed_spill_line_is_set_aside_and_the_rest_imported() {
        let dir = std::env::temp_dir().join(format!("fp-hook-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let text = format!(
            "{}\nthis is not json\n{}\n",
            task_line("a", "2026-12-21T11:33:00Z"),
            task_line("b", "2026-12-21T11:34:00Z")
        );
        std::fs::write(dir.join("spill.jsonl"), text).unwrap();
        store(&dir, &[]).unwrap();
        let conn = crate::db::open(&dir.join("footprint.db"), BUSY).unwrap();
        let all = crate::db::export(&conn, None, None).unwrap();
        assert_eq!(all.len(), 2);
        assert!(!dir.join("spill.jsonl").exists());
        let bad = std::fs::read_to_string(dir.join("spill.bad.jsonl")).unwrap();
        assert!(bad.contains("this is not json"));
        assert!(bad.starts_with("# 1 line(s)"));
        assert!(!bad.contains("\"session\":\"a\""));
        // The set-aside file is not itself re-imported or reported as waiting.
        assert!(spill_report(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stranded_spill_file_of_a_failed_import_is_imported() {
        let dir = std::env::temp_dir().join(format!("fp-hook-stranded-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("spill.424242.jsonl"),
            format!("{}\n", task_line("c", "2026-12-21T11:35:00Z")),
        )
        .unwrap();
        store(&dir, &[]).unwrap();
        let conn = crate::db::open(&dir.join("footprint.db"), BUSY).unwrap();
        assert_eq!(crate::db::export(&conn, None, None).unwrap().len(), 1);
        assert!(!dir.join("spill.424242.jsonl").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stale_spill_is_reported_with_its_size_and_start() {
        let dir = std::env::temp_dir().join(format!("fp-hook-report-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(spill_report(&dir).is_none());
        std::fs::write(
            dir.join("spill.jsonl"),
            format!(
                "{}\n{}\n",
                task_line("a", "2026-12-21T11:33:00Z"),
                task_line("b", "2026-12-21T12:00:00Z")
            ),
        )
        .unwrap();
        std::fs::write(
            dir.join("spill.7.jsonl"),
            format!("{}\n", task_line("c", "2026-12-21T11:00:00Z")),
        )
        .unwrap();
        assert_eq!(
            spill_report(&dir),
            Some((3, "2026-12-21T11:00:00Z".to_owned()))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lines_that_look_like_headers_are_a_hunks_content_in_changed_lines() {
        let got = parse_changed_lines(crate::diff_text::scratch::DIFF);
        assert_eq!(got.len(), 2);
        assert_eq!(
            (got[0].path.as_str(), got[1].path.as_str()),
            ("a.py", "b.py")
        );
        assert_eq!(got[0].old, [(2, 1), (8, 1)]);
        assert_eq!(got[0].new, [(2, 1), (8, 2)]);
    }

    #[test]
    fn diff_settings_do_not_move_changed_lines() {
        let repo = crate::diff_text::scratch::Repo::new("hook");
        let base = repo.git(&["rev-parse", "HEAD~"]);
        let check = || {
            let got = changed_lines(repo.path(), Some(&base));
            assert_eq!(got.len(), 2, "{got:?}");
            assert_eq!(got[0].path, "a.py");
            assert_eq!(got[0].new, [(2, 1), (8, 2)]);
        };
        // A diff against the working tree is where `mnemonicPrefix` counts.
        repo.git(&["config", "diff.mnemonicPrefix", "true"]);
        check();
        repo.unusual_settings();
        check();
    }
}
