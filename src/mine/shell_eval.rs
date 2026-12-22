//! How well fp reads agents' shell commands: `fp mine shell-eval`.
//!
//! Bash-only agents (mini-swe-agent) read and edit everything through the shell, and their
//! published runs keep each command's output and the run's final patch. Those are ground
//! truth for the shell classifier ([`super::shell::classify`]):
//!
//! - **reads**: a command's output shows the lines of a file it read. Each classified read of
//!   a repository file is confirmed when the output holds enough of that file's distinctive
//!   lines (at the task's base commit), and the lines shown give the range actually read.
//! - **missed reads**: a command naming a repository file (by path, file name, or dotted
//!   module) whose output holds a run of that file's lines, with no read classified.
//! - **edits**: the files the final patch changes, against the files edits were classified
//!   for anywhere in the run.
//!
//! Misses are grouped by the command's shape (program, flags, redirection, heredoc), so the
//! commonest gaps come first. Source text is read only to compare; nothing of it is kept.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::Value;

use super::shell::{self, Act};

/// One command and what it printed.
#[derive(Clone, Debug, Default)]
pub struct Step {
    pub command: String,
    pub output: String,
}

/// One trajectory: its label (the directory it came from), model and steps.
#[derive(Clone, Debug, Default)]
pub struct Run {
    pub label: String,
    pub model: String,
    pub instance: String,
    pub steps: Vec<Step>,
    /// Files the final patch changes.
    pub patched: Vec<String>,
    /// Where the agent's checkout was, when the trajectory says (else the command's default).
    pub root: Option<String>,
    /// Paths edited through tools other than the shell (an editor tool), as written.
    pub tool_edits: Vec<String>,
}

/// The output text inside mini-swe-agent's observation wrapper (`<output>`, or the head and
/// tail of a long one).
fn observation(text: &str) -> String {
    let between = |open: &str, close: &str| -> Option<&str> {
        let i = text.find(open)? + open.len();
        let j = text[i..].find(close)? + i;
        Some(&text[i..j])
    };
    if let Some(o) = between("<output>", "</output>") {
        return o.to_owned();
    }
    let head = between("<output_head>", "</output_head>").unwrap_or("");
    let tail = between("<output_tail>", "</output_tail>").unwrap_or("");
    if head.is_empty() && tail.is_empty() {
        text.to_owned()
    } else {
        format!("{head}\n{tail}")
    }
}

/// The ```bash blocks in a message (mini-swe-agent's text format).
fn bash_blocks(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("```bash") {
        let body = &rest[i + 7..];
        let Some(j) = body.find("```") else { break };
        out.push(body[..j].trim().to_owned());
        rest = &body[j + 3..];
    }
    out
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// The files a unified diff changes (its `diff --git a/X b/X` headers, `b` side).
pub fn patched_files(patch: &str) -> Vec<String> {
    let mut out: Vec<String> = patch
        .lines()
        .filter_map(|l| l.strip_prefix("diff --git "))
        .filter_map(|l| l.split(" b/").nth(1))
        .map(|p| p.trim().to_owned())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// A mini-swe-agent trajectory (`trajectory_format` `mini-swe-agent-1.x`): commands from
/// tool calls, or from ```bash blocks in the assistant's text, each followed by its output.
pub fn mini_swe_agent(label: &str, v: &Value) -> Option<Run> {
    let instance = v.get("instance_id")?.as_str()?.to_owned();
    let info = v.get("info");
    let model = info
        .and_then(|i| i.pointer("/config/model/model_name"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let patch = info
        .and_then(|i| i.get("submission"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let messages = v.get("messages")?.as_array()?;
    // Outputs by call id: chat tool messages (`tool_call_id`) and Responses-style
    // `function_call_output` items (`call_id`); the untruncated `extra.raw_output` when kept.
    let mut outputs: HashMap<String, String> = HashMap::new();
    for m in messages {
        // `tool_call_id` (chat) may be present but null in Responses-style items.
        let id = m.get("tool_call_id").and_then(Value::as_str).or_else(|| {
            (m.get("type").and_then(Value::as_str) == Some("function_call_output"))
                .then(|| m.get("call_id").and_then(Value::as_str))
                .flatten()
        });
        if let Some(id) = id {
            let raw = m.pointer("/extra/raw_output").and_then(Value::as_str);
            let text = match raw {
                Some(r) => r.to_owned(),
                None => observation(&text_of(
                    m.get("content")
                        .or_else(|| m.get("output"))
                        .unwrap_or(&Value::Null),
                )),
            };
            outputs.insert(id.to_owned(), text);
        }
    }
    let mut steps: Vec<Step> = Vec::new();
    let mut waiting: Vec<usize> = Vec::new();
    let call = |c: &Value| -> Option<(String, String)> {
        // Responses-style items carry their own `id` besides the `call_id` outputs answer.
        let id = c
            .get("call_id")
            .or_else(|| c.get("id"))?
            .as_str()?
            .to_owned();
        let args = c
            .pointer("/function/arguments")
            .or_else(|| c.get("arguments"))?;
        let args: Value = match args {
            Value::String(s) => serde_json::from_str(s).ok()?,
            other => other.clone(),
        };
        Some((id, args.get("command")?.as_str()?.to_owned()))
    };
    for m in messages {
        let role = m.get("role").and_then(Value::as_str).unwrap_or("");
        let mut calls: Vec<(String, String)> = m
            .get("tool_calls")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(call)
            .collect();
        if m.get("type").and_then(Value::as_str) == Some("function_call") {
            calls.extend(call(m));
        }
        calls.extend(
            m.get("output")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|o| o.get("type").and_then(Value::as_str) == Some("function_call"))
                .filter_map(call),
        );
        if !calls.is_empty() {
            for (id, command) in calls {
                steps.push(Step {
                    output: outputs.get(&id).cloned().unwrap_or_default(),
                    command,
                });
            }
            continue;
        }
        match role {
            "assistant" => {
                // The text format: ```bash blocks, each answered by the next user message.
                waiting.clear();
                for c in bash_blocks(&text_of(m.get("content").unwrap_or(&Value::Null))) {
                    waiting.push(steps.len());
                    steps.push(Step {
                        command: c,
                        output: String::new(),
                    });
                }
            }
            "user" if !waiting.is_empty() => {
                let i = waiting.remove(0);
                steps[i].output = observation(&text_of(m.get("content").unwrap_or(&Value::Null)));
            }
            _ => {}
        }
    }
    Some(Run {
        label: label.to_owned(),
        model,
        instance,
        steps,
        patched: patched_files(patch),
        ..Run::default()
    })
}

/// An OpenHands trajectory row (`messages`, `git_patch`, as in SWE-Gym's published runs):
/// `execute_bash` calls with their outputs; `str_replace_editor` edits count as tool edits.
/// The label is the run's model, from its `run_id` before `_maxiter`.
pub fn openhands(v: &Value) -> Option<Run> {
    let instance = v.get("instance_id")?.as_str()?.to_owned();
    let run_id = v.get("run_id").and_then(Value::as_str).unwrap_or("");
    let model = run_id.split("_maxiter").next().unwrap_or(run_id).to_owned();
    let messages = v
        .get("messages")
        .or_else(|| v.get("trajectory"))?
        .as_array()?;
    let outputs: HashMap<&str, String> = messages
        .iter()
        .filter(|m| m.get("role").and_then(Value::as_str) == Some("tool"))
        .filter_map(|m| {
            let id = m.get("tool_call_id")?.as_str()?;
            let text = text_of(m.get("content")?);
            let text = text
                .strip_prefix("OBSERVATION:")
                .unwrap_or(&text)
                .trim_start();
            Some((id, text.to_owned()))
        })
        .collect();
    let root = messages
        .iter()
        .find(|m| m.get("role").and_then(Value::as_str) == Some("user"))
        .map(|m| text_of(m.get("content").unwrap_or(&Value::Null)))
        .and_then(|p| {
            let rest = p.split("<uploaded_files>").nth(1)?;
            let dir = rest
                .split("</uploaded_files>")
                .next()?
                .split_whitespace()
                .next()?;
            dir.starts_with('/')
                .then(|| dir.trim_end_matches('/').to_owned())
        });
    let mut steps = Vec::new();
    let mut tool_edits = Vec::new();
    for m in messages {
        for c in m
            .get("tool_calls")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let name = c
                .pointer("/function/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let args: Value = match c.pointer("/function/arguments") {
                Some(Value::String(s)) => serde_json::from_str(s).unwrap_or(Value::Null),
                Some(other) => other.clone(),
                None => Value::Null,
            };
            let id = c.get("id").and_then(Value::as_str).unwrap_or("");
            match name {
                "execute_bash" => {
                    if let Some(cmd) = args.get("command").and_then(Value::as_str) {
                        steps.push(Step {
                            command: cmd.to_owned(),
                            output: outputs.get(id).cloned().unwrap_or_default(),
                        });
                    }
                }
                "str_replace_editor" => {
                    let sub = args.get("command").and_then(Value::as_str).unwrap_or("");
                    if sub != "view"
                        && let Some(p) = args.get("path").and_then(Value::as_str)
                    {
                        tool_edits.push(p.to_owned());
                    }
                }
                _ => {}
            }
        }
    }
    let patch = v
        .get("git_patch")
        .or_else(|| v.get("model_patch"))
        .and_then(Value::as_str)
        .unwrap_or("");
    Some(Run {
        label: model.clone(),
        model: String::new(),
        instance,
        steps,
        patched: patched_files(patch),
        root,
        tool_edits,
    })
}

/// A repository at one commit: its files, and their lines on demand.
struct Tree<'a> {
    repo: &'a Path,
    commit: String,
    files: BTreeSet<String>,
    lines: HashMap<String, Option<FileLines>>,
}

/// A file's distinctive lines (long enough, and rare within it) by trimmed text.
struct FileLines {
    by_text: HashMap<String, Vec<usize>>,
    /// Distinctive lines, by line number.
    distinctive: BTreeSet<usize>,
}

fn git(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()?;
    if !out.status.success() {
        bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}

impl<'a> Tree<'a> {
    fn new(repo: &'a Path, commit: &str) -> Result<Self> {
        let names = git(repo, &["ls-tree", "-r", "--name-only", commit])?;
        Ok(Tree {
            repo,
            commit: commit.to_owned(),
            files: String::from_utf8_lossy(&names)
                .lines()
                .map(str::to_owned)
                .collect(),
            lines: HashMap::new(),
        })
    }

    fn lines(&mut self, path: &str) -> Option<&FileLines> {
        if !self.lines.contains_key(path) {
            let text = git(self.repo, &["show", &format!("{}:{path}", self.commit)]).ok();
            let parsed = text.map(|t| {
                let text = String::from_utf8_lossy(&t).into_owned();
                let mut by_text: HashMap<String, Vec<usize>> = HashMap::new();
                for (i, l) in text.lines().enumerate() {
                    let t = l.trim();
                    if t.len() >= 8 && t.chars().any(char::is_alphanumeric) {
                        by_text.entry(t.to_owned()).or_default().push(i + 1);
                    }
                }
                // Lines that occur once: a match places them exactly.
                by_text.retain(|_, v| v.len() == 1);
                let distinctive = by_text.values().flatten().copied().collect();
                FileLines {
                    by_text,
                    distinctive,
                }
            });
            self.lines.insert(path.to_owned(), parsed);
        }
        self.lines.get(path)?.as_ref()
    }

    /// The file's line numbers whose text the output shows, each output line taken as is or
    /// without a leading line number (`cat -n`, `nl`, `grep -n`).
    fn shown(&mut self, path: &str, output: &str) -> BTreeSet<usize> {
        let Some(f) = self.lines(path) else {
            return BTreeSet::new();
        };
        let mut out = BTreeSet::new();
        for l in output.lines() {
            let t = l.trim();
            let hit = f
                .by_text
                .get(t)
                .or_else(|| f.by_text.get(strip_number(t)))
                .or_else(|| f.by_text.get(strip_number(strip_file(t))));
            if let Some(ns) = hit {
                out.extend(ns);
            }
        }
        out
    }
}

/// `t` without a leading file name and its separator (`a/b.py:12:x`, `a/b.py-12-x`,
/// `a/b.py:x`), as grep prints with several files or `-H`.
fn strip_file(t: &str) -> &str {
    let end = t.find(|c: char| c.is_whitespace()).unwrap_or(t.len());
    let head = &t[..end];
    match head.find([':', '-']) {
        Some(i) if i > 0 && head[..i].contains('.') => t[i + 1..].trim_start(),
        _ => t,
    }
}

/// `t` without a leading line number and its separator (`12\t`, `12:`, `12|`, `12-`).
fn strip_number(t: &str) -> &str {
    let digits = t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits == 0 {
        return t;
    }
    t[digits..]
        .trim_start_matches(['\t', ':', '|', '-', ' '])
        .trim_start()
}

/// The repository path a command's path names, if it is one: relative to the checkout root
/// the agent worked in (`/testbed`), or absolute under it.
fn in_repo(path: &str, roots: &[String], files: &BTreeSet<String>) -> Option<String> {
    let under = roots.iter().find_map(|r| {
        path.strip_prefix(r.trim_end_matches('/'))
            .filter(|rest| rest.is_empty() || rest.starts_with('/'))
    });
    let rel = match under {
        Some(r) => r.trim_start_matches('/'),
        None if path.starts_with('/') || path.starts_with('~') => return None,
        None => path,
    };
    let rel = crate::resolve::normalise(Path::new(rel))
        .to_string_lossy()
        .into_owned();
    files.contains(&rel).then_some(rel)
}

/// The repository files a command names: paths, file names (`separable.py`), and dotted
/// modules (`astropy.modeling.separable`).
fn named(command: &str, root: &[String], files: &BTreeSet<String>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let by_name: HashMap<&str, Vec<&String>> = {
        let mut m: HashMap<&str, Vec<&String>> = HashMap::new();
        for f in files {
            if let Some(n) = f.rsplit('/').next() {
                m.entry(n).or_default().push(f);
            }
        }
        m
    };
    for token in command.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '"' | '\'' | '(' | ')' | ',' | ';' | '`' | '=' | '[' | ']'
            )
    }) {
        let token = token.trim_matches(|c: char| matches!(c, ':' | '.' | '>' | '<' | '|' | '&'));
        if token.len() < 4 {
            continue;
        }
        if let Some(p) = in_repo(token, root, files) {
            out.insert(p);
            continue;
        }
        if let Some(ps) = by_name.get(token)
            && ps.len() <= 3
        {
            out.extend(ps.iter().map(|p| (*p).clone()));
            continue;
        }
        if token.contains('.') && !token.contains('/') {
            let base = token.replace('.', "/");
            for cand in [format!("{base}.py"), format!("{base}/__init__.py")] {
                if files.contains(&cand) {
                    out.insert(cand);
                }
            }
        }
    }
    out
}

/// A command line's shape: its first program (after `cd`) with up to two flags, and whether
/// it writes through a redirect or reads a heredoc.
pub fn shape(command: &str) -> String {
    let cmds = shell::split(command);
    let main = cmds
        .iter()
        .find(|w| w.first().is_some_and(|p| p != "cd"))
        .or(cmds.first());
    let mut out = String::new();
    if let Some(words) = main {
        let program = words
            .first()
            .map(|p| p.rsplit('/').next().unwrap_or(p).to_owned())
            .unwrap_or_default();
        out.push_str(&program);
        for w in words.iter().skip(1).filter(|w| w.starts_with('-')).take(2) {
            out.push(' ');
            out.push_str(&w.chars().take(12).collect::<String>());
        }
        if words.iter().any(|w| w == ">" || w == ">>") {
            out.push_str(" >");
        }
    }
    if command.contains("<<") {
        out.push_str(" <<heredoc");
    }
    if cmds.len() > 1 {
        out.push_str(" (+more)");
    }
    out
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Tally {
    pub runs: usize,
    pub commands: usize,
    /// Classified reads of repository files; confirmed by the output; not shown in it.
    pub reads: usize,
    pub confirmed: usize,
    pub not_shown: usize,
    /// Classified reads of files outside the repository at its base (new files, other paths).
    pub reads_elsewhere: usize,
    /// Confirmed reads that gave a range; and those whose shown lines fall within it.
    pub ranged: usize,
    pub range_agrees: usize,
    /// Confirmed whole-file reads whose output showed only part of the file (a pipe to
    /// `head`, a truncated output).
    pub whole_but_partial: usize,
    pub missed_reads: usize,
    pub missed_read_shapes: BTreeMap<String, usize>,
    pub patched: usize,
    pub patched_detected: usize,
    pub missed_edit_shapes: BTreeMap<String, usize>,
    /// Commands classified as nothing but runs, by program.
    pub runs_only: BTreeMap<String, usize>,
    pub not_shown_shapes: BTreeMap<String, usize>,
    /// A few commands per kind of miss (`missed_read`, `not_shown`, `missed_edit`), cut short:
    /// commands only, never their output.
    pub examples: BTreeMap<String, Vec<String>>,
}

impl Tally {
    fn example(&mut self, kind: &str, command: &str) {
        let v = self.examples.entry(kind.to_owned()).or_default();
        if v.len() < 8 {
            v.push(command.chars().take(240).collect());
        }
    }
}

/// Score `runs` (tasks give each instance's repository and base commit; repositories are
/// `repos/<owner>__<name>` clones, cloned when missing).
pub fn evaluate(
    runs: &[Run],
    tasks: &HashMap<String, (String, String)>,
    repos: &Path,
    aliases: &[String],
) -> Result<BTreeMap<String, Tally>> {
    let mut out: BTreeMap<String, Tally> = BTreeMap::new();
    for run in runs {
        let Some((repo, commit)) = tasks.get(&run.instance) else {
            continue;
        };
        let dir = checkout(repos, repo)?;
        let mut tree = match Tree::new(&dir, commit) {
            Ok(t) => t,
            Err(e) => {
                crate::sanitize::eprintln(format_args!("fp: {}: {e}", run.instance));
                continue;
            }
        };
        let key = if run.model.is_empty() {
            run.label.clone()
        } else {
            format!("{} ({})", run.label, run.model)
        };
        score_run(out.entry(key).or_default(), run, &mut tree, aliases);
    }
    Ok(out)
}

/// Add one run's reads, misses and edits to `t`.
fn score_run(t: &mut Tally, run: &Run, tree: &mut Tree<'_>, aliases: &[String]) {
    t.runs += 1;
    // The trajectory's checkout and the given aliases, else where its commands went most.
    let mut roots: Vec<String> = run.root.iter().chain(aliases).cloned().collect();
    if roots.is_empty() {
        roots.extend(commonest_cd(run));
    }
    let root = roots.as_slice();
    let mut edited: BTreeSet<String> = run
        .tool_edits
        .iter()
        .filter_map(|p| in_repo(p, root, &tree.files))
        .collect();
    for step in &run.steps {
        t.commands += 1;
        let acts = step_acts(step);
        let mut read_here: BTreeSet<String> = BTreeSet::new();
        for act in &acts {
            match act {
                Act::Read { path, .. } => match in_repo(path, root, &tree.files) {
                    Some(p) => {
                        score_read(t, tree, step, act, &p);
                        read_here.insert(p);
                    }
                    None => t.reads_elsewhere += 1,
                },
                Act::Edit { path, .. } => edited.extend(in_repo(path, root, &tree.files)),
                _ => {}
            }
        }
        if acts.iter().all(|a| matches!(a, Act::Run { .. })) {
            for a in &acts {
                if let Act::Run { program } = a {
                    *t.runs_only.entry(program.clone()).or_default() += 1;
                }
            }
        }
        missed_reads(t, tree, step, root, &read_here);
    }
    score_edits(t, tree, run, root, &edited);
}

/// The absolute directory a run's commands `cd` to most: where its checkout was, when nothing
/// else says.
fn commonest_cd(run: &Run) -> Option<String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for step in &run.steps {
        for d in shell::directories(&step.command) {
            if d.starts_with('/') {
                *counts
                    .entry(d.trim_end_matches('/').to_owned())
                    .or_default() += 1;
            }
        }
    }
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
        .map(|(d, _)| d)
}

/// What fp records for a command: its classified acts, and the files and lines its search
/// output shows, as partial reads.
fn step_acts(step: &Step) -> Vec<Act> {
    let mut acts = shell::classify(&step.command);
    if let Some((via, hits)) = shell::search_hits(&step.command, &step.output) {
        acts.extend(hits.into_iter().map(|h| Act::Read {
            path: h.path,
            start_line: h.start_line,
            end_line: h.end_line,
            via: via.clone(),
        }));
    }
    acts
}

/// Whether the output shows the read of repository file `p`, and the range it showed.
fn score_read(t: &mut Tally, tree: &mut Tree<'_>, step: &Step, act: &Act, p: &str) {
    let Act::Read {
        start_line,
        end_line,
        via,
        ..
    } = act
    else {
        return;
    };
    t.reads += 1;
    let shown = tree.shown(p, &step.output);
    // A search shows its matching lines, not the range they span.
    let searched =
        ["grep", "egrep", "fgrep", "rg", "ag", "ack", "git grep"].contains(&via.as_str());
    let want = match (start_line, end_line) {
        _ if searched => 1,
        (Some(s), Some(e)) => tree
            .lines(p)
            .map(|f| f.distinctive.range(*s..=*e).count())
            .unwrap_or(0),
        _ => 3,
    };
    let (Some(&lo), Some(&hi)) = (shown.first(), shown.last()) else {
        return not_shown(t, step);
    };
    if shown.len() < want.clamp(1, 3) {
        return not_shown(t, step);
    }
    t.confirmed += 1;
    match (start_line, end_line) {
        (Some(s), Some(e)) => {
            t.ranged += 1;
            if lo + 1 >= *s && hi <= e + 1 {
                t.range_agrees += 1;
            }
        }
        _ => {
            let total = tree.lines(p).map_or(0, |f| f.distinctive.len());
            if shown.len() * 2 < total {
                t.whole_but_partial += 1;
            }
        }
    }
}

fn not_shown(t: &mut Tally, step: &Step) {
    t.not_shown += 1;
    *t.not_shown_shapes.entry(shape(&step.command)).or_default() += 1;
    t.example("not_shown", &step.command);
}

/// Files the command names whose text the output shows, with no read recorded.
fn missed_reads(
    t: &mut Tally,
    tree: &mut Tree<'_>,
    step: &Step,
    root: &[String],
    read: &BTreeSet<String>,
) {
    for p in named(&step.command, root, &tree.files) {
        // A run of at least 5 of its lines, contiguous within a few lines: file text, not a
        // stray matching line.
        if !read.contains(&p) && longest_run(&tree.shown(&p, &step.output), 3) >= 5 {
            t.missed_reads += 1;
            *t.missed_read_shapes
                .entry(shape(&step.command))
                .or_default() += 1;
            t.example("missed_read", &step.command);
        }
    }
}

/// The final patch's files against those edits were recorded for; for each missed one, the
/// shapes of the commands that name it (and aren't plain reads).
fn score_edits(
    t: &mut Tally,
    tree: &Tree<'_>,
    run: &Run,
    root: &[String],
    edited: &BTreeSet<String>,
) {
    for p in &run.patched {
        if !tree.files.contains(p) {
            continue; // a new file: no base text to name it by
        }
        t.patched += 1;
        if edited.contains(p) {
            t.patched_detected += 1;
            continue;
        }
        t.example("missed_edit_file", &format!("{} {p}", run.instance));
        for step in &run.steps {
            if !named(&step.command, root, &tree.files).contains(p) {
                continue;
            }
            let reads_only = shell::classify(&step.command)
                .iter()
                .any(|a| matches!(a, Act::Read { .. }))
                && !step.command.contains(" -i")
                && !step.command.contains('>');
            if !reads_only {
                *t.missed_edit_shapes
                    .entry(shape(&step.command))
                    .or_default() += 1;
                t.example("missed_edit", &step.command);
            }
        }
    }
}

/// The most line numbers in `lines` that follow one another with gaps of at most `gap`.
fn longest_run(lines: &BTreeSet<usize>, gap: usize) -> usize {
    let (mut best, mut cur, mut prev) = (0, 0, None::<usize>);
    for &n in lines {
        cur = match prev {
            Some(p) if n - p <= gap => cur + 1,
            _ => 1,
        };
        best = best.max(cur);
        prev = Some(n);
    }
    best
}

/// `repos/<owner>__<name>`, cloned without blobs when missing.
pub(crate) fn checkout(repos: &Path, repo: &str) -> Result<PathBuf> {
    let dir = repos.join(repo.replace('/', "__"));
    if !dir.exists() {
        std::fs::create_dir_all(repos)?;
        let status = Command::new("git")
            .args(["clone", "-q", "--filter=blob:none", "--no-checkout"])
            .arg(format!("https://github.com/{repo}"))
            .arg(&dir)
            .status()
            .context("git clone")?;
        if !status.success() {
            bail!("cloning {repo} failed");
        }
    }
    Ok(dir)
}

/// The tallies as text: per label, the shares, then the commonest misses.
pub fn text(tallies: &BTreeMap<String, Tally>) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let pct = |a: usize, b: usize| 100.0 * a as f64 / b.max(1) as f64;
    let top = |m: &BTreeMap<String, usize>, n: usize| -> String {
        let mut v: Vec<(&String, &usize)> = m.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        v.iter()
            .take(n)
            .map(|(k, c)| format!("{c} `{k}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut all = Tally::default();
    for (label, t) in tallies {
        let _ = writeln!(out, "{label}: {} runs, {} commands", t.runs, t.commands);
        let _ = writeln!(
            out,
            "  reads of repository files: {} ({:.0}% confirmed by the output, {:.0}% not shown: {}); {} of other paths",
            t.reads,
            pct(t.confirmed, t.reads),
            pct(t.not_shown, t.reads),
            top(&t.not_shown_shapes, 5),
            t.reads_elsewhere
        );
        let _ = writeln!(
            out,
            "  ranges: {:.0}% of {} ranged reads agree with the lines shown; {} whole-file reads showed under half the file",
            pct(t.range_agrees, t.ranged),
            t.ranged,
            t.whole_but_partial
        );
        let _ = writeln!(
            out,
            "  missed reads (file text in the output, no read): {} = {:.0}% of reads; {}",
            t.missed_reads,
            pct(t.missed_reads, t.reads + t.missed_reads),
            top(&t.missed_read_shapes, 6)
        );
        let _ = writeln!(
            out,
            "  edits: {} of {} patched files detected ({:.0}%); commands naming a missed one: {}",
            t.patched_detected,
            t.patched,
            pct(t.patched_detected, t.patched),
            top(&t.missed_edit_shapes, 6)
        );
        let _ = writeln!(out, "  only runs: {}", top(&t.runs_only, 8));
        all.runs += t.runs;
        all.reads += t.reads;
        all.confirmed += t.confirmed;
        all.missed_reads += t.missed_reads;
        all.patched += t.patched;
        all.patched_detected += t.patched_detected;
        for (k, v) in &t.missed_read_shapes {
            *all.missed_read_shapes.entry(k.clone()).or_default() += v;
        }
        for (k, v) in &t.missed_edit_shapes {
            *all.missed_edit_shapes.entry(k.clone()).or_default() += v;
        }
    }
    let _ = writeln!(
        out,
        "\nall: {} runs; reads {:.0}% confirmed; missed reads {:.0}% of reads; edits {:.0}% detected\n  missed reads by shape: {}\n  missed edits by shape: {}",
        all.runs,
        pct(all.confirmed, all.reads),
        pct(all.missed_reads, all.reads + all.missed_reads),
        pct(all.patched_detected, all.patched),
        top(&all.missed_read_shapes, 12),
        top(&all.missed_edit_shapes, 12)
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mini_swe_agent_steps_pair_commands_with_outputs() {
        let v: Value = serde_json::json!({
            "instance_id": "o__r-1",
            "info": {"config": {"model": {"model_name": "m"}},
                     "submission": "diff --git a/a/b.py b/a/b.py\n--- a/a/b.py\n+++ b/a/b.py\n"},
            "messages": [
                {"role": "system", "content": "s"},
                {"role": "assistant", "content": null, "tool_calls": [
                    {"id": "c1", "function": {"arguments": "{\"command\": \"cat a/b.py\"}"}},
                    {"id": "c2", "function": {"arguments": "{\"command\": \"ls\"}"}}]},
                {"role": "tool", "tool_call_id": "c1", "content": "<returncode>0</returncode>\n<output>\nx = 1\n</output>"},
                {"role": "tool", "tool_call_id": "c2", "content": "<returncode>0</returncode>\n<output>\na\n</output>", "extra": {"raw_output": "a"}},
                {"role": "assistant", "content": "Now:\n```bash\nsed -n '1,5p' a/b.py\n```"},
                {"role": "user", "content": "<output_head>\nh\n</output_head><output_tail>\nt\n</output_tail>"}
            ]
        });
        let r = mini_swe_agent("e", &v).unwrap();
        assert_eq!((r.model.as_str(), r.instance.as_str()), ("m", "o__r-1"));
        let got: Vec<(&str, &str)> = r
            .steps
            .iter()
            .map(|s| (s.command.as_str(), s.output.trim()))
            .collect();
        assert_eq!(
            got,
            [
                ("cat a/b.py", "x = 1"),
                ("ls", "a"),
                ("sed -n '1,5p' a/b.py", "h\n\n\nt")
            ]
        );
        assert_eq!(r.patched, ["a/b.py"]);
    }

    #[test]
    fn numbers_and_names() {
        assert_eq!(strip_number("12\tdef f():"), "def f():");
        assert_eq!(strip_number("7: x"), "x");
        assert_eq!(strip_number("def f():"), "def f():");
        assert_eq!(
            strip_number(strip_file("moto/x.py:12:    def f():")),
            "def f():"
        );
        assert_eq!(strip_number(strip_file("moto/x.py-13-    pass")), "pass");
        let files: BTreeSet<String> = ["astropy/modeling/separable.py", "astropy/__init__.py"]
            .map(String::from)
            .into();
        let got = named(
            "python -c 'import astropy.modeling.separable' && grep x separable.py",
            &["/testbed".to_owned()],
            &files,
        );
        assert_eq!(got.len(), 1);
        assert_eq!(
            in_repo(
                "/testbed/astropy/__init__.py",
                &["/testbed".to_owned()],
                &files
            )
            .as_deref(),
            Some("astropy/__init__.py")
        );
        assert_eq!(
            in_repo("/etc/passwd", &["/testbed".to_owned()], &files),
            None
        );
        assert_eq!(longest_run(&[1, 2, 3, 7, 8, 20].into(), 4), 5);
        assert_eq!(longest_run(&[1, 2, 3, 7, 8, 20].into(), 3), 3);
        assert_eq!(
            shape("cd /testbed && sed -i 's/a/b/' x.py"),
            "sed -i (+more)"
        );
        assert_eq!(shape("cat > f.py <<'EOF'\nx\nEOF"), "cat > <<heredoc");
    }
}
