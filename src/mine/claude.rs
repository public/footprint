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
//! - Paths are made relative to the git checkout they are in, and name its repository when
//!   it isn't the session's (see `super::checkouts`). Worktrees the transcript added and that
//!   have since been deleted still count; anything outside every checkout is dropped.
//! - A subagent's records join the main session, under the task that was running when it
//!   started.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::Value;

use super::checkouts::Checkouts;
use super::shell::{self, Act};
use crate::events::{EVENTS_VERSION, Event};

/// A path prefix as a transcript has it, and where that is on this machine: an agent in a
/// box or a cloud session works in `/workspace/repo`, which is a checkout here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathMap {
    pub from: String,
    pub to: String,
}

impl std::str::FromStr for PathMap {
    type Err = String;

    /// `FROM=TO`.
    fn from_str(s: &str) -> std::result::Result<Self, String> {
        let (from, to) = s
            .split_once('=')
            .ok_or_else(|| format!("{s:?}: expected FROM=TO"))?;
        let (from, to) = (from.trim_end_matches('/'), to.trim_end_matches('/'));
        if from.is_empty() || to.is_empty() {
            return Err(format!("{s:?}: expected FROM=TO"));
        }
        Ok(PathMap {
            from: from.to_owned(),
            to: to.to_owned(),
        })
    }
}

/// `text` with each mapped prefix replaced where it stands as a path: followed by `/`, the
/// end, or a character that can't continue a file name (`/workspace/wicket2` stays).
fn map_text(text: &str, maps: &[PathMap]) -> String {
    let mut out = text.to_owned();
    for m in maps {
        let mut result = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(i) = rest.find(&m.from) {
            let after = &rest[i + m.from.len()..];
            let boundary = after
                .chars()
                .next()
                .is_none_or(|c| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '.')));
            result.push_str(&rest[..i]);
            result.push_str(if boundary { &m.to } else { &m.from });
            rest = after;
        }
        result.push_str(rest);
        out = result;
    }
    out
}

/// `value` with every string in it mapped by `map_text`.
pub(crate) fn map_value(value: &mut Value, maps: &[PathMap]) {
    match value {
        Value::String(s) => {
            if maps.iter().any(|m| s.contains(&m.from)) {
                *s = map_text(s, maps);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|v| map_value(v, maps)),
        Value::Object(o) => o.values_mut().for_each(|v| map_value(v, maps)),
        _ => {}
    }
}

/// Call `f` with each line of `path`, reusing the line buffer; `f` returns whether to
/// continue. A line that doesn't parse (a partly written last line) is skipped by
/// `each_value`.
pub(crate) fn each_line(path: &Path, mut f: impl FnMut(&str) -> Result<bool>) -> Result<()> {
    let file = File::open(path).with_context(|| format!("reading {}", path.display()))?;
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .with_context(|| format!("reading {}", path.display()))?;
        if n == 0 {
            break;
        }
        if !f(&line)? {
            break;
        }
    }
    Ok(())
}

/// Call `f` with each JSON value of `path`, with mapped paths; stops when `f` returns false.
pub(crate) fn each_value(
    path: &Path,
    maps: &[PathMap],
    mut f: impl FnMut(Value) -> Result<bool>,
) -> Result<()> {
    each_line(path, |line| {
        let Ok(mut v) = serde_json::from_str::<Value>(line) else {
            return Ok(true);
        };
        if !maps.is_empty() {
            map_value(&mut v, maps);
        }
        f(v)
    })
}

/// The first `cwd` a transcript names, mapped, if it names one.
pub(crate) fn find_cwd(transcript: &Path, maps: &[PathMap]) -> Result<Option<String>> {
    let mut cwd = None;
    each_value(transcript, maps, |e| {
        if let Some(found) = e.get("cwd").and_then(Value::as_str) {
            cwd = Some(found.to_owned());
            return Ok(false);
        }
        Ok(true)
    })?;
    Ok(cwd)
}

/// Records for one session transcript and its subagents. `None` when the session didn't run
/// inside a git repository.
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
    let Some(cwd) = find_cwd(transcript, maps)? else {
        return Ok(false);
    };
    let subagents = subagent_paths(transcript)?;

    // Before any path is placed: the worktrees the session and its subagents added, in order
    // (a subagent may work in a worktree its session added later in the file); the mapped
    // checkout the records name most, before path rewriting (the session's repository when it
    // ran outside any, a box's `/workspace` above its checkout); session metadata and prompts;
    // and the subagents' start time and id.
    let mut checkouts = Checkouts::default();
    let mut named_counts = vec![0usize; maps.len()];
    let mut model: Option<String> = None;
    let mut at: Option<String> = None;
    let mut task_starts: Vec<(String, usize)> = Vec::new();
    let mut has_human_prompt = false;
    each_line(transcript, |line| {
        for (i, m) in maps.iter().enumerate() {
            named_counts[i] += line.matches(&m.from).count();
        }
        let Ok(mut e) = serde_json::from_str::<Value>(line) else {
            return Ok(true);
        };
        if !maps.is_empty() {
            map_value(&mut e, maps);
        }
        if model.is_none()
            && let Some(m) = e.pointer("/message/model").and_then(Value::as_str)
        {
            model = Some(m.to_owned());
        }
        if at.is_none()
            && let Some(t) = e.get("timestamp").and_then(Value::as_str)
        {
            at = Some(t.to_owned());
        }
        learn_checkouts_line(&mut checkouts, &cwd, &e);
        if is_human_prompt(&e) {
            has_human_prompt = true;
            let task = task_starts.len();
            let when = e
                .get("timestamp")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_default();
            task_starts.push((when, task));
        }
        Ok(true)
    })?;

    struct Subagent {
        path: PathBuf,
        started: String,
        agent: Option<String>,
    }
    let mut subagent_info = Vec::with_capacity(subagents.len());
    for path in subagents {
        let mut started: Option<String> = None;
        let mut agent: Option<String> = None;
        each_value(&path, maps, |e| {
            if started.is_none()
                && let Some(t) = e.get("timestamp").and_then(Value::as_str)
            {
                started = Some(t.to_owned());
            }
            if agent.is_none()
                && let Some(id) = e.get("agentId").and_then(Value::as_str)
            {
                agent = Some(id.to_owned());
            }
            learn_checkouts_line(&mut checkouts, &cwd, &e);
            Ok(true)
        })?;
        subagent_info.push(Subagent {
            path,
            started: started.unwrap_or_default(),
            agent,
        });
    }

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

    let mut sink = Sink::new(emit);
    sink.send(Event::Session {
        version: EVENTS_VERSION,
        session: session.clone(),
        harness: "claude-code".into(),
        repo: Some(repo.to_string_lossy().into_owned()),
        commit: None,
        dirty: None,
        model,
        at: at.clone(),
    })?;

    let mut walker = Walker::new(&session, &repo, &checkouts);
    // A harness's stream (`claude -p --output-format stream-json`, as boxes run it) has no
    // prompt record: the prompt went in on the command line. The session is one task, from
    // its first record.
    if !has_human_prompt {
        task_starts.push((at.clone().unwrap_or_default(), 0));
        sink.send(Event::Task {
            session: session.clone(),
            task: 0,
            at,
            commit: None,
        })?;
    }
    let mut next_task = 0usize;
    let mut last_at: Option<String> = None;
    each_value(transcript, maps, |e| {
        if is_human_prompt(&e) {
            walker.task = next_task;
            let when = e
                .get("timestamp")
                .and_then(Value::as_str)
                .map(str::to_owned);
            sink.send(Event::Task {
                session: session.clone(),
                task: next_task,
                at: when,
                commit: None,
            })?;
            next_task += 1;
            return Ok(true);
        }
        let mut batch = Vec::new();
        walker.event(&e, &mut batch);
        // A line without a time is at the one before it.
        if let Some(t) = e.get("timestamp").and_then(Value::as_str) {
            last_at = Some(t.to_owned());
        }
        for mut event in batch {
            event.fill_at(last_at.as_deref());
            sink.send(event)?;
        }
        Ok(true)
    })?;

    for sub in &subagent_info {
        // The task running when it started: the last prompt at or before then.
        walker.task = task_starts
            .iter()
            .rev()
            .find(|(at, _)| at.as_str() <= sub.started.as_str())
            .map_or(0, |(_, t)| *t);
        let mut last_at = Some(sub.started.clone()).filter(|t| !t.is_empty());
        each_value(&sub.path, maps, |e| {
            let mut batch = Vec::new();
            walker.event(&e, &mut batch);
            if let Some(t) = e.get("timestamp").and_then(Value::as_str) {
                last_at = Some(t.to_owned());
            }
            for mut event in batch {
                event.fill_at(last_at.as_deref());
                // Each subagent transcript is one subagent's: its records name it.
                event.set_agent(sub.agent.as_deref());
                sink.send(event)?;
            }
            Ok(true)
        })?;
    }

    sink.send(Event::End {
        session,
        commit: None,
        changed: Vec::new(),
    })?;
    Ok(true)
}

/// Sends records to the caller, dropping a checkout record when the task is already in that
/// checkout, so the records between say which branch the task was working on.
pub(crate) struct Sink<'a> {
    last: HashMap<(usize, Option<String>), String>,
    emit: &'a mut dyn FnMut(Event) -> Result<()>,
}

impl<'a> Sink<'a> {
    pub(crate) fn new(emit: &'a mut dyn FnMut(Event) -> Result<()>) -> Sink<'a> {
        Sink {
            last: HashMap::new(),
            emit,
        }
    }

    pub(crate) fn send(&mut self, e: Event) -> Result<()> {
        if let Event::Checkout {
            task, root, agent, ..
        } = &e
        {
            // Each agent's own: a subagent in another checkout doesn't hide the main agent's.
            let key = (*task, agent.clone());
            if self.last.get(&key) == Some(root) {
                return Ok(());
            }
            self.last.insert(key, root.clone());
        }
        (self.emit)(e)
    }
}

/// The subagent transcripts of a session, in file name order.
fn subagent_paths(transcript: &Path) -> Result<Vec<PathBuf>> {
    let dir = transcript.with_extension("").join("subagents");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Ok(Vec::new());
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect();
    paths.sort();
    Ok(paths)
}

/// The worktrees a line added, if it is an assistant shell call.
fn learn_checkouts_line(checkouts: &mut Checkouts, session_cwd: &str, e: &Value) {
    if e.get("type").and_then(Value::as_str) != Some("assistant") {
        return;
    }
    let cwd = Path::new(e.get("cwd").and_then(Value::as_str).unwrap_or(session_cwd));
    for block in e.get("message").map(content).into_iter().flatten() {
        if block.get("type").and_then(Value::as_str) == Some("tool_use")
            && block.get("name").and_then(Value::as_str) == Some("Bash")
            && let Some(command) = block.pointer("/input/command").and_then(Value::as_str)
        {
            checkouts.learn(cwd, command);
        }
    }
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
    checkouts: &'a Checkouts,
    task: usize,
    /// Tool calls waiting for their result: id to (tool, input, working directory).
    pending: HashMap<String, (String, Value, PathBuf)>,
    /// Requests whose usage has been counted.
    counted: HashSet<String>,
}

impl<'a> Walker<'a> {
    fn new(session: &'a str, repo: &'a Path, checkouts: &'a Checkouts) -> Self {
        Walker {
            session,
            repo,
            checkouts,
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
                let model = message
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                // `<synthetic>`: a message the harness made up (an error, an interruption),
                // served by no model: no call to count.
                let synthetic = model.as_deref().is_some_and(|m| m.starts_with('<'));
                if let (Some(usage), Some(request)) = (message.get("usage"), request)
                    && let (Some(input), Some(cache_read), Some(cache_write), Some(output)) = (
                        usage.get("input_tokens").and_then(Value::as_u64),
                        usage.get("cache_read_input_tokens").and_then(Value::as_u64),
                        usage
                            .get("cache_creation_input_tokens")
                            .and_then(Value::as_u64),
                        usage.get("output_tokens").and_then(Value::as_u64),
                    )
                    && !synthetic
                    && self.counted.insert(request)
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
                        cost: None,
                        cost_from_provider: None,
                        purpose: None,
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
                    // The output as the model got it (`toolUseResult.stdout` can be longer).
                    let text = result_text(block.get("content"));
                    let failed = block.get("is_error").and_then(Value::as_bool) == Some(true);
                    if failed
                        && failed_edit_event(
                            self.session,
                            self.repo,
                            self.checkouts,
                            self.task,
                            &name,
                            &input,
                            &cwd,
                            text.as_deref(),
                            out,
                        )
                    {
                        continue;
                    }
                    if let Some(e) = check_event(
                        self.session,
                        self.task,
                        &name,
                        &input,
                        failed,
                        text.as_deref(),
                    ) {
                        out.push(e);
                    }
                    // A tool error did nothing: like the hook, it isn't a read, search,
                    // edit or run. A failed edit and a failed check were kept above.
                    if failed {
                        continue;
                    }
                    tool_events(
                        self.session,
                        self.repo,
                        self.checkouts,
                        self.task,
                        &name,
                        &input,
                        &cwd,
                        bytes,
                        text.as_deref(),
                        out,
                    );
                    add_edit_span(out, &name, e.get("toolUseResult"));
                }
            }
            _ => {}
        }
    }
}

/// The lines an edit tool changed, from its result's patch (`structuredPatch`: blocks with
/// `oldStart` and `oldLines`): the first and last, as the file was before. Only numbers.
pub fn edit_span(result: &Value) -> Option<(usize, usize)> {
    let blocks = result.get("structuredPatch")?.as_array()?;
    let mut span: Option<(usize, usize)> = None;
    for b in blocks {
        let start = b.get("oldStart")?.as_u64()? as usize;
        let lines = b.get("oldLines").and_then(Value::as_u64).unwrap_or(0) as usize;
        let end = start.saturating_add(lines.saturating_sub(1));
        span = Some(match span {
            Some((a, z)) => (a.min(start), z.max(end)),
            None => (start, end),
        });
    }
    span
}

/// Give the last edit record in `out` the lines `result` says the edit changed.
pub fn add_edit_span(out: &mut [Event], name: &str, result: Option<&Value>) {
    if !matches!(name, "Edit" | "MultiEdit") {
        return;
    }
    let Some((a, z)) = result.and_then(edit_span) else {
        return;
    };
    if let Some(Event::Edit {
        start_line,
        end_line,
        ..
    }) = out
        .iter_mut()
        .rev()
        .find(|e| matches!(e, Event::Edit { .. }))
    {
        *start_line = Some(a);
        *end_line = Some(z);
    }
}

/// Whether a tool changes a file, so a failed call is a failed edit.
pub(crate) fn is_edit_tool(name: &str) -> bool {
    matches!(name, "Edit" | "MultiEdit" | "Write" | "NotebookEdit")
}

/// The kind of a failed edit, from the tool's error text; never the text itself.
pub(crate) fn edit_error_kind(text: Option<&str>) -> String {
    let text = text.unwrap_or("").to_ascii_lowercase();
    let kind = if text.contains("not unique")
        || text.contains("must be unique")
        || text.contains("matches of the string")
        || (text.contains("found ") && (text.contains("matches") || text.contains("occurrences")))
    {
        "not unique"
    } else if text.contains("not found")
        || text.contains("could not find")
        || text.contains("no match")
    {
        "old_string not found"
    } else if text.contains("has not been read") || text.contains("not been read") {
        "file not read"
    } else if text.contains("overlap") {
        "overlapping edits"
    } else if text.contains("must not be empty") {
        "empty old_string"
    } else if text.contains("identical content") || text.contains("no changes made") {
        "no change"
    } else {
        "other"
    };
    kind.to_owned()
}

/// Record a failed edit call, when it names a file in a git checkout. Returns whether it did.
#[allow(clippy::too_many_arguments)]
pub fn failed_edit_event(
    session: &str,
    repo: &Path,
    checkouts: &Checkouts,
    task: usize,
    name: &str,
    input: &Value,
    cwd: &Path,
    error: Option<&str>,
    out: &mut Vec<Event>,
) -> bool {
    if !is_edit_tool(name) {
        return false;
    }
    let s = |k: &str| input.get(k).and_then(Value::as_str);
    let file = s("file_path").or_else(|| s("notebook_path"));
    let Some((in_repo, path)) = file.and_then(|p| file_place(repo, checkouts, cwd, p)) else {
        return false;
    };
    out.push(Event::Edit {
        at: None,
        agent: None,
        session: session.to_owned(),
        task,
        repo: in_repo,
        path,
        via: name.to_owned(),
        start_line: None,
        end_line: None,
        failed: true,
        error: Some(edit_error_kind(error)),
    });
    true
}

/// The check a shell tool call ran, if it ran one, and whether it passed: it failed when the
/// tool reported an error (a non-zero exit) or its output shows a failure
/// (`shell::check_failed`). Only the label is kept. Shared by the transcript adapter and
/// `fp hook`.
pub fn check_event(
    session: &str,
    task: usize,
    name: &str,
    input: &Value,
    failed: bool,
    output: Option<&str>,
) -> Option<Event> {
    if name != "Bash" {
        return None;
    }
    let (check, program) = super::shell::check(input.get("command")?.as_str()?)?;
    let failed = failed || output.is_some_and(super::shell::check_failed);
    Some(Event::Check {
        at: None,
        session: session.to_owned(),
        task,
        check: check.to_owned(),
        program,
        passed: !failed,
    })
}

/// Records for one tool call of a Claude Code session and the size of its result. Shared by
/// the transcript adapter and `fp hook`. `checkouts` places paths under worktrees deleted
/// since. `output` is the result's text, when known: a text search's output (grep, rg, git
/// grep) gives a partial read of each file it shows, with that file's share of `bytes`.
#[allow(clippy::too_many_arguments)]
pub fn tool_events(
    session: &str,
    repo: &Path,
    checkouts: &Checkouts,
    task: usize,
    name: &str,
    input: &Value,
    cwd: &Path,
    bytes: u64,
    output: Option<&str>,
    out: &mut Vec<Event>,
) {
    let s = |k: &str| input.get(k).and_then(Value::as_str);
    let session = session.to_owned();
    match name {
        "Read" => {
            if let Some((in_repo, path)) =
                s("file_path").and_then(|p| file_place(repo, checkouts, cwd, p))
            {
                let offset = input.get("offset").and_then(Value::as_u64);
                let limit = input.get("limit").and_then(Value::as_u64);
                let start = offset.or(limit.map(|_| 1));
                let end = match (start, limit) {
                    (Some(s), Some(l)) => Some(s.saturating_add(l.saturating_sub(1))),
                    _ => None,
                };
                out.push(Event::Read {
                    at: None,
                    agent: None,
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
            if let Some((in_repo, path)) = file.and_then(|p| file_place(repo, checkouts, cwd, p)) {
                out.extend(file.and_then(|f| checkout_of(&session, task, repo, checkouts, cwd, f)));
                out.push(Event::Edit {
                    at: None,
                    agent: None,
                    session,
                    task,
                    repo: in_repo,
                    path,
                    via: name.to_owned(),
                    start_line: None,
                    end_line: None,
                    failed: false,
                    error: None,
                });
            }
        }
        "Grep" | "Glob" | "Ls" => {
            // A search outside every git checkout isn't recorded, as a read there isn't.
            let Some((in_repo, path)) = search_place(repo, checkouts, cwd, s("path")) else {
                return;
            };
            out.push(Event::Search {
                at: None,
                agent: None,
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
            let command = s("command").unwrap_or("");
            let acts = shell::classify(command);
            // The files a search showed, each a partial read with its own output lines' bytes,
            // which the search no longer carries.
            let mut hits = Vec::new();
            if let Some((via, found)) = output.and_then(|o| shell::search_hits(command, o)) {
                for hit in found {
                    if let Some((in_repo, path)) = file_place(repo, checkouts, cwd, &hit.path) {
                        hits.push(Event::Read {
                            at: None,
                            agent: None,
                            session: session.clone(),
                            task,
                            repo: in_repo,
                            path,
                            start_line: hit.start_line,
                            end_line: hit.end_line,
                            bytes: Some(hit.bytes),
                            via: via.clone(),
                        });
                    }
                }
            }
            let hit_bytes: u64 = hits
                .iter()
                .map(|e| match e {
                    Event::Read { bytes, .. } => bytes.unwrap_or(0),
                    _ => 0,
                })
                .sum();
            let bytes = bytes.saturating_sub(hit_bytes);
            // The output is one block for the whole command line: it goes with the one
            // read or search when there is one, else with the first act. A file a Python
            // script read never carries it: the script's output isn't the file.
            let carrier = acts
                .iter()
                .position(|a| match a {
                    Act::Read { via, .. } => via != "python",
                    Act::Search { .. } => true,
                    _ => false,
                })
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
                        if let Some((in_repo, path)) = file_place(repo, checkouts, cwd, &path) {
                            out.push(Event::Read {
                                at: None,
                                agent: None,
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
                        let Some((in_repo, path)) =
                            search_place(repo, checkouts, cwd, path.as_deref())
                        else {
                            continue;
                        };
                        out.push(Event::Search {
                            at: None,
                            agent: None,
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
                        out.extend(checkout_of(&session, task, repo, checkouts, cwd, &path));
                        if let Some((in_repo, path)) = file_place(repo, checkouts, cwd, &path) {
                            out.push(Event::Edit {
                                at: None,
                                agent: None,
                                session: session.clone(),
                                task,
                                repo: in_repo,
                                path,
                                via,
                                start_line: None,
                                end_line: None,
                                failed: false,
                                error: None,
                            });
                        }
                    }
                    Act::Run { program } => out.push(Event::Run {
                        at: None,
                        session: session.clone(),
                        task,
                        program,
                        bytes: b,
                    }),
                }
            }
            out.extend(hits);
        }
        _ => out.push(Event::Run {
            at: None,
            session,
            task,
            program: format!("tool:{name}"),
            bytes: Some(bytes),
        }),
    }
}

/// The checkout an edit to `path` lands in, as a record: its root, repository and branch (as
/// the transcript set it, else a worktree's branch on disk if it's still there).
fn checkout_of(
    session: &str,
    task: usize,
    session_repo: &Path,
    checkouts: &Checkouts,
    cwd: &Path,
    path: &str,
) -> Option<Event> {
    let p = checkouts.locate(cwd, path)?;
    let branch = checkouts.branch(&p.root).map(str::to_owned).or_else(|| {
        // A worktree keeps one branch; a repository's own checkout moves between them, so
        // its branch now says nothing about then, unless now is then (the hook).
        (checkouts.is_live() || p.root != p.repo)
            .then(|| current_branch(&p.root))
            .flatten()
    });
    Some(Event::Checkout {
        agent: None,
        at: None,
        session: session.to_owned(),
        task,
        repo: (p.repo != session_repo).then(|| p.repo.to_string_lossy().into_owned()),
        root: p.root.to_string_lossy().into_owned(),
        branch,
        commit: None,
    })
}

/// The branch checked out in checkout `root`, read from its `HEAD`; `None` when detached or
/// gone.
pub(crate) fn current_branch(root: &Path) -> Option<String> {
    let dot_git = root.join(".git");
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        let text = std::fs::read_to_string(&dot_git).ok()?;
        PathBuf::from(text.trim().strip_prefix("gitdir:")?.trim())
    };
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    head.trim()
        .strip_prefix("ref: refs/heads/")
        .map(str::to_owned)
}

/// Where a path is, as a record gives it: the repository when it isn't the session's own
/// (`None` when it is), and the path relative to its checkout.
fn place(
    session_repo: &Path,
    checkouts: &Checkouts,
    cwd: &Path,
    path: &str,
) -> Option<(Option<String>, String)> {
    let p = checkouts.locate(cwd, path)?;
    let other = (p.repo != session_repo).then(|| p.repo.to_string_lossy().into_owned());
    Some((other, p.rel))
}

/// A file a record can name: in some git checkout, and not the checkout's root itself.
fn file_place(
    session_repo: &Path,
    checkouts: &Checkouts,
    cwd: &Path,
    path: &str,
) -> Option<(Option<String>, String)> {
    place(session_repo, checkouts, cwd, path).filter(|(_, rel)| !rel.is_empty())
}

/// Where a search looked: its path (none for a checkout's root), or the working directory's
/// checkout when it named none. `None` when that is outside every git checkout.
fn search_place(
    session_repo: &Path,
    checkouts: &Checkouts,
    cwd: &Path,
    path: Option<&str>,
) -> Option<(Option<String>, Option<String>)> {
    let (repo, rel) = place(session_repo, checkouts, cwd, path.unwrap_or("."))?;
    Some((repo, (!rel.is_empty()).then_some(rel)))
}

/// The paths a tool call named, relative to its working directory: the files it read,
/// searched or edited, and for a shell command, the directories it ran in (its own and each
/// `cd` or `git -C` target). Which checkouts a task touched is the checkouts of these.
pub fn tool_paths(name: &str, input: &Value) -> Vec<String> {
    let s = |k: &str| input.get(k).and_then(Value::as_str).map(str::to_owned);
    match name {
        "Read" | "Edit" | "MultiEdit" | "Write" => s("file_path").into_iter().collect(),
        "NotebookEdit" => s("notebook_path").into_iter().collect(),
        "Grep" | "Glob" => vec![s("path").unwrap_or_else(|| ".".into())],
        "Bash" => {
            let command = s("command").unwrap_or_default();
            let mut paths = vec![".".to_owned()];
            paths.extend(shell::directories(&command));
            for act in shell::classify(&command) {
                match act {
                    Act::Read { path, .. } | Act::Edit { path, .. } => paths.push(path),
                    Act::Search { path, .. } => paths.extend(path),
                    Act::Run { .. } => {}
                }
            }
            paths
        }
        _ => Vec::new(),
    }
}

pub(crate) fn content(message: &Value) -> impl Iterator<Item = &Value> {
    message
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// A tool result's text, whether a string or a list of text blocks.
pub(crate) fn result_text(content: Option<&Value>) -> Option<String> {
    match content {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Array(blocks)) => Some(
            blocks
                .iter()
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(""),
        ),
        _ => None,
    }
}

/// The size of a tool result's text, whether a string or a list of text blocks.
pub(crate) fn result_bytes(content: Option<&Value>) -> u64 {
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
    use serde_json::json;

    #[test]
    fn edit_spans_from_the_patch() {
        let result = serde_json::json!({"structuredPatch":[
            {"oldStart":12,"oldLines":3,"newStart":12,"newLines":4,"lines":[]},
            {"oldStart":40,"oldLines":0,"newStart":41,"newLines":2,"lines":[]}]});
        assert_eq!(edit_span(&result), Some((12, 40)));
        assert_eq!(edit_span(&serde_json::json!({})), None);
        let mut out = vec![Event::Edit {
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
        }];
        add_edit_span(&mut out, "Edit", Some(&result));
        assert!(matches!(
            out[0],
            Event::Edit {
                start_line: Some(12),
                end_line: Some(40),
                ..
            }
        ));
    }

    #[test]
    fn edit_spans_near_the_top_of_the_number_range_do_not_overflow() {
        let big = usize::MAX;
        let result = serde_json::json!({"structuredPatch":[
            {"oldStart": big, "oldLines": 2, "newStart": big, "newLines": 2, "lines": []}]});
        assert_eq!(edit_span(&result), Some((big, big)));
    }

    #[test]
    fn read_ranges_near_the_top_of_the_number_range_do_not_overflow() {
        let dir =
            std::env::temp_dir().join(format!("fp-claude-read-overflow-{}", std::process::id()));
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let big = usize::MAX;
        let input = serde_json::json!({
            "file_path": repo.join("src/a.rs").to_string_lossy(),
            "offset": big,
            "limit": 2,
        });
        let mut out = Vec::new();
        tool_events(
            "s",
            &repo,
            &Checkouts::default(),
            0,
            "Read",
            &input,
            &repo,
            0,
            None,
            &mut out,
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert!(matches!(
            out.as_slice(),
            [Event::Read {
                start_line: Some(s),
                end_line: Some(e),
                ..
            }] if *s == big && *e == big
        ));
    }

    #[test]
    fn checks_and_their_outcomes() {
        let cmd = |c: &str| serde_json::json!({"command": c});
        assert_eq!(
            check_event("s", 2, "Bash", &cmd("cargo test -p x"), true, None),
            Some(Event::Check {
                at: None,
                session: "s".into(),
                task: 2,
                check: "test".into(),
                program: "cargo".into(),
                passed: false,
            })
        );
        assert!(matches!(
            check_event(
                "s",
                0,
                "Bash",
                &cmd("pytest -q"),
                false,
                Some("== 3 passed in 1s ==")
            ),
            Some(Event::Check { passed: true, .. })
        ));
        assert_eq!(check_event("s", 0, "Bash", &cmd("ls"), false, None), None);
        assert_eq!(
            check_event("s", 0, "Read", &cmd("cargo test"), false, None),
            None
        );
        // A piped check exits 0; its output still says it failed.
        assert!(matches!(
            check_event(
                "s",
                0,
                "Bash",
                &cmd("cargo test 2>&1 | tail -3"),
                false,
                Some("test result: FAILED. 1 passed; 1 failed")
            ),
            Some(Event::Check { passed: false, .. })
        ));
    }

    #[test]
    fn mapped_paths() {
        let m: PathMap = "/workspace/app/=/home/me/src/app".parse().unwrap();
        assert_eq!(
            (m.from.as_str(), m.to.as_str()),
            ("/workspace/app", "/home/me/src/app")
        );
        assert!("nothing".parse::<PathMap>().is_err());
        let maps = [m];
        assert_eq!(
            map_text(
                "cd /workspace/app && sed -n 1,5p /workspace/app/src/a.rs",
                &maps
            ),
            "cd /home/me/src/app && sed -n 1,5p /home/me/src/app/src/a.rs"
        );
        // Another directory that only starts the same stays.
        assert_eq!(map_text("/workspace/app2/x", &maps), "/workspace/app2/x");
        assert_eq!(map_text("/workspace/app", &maps), "/home/me/src/app");
    }

    #[test]
    fn a_box_stream_maps_to_a_checkout_and_is_one_task() {
        let dir = std::env::temp_dir().join(format!("fp-box-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("app");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("src/a.rs"), "fn a() {}\n").unwrap();
        // As a box's harness writes it: cwd above the checkout, no prompt record. The box's root is a
        // name no machine has: in a CI job a box's own workspace directory is a repository (fp-td9q).
        let lines = [
            serde_json::json!({"type":"system","subtype":"init","cwd":"/fp-box-root","session_id":"s"}),
            serde_json::json!({"type":"assistant","timestamp":"2026-12-05T10:00:00Z","message":{"id":"m1","model":"x","usage":{"input_tokens":1,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":1},"content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"/fp-box-root/app/src/a.rs"}}]}}),
            serde_json::json!({"type":"user","timestamp":"2026-12-05T10:00:01Z","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"fn a() {}"}]}}),
        ];
        let transcript = dir.join("run1.jsonl");
        std::fs::write(
            &transcript,
            lines.iter().map(|l| format!("{l}\n")).collect::<String>(),
        )
        .unwrap();
        let maps = [PathMap {
            from: "/fp-box-root/app".into(),
            to: repo.to_string_lossy().into_owned(),
        }];
        assert!(mine(&transcript).unwrap().is_none());
        let events = mine_mapped(&transcript, &maps).unwrap().unwrap();
        let tasks: Vec<&Event> = events
            .iter()
            .filter(|e| matches!(e, Event::Task { .. }))
            .collect();
        assert_eq!(tasks.len(), 1);
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Read { path, .. } if path == "src/a.rs"))
        );
    }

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
        let in_tree = place(&repo, &Checkouts::default(), &tree, "src/a.rs");
        let outside = place(&repo, &Checkouts::default(), &other, "x.rs");
        // Another repository is recorded as such.
        let second = dir.join("second");
        std::fs::create_dir_all(second.join(".git")).unwrap();
        let in_second = place(&repo, &Checkouts::default(), &second, "lib.py");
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

    /// An Opus session that hands an edit to a Sonnet subagent: each call names its model,
    /// and the subagent's records name the subagent; `fp db models` tells the two apart.
    #[test]
    fn a_subagent_on_another_model() {
        let dir = std::env::temp_dir().join(format!("fp-claude-sub-{}", std::process::id()));
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let cwd = repo.to_string_lossy();
        let main = [
            serde_json::json!({"type":"user","cwd":cwd,"timestamp":"2026-12-05T10:00:00Z","origin":{"kind":"human"},"message":{"content":"fix it"}}),
            serde_json::json!({"type":"assistant","cwd":cwd,"timestamp":"2026-12-05T10:00:01Z","message":{"id":"m1","model":"claude-opus-5-5","usage":{"input_tokens":10,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":5},"content":[{"type":"tool_use","id":"t1","name":"Agent","input":{"prompt":"edit a.rs"}}]}}),
            // A message the harness made up: no model served it.
            serde_json::json!({"type":"assistant","cwd":cwd,"message":{"id":"m9","model":"<synthetic>","usage":{"input_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":0},"content":[]}}),
        ];
        let sub = [
            serde_json::json!({"type":"user","agentId":"a1","cwd":cwd,"timestamp":"2026-12-05T10:00:02Z","message":{"content":"edit a.rs"}}),
            serde_json::json!({"type":"assistant","agentId":"a1","cwd":cwd,"message":{"id":"m2","model":"claude-sonnet-5-5","usage":{"input_tokens":20,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":8},"content":[{"type":"tool_use","id":"t2","name":"Edit","input":{"file_path":format!("{cwd}/src/a.rs")}}]}}),
            serde_json::json!({"type":"user","agentId":"a1","cwd":cwd,"message":{"content":[{"type":"tool_result","tool_use_id":"t2","content":"ok"}]}}),
        ];
        let write = |path: &Path, lines: &[Value]| {
            let text: Vec<String> = lines.iter().map(Value::to_string).collect();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text.join("\n")).unwrap();
        };
        let transcript = dir.join("s1.jsonl");
        write(&transcript, &main);
        write(&dir.join("s1/subagents/agent-a1.jsonl"), &sub);
        let events = mine(&transcript).unwrap().unwrap();

        let calls: Vec<(Option<&str>, Option<&str>)> = events
            .iter()
            .filter_map(|e| match e {
                Event::Tokens { model, agent, .. } => Some((model.as_deref(), agent.as_deref())),
                _ => None,
            })
            .collect();
        assert_eq!(
            calls,
            [
                (Some("claude-opus-5-5"), None),
                (Some("claude-sonnet-5-5"), Some("a1"))
            ]
        );
        let edit = events
            .iter()
            .find(|e| matches!(e, Event::Edit { .. }))
            .unwrap();
        assert_eq!(edit.agent(), Some("a1"));

        let db = dir.join("fp.db");
        let mut conn = crate::db::open(&db, std::time::Duration::from_millis(200)).unwrap();
        crate::db::append(&mut conn, "transcript", &events).unwrap();
        let models = crate::models::model_activity(&conn).unwrap();
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
        let row = |m: &str| models.iter().find(|r| r.model == m).unwrap();
        assert_eq!(
            (row("claude-opus-5-5").tokens, row("claude-opus-5-5").edits),
            (15, 0)
        );
        let sonnet = row("claude-sonnet-5-5");
        assert_eq!(
            (sonnet.subagent, sonnet.tokens, sonnet.edits),
            (true, 28, 1)
        );
        assert_eq!(models.len(), 2);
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
                Event::Check { .. } => "check",
                Event::Checkout { .. } => "checkout",
                Event::TaskEnd { .. } => "task_end",
                Event::End { .. } => "end",
            })
            .collect();
        // One tokens record (m1 counted once; m2 has no usage); /etc/hosts is outside.
        assert_eq!(
            kinds,
            [
                "session", "task", "tokens", "read", "read", "checkout", "edit", "end"
            ]
        );
        assert_eq!(
            events[3],
            Event::Read {
                at: None,
                agent: None,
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
                at: None,
                agent: None,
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

    /// Failed Edit/MultiEdit calls are edit records marked failed with the error's kind,
    /// never its text; successful edits keep their old shape.
    #[test]
    fn failed_edits_record_the_error_kind_from_a_transcript() {
        let dir = std::env::temp_dir().join(format!("fp-claude-failed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let fixture = dir.join("failed.jsonl");
        let text = include_str!("../../tests/fixtures/claude/failed-edits.jsonl")
            .replace("/work/repo", &repo.to_string_lossy());
        std::fs::write(&fixture, text).unwrap();
        let events = mine(&fixture).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        type Seen<'a> = (
            bool,
            Option<&'a str>,
            &'a str,
            &'a str,
            Option<usize>,
            Option<usize>,
        );
        let edits: Vec<Seen> = events
            .iter()
            .filter_map(|e| match e {
                Event::Edit {
                    failed,
                    error,
                    path,
                    via,
                    start_line,
                    end_line,
                    ..
                } => Some((
                    *failed,
                    error.as_deref(),
                    path.as_str(),
                    via.as_str(),
                    *start_line,
                    *end_line,
                )),
                _ => None,
            })
            .collect();
        assert_eq!(
            edits,
            [
                (true, Some("not unique"), "src/a.rs", "Edit", None, None),
                (
                    true,
                    Some("old_string not found"),
                    "src/b.rs",
                    "MultiEdit",
                    None,
                    None
                ),
                (false, None, "src/a.rs", "Edit", Some(1), Some(2)),
            ]
        );
        let failed = events
            .iter()
            .find(|e| matches!(e, Event::Edit { failed: true, .. }))
            .unwrap();
        let json = serde_json::to_string(failed).unwrap();
        assert!(json.contains(r#""failed":true"#), "{json}");
        assert!(json.contains(r#""error":"not unique""#), "{json}");
        assert!(!json.contains("2 matches"), "raw error text leaked: {json}");
        let ok = events
            .iter()
            .find(|e| matches!(e, Event::Edit { failed: false, .. }))
            .unwrap();
        let json = serde_json::to_string(ok).unwrap();
        assert!(!json.contains(r#""failed":"#), "{json}");
        assert!(!json.contains(r#""error":"#), "{json}");
    }

    /// Failed Read and Edit tool calls match the hook: the failed read is not a read, the
    /// failed edit is kept as a failed edit, and successful calls keep their records.
    #[test]
    fn failed_reads_and_edits_are_counted_like_the_hook() {
        let dir =
            std::env::temp_dir().join(format!("fp-claude-failed-tools-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let fixture = dir.join("failed-tools.jsonl");
        std::fs::write(
            &fixture,
            include_str!("../../tests/fixtures/claude/failed-tools.jsonl")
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
        type Seen<'a> = (bool, Option<&'a str>, &'a str, Option<usize>, Option<usize>);
        let edits: Vec<Seen> = events
            .iter()
            .filter_map(|e| match e {
                Event::Edit {
                    failed,
                    error,
                    path,
                    start_line,
                    end_line,
                    ..
                } => Some((
                    *failed,
                    error.as_deref(),
                    path.as_str(),
                    *start_line,
                    *end_line,
                )),
                _ => None,
            })
            .collect();
        assert_eq!(
            edits,
            [
                (false, None, "src/a.rs", Some(1), Some(2)),
                (true, Some("old_string not found"), "src/b.rs", None, None),
            ]
        );
    }

    /// A Python script's reads and edits are recorded, and its output stays the run's.
    #[test]
    fn a_python_script_keeps_its_output_on_the_run() {
        let dir = std::env::temp_dir().join(format!("fp-claude-py-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let mut out = Vec::new();
        let command = "python3 - <<'EOF'\np = 'a.rs'\nopen('a.rs', 'w').write(open(p).read())\nEOF";
        tool_events(
            "s",
            &repo,
            &Checkouts::default(),
            0,
            "Bash",
            &serde_json::json!({ "command": command }),
            &repo,
            42,
            None,
            &mut out,
        );
        let _ = std::fs::remove_dir_all(&dir);
        let summary: Vec<(&str, &str, Option<u64>)> = out
            .iter()
            .filter(|e| !matches!(e, Event::Checkout { .. }))
            .map(|e| match e {
                Event::Run { program, bytes, .. } => ("run", program.as_str(), *bytes),
                Event::Read { via, bytes, .. } => ("read", via.as_str(), *bytes),
                Event::Edit { via, .. } => ("edit", via.as_str(), None),
                _ => ("other", "", None),
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("run", "python3", Some(42)),
                ("edit", "python", None),
                ("read", "python", None)
            ]
        );
    }

    /// A search's hits are partial reads with their own bytes, taken from the search's.
    #[test]
    fn search_hits_are_partial_reads() {
        let dir = std::env::temp_dir().join(format!("fp-claude-hits-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let mut out = Vec::new();
        let output = "src/a.rs:3:x\nsrc/a.rs:7:y\n/elsewhere/b.rs:1:z\n";
        tool_events(
            "s",
            &repo,
            &Checkouts::default(),
            0,
            "Bash",
            &serde_json::json!({ "command": "rg -n route" }),
            &repo,
            output.len() as u64,
            Some(output),
            &mut out,
        );
        let _ = std::fs::remove_dir_all(&dir);
        // The file outside every checkout isn't recorded; its bytes stay the search's.
        assert!(matches!(
            &out[0],
            Event::Search {
                bytes: Some(20),
                ..
            }
        ));
        assert_eq!(
            out[1],
            Event::Read {
                at: None,
                agent: None,
                session: "s".into(),
                task: 0,
                repo: None,
                path: "src/a.rs".into(),
                start_line: Some(3),
                end_line: Some(7),
                bytes: Some(26),
                via: "rg".into(),
            }
        );
        assert_eq!(out.len(), 2);
    }

    /// A worktree the session added and that is gone by the time it is mined: reads and
    /// edits in it, by absolute path and from a working directory inside it, still count;
    /// a deleted directory the transcript never added doesn't.
    #[test]
    fn paths_in_a_deleted_worktree() {
        let dir = std::env::temp_dir().join(format!("fp-claude-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let cwd = repo.to_string_lossy().into_owned();
        let wt = dir.join("work/topic").to_string_lossy().into_owned();
        let gone = dir.join("work/unknown").to_string_lossy().into_owned();
        let call = |id: &str, cwd: &str, name: &str, input: serde_json::Value| {
            [
                serde_json::json!({"type":"assistant","cwd":cwd,"message":{"id":format!("m{id}"),"content":[{"type":"tool_use","id":id,"name":name,"input":input}]}}),
                serde_json::json!({"type":"user","cwd":cwd,"message":{"content":[{"type":"tool_result","tool_use_id":id,"content":"x"}]}}),
            ]
        };
        let mut lines = vec![
            serde_json::json!({"type":"user","cwd":cwd,"timestamp":"2026-12-05T10:00:00Z","origin":{"kind":"human"},"message":{"content":"go"}}),
        ];
        lines.extend(call(
            "t1",
            &cwd,
            "Bash",
            serde_json::json!({"command":format!("cd {cwd} && git worktree add -b topic {wt}")}),
        ));
        lines.extend(call(
            "t2",
            &cwd,
            "Bash",
            serde_json::json!({"command":format!("sed -n '1,5p' {wt}/src/a.rs")}),
        ));
        lines.extend(call(
            "t3",
            &wt,
            "Edit",
            serde_json::json!({"file_path":"src/b.rs"}),
        ));
        lines.extend(call(
            "t4",
            &cwd,
            "Bash",
            serde_json::json!({"command":format!("cat {gone}/src/c.rs")}),
        ));
        let transcript = dir.join("s2.jsonl");
        let text: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        std::fs::write(&transcript, text.join("\n")).unwrap();

        let events = mine(&transcript).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let touched: Vec<(&str, &Option<String>, &str)> = events
            .iter()
            .filter_map(|e| match e {
                Event::Read { repo, path, .. } => Some(("read", repo, path.as_str())),
                Event::Edit { repo, path, .. } => Some(("edit", repo, path.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(
            touched,
            [("read", &None, "src/a.rs"), ("edit", &None, "src/b.rs")]
        );
        // The edit's checkout: the worktree, on the branch it was added with.
        let checkouts: Vec<(&str, Option<&str>)> = events
            .iter()
            .filter_map(|e| match e {
                Event::Checkout { root, branch, .. } => Some((root.as_str(), branch.as_deref())),
                _ => None,
            })
            .collect();
        assert_eq!(checkouts, [(wt.as_str(), Some("topic"))]);
    }

    #[test]
    fn an_assistant_message_without_all_four_counts_is_no_tokens_record() {
        let dir = std::env::temp_dir().join(format!("fp-claude-usage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let cwd = repo.to_string_lossy();
        let message = |id: &str, usage: Option<Value>| {
            let mut message = json!({
                "id": id,
                "model": "x",
                "content": [{"type": "text", "text": "ok"}],
            });
            if let Some(usage) = usage {
                message["usage"] = usage;
            }
            json!({"type": "assistant", "cwd": cwd, "message": message})
        };
        let lines = [
            json!({"type":"user","cwd":cwd,"timestamp":"2026-12-05T10:00:00Z","origin":{"kind":"human"},"message":{"content":"go"}}),
            message(
                "m1",
                Some(
                    json!({"input_tokens":1,"cache_read_input_tokens":2,"cache_creation_input_tokens":3,"output_tokens":4}),
                ),
            ),
            // No usage, null or an empty object: no record, never zeros.
            message("m2", None),
            message("m3", Some(Value::Null)),
            message("m4", Some(json!({}))),
            // Partial or non-numeric counts: no record, never zeros.
            message(
                "m5",
                Some(
                    json!({"input_tokens":5,"cache_read_input_tokens":6,"cache_creation_input_tokens":7}),
                ),
            ),
            message(
                "m6",
                Some(
                    json!({"input_tokens":"5","cache_read_input_tokens":6,"cache_creation_input_tokens":7,"output_tokens":8}),
                ),
            ),
            // Zeros with all four counts stay zeros.
            message(
                "m7",
                Some(
                    json!({"input_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":0}),
                ),
            ),
        ];
        let transcript = dir.join("s1.jsonl");
        let text: Vec<String> = lines.iter().map(Value::to_string).collect();
        std::fs::write(&transcript, text.join("\n")).unwrap();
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
                    ..
                } => Some([*input, *cache_read, *cache_write, *output]),
                _ => None,
            })
            .collect();
        assert_eq!(tokens, [[1, 2, 3, 4], [0, 0, 0, 0]]);
    }
}
