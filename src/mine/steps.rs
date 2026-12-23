//! Agent steps labelled by rule: role × target × result (docs/research/29-agent-motifs-design.md).
//!
//! Input is fp's step format, one JSON object per line (`scripts/motifs/convert-*`): a run's
//! steps in order, each a tool call with its result, or a thought. The steps carry no outcome:
//! nothing here can see whether a run passed.
//!
//! - **Role:** `read`, `search`, `list`, `edit`, `write`, `test`, `build`, `lint`, `run`
//!   (any other command), `submit`, `other` (a tool nothing knows), `thought`, `final`.
//! - **Target**, relative to the run's earlier steps: `same` (the last step's file), `seen`
//!   (a file an earlier step touched), `new`, `outside` (not in the repository), or `none`;
//!   `test_file` says the file is a test file.
//! - **Result:** `ok`, `error`, `empty` (nothing found or printed), `not_applied` (an edit
//!   that did not apply), `failed` or `passed` (a check).
//!
//! Known tools and the commands `shell` reads get all three from rules. What rules can't
//! label carries `llm`, with the text to label in `key`: `command` (a shell command whose
//! program no rule knows), `call` (a tool no rule knows) or `thought` (the agent's reasoning,
//! which rules never label). Each distinct key is labelled once by `scripts/motifs/label-llm`.

use std::collections::HashSet;
use std::io::{BufRead, Write};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::shell::{self, Act};

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Step {
    pub run: String,
    pub n: u64,
    pub kind: String,
    pub tool: String,
    pub args: Args,
    pub text: String,
    pub raw: String,
    pub out: String,
    pub out_len: u64,
    pub ok: Option<bool>,
    pub exit: Option<i64>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Args {
    pub command: String,
    pub path: String,
    pub pattern: String,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct Label {
    pub run: String,
    pub n: u64,
    pub role: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
    pub target: &'static str,
    pub test_file: bool,
    pub result: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub llm: Option<&'static str>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub key: String,
}

/// Programs that are plain runs, said by what they are for; other programs go to the LLM.
fn known_program(p: &str) -> Option<&'static str> {
    Some(match p {
        "python" | "python3" | "node" | "ruby" | "go" | "cargo" | "java" | "mvn" | "gradle"
        | "make" | "bash" | "sh" | "npx" | "npm" | "yarn" | "pnpm" | "php" | "dotnet" => "script",
        "git" => "vcs",
        "pip" | "pip3" | "uv" | "apt" | "apt-get" | "conda" | "poetry" => "install",
        "cd" | "pwd" | "echo" | "printf" | "true" | "false" | "export" | "source" | "clear"
        | "which" | "env" | "set" | "sleep" | "exit" | "read" | "test" | "[" => "trivial",
        "mkdir" | "rm" | "chmod" | "touch" | "ln" | "mv" | "cp" | "rmdir" => "files",
        "wc" | "sort" | "uniq" | "diff" | "cmp" | "file" | "stat" | "du" | "df" | "tr" | "cut"
        | "xargs" | "jq" | "md5sum" | "sha256sum" | "date" | "whoami" | "uname" | "ps" | "kill"
        | "timeout" => "util",
        _ => return None,
    })
}

fn is_test_file(path: &str) -> bool {
    let lower = path.to_lowercase();
    let name = lower.rsplit('/').next().unwrap_or("");
    lower.split('/').any(|c| {
        matches!(
            c,
            "test" | "tests" | "__tests__" | "spec" | "specs" | "testing"
        )
    }) || name.starts_with("test_")
        || name.starts_with("tests.")
        || name.contains("_test.")
        || name.contains(".test.")
        || name.contains(".spec.")
        || name == "conftest.py"
}

/// A path as the run's earlier steps compare it: relative to the repository where that can
/// be told (`./x`, `/testbed/x`, `/repo-name/x`), and `None` for a place outside it.
fn normalise(path: &str) -> Option<String> {
    let p = path.trim().trim_matches(['"', '\'']);
    if p.is_empty() {
        return Some(String::new());
    }
    if let Some(rest) = p.strip_prefix('/') {
        const OUTSIDE: [&str; 11] = [
            "tmp", "usr", "etc", "opt", "root", "home", "var", "dev", "proc", "lib", "bin",
        ];
        let mut parts = rest.split('/');
        let first = parts.next().unwrap_or("");
        if OUTSIDE.contains(&first) {
            return None;
        }
        // /workspace/<repo>/x, /<repo>/x, /testbed/x
        let rest: Vec<&str> = if first == "workspace" {
            parts.skip(1).collect()
        } else {
            parts.collect()
        };
        return Some(rest.join("/"));
    }
    Some(p.trim_start_matches("./").to_owned())
}

#[derive(Default)]
struct Seen {
    files: HashSet<String>,
    last: Option<String>,
}

impl Seen {
    /// The target of a step on `path`, and remember it.
    fn target(&mut self, path: &str) -> (&'static str, bool) {
        let Some(p) = normalise(path) else {
            return ("outside", false);
        };
        if p.is_empty() {
            return ("none", false);
        }
        let t = if self.last.as_deref() == Some(p.as_str()) {
            "same"
        } else if self.files.contains(&p) {
            "seen"
        } else {
            "new"
        };
        let test = is_test_file(&p);
        self.files.insert(p.clone());
        self.last = Some(p);
        (t, test)
    }
}

const NOT_APPLIED: [&str; 14] = [
    "has not been applied",
    "was not applied",
    "not been applied",
    "not found in displayed lines",
    "introduced new syntax error",
    "did not appear verbatim",
    "no replacement was performed",
    "string to replace not found",
    "old_string",
    "not unique",
    "no match found",
    "failed to apply",
    "could not find",
    "did not match",
];

fn not_applied(out: &str) -> bool {
    let low = out.to_lowercase();
    NOT_APPLIED.iter().any(|m| low.contains(m))
}

/// Signs of failure in a check's output that `shell::check_failed` doesn't read: Maven's
/// `[ERROR]` lines, a type checker's `file:1: error:`, a missing program, no tests collected.
/// Runs of agents whose terminal reports no exit status (SWE-agent style) show failure only so.
fn failed_output(out: &str) -> bool {
    out.lines().any(|l| {
        let t = l.trim_start();
        t.starts_with("[ERROR]")
            || t.starts_with("ERROR:")
            || t.contains(": error:")
            || t.contains("command not found")
            || t.starts_with("no tests ran")
            || t.starts_with("BUILD FAILED")
            || t.starts_with("Traceback (most recent call last)")
    })
}

fn failed_exit(s: &Step) -> bool {
    s.ok == Some(false) || s.exit.is_some_and(|c| c != 0)
}

/// One step's labels; `seen` is the run's state so far.
fn label_step(s: &Step, seen: &mut Seen) -> Label {
    let mut l = Label {
        run: s.run.clone(),
        n: s.n,
        role: "other",
        sub: None,
        target: "none",
        test_file: false,
        result: "ok",
        llm: None,
        key: String::new(),
    };
    match s.kind.as_str() {
        "thought" => {
            l.role = "thought";
            l.llm = Some("thought");
            l.key = s.text.clone();
            return l;
        }
        "final" => {
            l.role = "final";
            return l;
        }
        _ => {}
    }
    let path = s.args.path.as_str();
    match s.tool.as_str() {
        "bash" => bash(s, seen, &mut l),
        "read" => file_step(&mut l, seen, "read", path),
        "edit" => file_step(&mut l, seen, "edit", path),
        "write" => file_step(&mut l, seen, "write", path),
        "list" | "glob" => {
            l.role = "list";
            if !path.is_empty() {
                (l.target, l.test_file) = seen.target(path);
            }
        }
        "search" => {
            l.role = "search";
            if !s.args.path.is_empty() && normalise(&s.args.path).is_some_and(|p| p.contains('.')) {
                (l.target, l.test_file) = seen.target(path);
            }
        }
        "submit" => l.role = "submit",
        _ => {
            l.llm = Some("call");
            l.key = format!("{} {}", s.raw, s.out.chars().take(200).collect::<String>());
        }
    }
    result(&mut l, s);
    l
}

fn file_step(l: &mut Label, seen: &mut Seen, role: &'static str, path: &str) {
    l.role = role;
    (l.target, l.test_file) = seen.target(path);
}

fn bash(s: &Step, seen: &mut Seen, l: &mut Label) {
    let cmd = s.args.command.as_str();
    if swe_agent_command(s, seen, l) {
        return;
    }
    let acts = shell::classify(cmd);
    if let Some((kind, program)) = shell::check(cmd)
        .or_else(|| wrapper_check(cmd))
        .or_else(|| scanned_check(cmd))
    {
        l.role = match kind {
            "test" => "test",
            "build" => "build",
            _ => "lint",
        };
        l.sub = Some(program);
        // A check's own file is not its target, but a pytest path argument is a test file.
        return;
    }
    let act = acts
        .iter()
        .find(|a| matches!(a, Act::Edit { .. }))
        .or_else(|| acts.iter().find(|a| matches!(a, Act::Read { .. })))
        .or_else(|| acts.iter().find(|a| matches!(a, Act::Search { .. })))
        .or(acts.first());
    match act {
        Some(Act::Edit { path, via }) => {
            l.role = "edit";
            l.sub = Some(via.clone());
            (l.target, l.test_file) = seen.target(path);
        }
        Some(Act::Read { path, via, .. }) => {
            l.role = "read";
            l.sub = Some(via.clone());
            (l.target, l.test_file) = seen.target(path);
        }
        Some(Act::Search { via, path, .. }) => {
            l.role = if matches!(
                via.as_str(),
                "ls" | "tree" | "find" | "fd" | "fdfind" | "git ls-files"
            ) {
                "list"
            } else {
                "search"
            };
            l.sub = Some(via.clone());
            if let Some(p) = path
                && normalise(p).is_some_and(|p| p.contains('.') && !p.ends_with('/'))
            {
                (l.target, l.test_file) = seen.target(p);
            }
        }
        Some(Act::Run { program }) => {
            l.role = "run";
            match known_program(program) {
                Some(sub) => l.sub = Some(format!("{sub}:{program}")),
                None => {
                    l.sub = Some(program.clone());
                    l.llm = Some("command");
                    l.key = cmd.chars().take(600).collect();
                }
            }
        }
        None => {
            // Nothing parsed: an empty or shell-only line.
            l.role = "run";
            l.sub = Some("trivial:".to_owned());
        }
    }
}

/// The file viewer and editor commands of SWE-agent-style terminals (`open F`, `goto N`,
/// `scroll_down`, `edit A:B`, `replace`, `create F`, `search_file`, `submit`): they act on the
/// file that is open, which is the last step's.
fn swe_agent_command(s: &Step, seen: &mut Seen, l: &mut Label) -> bool {
    let mut command = s.args.command.trim();
    while let Some(rest) = command.strip_prefix("cd ") {
        match rest.split_once("&&").or_else(|| rest.split_once(';')) {
            Some((_, after)) => command = after.trim(),
            None => return false,
        }
    }
    let words: Vec<&str> = command.split_whitespace().collect();
    let Some(&first) = words.first() else {
        return false;
    };
    let role = match first {
        "open" | "goto" | "scroll_down" | "scroll_up" => "read",
        "edit" | "replace" | "insert" => "edit",
        "create" => "write",
        "search_file" | "search_dir" | "find_file" => "search",
        "submit" => "submit",
        _ => return false,
    };
    l.role = role;
    l.sub = Some(first.to_owned());
    if matches!(role, "read" | "edit" | "write") {
        let named = words
            .iter()
            .position(|w| *w == "--file")
            .and_then(|i| words.get(i + 1))
            .or_else(|| {
                (first == "open" || first == "create")
                    .then(|| words.get(1))
                    .flatten()
            });
        let path = named
            .map(|p| (*p).to_owned())
            .or_else(|| seen.last.clone())
            .unwrap_or_default();
        (l.target, l.test_file) = seen.target(&path);
    }
    true
}

/// A check run through a wrapper the shell reader doesn't look inside (`uv run ruff check`,
/// `source .venv/bin/activate && ruff check`, `python -m mypy`): by the checker's name as a word.
fn scanned_check(cmd: &str) -> Option<(&'static str, String)> {
    let mut found: Option<(&'static str, String)> = None;
    // Not what a heredoc writes: a test file's text names pytest.
    let cmd = cmd.split("<<").next().unwrap_or(cmd);
    if cmd.trim_start().starts_with("cat >") {
        return None;
    }
    for w in cmd.split(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')')) {
        let name = w.rsplit('/').next().unwrap_or(w);
        let kind = match name {
            "pytest" | "py.test" => "test",
            "mypy" | "pyright" | "tsc" => "build",
            "ruff" | "flake8" | "pylint" | "eslint" | "black" | "isort" | "spotless:check"
            | "spotless:apply" => "lint",
            _ => continue,
        };
        if found
            .as_ref()
            .is_none_or(|(k, _)| kind == "test" && *k != "test")
        {
            found = Some((kind, name.to_owned()));
        }
    }
    found
}

/// Build tool wrappers the shell reader doesn't know: `./gradlew :core:test`, `mvnw verify`.
fn wrapper_check(cmd: &str) -> Option<(&'static str, String)> {
    let words: Vec<&str> = cmd.split_whitespace().collect();
    let program = words.iter().find(|w| {
        w.ends_with("gradlew") || w.ends_with("mvnw") || matches!(**w, "gradle" | "mvn")
    })?;
    let tasks: Vec<&str> = words
        .iter()
        .map(|w| w.rsplit(':').next().unwrap_or(w))
        .collect();
    let any = |names: &[&str]| tasks.iter().any(|t| names.contains(t));
    let kind = if any(&["check", "verify", "integrationTest"])
        || tasks.iter().any(|t| t.starts_with("test"))
    {
        "test"
    } else if any(&[
        "build",
        "compile",
        "compileJava",
        "compileTestJava",
        "assemble",
        "package",
        "install",
        "classes",
    ]) {
        "build"
    } else {
        return None;
    };
    Some((
        kind,
        (*program).rsplit('/').next().unwrap_or(program).to_owned(),
    ))
}

fn result(l: &mut Label, s: &Step) {
    let failed = failed_exit(s);
    l.result = match l.role {
        "test" | "build" | "lint" => {
            if shell::check_failed(&s.out) || failed_output(&s.out) || failed {
                "failed"
            } else {
                "passed"
            }
        }
        "edit" | "write" if failed || not_applied(&s.out) => "not_applied",
        "read" | "search" | "list" if s.out_len == 0 && !failed => "empty",
        "search" if failed && s.out_len == 0 => "empty",
        _ if failed => "error",
        _ => "ok",
    };
}

/// Label every step of `input` (a run's steps in order, runs one after another) to `out`.
pub fn label(input: impl BufRead, mut out: impl Write) -> Result<(u64, u64)> {
    let mut seen = Seen::default();
    let mut run = String::new();
    let (mut steps, mut llm) = (0, 0);
    for (i, line) in input.lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let step: Step = serde_json::from_str(&line).with_context(|| format!("line {}", i + 1))?;
        if step.run != run {
            run.clone_from(&step.run);
            seen = Seen::default();
        }
        let mut l = label_step(&step, &mut seen);
        if step.tool == "bash" && l.role == "run" && step.exit.is_some_and(|c| c != 0) {
            l.result = "error";
        }
        steps += 1;
        llm += u64::from(l.llm.is_some());
        serde_json::to_writer(&mut out, &l)?;
        writeln!(out)?;
    }
    Ok((steps, llm))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(steps: &[&str]) -> Vec<Label> {
        let input = steps.join("\n");
        let mut out = Vec::new();
        label(input.as_bytes(), &mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| {
                let v: serde_json::Value = serde_json::from_str(l).unwrap();
                Label {
                    run: v["run"].as_str().unwrap().into(),
                    n: v["n"].as_u64().unwrap(),
                    role: leak(v["role"].as_str().unwrap()),
                    sub: v["sub"].as_str().map(Into::into),
                    target: leak(v["target"].as_str().unwrap()),
                    test_file: v["test_file"].as_bool().unwrap(),
                    result: leak(v["result"].as_str().unwrap()),
                    llm: v["llm"].as_str().map(leak),
                    key: v["key"].as_str().unwrap_or("").into(),
                }
            })
            .collect()
    }

    fn leak(s: &str) -> &'static str {
        Box::leak(s.to_owned().into_boxed_str())
    }

    #[test]
    fn edit_after_read_of_the_same_file_that_does_not_apply() {
        let l = run(&[
            r#"{"run":"a","n":0,"kind":"call","tool":"read","args":{"path":"/repo/src/x.rs"},"out":"fn x","out_len":4,"ok":true}"#,
            r#"{"run":"a","n":1,"kind":"call","tool":"edit","args":{"path":"/repo/src/x.rs"},"out":"old_string not unique","out_len":20,"ok":false}"#,
        ]);
        assert_eq!((l[0].role, l[0].target), ("read", "new"));
        assert_eq!(
            (l[1].role, l[1].target, l[1].result),
            ("edit", "same", "not_applied")
        );
    }

    #[test]
    fn shell_commands_are_read_as_their_role_and_checks_by_their_output() {
        let l = run(&[
            r#"{"run":"a","n":0,"kind":"call","tool":"bash","args":{"command":"grep -rn foo src"},"out":"","out_len":0,"exit":1}"#,
            r#"{"run":"a","n":1,"kind":"call","tool":"bash","args":{"command":"sed -n '1,40p' tests/test_x.py"},"out":"x","out_len":1,"exit":0}"#,
            r#"{"run":"a","n":2,"kind":"call","tool":"bash","args":{"command":"pytest tests/test_x.py"},"out":"FAILED tests/test_x.py::t - assert","out_len":30,"exit":1}"#,
            r#"{"run":"a","n":3,"kind":"call","tool":"bash","args":{"command":"pytest tests/test_x.py"},"out":"1 passed","out_len":8,"exit":0}"#,
        ]);
        assert_eq!((l[0].role, l[0].result), ("search", "empty"));
        assert_eq!((l[1].role, l[1].test_file), ("read", true));
        assert_eq!((l[2].role, l[2].result), ("test", "failed"));
        assert_eq!((l[3].role, l[3].result), ("test", "passed"));
    }

    #[test]
    fn unknown_commands_and_thoughts_go_to_the_llm() {
        let l = run(&[
            r#"{"run":"a","n":0,"kind":"call","tool":"bash","args":{"command":"frobnicate --all"},"out":"ok","out_len":2,"exit":0}"#,
            r#"{"run":"a","n":1,"kind":"thought","text":"I should look at the parser."}"#,
            r#"{"run":"a","n":2,"kind":"call","tool":"bash","args":{"command":"ls -la"},"out":"x","out_len":1,"exit":0}"#,
        ]);
        assert_eq!(
            (l[0].llm, l[0].key.as_str()),
            (Some("command"), "frobnicate --all")
        );
        assert_eq!((l[1].llm, l[1].role), (Some("thought"), "thought"));
        assert_eq!((l[2].llm, l[2].role), (None, "list"));
    }

    #[test]
    fn terminal_commands_act_on_the_open_file() {
        let l = run(&[
            r#"{"run":"a","n":0,"kind":"call","tool":"bash","args":{"command":"open src/a.py"},"out":"x","out_len":1}"#,
            r#"{"run":"a","n":1,"kind":"call","tool":"bash","args":{"command":"edit 3:4\nx"},"out":"x","out_len":1}"#,
            r#"{"run":"a","n":2,"kind":"call","tool":"bash","args":{"command":"./gradlew :core:test --tests X"},"out":"BUILD SUCCESSFUL","out_len":16,"exit":0}"#,
        ]);
        assert_eq!((l[0].role, l[0].target), ("read", "new"));
        assert_eq!((l[1].role, l[1].target), ("edit", "same"));
        assert_eq!((l[2].role, l[2].result), ("test", "passed"));
    }

    #[test]
    fn a_new_run_starts_with_nothing_seen() {
        let l = run(&[
            r#"{"run":"a","n":0,"kind":"call","tool":"read","args":{"path":"x.py"},"out":"x","out_len":1}"#,
            r#"{"run":"b","n":0,"kind":"call","tool":"read","args":{"path":"x.py"},"out":"x","out_len":1}"#,
        ]);
        assert_eq!((l[0].target, l[1].target), ("new", "new"));
    }

    #[test]
    fn paths_outside_the_repository_are_outside() {
        let l = run(&[
            r#"{"run":"a","n":0,"kind":"call","tool":"read","args":{"path":"/tmp/x.py"},"out":"x","out_len":1}"#,
        ]);
        assert_eq!(l[0].target, "outside");
    }
}
