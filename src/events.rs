//! What a coding agent did in a session, in one format whatever the agent: the files it read
//! and edited, what it searched for, what it ran, and the tokens each step cost.
//!
//! Every adapter (a Claude Code or pi transcript, a live hook, a published trajectory) writes
//! these records, one JSON object per line, so the same analysis runs on all of them. The format
//! holds no source text and no command output: paths, line ranges, sizes and counts, plus the
//! one free-text field a search's pattern. A command keeps only its program name, since a
//! command line can carry secrets. Paths are relative to the repository root; activity outside
//! the repository isn't recorded. See docs/reference/events.md.

use crate::wrappers;
use serde::{Deserialize, Serialize};

/// Version of the record shapes. Bump it when a field changes meaning or goes away.
///
/// 2: a `task_end`'s `changed` and `lines` are the task's own changes, not the checkout's
/// whole uncommitted diff.
/// 3: `tokens` records carry the model that served the call, and `tokens`, `read`, `search`
/// and `edit` records the subagent that made them (absent: the session's main agent).
pub const EVENTS_VERSION: u32 = 3;

/// One record. `session` ties records together; `task` numbers the user's prompts within a
/// session from 0, and is absent on the records about the session as a whole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    /// A session began.
    Session {
        version: u32,
        session: String,
        /// Which agent harness produced it (`claude-code`, …).
        harness: String,
        /// The repository's root directory, absolute, if the session ran inside one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo: Option<String>,
        /// The commit checked out when the session began, if known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
        /// Whether the working tree had uncommitted changes then, if known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dirty: Option<bool>,
        /// The model, if recorded.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// When, as RFC 3339, if recorded.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
    },
    /// The user gave a prompt: a new task begins.
    Task {
        session: String,
        task: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
        /// The commit checked out at this point, if known (hooks record it).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
    },
    /// What one model call cost, in tokens.
    Tokens {
        session: String,
        task: usize,
        /// When, as RFC 3339, if recorded: what orders a session's records across its main
        /// agent and its subagents.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
        /// Input not read from the cache.
        input: u64,
        cache_read: u64,
        cache_write: u64,
        output: u64,
        /// The model that served the call, if recorded (it can differ from the session's: a
        /// subagent on another model, a switch mid-session).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// What the call cost, when the harness reports it (pi's `usage.cost.total`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cost: Option<f64>,
        /// Whether the provider reported `cost` itself rather than the harness estimating it
        /// (pi's `cost.totalFromProvider`); absent when there is no cost.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cost_from_provider: Option<bool>,
        /// The subagent that did it (its id), absent for the session's main agent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// What the call was for, when it wasn't a reply of the agent: `compaction` (pi's
        /// summary of its conversation), `branch_summary` (its summary of a branch it left) or
        /// `cache_warm` (a cache-warming usage entry). Absent on every other record.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        purpose: Option<String>,
    },
    /// The agent read a file, or part of one.
    Read {
        session: String,
        task: usize,
        /// When, as RFC 3339, if recorded: what orders a session's records across its main
        /// agent and its subagents.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
        /// The subagent that did it (its id), absent for the session's main agent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// The repository the path is in, when it isn't the session's (absent: the session's).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo: Option<String>,
        path: String,
        /// First and last lines read, 1-based, when only part of the file was.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start_line: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end_line: Option<usize>,
        /// Bytes that came back into the agent's context, if known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bytes: Option<u64>,
        /// How the read was done: a tool's name (`Read`) or a program (`cat`, `sed`).
        via: String,
    },
    /// The agent searched for text or files.
    Search {
        session: String,
        task: usize,
        /// When, as RFC 3339, if recorded: what orders a session's records across its main
        /// agent and its subagents.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
        /// The subagent that did it (its id), absent for the session's main agent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// The repository the path is in, when it isn't the session's (absent: the session's).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo: Option<String>,
        /// The tool or program (`Grep`, `rg`, `find`).
        via: String,
        /// What it searched for, as given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pattern: Option<String>,
        /// Where it searched, if narrower than the repository.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        /// Bytes that came back, if known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bytes: Option<u64>,
    },
    /// The agent changed a file, or tried to: a failed edit is an edit record with
    /// `failed` true and the kind of error, never its text.
    Edit {
        session: String,
        task: usize,
        /// When, as RFC 3339, if recorded: what orders a session's records across its main
        /// agent and its subagents.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
        /// The subagent that did it (its id), absent for the session's main agent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// The repository the path is in, when it isn't the session's (absent: the session's).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo: Option<String>,
        path: String,
        /// The tool or program (`Edit`, `Write`, `sed -i`).
        via: String,
        /// The lines it changed, as the file was before (first and last), when the tool says
        /// (Claude Code's edit results do).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start_line: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end_line: Option<usize>,
        /// Whether the edit failed (the tool reported an error): it changed nothing.
        #[serde(default, skip_serializing_if = "is_false")]
        failed: bool,
        /// The kind of error a failed edit hit (`old_string not found`, `not unique`, ...),
        /// never the error's text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// The agent ran a command that wasn't a read, search or edit.
    Run {
        session: String,
        task: usize,
        /// When, as RFC 3339, if recorded: what orders a session's records across its main
        /// agent and its subagents.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
        /// The program, without its arguments.
        program: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bytes: Option<u64>,
    },
    /// The agent finished answering a prompt.
    /// A check the agent ran (a test run, a build, a linter) and whether it passed. Only the
    /// kind and the program, never the output.
    Check {
        session: String,
        task: usize,
        /// When, as RFC 3339, if recorded: what orders a session's records across its main
        /// agent and its subagents.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
        /// `test`, `build` or `lint`.
        check: String,
        program: String,
        passed: bool,
    },
    TaskEnd {
        session: String,
        task: usize,
        /// The repository of the checkout it describes, when it isn't the session's (absent:
        /// the session's). A task that touched several checkouts has one record for each.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo: Option<String>,
        /// The commit checked out then, if known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
        /// Files changed since the task began (from `git diff` and untracked files), when known.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        changed: Vec<String>,
        /// How many more changed files than `changed` names: a task that creates thousands of
        /// files (a build's output, a vendored tree) keeps the files with changed lines and a
        /// bounded sample of the rest, and the count of the others here.
        #[serde(default, skip_serializing_if = "is_zero")]
        omitted: usize,
        /// The lines changed in each changed tracked file, as `git diff -U0` gives them: line
        /// numbers only, never text.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        lines: Vec<ChangedLines>,
    },
    /// The task changed files in a checkout: which checkout, on which branch. One per task and
    /// checkout, so a task's work ties to the branch (and the change) it went into.
    Checkout {
        session: String,
        task: usize,
        /// When, as RFC 3339, if recorded: what orders a session's records across its main
        /// agent and its subagents.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
        /// The subagent that did it (its id), absent for the session's main agent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// The repository the checkout belongs to, when it isn't the session's (absent: the
        /// session's).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo: Option<String>,
        /// The checkout's root directory, absolute (a worktree's, or the repository's own).
        root: String,
        /// The branch checked out there, when known (absent: detached, or not known).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
        /// The commit checked out there, when known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
    },
    /// The session ended.
    End {
        session: String,
        /// The commit checked out at the end, if known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
        /// Files changed since the session began (from `git diff`), when known.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        changed: Vec<String>,
    },
}

impl Event {
    /// Say which subagent made a record that can carry one (`tokens`, `read`, `search`,
    /// `edit`, `checkout`); others are left as they are.
    pub fn set_agent(&mut self, id: Option<&str>) {
        if let Event::Tokens { agent, .. }
        | Event::Read { agent, .. }
        | Event::Search { agent, .. }
        | Event::Edit { agent, .. }
        | Event::Checkout { agent, .. } = self
        {
            *agent = id.map(str::to_owned);
        }
    }

    /// Say when a record that can carry a time was made, unless it already says.
    pub fn fill_at(&mut self, when: Option<&str>) {
        if let Event::Tokens { at, .. }
        | Event::Read { at, .. }
        | Event::Search { at, .. }
        | Event::Edit { at, .. }
        | Event::Run { at, .. }
        | Event::Check { at, .. }
        | Event::Checkout { at, .. } = self
            && at.is_none()
        {
            *at = when.map(str::to_owned);
        }
    }

    /// When the record was made, if it says.
    pub fn at(&self) -> Option<&str> {
        match self {
            Event::Session { at, .. }
            | Event::Task { at, .. }
            | Event::Tokens { at, .. }
            | Event::Read { at, .. }
            | Event::Search { at, .. }
            | Event::Edit { at, .. }
            | Event::Run { at, .. }
            | Event::Check { at, .. }
            | Event::Checkout { at, .. } => at.as_deref(),
            _ => None,
        }
    }

    /// The subagent that made the record, if it says.
    pub fn agent(&self) -> Option<&str> {
        match self {
            Event::Tokens { agent, .. }
            | Event::Read { agent, .. }
            | Event::Search { agent, .. }
            | Event::Edit { agent, .. }
            | Event::Checkout { agent, .. } => agent.as_deref(),
            _ => None,
        }
    }

    /// Forget what a search looked for (free text); the search itself stays.
    pub fn drop_pattern(&mut self) {
        if let Event::Search { pattern, .. } = self {
            *pattern = None;
        }
    }

    pub fn session(&self) -> &str {
        match self {
            Event::Session { session, .. }
            | Event::Task { session, .. }
            | Event::Tokens { session, .. }
            | Event::Read { session, .. }
            | Event::Search { session, .. }
            | Event::Edit { session, .. }
            | Event::Run { session, .. }
            | Event::Check { session, .. }
            | Event::TaskEnd { session, .. }
            | Event::Checkout { session, .. }
            | Event::End { session, .. } => session,
        }
    }
}

/// One file's changed lines: blocks of `(start, count)` in the old version (the task's start)
/// and the new one (its end). A count of 0 is a pure insertion or deletion at `start`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedLines {
    pub path: String,
    pub old: Vec<(usize, usize)>,
    pub new: Vec<(usize, usize)>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// The bare program name of a recorded command: the basename of the word that names it, after
/// leading environment assignments and wrappers with their options and those options' values
/// (`wrappers`). Arguments, paths and assignments (which can carry secrets) are never kept. A
/// `tool:name` stays as it is; a command whose program can't be told, or a word with anything
/// but name characters, is recorded as `unknown`.
pub fn program_name(command: &str) -> String {
    let trimmed = command.trim();
    if let Some(tool) = trimmed.strip_prefix("tool:")
        && is_name(tool)
    {
        return trimmed.to_owned();
    }
    // Split as a shell would, so a quoted value stays one word.
    for command in crate::mine::shell::split_simple(&keep_backslashes(trimmed)) {
        match wrappers::program(&command.words, &command.within) {
            wrappers::Program::At(i) => return bare_name(&command.words[i]),
            wrappers::Program::Absent => {}
            wrappers::Program::Unclear => break,
        }
    }
    "unknown".to_owned()
}

/// Double each backslash before a letter or digit, so that splitting doesn't remove it: a
/// Windows path would otherwise run together into one name, user name and all.
fn keep_backslashes(command: &str) -> String {
    let mut out = String::with_capacity(command.len());
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '\\' && chars.peek().is_some_and(|n| n.is_alphanumeric()) {
            out.push(c);
        }
    }
    out
}

/// The program named by one word of a command, its quotes already removed.
pub(crate) fn bare_name(word: &str) -> String {
    let base = word.rsplit('/').next().unwrap_or(word);
    if is_name(base) {
        base.to_owned()
    } else {
        "unknown".to_owned()
    }
}

fn is_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '+' | '-' | ':' | '@'))
}

impl Event {
    /// The record with its program fields (`run`, `check`) reduced to the program name.
    pub fn confined(mut self) -> Event {
        if let Event::Run { program, .. } | Event::Check { program, .. } = &mut self {
            *program = program_name(program);
        }
        self
    }
}

/// Read records from JSON lines, skipping blank lines.
pub fn parse(text: &str) -> serde_json::Result<Vec<Event>> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Event>(l).map(Event::confined))
        .collect()
}

/// Write records as JSON lines.
pub fn write(events: &[Event], out: &mut impl std::io::Write) -> std::io::Result<()> {
    for e in events {
        serde_json::to_writer(&mut *out, &e.clone().confined())?;
        out.write_all(b"\n")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_bare_names() {
        for (given, want) in [
            ("cargo test --all", "cargo"),
            ("/usr/bin/cargo", "cargo"),
            ("FOO=secret BAR=x ./target/debug/tool --token abc", "tool"),
            ("sudo -E env A=1 pytest tests/", "pytest"),
            ("timeout -s KILL 5 make test", "make"),
            ("tool:Task", "tool:Task"),
            ("", "unknown"),
            ("$(curl evil)", "unknown"),
            (r"C:\Users\bob\tool.exe --all", "unknown"),
            ("A=b", "unknown"),
        ] {
            assert_eq!(program_name(given), want, "{given}");
        }
    }

    /// Every case is tried, so a failure lists all that are wrong.
    fn assert_names(cases: &[(&str, &str)]) {
        let wrong: Vec<String> = cases
            .iter()
            .filter(|(given, want)| program_name(given) != *want)
            .map(|(given, want)| format!("{given:?}: {:?}, not {want:?}", program_name(given)))
            .collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn a_wrapper_options_value_is_never_the_program() {
        // The options that take a value, from each wrapper's manual.
        let wrappers: [(&str, &str, &[&str], &str); 7] = [
            (
                "sudo",
                "aCcDghpRrTtUu",
                &[
                    "auth-type",
                    "chdir",
                    "chroot",
                    "close-from",
                    "command-timeout",
                    "group",
                    "host",
                    "login-class",
                    "other-user",
                    "prompt",
                    "role",
                    "type",
                    "user",
                ],
                "",
            ),
            ("env", "auCP", &["argv0", "chdir", "unset"], ""),
            ("timeout", "ks", &["kill-after", "signal"], "10 "),
            ("nice", "n", &["adjustment"], ""),
            ("time", "fo", &["format", "output"], ""),
            ("exec", "a", &[], ""),
            (
                "xargs",
                "adEILnPsJRS",
                &[
                    "arg-file",
                    "delimiter",
                    "max-args",
                    "max-chars",
                    "max-procs",
                    "process-slot-var",
                ],
                "",
            ),
        ];
        let mut cases = Vec::new();
        for (wrapper, short, long, operand) in wrappers {
            let mut forms = Vec::new();
            for o in short.chars() {
                forms.push(format!("-{o} hunter2"));
                forms.push(format!("-{o}hunter2"));
                forms.push(format!("-{o} /home/bob/x"));
                forms.push(format!("-{o}/home/bob/x"));
                forms.push(format!("-{o} 'bob and alice'"));
                forms.push(format!("-{o} \"$(id -un bob)\""));
                forms.push(format!("-{o} $(id -un bob)"));
            }
            for o in long {
                forms.push(format!("--{o} hunter2"));
                forms.push(format!("--{o}=hunter2"));
                forms.push(format!("--{o} 'bob and alice'"));
                forms.push(format!("--{o}='bob and alice'"));
            }
            for f in forms {
                cases.push(format!("{wrapper} {f} {operand}cargo test"));
                cases.push(format!("{wrapper} {f} -- {operand}cargo test"));
            }
        }
        let cases: Vec<(&str, &str)> = cases.iter().map(|c| (c.as_str(), "cargo")).collect();
        assert_names(&cases);
    }

    #[test]
    fn wrapper_flags_and_values_are_passed_over() {
        assert_names(&[
            ("sudo -u bob cargo test", "cargo"),
            ("timeout -s KILL 10 pytest", "pytest"),
            ("env -u X npm test", "npm"),
            // Flags and a value in one word.
            ("sudo -nu bob cargo test", "cargo"),
            ("sudo -EHnubob cargo test", "cargo"),
            ("env -iu X npm test", "npm"),
            ("timeout -vk 5 10 pytest", "pytest"),
            ("exec -cla bob make", "make"),
            ("xargs -0rn 1 rm", "rm"),
            ("xargs -I {} rm {}", "rm"),
            ("xargs -i rm {}", "rm"),
            ("xargs -d '\\n' rm", "rm"),
            // Several, and wrappers inside wrappers.
            (
                "sudo -u bob -g staff env -C /home/bob A=1 timeout -k 5 -s INT 10 nice -n 5 make",
                "make",
            ),
            ("sudo -u bob VAR=x cargo test", "cargo"),
            ("sudo --preserve-env=HOME -u bob cargo", "cargo"),
            ("env --ignore-signal=INT a.b=hunter2 make", "make"),
            ("env - A=1 npm test", "npm"),
            ("nice -10 make", "make"),
            ("nice --10 make", "make"),
            ("command -p make", "make"),
            ("time -p make", "make"),
            ("nohup -- ./server", "server"),
            ("sudo -- cargo test", "cargo"),
            ("timeout -- 10 pytest", "pytest"),
        ]);
    }

    #[test]
    fn values_holding_spaces_are_not_the_program() {
        assert_names(&[
            ("TOKEN='abc hunter2' cargo test", "cargo"),
            ("env A=\"x hunter2 y\" make", "make"),
            ("sudo -p \"Password for bob:\" make", "make"),
            ("REV=$(git rev-parse HEAD) make", "make"),
            ("REV=`git rev-parse HEAD` make", "make"),
            ("OUT=${OUT:-/home/bob/My Files} make", "make"),
            ("N=$(( (1 + 2) * 3 )) make", "make"),
            ("sudo -u `id -un bob` make", "make"),
            ("timeout $(( 5 * 60 )) make", "make"),
            ("\"/home/bob/My Tools/run\" --all", "run"),
            ("FILES=(a hunter2 c) make", "make"),
            ("A=1\nmake", "make"),
        ]);
    }

    #[test]
    fn a_quoted_or_escaped_bracket_is_text() {
        assert_names(&[
            (r"sudo -p 'a`b' make 'x`y' hunter2", "make"),
            (r"sudo -p 'a$(b' make 'x)y' hunter2", "make"),
            (r"sudo -p '$(' make ')' hunter2", "make"),
            (r"sudo -p '${' make '}' hunter2", "make"),
            (r"A='x`y' make 'p`q' hunter2", "make"),
            (r"A='$(' make ')' hunter2", "make"),
            (r"A='=(' make ')' hunter2", "make"),
            (r"sudo -p a\`b make x\`y hunter2", "make"),
            (r#"sudo -p "a\`b" make "x\`y" hunter2"#, "make"),
            (r"A=\$\( make \) hunter2", "make"),
            (r#"A="\$(" make ")" hunter2"#, "make"),
            (r#"sudo -p "it's" make "'" hunter2"#, "make"),
            (r"sudo -p $'a(' make hunter2", "make"),
        ]);
    }

    #[test]
    fn an_extglob_pattern_is_part_of_the_value_it_is_in() {
        assert_names(&[
            ("sudo -p @(a b hunter2) make", "make"),
            ("sudo -p ?(a b hunter2) make", "make"),
            ("sudo -p *(a b hunter2) make", "make"),
            ("sudo -p +(a b hunter2) make", "make"),
            ("sudo -p !(a b hunter2) make", "make"),
            ("A=x@(a hunter2) make", "make"),
            ("sudo -p @((a) hunter2 (b)) make", "make"),
            ("sudo -p @(a *(b) hunter2) make", "make"),
            ("sudo -p @(a #b hunter2) make", "make"),
            ("sudo -p @(')' hunter2) make", "make"),
            ("sudo -p $(ls !(a hunter2)) make", "make"),
            // A `|`, `&` or `;` in a pattern cuts the command: the rest of it is text.
            ("sudo -p @(a|hunter2) make", "unknown"),
            ("A=?(a|hunter2|b) make", "unknown"),
            // To the splitter a heredoc, whose delimiter takes the `)`.
            ("sudo -p @( <<) make hunter2", "unknown"),
            // Never closed.
            ("sudo -p @(hunter2 make", "unknown"),
        ]);
    }

    #[test]
    fn quotes_nested_in_a_substitution_stay_in_the_value() {
        assert_names(&[
            (r#""$(cat "my hunter2 file")" make"#, "unknown"),
            (r#"A="$(cat "my hunter2 file")" make"#, "make"),
            (r#"sudo -p "$(cat "my hunter2 file")" make"#, "make"),
            (r#"sudo -p "$(echo "a b) hunter2 c")" make"#, "make"),
            (r#"A="$(echo "a b) hunter2 c")" make"#, "make"),
            (r#"A="$(dirname "$(which cc)")" make"#, "make"),
            (r#"A="`cat "a b" hunter2`" make"#, "make"),
            ("A=$(echo a # )\n) hunter2", "unknown"),
            ("A=\"$(cat <<'EOF'\nit's (hunter2\nEOF\n)\" make", "make"),
            // A separator inside the nested quotes cuts the command in two.
            (r#"sudo -p "$(echo "x | hunter2 y")" make"#, "unknown"),
            (r#"A="$(echo "x; hunter2")" make"#, "unknown"),
            // A heredoc inside quotes holds a quote of its own.
            (
                "sudo -p \"$(cat <<'EOF'\nit's (\" )\nEOF\n)\" make a'=(' hunter2",
                "unknown",
            ),
            (
                "A=\"$(cat <<'EOF'\nhunter2 \"\nhunter2\nEOF\n)\" make",
                "unknown",
            ),
            // The splitter runs words together here: `$'…\'…'`, and a quote in a comment.
            (r#"A=$'\'' make \'\=\# "hunter2""#, "unknown"),
            (r"env -u $'\'' make a'$({\' hunter2", "unknown"),
            ("A=$(echo a # '\n) make 'q' hunter2", "unknown"),
            // A redirection where the value should be.
            ("sudo -p >hunter2 x make", "unknown"),
            ("timeout 2>hunter2 5 make", "unknown"),
            // Text cut off as a command inside quotes, even where it starts like one.
            (
                r##"nice -n a make "$(echo "# ;b=" \()${U:-{}#" hunter2"##,
                "make",
            ),
            // A case pattern's `)` closes nothing.
            (
                r#"A="$(case x in a) echo "b) hunter2";; esac)" make"#,
                "unknown",
            ),
        ]);
    }

    #[test]
    fn an_unclear_command_names_no_program() {
        assert_names(&[
            // Options not in the manuals: whether the next word is theirs can't be told.
            ("sudo --frobnicate hunter2 cargo", "unknown"),
            ("sudo -Z hunter2 cargo", "unknown"),
            ("env --frobnicate=1 hunter2", "unknown"),
            ("timeout --frobnicate hunter2 5 make", "unknown"),
            // The command is inside a string.
            ("env -S 'hunter2 --all'", "unknown"),
            ("env --split-string='cargo hunter2' x", "unknown"),
            // The operands are files to edit.
            ("sudo -e /home/bob/notes", "unknown"),
            ("sudo -u bob -e /home/bob/notes", "unknown"),
            // No command.
            ("sudo -u bob", "unknown"),
            ("sudo -p hunter2", "unknown"),
            ("timeout -s KILL 10", "unknown"),
            // A value that never closes.
            ("sudo -u $(id -un hunter2", "unknown"),
            ("A=$(cat /home/bob/key | head) make", "unknown"),
        ]);
    }

    #[test]
    fn written_and_parsed_records_hold_only_the_program() {
        let e = Event::Run {
            at: None,
            session: "s".into(),
            task: 0,
            program: "FOO=hunter2 curl -H secret https://x".into(),
            bytes: None,
        };
        let mut out = Vec::new();
        write(&[e], &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(
            !text.contains("hunter2") && !text.contains("secret"),
            "{text}"
        );
        let raw = r#"{"kind":"check","session":"s","task":0,"check":"test","program":"cargo test /home/me/x","passed":true}"#;
        match &parse(raw).unwrap()[0] {
            Event::Check { program, .. } => assert_eq!(program, "cargo"),
            other => panic!("{other:?}"),
        }
    }

    const SAMPLE: &str = include_str!("../tests/fixtures/events/sample.jsonl");

    #[test]
    fn the_sample_round_trips() {
        let events = parse(SAMPLE).unwrap();
        assert_eq!(events.len(), 9);
        let mut out = Vec::new();
        write(&events, &mut out).unwrap();
        assert_eq!(parse(std::str::from_utf8(&out).unwrap()).unwrap(), events);
        assert!(events.iter().all(|e| e.session() == "s1"));
    }

    #[test]
    fn optional_fields_stay_out_of_the_output() {
        let e = Event::Read {
            at: None,
            session: "s".into(),
            task: 0,
            agent: None,
            repo: None,
            path: "src/a.rs".into(),
            start_line: None,
            end_line: None,
            bytes: Some(10),
            via: "Read".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert_eq!(
            json,
            r#"{"kind":"read","session":"s","task":0,"path":"src/a.rs","bytes":10,"via":"Read"}"#
        );
    }
}
