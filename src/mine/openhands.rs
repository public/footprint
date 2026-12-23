//! Published OpenHands trajectories (SWE-Gym's, SWE-rebench's) to activity records.
//!
//! A trajectory is one JSON object: the instance it worked on (`instance_id`, as SWE-bench
//! names them, `owner__repo-NUMBER`), and the conversation (`messages` or `trajectory`) in
//! OpenAI's chat shape, the agent's tool calls in `tool_calls` and each result in a `tool`
//! message with the call's id. Each becomes one session with one task:
//!
//! - The repository is a local clone, `<repos>/<owner>__<repo>`, and the task's commit is the
//!   instance's base commit (from the row, or from the benchmark's instance list), so
//!   `fp mine reads` measures the code the agent saw.
//! - Paths are made relative to the checkout the agent was given: the directory in the first
//!   prompt's `<uploaded_files>` block, else `/testbed` or `/repo`. Those two are the same
//!   checkout under another name in SWE-bench images, so paths under them count too. Paths
//!   outside are dropped (and counted).
//! - `str_replace_editor`: `view` of a file is a read, with `view_range` as its lines; of a
//!   directory, a search (a listing); `create`, `str_replace`, `insert` and `undo_edit` are
//!   edits. A call whose result is an error is a run, since it read or changed nothing.
//! - `execute_bash` goes through `shell::classify` (and `shell::search_hits` for grep output),
//!   as a Claude Code `Bash` call does. The shell persists between calls, so a `cd` moves the
//!   directory later calls start in. The first starts in the directory above the checkout
//!   (`/workspace`, where OpenHands starts), or in the checkout itself for `/testbed`.
//! - Any other tool is a run named `tool:<name>`.
//! - The patch the run produced (`git_patch`, `model_patch`), when the row has it, gives the
//!   task's changed files.
//!
//! Bytes are the length of each result as the model got it. Trajectories carry no token
//! counts and no times, so there are no `tokens` records and no `at`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::shell::{self, Act};
use crate::events::{EVENTS_VERSION, Event};
use crate::resolve::normalise;

/// What a benchmark's instance list says about one instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instance {
    /// `owner/repo`.
    pub repo: String,
    pub base_commit: String,
}

/// Instances from JSON lines with `instance_id`, `repo` and `base_commit` (SWE-bench's and
/// SWE-Gym's instance tables). Lines without them, or with values that aren't a plain
/// `owner/repo` and a hex commit, are left out.
pub fn instances(text: &str) -> HashMap<String, Instance> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let s = |k: &str| v.get(k).and_then(Value::as_str);
        if let (Some(id), Some(repo), Some(commit)) =
            (s("instance_id"), s("repo"), s("base_commit"))
            && valid_repo(repo)
            && valid_commit(commit)
        {
            out.insert(
                id.to_owned(),
                Instance {
                    repo: repo.to_owned(),
                    base_commit: commit.to_owned(),
                },
            );
        }
    }
    out
}

/// A plain `owner/repo`: two names of letters, digits, `-`, `_` and `.`, neither `.` nor `..`.
fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let name = |p: Option<&str>| {
        p.is_some_and(|p| {
            !p.is_empty()
                && p != "."
                && p != ".."
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })
    };
    name(parts.next()) && name(parts.next()) && parts.next().is_none()
}

fn valid_commit(commit: &str) -> bool {
    (7..=64).contains(&commit.len()) && commit.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The repository an instance id names: `owner__repo-123` is `owner/repo`.
fn repo_from_id(id: &str) -> Option<String> {
    let (name, number) = id.rsplit_once('-')?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let repo = name.replacen("__", "/", 1);
    valid_repo(&repo).then_some(repo)
}

/// One trajectory's records, and what the adapter made of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Mined {
    pub instance: String,
    pub resolved: bool,
    pub events: Vec<Event>,
    /// Paths the agent named outside its checkout, dropped.
    pub dropped: usize,
}

/// Why a trajectory gave no records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    /// No `instance_id`, or no conversation (the row was truncated or isn't a trajectory).
    NotATrajectory,
    /// No repository or base commit for the instance.
    NoInstance,
    /// The first prompt names no checkout, and no path is under `/testbed` or `/repo`.
    NoCheckout,
}

/// Records for one trajectory. `repos` is the absolute directory holding the clones.
pub fn mine(
    row: &Value,
    repos: &Path,
    instances: &HashMap<String, Instance>,
    aliases: &[PathBuf],
) -> Result<Mined, Skip> {
    let s = |k: &str| row.get(k).and_then(Value::as_str);
    let instance = s("instance_id").ok_or(Skip::NotATrajectory)?;
    let messages = row
        .get("messages")
        .or_else(|| row.get("trajectory"))
        .and_then(Value::as_array)
        .filter(|m| !m.is_empty())
        .ok_or(Skip::NotATrajectory)?;
    let known = instances.get(instance);
    let repo = s("repo")
        .filter(|r| valid_repo(r))
        .map(str::to_owned)
        .or_else(|| known.map(|i| i.repo.clone()))
        .or_else(|| repo_from_id(instance))
        .ok_or(Skip::NoInstance)?;
    let commit = s("base_commit")
        .filter(|c| valid_commit(c))
        .map(str::to_owned)
        .or_else(|| known.map(|i| i.base_commit.clone()))
        .ok_or(Skip::NoInstance)?;
    let root = checkout_root(messages, aliases).ok_or(Skip::NoCheckout)?;
    let session = match s("run_id") {
        Some(run) => format!("{instance}:{run}"),
        None => instance.to_owned(),
    };
    let local = repos.join(repo.replacen('/', "__", 1));
    let mut m = Miner {
        session: session.clone(),
        place: Placer::new(root, aliases),
        cwd: PathBuf::new(),
        out: vec![
            Event::Session {
                version: EVENTS_VERSION,
                session: session.clone(),
                harness: "openhands".into(),
                repo: Some(local.to_string_lossy().into_owned()),
                commit: Some(commit.clone()),
                dirty: Some(false),
                // The run's name starts with the model when the record doesn't say
                // (`gpt-4o-2024-08-06_maxiter_50_N_…`).
                model: s("model")
                    .or_else(|| s("model_name"))
                    .map(str::to_owned)
                    .or_else(|| {
                        let run = session.split_once(':')?.1;
                        let model = run.split("_maxiter").next()?;
                        (!model.is_empty() && model != run).then(|| model.to_owned())
                    }),
                at: None,
            },
            Event::Task {
                session: session.clone(),
                task: 0,
                at: None,
                commit: Some(commit),
            },
        ],
        dropped: 0,
    };
    m.cwd = m.place.start_dir();
    let results: HashMap<&str, &str> = messages
        .iter()
        .filter(|m| m.get("role").and_then(Value::as_str) == Some("tool"))
        .filter_map(|m| {
            Some((
                m.get("tool_call_id")?.as_str()?,
                m.get("content")?.as_str().unwrap_or(""),
            ))
        })
        .collect();
    for message in messages {
        for call in message
            .get("tool_calls")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(name) = call.pointer("/function/name").and_then(Value::as_str) else {
                continue;
            };
            let args = match call.pointer("/function/arguments") {
                Some(Value::String(text)) => serde_json::from_str(text).unwrap_or(Value::Null),
                Some(v) => v.clone(),
                None => Value::Null,
            };
            let output = call
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| results.get(id))
                .copied();
            m.call(name, &args, output);
        }
    }
    let patch = s("git_patch").or_else(|| s("model_patch")).unwrap_or("");
    let changed = m.place.patch_paths(patch);
    if !changed.is_empty() {
        m.out.push(Event::TaskEnd {
            session: session.clone(),
            task: 0,
            repo: None,
            commit: None,
            changed,
            omitted: 0,
            lines: Vec::new(),
        });
    }
    Ok(Mined {
        instance: instance.to_owned(),
        resolved: row
            .get("resolved")
            .is_some_and(|r| r.as_bool() == Some(true) || r.as_i64() == Some(1)),
        events: m.out,
        dropped: m.dropped,
    })
}

/// The checkout the agent was given: the first prompt's `<uploaded_files>` directory, else
/// the first of `aliases` (`--checkout-alias`, such as SWE-bench's `/testbed`) a call names a
/// path under.
fn checkout_root(messages: &[Value], aliases: &[PathBuf]) -> Option<PathBuf> {
    let prompt = messages
        .iter()
        .find(|m| m.get("role").and_then(Value::as_str) == Some("user"))
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if let Some(rest) = prompt.split("<uploaded_files>").nth(1)
        && let Some(dir) = rest.split("</uploaded_files>").next()
        && let Some(dir) = dir.split_whitespace().next()
        && dir.starts_with('/')
    {
        let root = normalise(Path::new(dir));
        if root.parent().is_some() {
            return Some(root);
        }
    }
    let text = serde_json::to_string(messages).unwrap_or_default();
    aliases
        .iter()
        .find(|r| text.contains(&format!("{}/", r.display())))
        .cloned()
}

/// Makes the agent's paths relative to its checkout.
struct Placer {
    root: PathBuf,
    /// Other names for it (`--checkout-alias`): SWE-bench images keep the checkout at
    /// `/testbed` too, and grep run in `/workspace/<name>` prints `/testbed/…` paths.
    aliases: Vec<PathBuf>,
}

impl Placer {
    fn new(root: PathBuf, aliases: &[PathBuf]) -> Self {
        let aliases = aliases.iter().filter(|a| **a != root).cloned().collect();
        Placer { root, aliases }
    }

    /// Where the first shell command runs.
    fn start_dir(&self) -> PathBuf {
        match self.root.parent() {
            Some(p) if p == Path::new("/workspace") => p.to_path_buf(),
            _ => self.root.clone(),
        }
    }

    /// `path` (relative to `cwd`) made absolute, with `.` and `..` resolved. `None` for
    /// what only a shell could resolve: a variable, a command, a glob, `~`.
    fn absolute(&self, cwd: &Path, path: &str) -> Option<PathBuf> {
        if path.is_empty() || path.starts_with('~') || path.contains(['$', '`', '*', '?', '[', '{'])
        {
            return None;
        }
        Some(normalise(&cwd.join(path)))
    }

    /// `path` relative to the checkout (empty for the checkout itself); `None` outside it.
    fn rel(&self, cwd: &Path, path: &str) -> Option<String> {
        let abs = self.absolute(cwd, path)?;
        let rel = std::iter::once(&self.root)
            .chain(&self.aliases)
            .find_map(|r| abs.strip_prefix(r).ok())?;
        Some(rel.to_string_lossy().into_owned())
    }

    /// The files a unified diff changes, relative to the checkout.
    fn patch_paths(&self, patch: &str) -> Vec<String> {
        let mut out: Vec<String> = patch
            .lines()
            .filter_map(|l| l.strip_prefix("diff --git a/"))
            .filter_map(|l| l.rsplit_once(" b/").map(|(_, b)| b.trim()))
            .filter_map(|p| self.rel(&self.root, p))
            .filter(|p| !p.is_empty())
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

struct Miner {
    session: String,
    place: Placer,
    /// Where the next shell command starts.
    cwd: PathBuf,
    out: Vec<Event>,
    dropped: usize,
}

impl Miner {
    /// A path relative to the checkout, counting it as dropped when outside.
    fn file(&mut self, cwd: &Path, path: &str) -> Option<String> {
        match self.place.rel(cwd, path) {
            Some(rel) if !rel.is_empty() => Some(rel),
            Some(_) => None,
            None => {
                self.dropped += 1;
                None
            }
        }
    }

    fn run(&mut self, program: String, bytes: u64) {
        self.out.push(Event::Run {
            at: None,
            session: self.session.clone(),
            task: 0,
            program,
            bytes: Some(bytes),
        });
    }

    fn call(&mut self, name: &str, args: &Value, output: Option<&str>) {
        let bytes = output.map_or(0, |o| o.len() as u64);
        let s = |k: &str| args.get(k).and_then(Value::as_str);
        match name {
            "str_replace_editor" => {
                let command = s("command").unwrap_or("");
                let result = output.map(observation).unwrap_or("");
                // A call with no result ended the trajectory; one with an error did nothing.
                if output.is_none() || result.starts_with("ERROR:") {
                    return self.run(format!("tool:{name}"), bytes);
                }
                let via = format!("{name} {command}");
                let root = self.place.root.clone();
                match command {
                    "view" if result.starts_with("Here's the files and directories") => {
                        match s("path").and_then(|p| self.place.rel(&root, p)) {
                            Some(rel) => self.out.push(Event::Search {
                                at: None,
                                agent: None,
                                session: self.session.clone(),
                                task: 0,
                                repo: None,
                                via,
                                pattern: None,
                                path: (!rel.is_empty()).then_some(rel),
                                bytes: Some(bytes),
                            }),
                            None => {
                                self.dropped += 1;
                                self.run(format!("tool:{name}"), bytes);
                            }
                        }
                    }
                    "view" => {
                        let Some(path) = s("path").and_then(|p| self.file(&root, p)) else {
                            return self.run(format!("tool:{name}"), bytes);
                        };
                        let range = args.get("view_range").and_then(Value::as_array);
                        let line = |i: usize| {
                            range
                                .and_then(|r| r.get(i))
                                .and_then(Value::as_i64)
                                .filter(|&n| n > 0)
                                .map(|n| n as usize)
                        };
                        let (start, end) = match range {
                            Some(_) => (Some(line(0).unwrap_or(1)), line(1)),
                            None => (None, None),
                        };
                        self.out.push(Event::Read {
                            at: None,
                            agent: None,
                            session: self.session.clone(),
                            task: 0,
                            repo: None,
                            path,
                            start_line: start,
                            end_line: end,
                            bytes: Some(bytes),
                            via,
                        });
                    }
                    "create" | "str_replace" | "insert" | "undo_edit" => {
                        match s("path").and_then(|p| self.file(&root, p)) {
                            Some(path) => self.out.push(Event::Edit {
                                at: None,
                                agent: None,
                                session: self.session.clone(),
                                task: 0,
                                repo: None,
                                path,
                                via,
                                start_line: None,
                                end_line: None,
                                failed: false,
                                error: None,
                            }),
                            None => self.run(format!("tool:{name}"), bytes),
                        }
                    }
                    _ => self.run(format!("tool:{name}"), bytes),
                }
            }
            "execute_bash" => {
                let command = s("command").unwrap_or("");
                self.bash(command, output.map(observation), bytes);
            }
            _ => self.run(format!("tool:{name}"), bytes),
        }
    }

    /// A shell command line, as `claude::tool_events` reads a `Bash` call: a search's hits are
    /// partial reads carrying their own lines' bytes, and the rest of the output goes with
    /// the one read or search (else the first act).
    fn bash(&mut self, command: &str, output: Option<&str>, bytes: u64) {
        let cwd = self.cwd.clone();
        let acts = shell::classify(command);
        let mut hits = Vec::new();
        let mut hit_bytes = 0;
        if let Some((via, found)) = output.and_then(|o| shell::search_hits(command, o)) {
            for hit in found {
                if let Some(path) = self.file(&cwd, &hit.path) {
                    hit_bytes += hit.bytes;
                    hits.push(Event::Read {
                        at: None,
                        agent: None,
                        session: self.session.clone(),
                        task: 0,
                        repo: None,
                        path,
                        start_line: hit.start_line,
                        end_line: hit.end_line,
                        bytes: Some(hit.bytes),
                        via: via.clone(),
                    });
                }
            }
        }
        let bytes = bytes.saturating_sub(hit_bytes);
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
            let session = self.session.clone();
            match act {
                Act::Read {
                    path,
                    start_line,
                    end_line,
                    via,
                } => {
                    if let Some(path) = self.file(&cwd, &path) {
                        self.out.push(Event::Read {
                            at: None,
                            agent: None,
                            session,
                            task: 0,
                            repo: None,
                            path,
                            start_line,
                            end_line,
                            bytes: b,
                            via,
                        });
                    }
                }
                Act::Search { via, pattern, path } => {
                    let place = self.place.rel(&cwd, path.as_deref().unwrap_or("."));
                    match place {
                        Some(rel) => self.out.push(Event::Search {
                            at: None,
                            agent: None,
                            session,
                            task: 0,
                            repo: None,
                            via,
                            pattern,
                            path: (!rel.is_empty()).then_some(rel),
                            bytes: b,
                        }),
                        None => self.dropped += 1,
                    }
                }
                Act::Edit { path, via } => {
                    if let Some(path) = self.file(&cwd, &path) {
                        self.out.push(Event::Edit {
                            at: None,
                            agent: None,
                            session,
                            task: 0,
                            repo: None,
                            path,
                            via,
                            start_line: None,
                            end_line: None,
                            failed: false,
                            error: None,
                        });
                    }
                }
                Act::Run { program } => self.out.push(Event::Run {
                    at: None,
                    session,
                    task: 0,
                    program,
                    bytes: b,
                }),
            }
        }
        self.out.extend(hits);
        // The shell persists: the last `cd` moves where the next command starts.
        for words in shell::split(command) {
            if words.first().map(String::as_str) == Some("cd") {
                let target = words.get(1).map_or("~", String::as_str);
                if let Some(dir) = self.place.absolute(&self.cwd, target) {
                    self.cwd = dir;
                }
            }
        }
    }
}

/// A tool result without OpenHands' `OBSERVATION:` heading.
fn observation(output: &str) -> &str {
    output
        .strip_prefix("OBSERVATION:")
        .map_or(output, |o| o.trim_start_matches('\n'))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SWE-bench's checkout paths, as `--checkout-alias` gives them.
    fn swe_bench() -> Vec<PathBuf> {
        vec![PathBuf::from("/testbed"), PathBuf::from("/repo")]
    }
    use serde_json::json;

    fn call(id: &str, name: &str, args: Value) -> Value {
        json!({"role": "assistant", "content": "", "tool_calls": [
            {"id": id, "type": "function",
             "function": {"name": name, "arguments": args.to_string()}}
        ]})
    }

    fn result(id: &str, text: &str) -> Value {
        json!({"role": "tool", "tool_call_id": id, "name": "x", "content": text})
    }

    fn trajectory() -> Value {
        let root = "/workspace/getmoto__moto__4.0";
        json!({
            "instance_id": "getmoto__moto-5321",
            "run_id": "run1",
            "resolved": true,
            "git_patch": "diff --git a/moto/rds/models.py b/moto/rds/models.py\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/reproduce.py b/reproduce.py\n",
            "messages": [
                {"role": "system", "content": "You are a helpful assistant."},
                {"role": "user", "content": format!("<uploaded_files>\n{root}\n</uploaded_files>\nFix it.")},
                call("c1", "str_replace_editor", json!({"command": "view", "path": root})),
                result("c1", "OBSERVATION:\nHere's the files and directories up to 2 levels deep in /workspace/getmoto__moto__4.0"),
                call("c2", "str_replace_editor", json!({"command": "view", "path": format!("{root}/moto/rds/models.py"), "view_range": [10, -1]})),
                result("c2", "OBSERVATION:\nHere's the result of running `cat -n` on a file:\n    10\tclass A:\n"),
                call("c3", "execute_bash", json!({"command": format!("grep -rn 'DBCluster' {root}/moto/rds")})),
                result("c3", &format!("OBSERVATION:\n{root}/moto/rds/responses.py:7:    DBCluster\n{root}/moto/rds/models.py:20:class DBCluster:\n")),
                call("c4", "str_replace_editor", json!({"command": "str_replace", "path": format!("{root}/moto/rds/nope.py"), "old_str": "x", "new_str": "y"})),
                result("c4", "OBSERVATION:\nERROR:\nNo replacement was performed."),
                call("c5", "str_replace_editor", json!({"command": "str_replace", "path": format!("{root}/moto/rds/models.py"), "old_str": "a", "new_str": "b"})),
                result("c5", "OBSERVATION:\nThe file /workspace/getmoto__moto__4.0/moto/rds/models.py has been edited."),
                call("c6", "execute_bash", json!({"command": "cd getmoto__moto__4.0 && sed -n 1,5p moto/core/utils.py"})),
                result("c6", "OBSERVATION:\nline\nline\n"),
                call("c7", "execute_bash", json!({"command": "cat setup.py /etc/passwd"})),
                result("c7", "OBSERVATION:\nsetup\n"),
                call("c8", "str_replace_editor", json!({"command": "view", "path": "/testbed/moto/core/models.py"})),
                result("c8", "OBSERVATION:\nHere's the result of running `cat -n` on a file:\n"),
                call("c9", "finish", json!({})),
            ]
        })
    }

    #[test]
    fn a_trajectory_is_one_session_with_one_task_at_its_base_commit() {
        let mut instances = HashMap::new();
        instances.insert(
            "getmoto__moto-5321".to_owned(),
            Instance {
                repo: "getmoto/moto".into(),
                base_commit: "abc1234def".into(),
            },
        );
        let m = mine(
            &trajectory(),
            Path::new("/clones"),
            &instances,
            &swe_bench(),
        )
        .unwrap();
        assert!(m.resolved);
        assert_eq!(m.instance, "getmoto__moto-5321");
        match &m.events[0] {
            Event::Session {
                session,
                harness,
                repo,
                commit,
                ..
            } => {
                assert_eq!(session, "getmoto__moto-5321:run1");
                assert_eq!(harness, "openhands");
                assert_eq!(repo.as_deref(), Some("/clones/getmoto__moto"));
                assert_eq!(commit.as_deref(), Some("abc1234def"));
            }
            e => panic!("{e:?}"),
        }
        assert!(matches!(&m.events[1],
            Event::Task { task: 0, commit: Some(c), .. } if c == "abc1234def"));
        // Without a base commit there is nothing to measure against.
        assert_eq!(
            mine(
                &trajectory(),
                Path::new("/clones"),
                &HashMap::new(),
                &swe_bench()
            ),
            Err(Skip::NoInstance)
        );
    }

    fn with_commit() -> Value {
        let mut t = trajectory();
        t["base_commit"] = json!("0123456789abcdef");
        t
    }

    #[test]
    fn editor_calls_are_reads_listings_and_edits() {
        let m = mine(
            &with_commit(),
            Path::new("/clones"),
            &HashMap::new(),
            &swe_bench(),
        )
        .unwrap();
        let reads: Vec<_> = m
            .events
            .iter()
            .filter_map(|e| match e {
                Event::Read {
                    path,
                    start_line,
                    end_line,
                    via,
                    bytes,
                    ..
                } => Some((path.as_str(), *start_line, *end_line, via.as_str(), *bytes)),
                _ => None,
            })
            .collect();
        let view =
            "OBSERVATION:\nHere's the result of running `cat -n` on a file:\n    10\tclass A:\n";
        assert_eq!(
            reads[0],
            (
                "moto/rds/models.py",
                Some(10),
                None,
                "str_replace_editor view",
                Some(view.len() as u64)
            )
        );
        // The grep's hits are partial reads; the cd persists into the next call.
        assert!(reads.contains(&("moto/rds/responses.py", Some(7), Some(7), "grep", Some(68))));
        assert!(
            reads
                .iter()
                .any(|r| r.0 == "moto/core/utils.py" && r.1 == Some(1))
        );
        assert!(reads.iter().any(|r| r.0 == "setup.py" && r.3 == "cat"));
        // /testbed is the same checkout under its SWE-bench name.
        assert!(reads.iter().any(|r| r.0 == "moto/core/models.py"));
        let edits: Vec<_> = m
            .events
            .iter()
            .filter_map(|e| match e {
                Event::Edit { path, .. } => Some(path.as_str()),
                _ => None,
            })
            .collect();
        // The failed str_replace changed nothing.
        assert_eq!(edits, ["moto/rds/models.py"]);
        assert!(m.events.iter().any(|e| matches!(e,
            Event::Search { via, path: None, .. } if via == "str_replace_editor view")));
        assert!(m.events.iter().any(|e| matches!(e,
            Event::Search { via, pattern: Some(p), path: Some(d), .. }
                if via == "grep" && p == "DBCluster" && d == "moto/rds")));
        assert!(m.events.iter().any(|e| matches!(e,
            Event::Run { program, .. } if program == "tool:finish")));
        // /etc/passwd is outside the checkout.
        assert_eq!(m.dropped, 1);
        match m.events.last().unwrap() {
            Event::TaskEnd { changed, .. } => {
                assert_eq!(changed, &["moto/rds/models.py", "reproduce.py"])
            }
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn nothing_but_paths_ranges_sizes_and_patterns_is_kept() {
        let m = mine(
            &with_commit(),
            Path::new("/clones"),
            &HashMap::new(),
            &swe_bench(),
        )
        .unwrap();
        let mut out = Vec::new();
        crate::events::write(&m.events, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        for secret in [
            "class A",
            "Fix it",
            "/etc/passwd",
            "setup\n",
            "old_str",
            "/workspace",
        ] {
            assert!(!text.contains(secret), "{secret} leaked: {text}");
        }
    }

    #[test]
    fn a_testbed_checkout_and_bad_inputs() {
        let t = json!({
            "instance_id": "django__django-11099",
            "base_commit": "ef082ebb84f00e38af4e8880d04e8365c2766d34",
            "trajectory": [
                {"role": "user", "content": "Fix the bug."},
                call("a", "str_replace_editor", json!({"command": "create", "path": "/testbed/django/x.py", "file_text": "secret"})),
                result("a", "File created successfully at: /testbed/django/x.py"),
            ]
        });
        let m = mine(&t, Path::new("/c"), &HashMap::new(), &swe_bench()).unwrap();
        assert!(matches!(&m.events[0],
            Event::Session { repo: Some(r), .. } if r == "/c/django__django"));
        assert!(m.events.iter().any(|e| matches!(e,
            Event::Edit { path, via, .. } if path == "django/x.py" && via == "str_replace_editor create")));
        // A repository name that would leave the clones directory is refused.
        let mut bad = t.clone();
        bad["instance_id"] = json!("..__x-1");
        assert_eq!(
            mine(&bad, Path::new("/c"), &HashMap::new(), &swe_bench()),
            Err(Skip::NoInstance)
        );
        let mut bad = t.clone();
        bad["base_commit"] = json!("HEAD; rm -rf /");
        assert_eq!(
            mine(&bad, Path::new("/c"), &HashMap::new(), &swe_bench()),
            Err(Skip::NoInstance)
        );
        assert_eq!(
            mine(
                &json!({"instance_id": "a__b-1", "truncated": true}),
                Path::new("/c"),
                &HashMap::new(),
                &swe_bench()
            ),
            Err(Skip::NotATrajectory)
        );
    }

    #[test]
    fn instance_lists_are_validated() {
        let text = concat!(
            r#"{"instance_id": "a__b-1", "repo": "a/b", "base_commit": "abcdef0"}"#,
            "\n",
            r#"{"instance_id": "c__d-2", "repo": "../d", "base_commit": "abcdef0"}"#,
            "\n",
            r#"{"instance_id": "e__f-3", "repo": "e/f", "base_commit": "main"}"#,
            "\n"
        );
        let i = instances(text);
        assert_eq!(i.len(), 1);
        assert_eq!(i["a__b-1"].repo, "a/b");
        assert_eq!(
            repo_from_id("pandas-dev__pandas-12345").as_deref(),
            Some("pandas-dev/pandas")
        );
        assert_eq!(repo_from_id("nonumber"), None);
    }

    #[test]
    fn mined_without_instances_uses_the_id() {
        let m = mined_with_commit();
        assert!(matches!(&m.events[0],
            Event::Session { repo: Some(r), .. } if r == "/clones/getmoto__moto"));
    }

    fn mined_with_commit() -> Mined {
        mine(
            &with_commit(),
            Path::new("/clones"),
            &HashMap::new(),
            &swe_bench(),
        )
        .unwrap()
    }
}
