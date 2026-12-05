//! Claude Code transcripts (`~/.claude/projects/<dir>/<session>.jsonl`, with subagents in
//! `<session>/subagents/*.jsonl`) to activity records.
//!
//! - A task begins at each prompt a person typed (a user message whose origin is `human`),
//!   not at the many messages the harness adds.
//! - Tokens come from each model response's usage, counted once per request (a response is
//!   written once per content block, each copy carrying the same usage).
//! - Each tool call is matched to its result, whose size is the bytes that came back into
//!   context. `Read`, `Edit`, `Write`, `Grep` and `Glob` map directly; `Bash` commands go
//!   through `shell::classify`; other tools are runs named `tool:<name>`.
//! - Paths are made relative to the repository the session ran in (found from its working
//!   directory); anything outside it is dropped.
//! - A subagent's records join the main session, under the task that was running when it
//!   started.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::Value;

use super::shell::{self, Act};
use crate::events::{EVENTS_VERSION, Event};
use crate::resolve::normalise;

/// Records for one session transcript and its subagents. `None` when the session didn't run
/// inside a git repository.
pub fn mine(transcript: &Path) -> Result<Option<Vec<Event>>> {
    let session = transcript
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown")
        .to_owned();
    let lines = read_lines(transcript)?;
    let Some(cwd) = lines
        .iter()
        .find_map(|e| e.get("cwd").and_then(Value::as_str))
    else {
        return Ok(None);
    };
    let Some(repo) = repo_root(Path::new(cwd)) else {
        return Ok(None);
    };

    let mut out = vec![Event::Session {
        version: EVENTS_VERSION,
        session: session.clone(),
        harness: "claude-code".into(),
        repo: Some(repo.to_string_lossy().into_owned()),
        commit: None,
        dirty: None,
        model: lines.iter().find_map(|e| {
            e.pointer("/message/model")
                .and_then(Value::as_str)
                .map(str::to_owned)
        }),
        at: lines.iter().find_map(|e| {
            e.get("timestamp")
                .and_then(Value::as_str)
                .map(str::to_owned)
        }),
    }];

    let mut walker = Walker::new(&session, &repo);
    let mut task_starts: Vec<(String, usize)> = Vec::new();
    for e in &lines {
        if is_human_prompt(e) {
            walker.task = task_starts.len();
            let at = e
                .get("timestamp")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if let Some(at) = &at {
                task_starts.push((at.clone(), walker.task));
            } else {
                task_starts.push((String::new(), walker.task));
            }
            out.push(Event::Task {
                session: session.clone(),
                task: walker.task,
                at,
                commit: None,
            });
            continue;
        }
        walker.event(e, &mut out);
    }

    let subagents = transcript.with_extension("").join("subagents");
    if let Ok(entries) = std::fs::read_dir(&subagents) {
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
            .collect();
        paths.sort();
        for path in paths {
            let lines = read_lines(&path)?;
            let started = lines
                .iter()
                .find_map(|e| e.get("timestamp").and_then(Value::as_str))
                .unwrap_or("");
            // The task running when it started: the last prompt at or before then.
            walker.task = task_starts
                .iter()
                .rev()
                .find(|(at, _)| at.as_str() <= started)
                .map_or(0, |(_, t)| *t);
            for e in &lines {
                walker.event(e, &mut out);
            }
        }
    }

    out.push(Event::End {
        session,
        commit: None,
        changed: Vec::new(),
    });
    Ok(Some(out))
}

fn read_lines(path: &Path) -> Result<Vec<Value>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    // A line that doesn't parse (a partly written last line) is skipped.
    Ok(text
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect())
}

/// The nearest directory at or above `dir` with a `.git`.
pub fn repo_root(dir: &Path) -> Option<PathBuf> {
    dir.ancestors()
        .find(|d| d.join(".git").exists())
        .map(Path::to_path_buf)
}

/// A prompt a person typed, as opposed to a message the harness or a tool added.
fn is_human_prompt(e: &Value) -> bool {
    e.get("type").and_then(Value::as_str) == Some("user")
        && e.get("isMeta").and_then(Value::as_bool) != Some(true)
        && e.pointer("/origin/kind").and_then(Value::as_str) == Some("human")
}

/// Turns transcript lines into records, remembering pending tool calls and counted requests.
struct Walker<'a> {
    session: &'a str,
    repo: &'a Path,
    task: usize,
    /// Tool calls waiting for their result: id to (tool, input, working directory).
    pending: HashMap<String, (String, Value, PathBuf)>,
    /// Requests whose usage has been counted.
    counted: HashSet<String>,
}

impl<'a> Walker<'a> {
    fn new(session: &'a str, repo: &'a Path) -> Self {
        Walker {
            session,
            repo,
            task: 0,
            pending: HashMap::new(),
            counted: HashSet::new(),
        }
    }

    fn event(&mut self, e: &Value, out: &mut Vec<Event>) {
        let cwd = e
            .get("cwd")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| self.repo.to_path_buf());
        match e.get("type").and_then(Value::as_str) {
            Some("assistant") => {
                let Some(message) = e.get("message") else {
                    return;
                };
                let request = message
                    .get("id")
                    .and_then(Value::as_str)
                    .or_else(|| e.get("requestId").and_then(Value::as_str))
                    .map(str::to_owned);
                if let (Some(usage), Some(request)) = (message.get("usage"), request)
                    && self.counted.insert(request)
                {
                    let n = |k: &str| usage.get(k).and_then(Value::as_u64).unwrap_or(0);
                    out.push(Event::Tokens {
                        session: self.session.to_owned(),
                        task: self.task,
                        input: n("input_tokens"),
                        cache_read: n("cache_read_input_tokens"),
                        cache_write: n("cache_creation_input_tokens"),
                        output: n("output_tokens"),
                    });
                }
                for block in content(message) {
                    if block.get("type").and_then(Value::as_str) == Some("tool_use")
                        && let (Some(id), Some(name)) = (
                            block.get("id").and_then(Value::as_str),
                            block.get("name").and_then(Value::as_str),
                        )
                    {
                        let input = block.get("input").cloned().unwrap_or(Value::Null);
                        self.pending
                            .insert(id.to_owned(), (name.to_owned(), input, cwd.clone()));
                    }
                }
            }
            Some("user") => {
                let Some(message) = e.get("message") else {
                    return;
                };
                for block in content(message) {
                    if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                        continue;
                    }
                    let Some(id) = block.get("tool_use_id").and_then(Value::as_str) else {
                        continue;
                    };
                    let Some((name, input, cwd)) = self.pending.remove(id) else {
                        continue;
                    };
                    let bytes = result_bytes(block.get("content"));
                    tool_events(
                        self.session,
                        self.repo,
                        self.task,
                        &name,
                        &input,
                        &cwd,
                        bytes,
                        out,
                    );
                }
            }
            _ => {}
        }
    }
}

/// Records for one tool call of a Claude Code session and the size of its result. Shared by
/// the transcript adapter and `fp hook`.
#[allow(clippy::too_many_arguments)]
pub fn tool_events(
    session: &str,
    repo: &Path,
    task: usize,
    name: &str,
    input: &Value,
    cwd: &Path,
    bytes: u64,
    out: &mut Vec<Event>,
) {
    let s = |k: &str| input.get(k).and_then(Value::as_str);
    let session = session.to_owned();
    match name {
        "Read" => {
            if let Some((in_repo, path)) = s("file_path").and_then(|p| file_place(repo, cwd, p)) {
                let offset = input.get("offset").and_then(Value::as_u64);
                let limit = input.get("limit").and_then(Value::as_u64);
                let start = offset.or(limit.map(|_| 1));
                let end = match (start, limit) {
                    (Some(s), Some(l)) => Some(s + l.saturating_sub(1)),
                    _ => None,
                };
                out.push(Event::Read {
                    session,
                    task,
                    repo: in_repo,
                    path,
                    start_line: start.map(|v| v as usize),
                    end_line: end.map(|v| v as usize),
                    bytes: Some(bytes),
                    via: "Read".into(),
                });
            }
        }
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => {
            let file = s("file_path").or_else(|| s("notebook_path"));
            if let Some((in_repo, path)) = file.and_then(|p| file_place(repo, cwd, p)) {
                out.push(Event::Edit {
                    session,
                    task,
                    repo: in_repo,
                    path,
                    via: name.to_owned(),
                });
            }
        }
        "Grep" | "Glob" => {
            // A search outside every git checkout isn't recorded, as a read there isn't.
            let Some((in_repo, path)) = search_place(repo, cwd, s("path")) else {
                return;
            };
            out.push(Event::Search {
                session,
                task,
                repo: in_repo,
                via: name.to_owned(),
                pattern: s("pattern").map(str::to_owned),
                path,
                bytes: Some(bytes),
            })
        }
        "Bash" => {
            let acts = shell::classify(s("command").unwrap_or(""));
            // The output is one block for the whole command line: it goes with the one
            // read or search when there is one, else with the first, else the first run.
            let carrier = acts
                .iter()
                .position(|a| matches!(a, Act::Read { .. } | Act::Search { .. }))
                .or_else(|| (!acts.is_empty()).then_some(0));
            for (i, act) in acts.into_iter().enumerate() {
                let b = (Some(i) == carrier).then_some(bytes);
                match act {
                    Act::Read {
                        path,
                        start_line,
                        end_line,
                        via,
                    } => {
                        if let Some((in_repo, path)) = file_place(repo, cwd, &path) {
                            out.push(Event::Read {
                                session: session.clone(),
                                task,
                                repo: in_repo,
                                path,
                                start_line,
                                end_line,
                                bytes: b,
                                via,
                            });
                        }
                    }
                    Act::Search { via, pattern, path } => {
                        let Some((in_repo, path)) = search_place(repo, cwd, path.as_deref()) else {
                            continue;
                        };
                        out.push(Event::Search {
                            session: session.clone(),
                            task,
                            repo: in_repo,
                            via,
                            pattern,
                            path,
                            bytes: b,
                        })
                    }
                    Act::Edit { path, via } => {
                        if let Some((in_repo, path)) = file_place(repo, cwd, &path) {
                            out.push(Event::Edit {
                                session: session.clone(),
                                task,
                                repo: in_repo,
                                path,
                                via,
                            });
                        }
                    }
                    Act::Run { program } => out.push(Event::Run {
                        session: session.clone(),
                        task,
                        program,
                        bytes: b,
                    }),
                }
            }
        }
        _ => out.push(Event::Run {
            session,
            task,
            program: format!("tool:{name}"),
            bytes: Some(bytes),
        }),
    }
}

/// `path` made absolute against `cwd`, with `~` expanded.
fn absolute(cwd: &Path, path: &str) -> Option<PathBuf> {
    let expanded = match path.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME").map(|h| PathBuf::from(h).join(rest))?,
        None if path == "~" => std::env::var_os("HOME").map(PathBuf::from)?,
        None => PathBuf::from(path),
    };
    Some(normalise(&cwd.join(expanded)))
}

/// The repository a path is in and the path relative to its checkout: the nearest
/// directory above it with a `.git`, a worktree standing for the repository its `.git` file
/// points to. `None` outside any git checkout.
pub fn locate(cwd: &Path, path: &str) -> Option<(PathBuf, String)> {
    let abs = absolute(cwd, path)?;
    let root = abs.ancestors().find(|d| d.join(".git").exists())?;
    let rel = abs.strip_prefix(root).ok()?.to_string_lossy().into_owned();
    let dot_git = root.join(".git");
    let repo = if dot_git.is_file() {
        // A worktree: `gitdir: <repository>/.git/worktrees/<name>`.
        std::fs::read_to_string(&dot_git)
            .ok()
            .and_then(|t| {
                let target = PathBuf::from(t.trim().strip_prefix("gitdir:")?.trim());
                let git_dir = target
                    .ancestors()
                    .find(|a| a.file_name().is_some_and(|n| n == ".git"))?;
                git_dir.parent().map(Path::to_path_buf)
            })
            .unwrap_or_else(|| root.to_path_buf())
    } else {
        root.to_path_buf()
    };
    Some((repo, rel))
}

/// Where a path is, as a record gives it: the repository when it isn't the session's own
/// (`None` when it is), and the path relative to its checkout.
fn place(session_repo: &Path, cwd: &Path, path: &str) -> Option<(Option<String>, String)> {
    let (repo, rel) = locate(cwd, path)?;
    let other = (repo != session_repo).then(|| repo.to_string_lossy().into_owned());
    Some((other, rel))
}

/// A file a record can name: in some git checkout, and not the checkout's root itself.
fn file_place(session_repo: &Path, cwd: &Path, path: &str) -> Option<(Option<String>, String)> {
    place(session_repo, cwd, path).filter(|(_, rel)| !rel.is_empty())
}

/// Where a search looked: its path (none for a checkout's root), or the working directory's
/// checkout when it named none. `None` when that is outside every git checkout.
fn search_place(
    session_repo: &Path,
    cwd: &Path,
    path: Option<&str>,
) -> Option<(Option<String>, Option<String>)> {
    let (repo, rel) = place(session_repo, cwd, path.unwrap_or("."))?;
    Some((repo, (!rel.is_empty()).then_some(rel)))
}

fn content(message: &Value) -> impl Iterator<Item = &Value> {
    message
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// The size of a tool result's text, whether a string or a list of text blocks.
fn result_bytes(content: Option<&Value>) -> u64 {
    match content {
        Some(Value::String(s)) => s.len() as u64,
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .map(|t| t.len() as u64)
            .sum(),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worktrees_are_the_same_project() {
        let dir = std::env::temp_dir().join(format!("fp-worktree-{}", std::process::id()));
        let repo = dir.join("repo");
        let tree = dir.join("work/feature");
        std::fs::create_dir_all(repo.join(".git/worktrees/feature")).unwrap();
        std::fs::create_dir_all(tree.join("src")).unwrap();
        std::fs::write(
            tree.join(".git"),
            format!(
                "gitdir: {}\n",
                repo.join(".git/worktrees/feature").display()
            ),
        )
        .unwrap();
        let other = dir.join("elsewhere");
        std::fs::create_dir_all(&other).unwrap();
        let in_tree = place(&repo, &tree, "src/a.rs");
        let outside = place(&repo, &other, "x.rs");
        // Another repository is recorded as such.
        let second = dir.join("second");
        std::fs::create_dir_all(second.join(".git")).unwrap();
        let in_second = place(&repo, &second, "lib.py");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(in_tree, Some((None, "src/a.rs".to_owned())));
        assert_eq!(outside, None);
        assert_eq!(
            in_second,
            Some((
                Some(second.to_string_lossy().into_owned()),
                "lib.py".to_owned()
            ))
        );
    }

    /// A transcript in a temporary repository: a prompt, a Read, a Bash read and an edit.
    #[test]
    fn a_small_session() {
        let dir = std::env::temp_dir().join(format!("fp-claude-{}", std::process::id()));
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        let cwd = repo.to_string_lossy();
        let lines = [
            serde_json::json!({"type":"user","cwd":cwd,"timestamp":"2026-12-05T10:00:00Z","origin":{"kind":"human"},"message":{"content":"fix it"}}),
            serde_json::json!({"type":"assistant","cwd":cwd,"message":{"id":"m1","model":"x","usage":{"input_tokens":10,"cache_read_input_tokens":100,"cache_creation_input_tokens":5,"output_tokens":7},"content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":format!("{cwd}/src/a.rs"),"offset":10,"limit":5}}]}}),
            // The same response's second content block repeats its usage.
            serde_json::json!({"type":"assistant","cwd":cwd,"message":{"id":"m1","usage":{"input_tokens":10,"cache_read_input_tokens":100,"cache_creation_input_tokens":5,"output_tokens":7},"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"sed -n '1,20p' src/b.rs && cat /etc/hosts"}}]}}),
            serde_json::json!({"type":"user","cwd":cwd,"message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"12345"},{"type":"tool_result","tool_use_id":"t2","content":[{"type":"text","text":"abc"}]}]}}),
            serde_json::json!({"type":"assistant","cwd":cwd,"message":{"id":"m2","content":[{"type":"tool_use","id":"t3","name":"Edit","input":{"file_path":"src/a.rs"}}]}}),
            serde_json::json!({"type":"user","cwd":cwd,"message":{"content":[{"type":"tool_result","tool_use_id":"t3","content":"ok"}]}}),
        ];
        let transcript = dir.join("s1.jsonl");
        let text: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        std::fs::write(&transcript, text.join("\n")).unwrap();

        let events = mine(&transcript).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        let kinds: Vec<&str> = events
            .iter()
            .map(|e| match e {
                Event::Session { .. } => "session",
                Event::Task { .. } => "task",
                Event::Tokens { .. } => "tokens",
                Event::Read { .. } => "read",
                Event::Search { .. } => "search",
                Event::Edit { .. } => "edit",
                Event::Run { .. } => "run",
                Event::TaskEnd { .. } => "task_end",
                Event::End { .. } => "end",
            })
            .collect();
        // One tokens record (m1 counted once; m2 has no usage); /etc/hosts is outside.
        assert_eq!(
            kinds,
            ["session", "task", "tokens", "read", "read", "edit", "end"]
        );
        assert_eq!(
            events[3],
            Event::Read {
                session: "s1".into(),
                task: 0,
                repo: None,
                path: "src/a.rs".into(),
                start_line: Some(10),
                end_line: Some(14),
                bytes: Some(5),
                via: "Read".into(),
            }
        );
        assert_eq!(
            events[4],
            Event::Read {
                session: "s1".into(),
                task: 0,
                repo: None,
                path: "src/b.rs".into(),
                start_line: Some(1),
                end_line: Some(20),
                bytes: Some(3),
                via: "sed".into(),
            }
        );
    }
}
