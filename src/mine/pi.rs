//! pi session transcripts (`~/.pi/agent/sessions/<cwd>/<session>.jsonl`, version 3) to activity
//! records.
//!
//! - A task begins at each `user` message: pi writes tool results as `toolResult` messages, so
//!   a user message is a prompt a person typed.
//! - `model_change` sets the provider and model; an assistant message can name another (a
//!   subagent or a switch), and its `usage` counts once per response, however many tool calls
//!   it holds. A model is recorded provider-qualified (`opencode-go/deepseek-v4.1-flash`),
//!   and a positive `usage.cost.total` with whether the provider reported it.
//! - A `compaction` or `branch_summary` entry, or a `usage` entry of kind `cache_warm`, with
//!   all four usage counts is one `tokens` record with its purpose, counted once per entry id.
//!   A summary's model is the one in force (pi's own summary uses it) unless an extension
//!   provided it (`fromHook: true`), where the entry names no model; a `cache_warm` entry
//!   names its provider and model itself. Other usage kinds and tool results' usage are left
//!   out: they can report calls fp reads elsewhere (a subagent's session, nested tool calls).
//! - Tool calls map as Claude Code's do: `read`, `write`, `edit` and `bash` directly; `grep`,
//!   `find` and `ls` are searches; `bash` goes through `shell::classify`. A result's text is the
//!   bytes that came back into context.
//! - Paths are made relative to the git checkout they are in, and name its repository when it
//!   isn't the session's (see `super::checkouts`), exactly as for Claude Code.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde_json::{Value, json};

use super::checkouts::Checkouts;
use super::claude::{self, PathMap};
use crate::events::{EVENTS_VERSION, Event};

/// Records for one pi session transcript. `None` when the session didn't run inside a git
/// repository.
pub fn mine(transcript: &Path) -> Result<Option<Vec<Event>>> {
    mine_mapped(transcript, &[])
}

/// As `mine`, with the transcript's paths mapped to this machine's first.
pub fn mine_mapped(transcript: &Path, maps: &[PathMap]) -> Result<Option<Vec<Event>>> {
    let mut out = Vec::new();
    let found = mine_mapped_into(transcript, maps, &mut |e| {
        out.push(e);
        Ok(())
    })?;
    Ok(found.then_some(out))
}

/// As `mine_mapped`, sending each record to `emit` as its transcript line is read instead of
/// holding the session in memory. Returns whether the session ran in a git repository.
pub fn mine_mapped_into(
    transcript: &Path,
    maps: &[PathMap],
    emit: &mut dyn FnMut(Event) -> Result<()>,
) -> Result<bool> {
    let session = transcript
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown")
        .to_owned();
    let Some(cwd) = claude::find_cwd(transcript, maps)? else {
        return Ok(false);
    };

    // Before any path is placed: the worktrees the session added, the mapped checkout the
    // records name most before path rewriting, and session metadata.
    let mut checkouts = Checkouts::default();
    let mut named_counts = vec![0usize; maps.len()];
    let mut model_change: Option<String> = None;
    let mut message_model: Option<String> = None;
    let mut first_line_seen = false;
    let mut first_at: Option<String> = None;
    // `Some` once the first `session` line is seen; its timestamp may be absent.
    let mut session_at: Option<Option<String>> = None;
    claude::each_line(transcript, |line| {
        for (i, m) in maps.iter().enumerate() {
            named_counts[i] += line.matches(&m.from).count();
        }
        let Ok(mut e) = serde_json::from_str::<Value>(line) else {
            return Ok(true);
        };
        if !maps.is_empty() {
            claude::map_value(&mut e, maps);
        }
        if !first_line_seen {
            first_line_seen = true;
            first_at = e
                .get("timestamp")
                .and_then(Value::as_str)
                .map(str::to_owned);
        }
        if e.get("type").and_then(Value::as_str) == Some("session") && session_at.is_none() {
            session_at = Some(
                e.get("timestamp")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            );
        }
        if model_change.is_none() && e.get("type").and_then(Value::as_str) == Some("model_change") {
            model_change = qualified(
                e.get("provider").and_then(Value::as_str),
                e.get("modelId").and_then(Value::as_str),
            );
        }
        if message_model.is_none()
            && let Some(message) = e.get("message")
        {
            message_model = qualified(
                message.get("provider").and_then(Value::as_str),
                message
                    .get("responseModel")
                    .and_then(Value::as_str)
                    .or_else(|| message.get("model").and_then(Value::as_str)),
            );
        }
        learn_checkouts_line(&mut checkouts, &cwd, &e);
        Ok(true)
    })?;

    let named_most = maps
        .iter()
        .zip(named_counts)
        .filter(|(_, n)| *n > 0)
        .max_by_key(|(_, n)| *n)
        .map(|(m, _)| m.to.clone());
    let Some(repo) = checkouts
        .locate(Path::new(&cwd), ".")
        .or_else(|| checkouts.locate(Path::new(named_most.as_deref()?), "."))
        .map(|p| p.root)
    else {
        return Ok(false);
    };
    let at = match session_at {
        Some(timestamp) => timestamp,
        None => first_at,
    };

    let mut sink = claude::Sink::new(emit);
    sink.send(Event::Session {
        version: EVENTS_VERSION,
        session: session.clone(),
        harness: "pi".into(),
        repo: Some(repo.to_string_lossy().into_owned()),
        commit: None,
        dirty: None,
        model: model_change.or(message_model),
        at,
    })?;

    let mut walker = Walker::new(&session, &repo, &checkouts);
    claude::each_value(transcript, maps, |e| {
        match e.get("type").and_then(Value::as_str) {
            Some("model_change") => {
                if let Some(model) = e.get("modelId").and_then(Value::as_str) {
                    walker.model = Some(model.to_owned());
                    walker.provider = e.get("provider").and_then(Value::as_str).map(str::to_owned);
                }
            }
            Some("message")
                if e.pointer("/message/role").and_then(Value::as_str) == Some("user") =>
            {
                if walker.started {
                    walker.task += 1;
                }
                walker.started = true;
                let at = e
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                sink.send(Event::Task {
                    session: session.clone(),
                    task: walker.task,
                    at,
                    commit: None,
                })?;
            }
            Some("message") => {
                let mut batch = Vec::new();
                walker.message(&e, &mut batch);
                for event in batch {
                    sink.send(event)?;
                }
            }
            Some("compaction") => {
                if let Some(event) = walker.compaction(&e) {
                    sink.send(event)?;
                }
            }
            Some("branch_summary") => {
                if let Some(event) = walker.branch_summary(&e) {
                    sink.send(event)?;
                }
            }
            Some("usage") => {
                if let Some(event) = walker.usage(&e) {
                    sink.send(event)?;
                }
            }
            _ => {}
        }
        Ok(true)
    })?;
    sink.send(Event::End {
        session,
        commit: None,
        changed: Vec::new(),
    })?;
    Ok(true)
}

/// Every `.jsonl` session under `dir`, recursively: pi keeps them in a directory named for the
/// session's working directory, so a whole `sessions/` tree is one argument.
pub fn transcripts(dir: &Path) -> Result<Vec<PathBuf>> {
    fn visit(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)?
            .flatten()
            .map(|e| e.path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                visit(&path, out)?;
            } else if path.extension().is_some_and(|x| x == "jsonl") {
                out.push(path);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    visit(dir, &mut out)?;
    out.sort();
    Ok(out)
}

/// The worktrees a line added, if it is an assistant bash call, before any path is placed.
fn learn_checkouts_line(checkouts: &mut Checkouts, session_cwd: &str, e: &Value) {
    if e.get("type").and_then(Value::as_str) != Some("message")
        || e.pointer("/message/role").and_then(Value::as_str) != Some("assistant")
    {
        return;
    }
    let cwd = Path::new(e.get("cwd").and_then(Value::as_str).unwrap_or(session_cwd));
    let Some(message) = e.get("message") else {
        return;
    };
    for block in claude::content(message) {
        if block.get("type").and_then(Value::as_str) == Some("toolCall")
            && block.get("name").and_then(Value::as_str) == Some("bash")
            && let Some(command) = block.pointer("/arguments/command").and_then(Value::as_str)
        {
            checkouts.learn(cwd, command);
        }
    }
}

/// A pi tool call in the shape the records' shared tool reader takes: Claude Code's tool names
/// and arguments. Other tools keep their name and arguments and become runs.
fn canonical(name: &str, input: &Value) -> (String, Value) {
    let s = |k: &str| input.get(k).and_then(Value::as_str);
    match name {
        "read" => (
            "Read".into(),
            json!({"file_path": s("path"), "offset": input.get("offset"), "limit": input.get("limit")}),
        ),
        "write" => ("Write".into(), json!({"file_path": s("path")})),
        "edit" => (
            "Edit".into(),
            json!({"file_path": s("path").or_else(|| s("file_path"))}),
        ),
        "bash" => ("Bash".into(), json!({"command": s("command")})),
        "grep" => (
            "Grep".into(),
            json!({"pattern": s("pattern"), "path": s("path")}),
        ),
        "find" => (
            "Glob".into(),
            json!({"pattern": s("pattern"), "path": s("path")}),
        ),
        "ls" => ("Glob".into(), json!({"pattern": "*", "path": s("path")})),
        _ => (name.to_owned(), input.clone()),
    }
}

/// A model qualified by its provider (`provider/model`), when both are known. A model that
/// already starts with its provider isn't qualified twice.
fn qualified(provider: Option<&str>, model: Option<&str>) -> Option<String> {
    let provider = provider.filter(|p| !p.is_empty());
    let model = model.filter(|m| !m.is_empty())?;
    match provider {
        Some(p) if model.starts_with(&format!("{p}/")) => Some(model.to_owned()),
        Some(p) => Some(format!("{p}/{model}")),
        None => Some(model.to_owned()),
    }
}

/// The four whole token counts and the positive cost fields of a usage object.
type UsageCounts = (u64, u64, u64, u64, Option<f64>, Option<bool>);

/// The four whole token counts and the positive cost fields of a usage object, or `None`
/// when any count is missing, null, non-numeric or not a whole number: a message without
/// counts gives no tokens record, never zero tokens.
fn usage_counts(usage: &Value) -> Option<UsageCounts> {
    let count = |k: &str| usage.get(k).and_then(Value::as_u64);
    let (Some(input), Some(cache_read), Some(cache_write), Some(output)) = (
        count("input"),
        count("cacheRead"),
        count("cacheWrite"),
        count("output"),
    ) else {
        return None;
    };
    let cost = usage
        .pointer("/cost/total")
        .and_then(Value::as_f64)
        .filter(|c| *c > 0.0);
    let cost_from_provider = cost.map(|_| {
        usage
            .pointer("/cost/totalFromProvider")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    });
    Some((
        input,
        cache_read,
        cache_write,
        output,
        cost,
        cost_from_provider,
    ))
}

/// A tool call waiting for its result.
struct Pending {
    name: String,
    input: Value,
    cwd: PathBuf,
}

/// Turns a pi session's messages into records, remembering pending tool calls and counted
/// responses.
struct Walker<'a> {
    session: &'a str,
    repo: &'a Path,
    checkouts: &'a Checkouts,
    task: usize,
    /// Whether a user message has started the first task.
    started: bool,
    /// The provider the last `model_change` set.
    provider: Option<String>,
    /// The model the last `model_change` set.
    model: Option<String>,
    /// The latest successful assistant message's own provider and model.
    answered: Option<(Option<String>, String)>,
    pending: HashMap<String, Pending>,
    /// Responses whose usage has been counted.
    counted: HashSet<String>,
}

impl<'a> Walker<'a> {
    fn new(session: &'a str, repo: &'a Path, checkouts: &'a Checkouts) -> Self {
        Walker {
            session,
            repo,
            checkouts,
            task: 0,
            started: false,
            provider: None,
            model: None,
            answered: None,
            pending: HashMap::new(),
            counted: HashSet::new(),
        }
    }

    /// Whether this entry's id hasn't been counted yet (entries without one always count).
    fn first_time(&mut self, e: &Value) -> bool {
        e.get("id")
            .and_then(Value::as_str)
            .is_none_or(|id| self.counted.insert(id.to_owned()))
    }

    /// A model call recorded by an entry of its own (compaction, branch summary, cache warm),
    /// when its usage has all four whole counts and its id wasn't counted already.
    fn token_entry(&mut self, e: &Value, purpose: &str, model: Option<String>) -> Option<Event> {
        let (input, cache_read, cache_write, output, cost, cost_from_provider) =
            usage_counts(e.get("usage")?)?;
        if !self.first_time(e) {
            return None;
        }
        Some(Event::Tokens {
            at: None,
            agent: None,
            model,
            session: self.session.to_owned(),
            task: self.task,
            input,
            cache_read,
            cache_write,
            output,
            cost,
            cost_from_provider,
            purpose: Some(purpose.to_owned()),
        })
    }

    /// The model a pi-generated summary is recorded with, only when confirmed: not provided
    /// by an extension, and the latest `model_change` and the latest successful assistant
    /// message name the same provider and model (a selection can be a virtual model that pi
    /// routes to another one, which the entry doesn't name).
    fn confirmed_model(&self, from_extension: bool) -> Option<String> {
        if from_extension {
            return None;
        }
        match (&self.provider, &self.model, &self.answered) {
            (provider, Some(model), Some((answered_provider, answered_model)))
                if answered_provider == provider && answered_model == model =>
            {
                qualified(provider.as_deref(), Some(model.as_str()))
            }
            _ => None,
        }
    }

    fn compaction(&mut self, e: &Value) -> Option<Event> {
        let from_extension = e.get("fromHook").and_then(Value::as_bool) == Some(true);
        let model = self.confirmed_model(from_extension);
        self.token_entry(e, "compaction", model)
    }

    fn branch_summary(&mut self, e: &Value) -> Option<Event> {
        let from_extension = e.get("fromHook").and_then(Value::as_bool) == Some(true);
        let model = self.confirmed_model(from_extension);
        self.token_entry(e, "branch_summary", model)
    }

    /// A pi usage entry that can't be counted twice: cache warming is its own model call,
    /// with its provider and model named on the entry. Other kinds (such as `subagent`) are
    /// left out, as is a tool result's usage.
    fn usage(&mut self, e: &Value) -> Option<Event> {
        if e.get("kind").and_then(Value::as_str) != Some("cache_warm") {
            return None;
        }
        let model = qualified(
            e.get("provider").and_then(Value::as_str),
            e.get("model").and_then(Value::as_str),
        );
        self.token_entry(e, "cache_warm", model)
    }

    fn message(&mut self, e: &Value, out: &mut Vec<Event>) {
        let Some(message) = e.get("message") else {
            return;
        };
        let cwd = e
            .get("cwd")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| self.repo.to_path_buf());
        match message.get("role").and_then(Value::as_str) {
            Some("assistant") => {
                // A failed or aborted request isn't an answer: virtual routing leaves the
                // selected (virtual) name on it.
                let successful = message
                    .get("stopReason")
                    .and_then(Value::as_str)
                    .is_none_or(|r| r != "error" && r != "aborted");
                if successful && let Some(model) = message.get("model").and_then(Value::as_str) {
                    self.answered = Some((
                        message
                            .get("provider")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        model.to_owned(),
                    ));
                }
                let provider = message
                    .get("provider")
                    .and_then(Value::as_str)
                    .or(self.provider.as_deref());
                let model = qualified(
                    provider,
                    message
                        .get("responseModel")
                        .and_then(Value::as_str)
                        .or_else(|| message.get("model").and_then(Value::as_str))
                        .or(self.model.as_deref()),
                );
                let request = e
                    .get("id")
                    .and_then(Value::as_str)
                    .or_else(|| message.get("responseId").and_then(Value::as_str))
                    .map(str::to_owned);
                if let Some(usage) = message.get("usage")
                    && let Some((input, cache_read, cache_write, output, cost, cost_from_provider)) =
                        usage_counts(usage)
                    && request
                        .as_ref()
                        .is_none_or(|r| self.counted.insert(r.clone()))
                {
                    out.push(Event::Tokens {
                        at: None,
                        agent: None,
                        model,
                        session: self.session.to_owned(),
                        task: self.task,
                        input,
                        cache_read,
                        cache_write,
                        output,
                        cost,
                        cost_from_provider,
                        purpose: None,
                    });
                }
                for block in claude::content(message) {
                    if block.get("type").and_then(Value::as_str) == Some("toolCall")
                        && let (Some(id), Some(name)) = (
                            block.get("id").and_then(Value::as_str),
                            block.get("name").and_then(Value::as_str),
                        )
                    {
                        self.pending.insert(
                            id.to_owned(),
                            Pending {
                                name: name.to_owned(),
                                input: block.get("arguments").cloned().unwrap_or(Value::Null),
                                cwd: cwd.clone(),
                            },
                        );
                    }
                }
            }
            Some("toolResult") => {
                let Some(id) = message.get("toolCallId").and_then(Value::as_str) else {
                    return;
                };
                let Some(pending) = self.pending.remove(id) else {
                    return;
                };
                let content = message.get("content");
                let bytes = claude::result_bytes(content);
                let text = claude::result_text(content);
                let (name, input) = canonical(&pending.name, &pending.input);
                let failed = message.get("isError").and_then(Value::as_bool) == Some(true);
                if failed
                    && claude::failed_edit_event(
                        self.session,
                        self.repo,
                        self.checkouts,
                        self.task,
                        &name,
                        &input,
                        &pending.cwd,
                        text.as_deref(),
                        out,
                    )
                {
                    return;
                }
                if let Some(e) = claude::check_event(
                    self.session,
                    self.task,
                    &name,
                    &input,
                    failed,
                    text.as_deref(),
                ) {
                    out.push(e);
                }
                // A tool error did nothing: like the hook, it isn't a read, search, edit or
                // run. A failed edit and a failed check were kept above.
                if failed {
                    return;
                }
                claude::tool_events(
                    self.session,
                    self.repo,
                    self.checkouts,
                    self.task,
                    &name,
                    &input,
                    &pending.cwd,
                    bytes,
                    text.as_deref(),
                    out,
                );
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION: &str = include_str!("../../tests/fixtures/pi/session.jsonl");

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fp-pi-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, name: &str, lines: &[Value]) -> PathBuf {
        let path = dir.join(name);
        let text: Vec<String> = lines.iter().map(Value::to_string).collect();
        std::fs::write(&path, text.join("\n") + "\n").unwrap();
        path
    }

    /// Tokens by model, summed from the fixture's own `usage`.
    fn usage_totals(lines: &[Value]) -> HashMap<String, [u64; 4]> {
        let mut out: HashMap<String, [u64; 4]> = HashMap::new();
        for e in lines {
            let Some(message) = e.get("message") else {
                continue;
            };
            let Some(usage) = message.get("usage") else {
                continue;
            };
            let model = qualified(
                message.get("provider").and_then(Value::as_str),
                message
                    .get("responseModel")
                    .and_then(Value::as_str)
                    .or_else(|| message.get("model").and_then(Value::as_str)),
            )
            .unwrap_or_else(|| "unknown".into());
            let n = |k: &str| usage.get(k).and_then(Value::as_u64);
            let (Some(input), Some(cache_read), Some(cache_write), Some(output)) =
                (n("input"), n("cacheRead"), n("cacheWrite"), n("output"))
            else {
                continue;
            };
            let t = out.entry(model).or_default();
            t[0] += input;
            t[1] += cache_read;
            t[2] += cache_write;
            t[3] += output;
        }
        out
    }

    #[test]
    fn a_made_up_session_keeps_its_usage_per_model_and_its_activity() {
        let dir = temp("made-up");
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let fixture = dir.join("session.jsonl");
        std::fs::write(
            &fixture,
            SESSION.replace("/work/demo", &repo.to_string_lossy()),
        )
        .unwrap();
        let lines: Vec<Value> = SESSION
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        let expected = usage_totals(&lines);
        let events = mine(&fixture).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        let session = events
            .iter()
            .find_map(|e| match e {
                Event::Session {
                    harness,
                    model,
                    repo,
                    ..
                } => Some((harness.as_str(), model.as_deref(), repo.clone())),
                _ => None,
            })
            .unwrap();
        assert_eq!(session.0, "pi");
        assert_eq!(session.1, Some("opencode-go/deepseek-v4.1-flash"));
        // One task for the prompt, not for each tool result.
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, Event::Task { .. }))
                .count(),
            1
        );
        let mut got: HashMap<String, [u64; 4]> = HashMap::new();
        for e in &events {
            if let Event::Tokens {
                model,
                input,
                cache_read,
                cache_write,
                output,
                ..
            } = e
            {
                let t = got.entry(model.clone().unwrap_or_default()).or_default();
                t[0] += input;
                t[1] += cache_read;
                t[2] += cache_write;
                t[3] += output;
            }
        }
        assert_eq!(got, expected);
        // Everything after the prompt is in task 0, as the hook records it.
        for e in &events {
            match e {
                Event::Tokens { task, .. }
                | Event::Read { task, .. }
                | Event::Search { task, .. }
                | Event::Edit { task, .. }
                | Event::Run { task, .. }
                | Event::Check { task, .. }
                | Event::TaskEnd { task, .. }
                | Event::Checkout { task, .. } => assert_eq!(*task, 0, "{e:?}"),
                _ => {}
            }
        }
        // Both tool calls in one response were recorded, once each.
        let paths: Vec<(&str, &str)> = events
            .iter()
            .filter_map(|e| match e {
                Event::Read { path, .. } => Some(("read", path.as_str())),
                Event::Search { path, via, .. } => {
                    let _ = via;
                    Some(("search", path.as_deref().unwrap_or("")))
                }
                Event::Edit { path, .. } => Some(("edit", path.as_str())),
                Event::Run { program, .. } => Some(("run", program.as_str())),
                _ => None,
            })
            .collect();
        assert!(paths.contains(&("read", "docs/units.md")), "{paths:?}");
        assert!(paths.contains(&("read", "src/convert.py")), "{paths:?}");
        assert!(
            paths.contains(&("edit", "examples/temperature.txt")),
            "{paths:?}"
        );
        assert!(
            paths
                .iter()
                .any(|(kind, path)| *kind == "search" && path.contains("tests")),
            "{paths:?}"
        );
    }

    #[test]
    fn a_model_switch_splits_each_response_into_its_model() {
        let dir = temp("models");
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let cwd = repo.to_string_lossy();
        let lines = [
            json!({"type":"session","version":3,"id":"s","timestamp":"2026-12-09T12:00:00.000Z","cwd":cwd}),
            json!({"type":"model_change","id":"m0","timestamp":"2026-12-09T12:00:01.000Z","provider":"p","modelId":"first"}),
            json!({"type":"message","id":"u1","timestamp":"2026-12-09T12:00:02.000Z","message":{"role":"user","content":[{"type":"text","text":"go"}]}}),
            json!({"type":"message","id":"a1","timestamp":"2026-12-09T12:00:03.000Z","message":{"role":"assistant","model":"first","usage":{"input":10,"cacheRead":20,"cacheWrite":3,"output":4},"content":[{"type":"toolCall","id":"t1","name":"read","arguments":{"path":"a.py"}},{"type":"toolCall","id":"t2","name":"read","arguments":{"path":"b.py"}}]}}),
            json!({"type":"message","id":"r1","timestamp":"2026-12-09T12:00:04.000Z","message":{"role":"toolResult","toolCallId":"t1","toolName":"read","isError":false,"content":[{"type":"text","text":"one"}]}}),
            json!({"type":"message","id":"r2","timestamp":"2026-12-09T12:00:05.000Z","message":{"role":"toolResult","toolCallId":"t2","toolName":"read","isError":false,"content":[{"type":"text","text":"two"}]}}),
            json!({"type":"model_change","id":"m1","timestamp":"2026-12-09T12:00:06.000Z","provider":"p","modelId":"second"}),
            json!({"type":"message","id":"a2","timestamp":"2026-12-09T12:00:07.000Z","message":{"role":"assistant","model":"second","usage":{"input":5,"cacheRead":6,"cacheWrite":0,"output":7},"content":[{"type":"text","text":"done"}]}}),
        ];
        let transcript = write(&dir, "s.jsonl", &lines);
        let events = mine(&transcript).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let tokens: Vec<(&str, usize, [u64; 4])> = events
            .iter()
            .filter_map(|e| match e {
                Event::Tokens {
                    model,
                    input,
                    cache_read,
                    cache_write,
                    output,
                    ..
                } => Some((
                    model.as_deref().unwrap_or(""),
                    events
                        .iter()
                        .filter(|x| matches!(x, Event::Task { .. }))
                        .count(),
                    [*input, *cache_read, *cache_write, *output],
                )),
                _ => None,
            })
            .collect();
        assert_eq!(
            tokens,
            [
                ("p/first", 1, [10, 20, 3, 4]),
                ("p/second", 1, [5, 6, 0, 7])
            ]
        );
        // Both tool calls of the first response were read, not lost when the second came.
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, Event::Read { .. }))
                .count(),
            2
        );
    }

    #[test]
    fn every_pi_tool_maps_to_the_same_activity_as_claude_code() {
        let dir = temp("tools");
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("src/a.rs"), "fn a() {}\n").unwrap();
        let cwd = repo.to_string_lossy();
        let pi = [
            json!({"type":"session","version":3,"id":"s","timestamp":"2026-12-09T12:00:00.000Z","cwd":cwd}),
            json!({"type":"message","id":"u","timestamp":"2026-12-09T12:00:01.000Z","message":{"role":"user","content":[{"type":"text","text":"go"}]}}),
            json!({"type":"message","id":"a1","timestamp":"2026-12-09T12:00:02.000Z","message":{"role":"assistant","model":"m","usage":{"input":1,"cacheRead":2,"cacheWrite":3,"output":4},"content":[{"type":"toolCall","id":"t1","name":"read","arguments":{"path":"src/a.rs","offset":2,"limit":3}}]}}),
            json!({"type":"message","id":"r1","timestamp":"2026-12-09T12:00:03.000Z","message":{"role":"toolResult","toolCallId":"t1","toolName":"read","isError":false,"content":[{"type":"text","text":"abc"}]}}),
            json!({"type":"message","id":"a2","timestamp":"2026-12-09T12:00:04.000Z","message":{"role":"assistant","model":"m","usage":{"input":1,"cacheRead":2,"cacheWrite":3,"output":4},"content":[{"type":"toolCall","id":"t2","name":"bash","arguments":{"command":"sed -n '1,20p' src/a.rs"}}]}}),
            json!({"type":"message","id":"r2","timestamp":"2026-12-09T12:00:05.000Z","message":{"role":"toolResult","toolCallId":"t2","toolName":"bash","isError":false,"content":[{"type":"text","text":"abcd"}]}}),
            json!({"type":"message","id":"a3","timestamp":"2026-12-09T12:00:06.000Z","message":{"role":"assistant","model":"m","usage":{"input":1,"cacheRead":2,"cacheWrite":3,"output":4},"content":[{"type":"toolCall","id":"t3","name":"grep","arguments":{"pattern":"fn","path":"src"}}]}}),
            json!({"type":"message","id":"r3","timestamp":"2026-12-09T12:00:07.000Z","message":{"role":"toolResult","toolCallId":"t3","toolName":"grep","isError":false,"content":[{"type":"text","text":"src/a.rs:1:fn a() {}"}]}}),
            json!({"type":"message","id":"a4","timestamp":"2026-12-09T12:00:08.000Z","message":{"role":"assistant","model":"m","usage":{"input":1,"cacheRead":2,"cacheWrite":3,"output":4},"content":[{"type":"toolCall","id":"t4","name":"find","arguments":{"pattern":"*.rs","path":"src"}}]}}),
            json!({"type":"message","id":"r4","timestamp":"2026-12-09T12:00:09.000Z","message":{"role":"toolResult","toolCallId":"t4","toolName":"find","isError":false,"content":[{"type":"text","text":"src/a.rs"}]}}),
            json!({"type":"message","id":"a5","timestamp":"2026-12-09T12:00:10.000Z","message":{"role":"assistant","model":"m","usage":{"input":1,"cacheRead":2,"cacheWrite":3,"output":4},"content":[{"type":"toolCall","id":"t5","name":"ls","arguments":{"path":"src"}}]}}),
            json!({"type":"message","id":"r5","timestamp":"2026-12-09T12:00:11.000Z","message":{"role":"toolResult","toolCallId":"t5","toolName":"ls","isError":false,"content":[{"type":"text","text":"a.rs"}]}}),
            json!({"type":"message","id":"a6","timestamp":"2026-12-09T12:00:12.000Z","message":{"role":"assistant","model":"m","usage":{"input":1,"cacheRead":2,"cacheWrite":3,"output":4},"content":[{"type":"toolCall","id":"t6","name":"write","arguments":{"path":"src/b.rs","content":"fn b() {}\n"}}]}}),
            json!({"type":"message","id":"r6","timestamp":"2026-12-09T12:00:13.000Z","message":{"role":"toolResult","toolCallId":"t6","toolName":"write","isError":false,"content":[{"type":"text","text":"ok"}]}}),
            json!({"type":"message","id":"a7","timestamp":"2026-12-09T12:00:14.000Z","message":{"role":"assistant","model":"m","usage":{"input":1,"cacheRead":2,"cacheWrite":3,"output":4},"content":[{"type":"toolCall","id":"t7","name":"edit","arguments":{"path":"src/a.rs","edits":[]}}]}}),
            json!({"type":"message","id":"r7","timestamp":"2026-12-09T12:00:15.000Z","message":{"role":"toolResult","toolCallId":"t7","toolName":"edit","isError":false,"content":[{"type":"text","text":"ok"}]}}),
            json!({"type":"message","id":"a8","timestamp":"2026-12-09T12:00:16.000Z","message":{"role":"assistant","model":"m","usage":{"input":1,"cacheRead":2,"cacheWrite":3,"output":4},"content":[{"type":"toolCall","id":"t8","name":"bash","arguments":{"command":"cargo test -q"}}]}}),
            json!({"type":"message","id":"r8","timestamp":"2026-12-09T12:00:17.000Z","message":{"role":"toolResult","toolCallId":"t8","toolName":"bash","isError":false,"content":[{"type":"text","text":"test result: FAILED. 0 passed; 1 failed"}]}}),
        ];
        // The Claude Code equivalent: one response per tool call, with its result on the user
        // message that follows.
        let mut claude = vec![
            json!({"type":"user","cwd":cwd,"timestamp":"2026-12-09T12:00:01.000Z","origin":{"kind":"human"},"message":{"content":"go"}}),
        ];
        let calls = [
            (
                "t1",
                "Read",
                json!({"file_path":format!("{cwd}/src/a.rs"),"offset":2,"limit":3}),
                "abc",
            ),
            (
                "t2",
                "Bash",
                json!({"command":"sed -n '1,20p' src/a.rs"}),
                "abcd",
            ),
            (
                "t3",
                "Grep",
                json!({"pattern":"fn","path":"src"}),
                "src/a.rs:1:fn a() {}",
            ),
            (
                "t4",
                "Glob",
                json!({"pattern":"*.rs","path":"src"}),
                "src/a.rs",
            ),
            ("t5", "Glob", json!({"pattern":"*","path":"src"}), "a.rs"),
            (
                "t6",
                "Write",
                json!({"file_path":format!("{cwd}/src/b.rs")}),
                "ok",
            ),
            (
                "t7",
                "Edit",
                json!({"file_path":format!("{cwd}/src/a.rs")}),
                "ok",
            ),
            (
                "t8",
                "Bash",
                json!({"command":"cargo test -q"}),
                "test result: FAILED. 0 passed; 1 failed",
            ),
        ];
        for (id, name, input, text) in calls {
            claude.push(json!({"type":"assistant","cwd":cwd,"message":{"id":format!("m{id}"),"usage":{"input_tokens":1,"cache_read_input_tokens":2,"cache_creation_input_tokens":3,"output_tokens":4},"content":[{"type":"tool_use","id":id,"name":name,"input":input}]}}));
            claude.push(json!({"type":"user","cwd":cwd,"message":{"content":[{"type":"tool_result","tool_use_id":id,"content":text}]}}));
        }
        let pi_path = write(&dir, "pi.jsonl", &pi);
        let claude_path = write(&dir, "claude.jsonl", &claude);
        let pi_events = mine(&pi_path).unwrap().unwrap();
        let claude_events = claude::mine(&claude_path).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let activity = |events: &[Event]| -> Vec<String> {
            events
                .iter()
                .filter_map(|e| match e {
                    Event::Read {
                        path,
                        start_line,
                        end_line,
                        bytes,
                        via,
                        ..
                    } => Some(format!(
                        "read {path} {start_line:?} {end_line:?} {bytes:?} {via}"
                    )),
                    Event::Search {
                        via,
                        pattern,
                        path,
                        bytes,
                        ..
                    } => Some(format!("search {via} {pattern:?} {path:?} {bytes:?}")),
                    Event::Edit { path, via, .. } => Some(format!("edit {path} {via}")),
                    Event::Run { program, bytes, .. } => Some(format!("run {program} {bytes:?}")),
                    Event::Check {
                        check,
                        program,
                        passed,
                        ..
                    } => Some(format!("check {check} {program} {passed}")),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(activity(&pi_events), activity(&claude_events));
    }

    #[test]
    fn provider_qualified_model_and_cost_come_from_the_session() {
        let dir = temp("cost");
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("src/a.rs"), "fn a() {}\n").unwrap();
        let cwd = repo.to_string_lossy();
        let fixture = dir.join("session.jsonl");
        std::fs::write(
            &fixture,
            include_str!("../../tests/fixtures/pi/opencode-go-cost.jsonl")
                .replace("/work/repo", &cwd),
        )
        .unwrap();
        let events = mine(&fixture).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        let session = events
            .iter()
            .find_map(|e| match e {
                Event::Session { harness, model, .. } => Some((harness.as_str(), model.as_deref())),
                _ => None,
            })
            .unwrap();
        assert_eq!(session, ("pi", Some("opencode-go/deepseek-v4.1-flash")));

        let tokens: Vec<(Option<&str>, Option<f64>, Option<bool>)> = events
            .iter()
            .filter_map(|e| match e {
                Event::Tokens {
                    model,
                    cost,
                    cost_from_provider,
                    ..
                } => Some((model.as_deref(), *cost, *cost_from_provider)),
                _ => None,
            })
            .collect();
        assert_eq!(
            tokens,
            [
                (
                    Some("opencode-go/deepseek-v4.1-flash"),
                    Some(0.0123),
                    Some(true)
                ),
                (
                    Some("opencode-go/deepseek-v4.1-flash"),
                    Some(0.004),
                    Some(false)
                ),
                (Some("opencode-go/deepseek-v4.1-flash"), None, None),
            ]
        );
        let first = events
            .iter()
            .find(|e| matches!(e, Event::Tokens { cost: Some(_), .. }))
            .unwrap();
        let json = serde_json::to_string(first).unwrap();
        assert!(json.contains(r#""cost":0.0123"#), "{json}");
        assert!(json.contains(r#""cost_from_provider":true"#), "{json}");
        // The zero-cost response leaves both fields out.
        let last = events
            .iter()
            .rev()
            .find(|e| matches!(e, Event::Tokens { .. }))
            .unwrap();
        let json = serde_json::to_string(last).unwrap();
        assert!(!json.contains(r#""cost""#), "{json}");
        assert!(!json.contains("cost_from_provider"), "{json}");
        assert!(events.iter().any(|e| matches!(e, Event::Edit { .. })));
    }

    #[test]
    fn failed_pi_edits_record_the_error_kind() {
        let dir = temp("failed-edits");
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let fixture = dir.join("failed.jsonl");
        std::fs::write(
            &fixture,
            include_str!("../../tests/fixtures/pi/failed-edits.jsonl")
                .replace("/work/repo", &repo.to_string_lossy()),
        )
        .unwrap();
        let events = mine(&fixture).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let edits: Vec<(bool, Option<&str>, &str, &str)> = events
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
                (true, Some("old_string not found"), "src/b.rs", "Edit"),
            ]
        );
        assert!(
            events
                .iter()
                .filter(|e| matches!(e, Event::Edit { .. }))
                .all(|e| serde_json::to_string(e)
                    .unwrap()
                    .contains(r#""failed":true"#))
        );
    }

    #[test]
    fn failed_reads_and_edits_are_counted_like_the_hook() {
        let dir = temp("failed-tools");
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let fixture = dir.join("failed-tools.jsonl");
        std::fs::write(
            &fixture,
            include_str!("../../tests/fixtures/pi/failed-tools.jsonl")
                .replace("/work/repo", &repo.to_string_lossy()),
        )
        .unwrap();
        let events = mine(&fixture).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let reads: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                Event::Read { path, .. } => Some(path.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(reads, ["src/a.rs"]);
        let edits: Vec<(bool, Option<&str>, &str)> = events
            .iter()
            .filter_map(|e| match e {
                Event::Edit {
                    failed,
                    error,
                    path,
                    ..
                } => Some((*failed, error.as_deref(), path.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(
            edits,
            [
                (false, None, "src/a.rs"),
                (true, Some("old_string not found"), "src/b.rs"),
            ]
        );
    }

    #[test]
    fn a_compaction_is_one_tokens_record_with_its_usage_and_the_model_confirmed() {
        let dir = temp("compaction");
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let cwd = repo.to_string_lossy();
        let usage = |input: u64, output: u64, cost: f64, from: bool| {
            json!({"input": input, "cacheRead": 3, "cacheWrite": 4, "output": output,
                   "cost": {"total": cost, "totalFromProvider": from}})
        };
        let compaction = |id: &str, from_hook: bool, usage: Value| {
            json!({"type": "compaction", "id": id, "timestamp": "2026-12-09T12:00:09.000Z",
                   "summary": "s", "firstKeptEntryId": "x", "tokensBefore": 100,
                   "usage": usage, "fromHook": from_hook,
                   "systemMessage": {"role": "system", "content": "sys"}})
        };
        let lines = [
            json!({"type":"session","version":3,"id":"s","timestamp":"2026-12-09T12:00:00.000Z","cwd":cwd}),
            json!({"type":"model_change","id":"m0","timestamp":"2026-12-09T12:00:01.000Z","provider":"p","modelId":"first"}),
            // Before the first prompt: task 0, but no answer yet, so no model.
            compaction("c0", false, usage(1, 2, 0.0, false)),
            json!({"type":"message","id":"u1","timestamp":"2026-12-09T12:00:02.000Z","message":{"role":"user","content":[{"type":"text","text":"go"}]}}),
            json!({"type":"message","id":"a1","timestamp":"2026-12-09T12:00:03.000Z","message":{"role":"assistant","provider":"p","model":"first","stopReason":"stop","content":[{"type":"text","text":"ok"}]}}),
            // Confirmed by the answer: the model is named. A positive cost with its reporter.
            compaction("c1", false, usage(10, 20, 0.5, true)),
            // The same entry id again counts once.
            compaction("c1", false, usage(10, 20, 0.5, true)),
            // Extension-provided: the entry names no model, so none is recorded.
            compaction("c2", true, usage(30, 40, 0.0, false)),
            // Missing, null, non-numeric, empty, all-null or partial usage: no record, never zeros.
            json!({"type":"compaction","id":"c3","timestamp":"2026-12-09T12:00:10.000Z","summary":"s","firstKeptEntryId":"x","tokensBefore":100}),
            json!({"type":"compaction","id":"c3n","timestamp":"2026-12-09T12:00:10.000Z","summary":"s","firstKeptEntryId":"x","tokensBefore":100,"usage":null}),
            json!({"type":"compaction","id":"c3s","timestamp":"2026-12-09T12:00:10.000Z","summary":"s","firstKeptEntryId":"x","tokensBefore":100,"usage":"100 tokens"}),
            json!({"type":"compaction","id":"c3e","timestamp":"2026-12-09T12:00:10.000Z","summary":"s","firstKeptEntryId":"x","tokensBefore":100,"usage":{}}),
            json!({"type":"compaction","id":"c3a","timestamp":"2026-12-09T12:00:10.000Z","summary":"s","firstKeptEntryId":"x","tokensBefore":100,"usage":{"input":null,"cacheRead":null,"cacheWrite":null,"output":null}}),
            json!({"type":"compaction","id":"c3t","timestamp":"2026-12-09T12:00:10.000Z","summary":"s","firstKeptEntryId":"x","tokensBefore":100,"usage":{"input":"5","output":"7","cacheRead":true,"cacheWrite":4}}),
            json!({"type":"compaction","id":"c3p","timestamp":"2026-12-09T12:00:10.000Z","summary":"s","firstKeptEntryId":"x","tokensBefore":100,"usage":{"input":5,"cacheRead":3,"output":4}}),
            json!({"type":"message","id":"u2","timestamp":"2026-12-09T12:00:11.000Z","message":{"role":"user","content":[{"type":"text","text":"again"}]}}),
            json!({"type":"model_change","id":"m1","timestamp":"2026-12-09T12:00:12.000Z","provider":"p","modelId":"second"}),
            // Right after a switch, no answer confirms the new selection yet.
            compaction("c4", false, usage(50, 60, 0.25, false)),
            json!({"type":"message","id":"a2","timestamp":"2026-12-09T12:00:13.000Z","message":{"role":"assistant","provider":"p","model":"second","stopReason":"toolUse","content":[{"type":"text","text":"ok"}]}}),
            // Confirmed again; zeros pi wrote stay zeros.
            compaction(
                "c5",
                false,
                json!({"input":0,"cacheRead":0,"cacheWrite":0,"output":0}),
            ),
        ];
        let transcript = write(&dir, "s.jsonl", &lines);
        let events = mine(&transcript).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        type Row<'a> = (
            usize,
            Option<&'a str>,
            Option<&'a str>,
            [u64; 4],
            Option<f64>,
            Option<bool>,
            Option<&'a str>,
            Option<&'a str>,
        );
        let tokens: Vec<Row> = events
            .iter()
            .filter_map(|e| match e {
                Event::Tokens {
                    task,
                    model,
                    purpose,
                    input,
                    cache_read,
                    cache_write,
                    output,
                    cost,
                    cost_from_provider,
                    at,
                    agent,
                    ..
                } => Some((
                    *task,
                    model.as_deref(),
                    purpose.as_deref(),
                    [*input, *cache_read, *cache_write, *output],
                    *cost,
                    *cost_from_provider,
                    at.as_deref(),
                    agent.as_deref(),
                )),
                _ => None,
            })
            .collect();
        assert_eq!(
            tokens,
            [
                (
                    0,
                    None,
                    Some("compaction"),
                    [1, 3, 4, 2],
                    None,
                    None,
                    None,
                    None
                ),
                (
                    0,
                    Some("p/first"),
                    Some("compaction"),
                    [10, 3, 4, 20],
                    Some(0.5),
                    Some(true),
                    None,
                    None
                ),
                (
                    0,
                    None,
                    Some("compaction"),
                    [30, 3, 4, 40],
                    None,
                    None,
                    None,
                    None
                ),
                (
                    1,
                    None,
                    Some("compaction"),
                    [50, 3, 4, 60],
                    Some(0.25),
                    Some(false),
                    None,
                    None
                ),
                (
                    1,
                    Some("p/second"),
                    Some("compaction"),
                    [0, 0, 0, 0],
                    None,
                    None,
                    None,
                    None
                ),
            ]
        );
        // A record with a purpose is never written without one, and ordinary calls have none.
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(
                    e,
                    Event::Tokens {
                        purpose: Some(_),
                        ..
                    }
                ))
                .count(),
            5
        );
    }

    #[test]
    fn a_compaction_names_a_model_only_when_the_change_and_latest_answer_agree() {
        let dir = temp("compaction-model");
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let cwd = repo.to_string_lossy();
        let change = |id: &str, provider: &str, model: &str| json!({"type":"model_change","id":id,"timestamp":"2026-12-09T12:00:01.000Z","provider":provider,"modelId":model});
        let answer = |id: &str,
                      provider: &str,
                      model: &str,
                      stop: Option<&str>,
                      response: Option<&str>| {
            let mut message = json!({"role":"assistant","provider":provider,"model":model,
                                     "content":[{"type":"text","text":"ok"}]});
            if let Some(stop) = stop {
                message["stopReason"] = json!(stop);
            }
            if let Some(response) = response {
                message["responseModel"] = json!(response);
            }
            json!({"type":"message","id":id,"timestamp":"2026-12-09T12:00:02.000Z","message":message})
        };
        let compaction = |id: &str| {
            json!({"type":"compaction","id":id,"timestamp":"2026-12-09T12:00:09.000Z",
                   "summary":"s","firstKeptEntryId":"x","tokensBefore":100,
                   "usage":{"input":1,"cacheRead":3,"cacheWrite":4,"output":2},"fromHook":false})
        };
        let lines = [
            json!({"type":"session","version":3,"id":"s","timestamp":"2026-12-09T12:00:00.000Z","cwd":cwd}),
            json!({"type":"message","id":"u1","timestamp":"2026-12-09T12:00:00.500Z","message":{"role":"user","content":[{"type":"text","text":"go"}]}}),
            // A virtual selection routed to a physical model: the answer names another model.
            change("m0", "router", "auto"),
            answer("a0", "openai", "gpt-5.6-luna", Some("stop"), None),
            compaction("c1"),
            // A failed request leaves the virtual name on its message; it isn't an answer.
            change("m1", "router", "auto2"),
            answer("a1", "router", "auto2", Some("error"), None),
            compaction("c2"),
            // The change and the latest answer agree; responseModel doesn't decide.
            change("m2", "p", "good"),
            answer("a2", "p", "good", Some("toolUse"), Some("alias")),
            compaction("c3"),
            // Right after a switch, no answer confirms the new selection.
            change("m3", "p", "new"),
            compaction("c4"),
            // An answer by another model doesn't confirm it.
            answer("a3", "q", "other", Some("stop"), None),
            compaction("c5"),
            // An aborted answer doesn't either; the latest successful one still differs.
            answer("a4", "p", "new", Some("aborted"), None),
            compaction("c6"),
            // A successful answer naming the selected model does.
            answer("a5", "p", "new", Some("stop"), None),
            compaction("c7"),
        ];
        let transcript = write(&dir, "s.jsonl", &lines);
        let events = mine(&transcript).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let models: Vec<Option<&str>> = events
            .iter()
            .filter_map(|e| match e {
                Event::Tokens {
                    purpose: Some(p),
                    model,
                    ..
                } if p == "compaction" => Some(model.as_deref()),
                _ => None,
            })
            .collect();
        assert_eq!(
            models,
            [None, None, Some("p/good"), None, None, None, Some("p/new")]
        );
    }

    #[test]
    fn a_branch_summary_is_one_tokens_record_with_its_usage_and_the_model_confirmed() {
        let dir = temp("branch-summary");
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let cwd = repo.to_string_lossy();
        let usage = |input: u64, output: u64, cost: f64, from: bool| {
            json!({"input": input, "cacheRead": 3, "cacheWrite": 4, "output": output,
                   "cost": {"total": cost, "totalFromProvider": from}})
        };
        let summary = |id: &str, from_hook: bool, usage: Value| {
            json!({"type": "branch_summary", "id": id, "timestamp": "2026-12-09T12:00:09.000Z",
                   "fromId": "x", "summary": "s", "usage": usage, "fromHook": from_hook})
        };
        let lines = [
            json!({"type":"session","version":3,"id":"s","timestamp":"2026-12-09T12:00:00.000Z","cwd":cwd}),
            json!({"type":"model_change","id":"m0","timestamp":"2026-12-09T12:00:01.000Z","provider":"p","modelId":"first"}),
            json!({"type":"message","id":"u1","timestamp":"2026-12-09T12:00:02.000Z","message":{"role":"user","content":[{"type":"text","text":"go"}]}}),
            json!({"type":"message","id":"a1","timestamp":"2026-12-09T12:00:03.000Z","message":{"role":"assistant","provider":"p","model":"first","stopReason":"stop","content":[{"type":"text","text":"ok"}]}}),
            summary("b0", false, usage(10, 20, 0.5, true)),
            summary("b0", false, usage(10, 20, 0.5, true)),
            summary("b1", true, usage(30, 40, 0.0, false)),
            json!({"type":"branch_summary","id":"b2","timestamp":"2026-12-09T12:00:10.000Z","fromId":"x","summary":"s"}),
            json!({"type":"branch_summary","id":"b2n","timestamp":"2026-12-09T12:00:10.000Z","fromId":"x","summary":"s","usage":null}),
            json!({"type":"branch_summary","id":"b2e","timestamp":"2026-12-09T12:00:10.000Z","fromId":"x","summary":"s","usage":{}}),
            json!({"type":"branch_summary","id":"b2p","timestamp":"2026-12-09T12:00:10.000Z","fromId":"x","summary":"s","usage":{"input":5,"cacheRead":3,"output":4}}),
            json!({"type":"message","id":"u2","timestamp":"2026-12-09T12:00:11.000Z","message":{"role":"user","content":[{"type":"text","text":"again"}]}}),
            json!({"type":"model_change","id":"m1","timestamp":"2026-12-09T12:00:12.000Z","provider":"p","modelId":"second"}),
            summary("b3", false, usage(50, 60, 0.25, false)),
            json!({"type":"message","id":"a2","timestamp":"2026-12-09T12:00:13.000Z","message":{"role":"assistant","provider":"p","model":"second","stopReason":"toolUse","content":[{"type":"text","text":"ok"}]}}),
            summary(
                "b4",
                false,
                json!({"input":0,"cacheRead":0,"cacheWrite":0,"output":0}),
            ),
        ];
        let transcript = write(&dir, "s.jsonl", &lines);
        let events = mine(&transcript).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        type Row<'a> = (
            usize,
            Option<&'a str>,
            Option<&'a str>,
            [u64; 4],
            Option<f64>,
            Option<bool>,
        );
        let tokens: Vec<Row> = events
            .iter()
            .filter_map(|e| match e {
                Event::Tokens {
                    task,
                    model,
                    purpose,
                    input,
                    cache_read,
                    cache_write,
                    output,
                    cost,
                    cost_from_provider,
                    at,
                    agent,
                    ..
                } => {
                    assert!(at.is_none() && agent.is_none());
                    Some((
                        *task,
                        model.as_deref(),
                        purpose.as_deref(),
                        [*input, *cache_read, *cache_write, *output],
                        *cost,
                        *cost_from_provider,
                    ))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            tokens,
            [
                (
                    0,
                    Some("p/first"),
                    Some("branch_summary"),
                    [10, 3, 4, 20],
                    Some(0.5),
                    Some(true)
                ),
                (0, None, Some("branch_summary"), [30, 3, 4, 40], None, None),
                (
                    1,
                    None,
                    Some("branch_summary"),
                    [50, 3, 4, 60],
                    Some(0.25),
                    Some(false)
                ),
                (
                    1,
                    Some("p/second"),
                    Some("branch_summary"),
                    [0, 0, 0, 0],
                    None,
                    None
                ),
            ]
        );
    }

    #[test]
    fn a_cache_warm_usage_entry_is_one_tokens_record_and_other_usage_kinds_are_left_out() {
        let dir = temp("usage-entry");
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let cwd = repo.to_string_lossy();
        let full =
            |input: u64| json!({"input": input, "cacheRead": 3, "cacheWrite": 4, "output": 5});
        let warm = |id: &str, usage: Value| {
            json!({"type":"usage","id":id,"timestamp":"2026-12-09T12:00:09.000Z",
                   "kind":"cache_warm","provider":"p","model":"warm","usage":usage})
        };
        let lines = [
            json!({"type":"session","version":3,"id":"s","timestamp":"2026-12-09T12:00:00.000Z","cwd":cwd}),
            json!({"type":"model_change","id":"m0","timestamp":"2026-12-09T12:00:01.000Z","provider":"p","modelId":"first"}),
            json!({"type":"message","id":"u1","timestamp":"2026-12-09T12:00:02.000Z","message":{"role":"user","content":[{"type":"text","text":"go"}]}}),
            json!({"type":"message","id":"a1","timestamp":"2026-12-09T12:00:03.000Z","message":{"role":"assistant","provider":"p","model":"first","stopReason":"stop","usage":{"input":1,"cacheRead":2,"cacheWrite":3,"output":4},"content":[{"type":"toolCall","id":"t1","name":"read","arguments":{"path":"a.py"}}]}}),
            json!({"type":"message","id":"r1","timestamp":"2026-12-09T12:00:04.000Z","message":{"role":"toolResult","toolCallId":"t1","toolName":"read","isError":false,"content":[{"type":"text","text":"ok"}],"usage":{"input":100,"cacheRead":100,"cacheWrite":100,"output":100}}}),
            warm(
                "w1",
                json!({"input":2,"cacheRead":3,"cacheWrite":4,"output":5,"cost":{"total":0.1,"totalFromProvider":false}}),
            ),
            warm("w1", full(2)),
            json!({"type":"usage","id":"w2","timestamp":"2026-12-09T12:00:10.000Z","kind":"cache_warm","provider":"p","model":"warm"}),
            json!({"type":"usage","id":"w2n","timestamp":"2026-12-09T12:00:10.000Z","kind":"cache_warm","provider":"p","model":"warm","usage":null}),
            json!({"type":"usage","id":"w2e","timestamp":"2026-12-09T12:00:10.000Z","kind":"cache_warm","provider":"p","model":"warm","usage":{}}),
            json!({"type":"usage","id":"w2p","timestamp":"2026-12-09T12:00:10.000Z","kind":"cache_warm","provider":"p","model":"warm","usage":{"input":5,"cacheRead":3,"output":4}}),
            json!({"type":"usage","id":"s1","timestamp":"2026-12-09T12:00:11.000Z","kind":"subagent","provider":"p","model":"sub","usage":full(9)}),
        ];
        let transcript = write(&dir, "s.jsonl", &lines);
        let events = mine(&transcript).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        type Row<'a> = (
            Option<&'a str>,
            Option<&'a str>,
            [u64; 4],
            Option<f64>,
            Option<bool>,
        );
        let tokens: Vec<Row> = events
            .iter()
            .filter_map(|e| match e {
                Event::Tokens {
                    model,
                    purpose,
                    input,
                    cache_read,
                    cache_write,
                    output,
                    cost,
                    cost_from_provider,
                    ..
                } => Some((
                    model.as_deref(),
                    purpose.as_deref(),
                    [*input, *cache_read, *cache_write, *output],
                    *cost,
                    *cost_from_provider,
                )),
                _ => None,
            })
            .collect();
        assert_eq!(
            tokens,
            [
                (Some("p/first"), None, [1, 2, 3, 4], None, None),
                (
                    Some("p/warm"),
                    Some("cache_warm"),
                    [2, 3, 4, 5],
                    Some(0.1),
                    Some(false)
                ),
            ]
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Read { path, .. } if path == "a.py"))
        );
    }

    #[test]
    fn a_session_without_a_compaction_writes_the_same_records() {
        let dir = temp("no-compaction");
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let cwd = repo.to_string_lossy();
        let lines = [
            json!({"type":"session","version":3,"id":"s","timestamp":"2026-12-09T12:00:00.000Z","cwd":cwd}),
            json!({"type":"model_change","id":"m0","timestamp":"2026-12-09T12:00:01.000Z","provider":"p","modelId":"first"}),
            json!({"type":"message","id":"u1","timestamp":"2026-12-09T12:00:02.000Z","message":{"role":"user","content":[{"type":"text","text":"go"}]}}),
            json!({"type":"message","id":"a1","timestamp":"2026-12-09T12:00:03.000Z","message":{"role":"assistant","model":"first","usage":{"input":10,"cacheRead":20,"cacheWrite":3,"output":4},"content":[{"type":"text","text":"ok"}]}}),
        ];
        let mut with = lines.to_vec();
        with.push(json!({"type":"compaction","id":"c1","timestamp":"2026-12-09T12:00:04.000Z","summary":"s","firstKeptEntryId":"x","tokensBefore":100,"usage":{"input":1,"cacheRead":0,"cacheWrite":0,"output":2},"fromHook":true}));
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::create_dir_all(dir.join("b")).unwrap();
        // Same file name (which names the session), in two directories.
        let plain = mine(&write(&dir, "a/s.jsonl", &lines)).unwrap().unwrap();
        let compacted = mine(&write(&dir, "b/s.jsonl", &with)).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let kept: Vec<&Event> = compacted
            .iter()
            .filter(|e| {
                !matches!(
                    e,
                    Event::Tokens {
                        purpose: Some(_),
                        ..
                    }
                )
            })
            .collect();
        assert_eq!(kept, plain.iter().collect::<Vec<_>>());
        assert!(
            compacted
                .iter()
                .any(|e| matches!(e, Event::Tokens { purpose: Some(p), .. } if p == "compaction"))
        );
    }

    #[test]
    fn a_whole_pi_sessions_tree_is_read_recursively() {
        let dir = temp("tree");
        std::fs::create_dir_all(dir.join("work/repo")).unwrap();
        std::fs::write(dir.join("top.jsonl"), "{}\n").unwrap();
        std::fs::write(dir.join("work/repo/s.jsonl"), "{}\n").unwrap();
        std::fs::write(dir.join("work/repo/notes.txt"), "").unwrap();
        let found = transcripts(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let names: Vec<String> = found
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["top.jsonl", "s.jsonl"]);
    }

    #[test]
    fn an_assistant_message_without_all_four_counts_is_no_tokens_record() {
        let dir = temp("assistant-usage");
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let cwd = repo.to_string_lossy();
        let message = |id: &str, stop: &str, usage: Option<Value>| {
            let mut message = json!({
                "role": "assistant",
                "provider": "p",
                "model": "first",
                "stopReason": stop,
                "content": [{"type": "text", "text": "ok"}],
            });
            if let Some(usage) = usage {
                message["usage"] = usage;
            }
            json!({"type": "message", "id": id, "timestamp": "2026-12-09T12:00:03.000Z", "message": message})
        };
        let lines = [
            json!({"type":"session","version":3,"id":"s","timestamp":"2026-12-09T12:00:00.000Z","cwd":cwd}),
            json!({"type":"model_change","id":"m0","timestamp":"2026-12-09T12:00:01.000Z","provider":"p","modelId":"first"}),
            json!({"type":"message","id":"u1","timestamp":"2026-12-09T12:00:02.000Z","message":{"role":"user","content":[{"type":"text","text":"go"}]}}),
            message(
                "a1",
                "stop",
                Some(json!({"input":1,"cacheRead":2,"cacheWrite":3,"output":4})),
            ),
            // No usage at all, null, or an empty object: no record, never zeros.
            message("a2", "stop", None),
            message("a3", "stop", Some(Value::Null)),
            message("a4", "stop", Some(json!({}))),
            // Partial or non-numeric counts: no record, never zeros.
            message(
                "a5",
                "stop",
                Some(json!({"input":5,"cacheRead":6,"cacheWrite":7})),
            ),
            message(
                "a6",
                "error",
                Some(json!({"input":"5","cacheRead":6,"cacheWrite":7,"output":8})),
            ),
            // A failed or aborted answer with all four counts is still a call.
            message(
                "a7",
                "error",
                Some(json!({"input":9,"cacheRead":10,"cacheWrite":11,"output":12})),
            ),
            message(
                "a8",
                "aborted",
                Some(json!({"input":13,"cacheRead":14,"cacheWrite":15,"output":16})),
            ),
            // Zeros pi wrote with all four counts stay zeros.
            message(
                "a9",
                "stop",
                Some(json!({"input":0,"cacheRead":0,"cacheWrite":0,"output":0})),
            ),
        ];
        let transcript = write(&dir, "s.jsonl", &lines);
        let events = mine(&transcript).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let tokens: Vec<[u64; 4]> = events
            .iter()
            .filter_map(|e| match e {
                Event::Tokens {
                    input,
                    cache_read,
                    cache_write,
                    output,
                    purpose: None,
                    ..
                } => Some([*input, *cache_read, *cache_write, *output]),
                _ => None,
            })
            .collect();
        assert_eq!(
            tokens,
            [
                [1, 2, 3, 4],
                [9, 10, 11, 12],
                [13, 14, 15, 16],
                [0, 0, 0, 0]
            ]
        );
    }
}
