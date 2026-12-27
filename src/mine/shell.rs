//! Shell commands an agent ran, read as reads, searches and edits.
//!
//! Agents read much of their code through the shell (`cat`, `sed -n`, `grep`) rather than a
//! read tool, so a miner that only counts tool calls misses most of it. This reads a command
//! line well enough to say which files it read (with line ranges where the command gives
//! them), what it searched for, and which files it changed. It isn't a shell: it splits on
//! quotes, pipes and command separators, and knows the common programs. Anything else is a
//! plain `run` of its program, counted so the share left unread is visible.

mod hits;
mod lex;
mod nesting;
mod python;

use std::path::Path;

use crate::wrappers::{self, Program};

pub(crate) use lex::split_simple;
pub use lex::{split, split_piped};
pub(crate) use nesting::Within;

/// What one command line did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Read {
        path: String,
        start_line: Option<usize>,
        end_line: Option<usize>,
        via: String,
    },
    Search {
        via: String,
        pattern: Option<String>,
        path: Option<String>,
    },
    Edit {
        path: String,
        via: String,
    },
    Run {
        program: String,
    },
}

/// What each simple command in `line` did. `cd` changes the directory later relative paths
/// are read from: the returned paths are as written, joined to the `cd` target when one came
/// before.
pub fn classify(line: &str) -> Vec<Act> {
    let mut acts = Vec::new();
    let cmds = commands(line);
    for (i, (cmd, redirects)) in cmds.iter().enumerate() {
        for target in redirects {
            acts.push(Act::Edit {
                path: cmd.at(target),
                via: format!("{} >", cmd.program),
            });
            // A Python script written from a heredoc (`cat > fix.py <<'EOF'`) is run next,
            // often by a later command: its file accesses are counted where it is written.
            // Only its writes: a script opening a file to read isn't the agent reading it.
            if target.ends_with(".py")
                && let Some(body) = &cmd.heredoc
            {
                acts.extend(
                    script_accesses(cmd, body)
                        .into_iter()
                        .filter(|a| matches!(a, Act::Edit { .. })),
                );
            }
        }
        if cmd.program == "cd" {
            continue;
        }
        // `cat F | grep …` shows F's matching lines, not F: a search of F.
        if is_cat(cmd)
            && let [file] = operands(&cmd.args, &[]).as_slice()
            && cmds
                .get(i + 1)
                .is_some_and(|(next, _)| next.piped && is_grep(&next.program))
        {
            acts.push(cmd.search("grep", None, Some(file)));
            continue;
        }
        acts.extend(program_acts(cmd));
    }
    acts
}

fn is_cat(cmd: &Command) -> bool {
    cmd.program == "cat" && !cmd.piped && cmd.heredoc.is_none()
}

fn is_grep(program: &str) -> bool {
    matches!(program, "grep" | "egrep" | "fgrep" | "rg")
}

/// The reads and writes of a Python script's text.
fn script_accesses(cmd: &Command, script: &str) -> Vec<Act> {
    python::accesses(script)
        .into_iter()
        .map(|access| match access {
            python::Access::Read(p) => read(cmd.at(&p), None, None, "python"),
            python::Access::Write(p) => cmd.edit(&p, "python"),
        })
        .collect()
}

/// The files a patch text changes: `apply_patch`'s `*** Update File: p` (and Add, Delete,
/// Move to), or a unified diff's `+++ b/p`.
///
/// The patch is as an agent wrote it, so its `@@` counts may be wrong or missing and it isn't
/// read by them. In `apply_patch`'s format only the `***` lines name files. In a unified diff
/// `+++ ` starts a header only between a `--- ` line and an `@@` line, and in git's form only
/// ahead of a file's first hunk: elsewhere it is an added line that begins `++ `.
fn patch_targets(text: &str) -> Vec<String> {
    const MARKERS: [&str; 4] = [
        "*** Update File: ",
        "*** Add File: ",
        "*** Delete File: ",
        "*** Move to: ",
    ];
    fn marked(line: &str) -> Option<&str> {
        MARKERS.iter().find_map(|m| line.strip_prefix(m))
    }
    let lines: Vec<&str> = text.lines().collect();
    let apply_patch = lines.iter().any(|l| marked(l).is_some());
    let (mut git, mut in_hunks) = (false, false);
    let mut out: Vec<String> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if l.starts_with("diff --git ") {
            (git, in_hunks) = (true, false);
        } else if l.starts_with("@@") {
            in_hunks = true;
        }
        let p = if apply_patch {
            marked(l)
        } else {
            l.strip_prefix("+++ ")
                .filter(|_| !(git && in_hunks))
                .filter(|_| i > 0 && lines[i - 1].starts_with("--- "))
                .filter(|_| lines.get(i + 1).is_some_and(|next| next.starts_with("@@")))
                .filter(|p| !p.starts_with("/dev/null"))
                .map(|p| p.strip_prefix("b/").unwrap_or(p))
        };
        if let Some(p) = p {
            let p = p.split('\t').next().unwrap_or(p).trim().to_owned();
            if !p.is_empty() && !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// What kind of check a command line runs, if it runs one, and its program: `test` (a test
/// runner), `build` (a compiler or type checker) or `lint`. A line running several takes the
/// strongest (test, then build, then lint).
pub fn check(line: &str) -> Option<(&'static str, String)> {
    let mut best: Option<(&'static str, String)> = None;
    let rank = |k: &str| match k {
        "test" => 3,
        "build" => 2,
        _ => 1,
    };
    for (cmd, _) in commands(line) {
        let sub = cmd
            .args
            .iter()
            .find(|a| !a.starts_with('-'))
            .map(String::as_str);
        let has = |w: &str| cmd.args.iter().any(|a| a == w);
        let kind = match (cmd.program.as_str(), sub) {
            ("cargo", Some("test" | "nextest" | "t")) => Some("test"),
            ("cargo", Some("build" | "check" | "b" | "c")) => Some("build"),
            ("cargo", Some("clippy")) => Some("lint"),
            ("cargo", Some("fmt")) if has("--check") => Some("lint"),
            ("go", Some("test")) => Some("test"),
            ("go", Some("build" | "vet")) => Some("build"),
            ("pytest" | "py.test" | "jest" | "vitest" | "mocha" | "nox" | "tox", _) => Some("test"),
            ("python" | "python3", _) if has("pytest") || has("unittest") => Some("test"),
            ("npm" | "yarn" | "pnpm" | "bun", Some("test" | "t")) => Some("test"),
            ("npm" | "yarn" | "pnpm" | "bun", Some("run")) => {
                match cmd
                    .args
                    .iter()
                    .filter(|a| !a.starts_with('-'))
                    .nth(1)
                    .map(String::as_str)
                {
                    Some(s) if s.starts_with("test") => Some("test"),
                    Some(s) if s.starts_with("build") || s == "typecheck" => Some("build"),
                    Some(s) if s.starts_with("lint") => Some("lint"),
                    _ => None,
                }
            }
            ("npx" | "pnpx" | "bunx", Some("jest" | "vitest" | "mocha" | "playwright")) => {
                Some("test")
            }
            ("npx" | "pnpx" | "bunx", Some("tsc")) => Some("build"),
            ("npx" | "pnpx" | "bunx", Some("eslint")) => Some("lint"),
            ("tsc" | "mypy" | "pyright", _) => Some("build"),
            ("ruff" | "flake8" | "pylint" | "eslint" | "golangci-lint" | "staticcheck", _) => {
                Some("lint")
            }
            ("make", Some("test" | "check")) => Some("test"),
            _ => None,
        };
        if let Some(k) = kind
            && best.as_ref().is_none_or(|(b, _)| rank(k) > rank(b))
        {
            best = Some((k, cmd.program.clone()));
        }
    }
    best
}

/// Whether a check's output shows it failed: the summary lines test runners, compilers and
/// linters print on failure. The output is the one the agent saw, so a check whose output
/// was cut before its summary reads as passed. Agents often pipe a check (`cargo test |
/// tail`), which hides its exit status, so this is read whatever the status says.
pub fn check_failed(output: &str) -> bool {
    output.lines().any(|l| {
        let t = l.trim_start();
        t.starts_with("test result: FAILED")
            || t.starts_with("error: could not compile")
            || t.starts_with("error[E")
            || t.starts_with("error: test failed")
            || t.starts_with("--- FAIL")
            || t == "FAIL"
            || t.starts_with("FAIL\t")
            || t.starts_with("FAILED ")
            || (t.contains(" failed") && t.contains(" in ") && t.starts_with('='))
            || t.contains(" error TS")
            || t.starts_with("Tests:") && t.contains(" failed")
            || t.starts_with("Found ") && t.contains(" error")
            || t.contains("panicked at")
    })
}

/// The simple commands of `line`, each with the files its output is redirected to, and the
/// directory an earlier `cd` moved to.
fn commands(line: &str) -> Vec<(Command, Vec<String>)> {
    let mut out = Vec::new();
    let mut dir: Option<String> = None;
    for lex::Simple {
        words,
        piped,
        heredoc,
        within,
    } in lex::split_simple(line)
    {
        let Some(words) = command_words(words, &within) else {
            continue;
        };
        let program = crate::events::bare_name(&words[0]);
        let (args, redirects) = split_redirects(&words[1..]);
        let cmd = Command {
            program,
            args,
            piped,
            dir: dir.clone(),
            heredoc,
        };
        if cmd.program == "cd" {
            dir = cmd.args.first().map(|d| cmd.at(d));
        }
        out.push((cmd, redirects));
    }
    out
}

/// The directories `line` runs commands in besides the shell's own: each `cd` target and
/// `git -C` directory, as written (joined to an earlier `cd` target).
pub fn directories(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (cmd, _) in commands(line) {
        if cmd.program == "cd" {
            out.extend(cmd.args.first().map(|d| cmd.at(d)));
        } else if cmd.program == "git"
            && let (Some(dir), _) = git_parts(&cmd)
        {
            out.push(dir);
        }
    }
    out
}

/// One file a search showed: its path as seen from where the command ran, the first and last
/// line shown (none with `-l`), and the bytes of its output lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: String,
    pub start_line: Option<usize>,
    pub end_line: Option<usize>,
    pub bytes: u64,
}

/// A grep's file operands: its arguments after the pattern (or all of them when `-e` or `-f`
/// gives it), leaving out options and their values.
fn grep_operands(args: &[String]) -> Vec<String> {
    const VALUED: &[u8] = b"efABCmdD";
    let mut out = Vec::new();
    let mut pattern_given = false;
    let mut skip = false;
    let mut words = Vec::new();
    for a in args {
        if skip {
            skip = false;
            continue;
        }
        if a == "--" {
            continue;
        }
        if let Some(long) = a.strip_prefix("--") {
            if matches!(long, "regexp" | "file") {
                pattern_given = true;
                skip = true;
            } else if long.starts_with("regexp=") || long.starts_with("file=") {
                pattern_given = true;
            } else if matches!(
                long,
                "after-context" | "before-context" | "context" | "max-count"
            ) {
                skip = true;
            }
            continue;
        }
        if a.len() > 1 && a.starts_with('-') {
            let flags = &a.as_bytes()[1..];
            if let Some(i) = flags.iter().position(|b| VALUED.contains(b)) {
                if matches!(flags[i], b'e' | b'f') {
                    pattern_given = true;
                }
                skip = i + 1 == flags.len();
            }
            continue;
        }
        words.push(a.clone());
    }
    if pattern_given {
        out.extend(words);
    } else {
        out.extend(words.into_iter().skip(1));
    }
    out
}

/// The programs whose output names files and lines.
const GREPS: &[&str] = &["grep", "egrep", "fgrep", "rg", "ag", "ack", "git grep"];

/// What a diff in the line (`git diff`, `git show`, `diff -u`) showed: the new side's lines of
/// each hunk. `None` when no diff runs, or a search does (its output wins).
fn diff_hits(cmds: &[(Command, Vec<String>)], output: &str) -> Option<(String, Vec<Hit>)> {
    if cmds.iter().any(|(c, _)| is_grep(&c.program)) {
        return None;
    }
    let (cmd, _) = cmds.iter().find(|(c, _)| {
        let first = c.args.first().map(String::as_str);
        (c.program == "git" && matches!(first, Some("diff" | "show")))
            || (c.program == "diff"
                && c.args
                    .iter()
                    .any(|a| a.starts_with("-u") || a == "--unified"))
    })?;
    let via = match cmd.program.as_str() {
        "git" => format!("git {}", cmd.args[0]),
        _ => "diff".to_owned(),
    };
    let hits = hits::parse_diff(output)
        .into_iter()
        .map(|f| placed(f, cmd.dir.as_deref()))
        .collect();
    Some((via, hits))
}

/// A search's or diff's file hits as a [`Hit`], its path joined to the directory it ran in.
fn placed(f: hits::FileHits, dir: Option<&str>) -> Hit {
    Hit {
        path: match dir {
            Some(d) if !f.path.starts_with('/') => format!("{d}/{}", f.path),
            _ => f.path,
        },
        start_line: f.lines.iter().min().copied(),
        end_line: f.lines.iter().max().copied(),
        bytes: f.bytes,
    }
}

/// The files and lines the one text search in `line` (grep, rg, git grep) showed, from the
/// command line's `output`, with the search's program. `None` unless exactly one command
/// searches, since their outputs can't be told apart. (Reads alongside print file text, whose
/// lines rarely parse as hits.)
pub fn search_hits(line: &str, output: &str) -> Option<(String, Vec<Hit>)> {
    let cmds = commands(line);
    if let Some((via, hits)) = diff_hits(&cmds, output) {
        return (!hits.is_empty()).then_some((via, hits));
    }
    // The file `cat` pipes into a search (`cat F | grep -n x`).
    let mut piped_from: Option<String> = None;
    let mut found = None;
    for (cmd, _) in cmds {
        if is_cat(&cmd) {
            piped_from = operands(&cmd.args, &[]).first().cloned();
        } else if !cmd.piped {
            piped_from = None;
        }
        if found.is_none() && cmd.piped && piped_from.is_some() && is_grep(&cmd.program) {
            let via = cmd.program.clone();
            found = Some((cmd, via));
            continue;
        }
        if cmd.program == "cd" {
            continue;
        }
        for act in program_acts(&cmd) {
            match act {
                Act::Search { via, .. } if found.is_none() && GREPS.contains(&via.as_str()) => {
                    found = Some((cmd, via));
                    break;
                }
                Act::Search { .. } => return None,
                _ => {}
            }
        }
    }
    let (cmd, via) = found?;
    let (dir, args) = if via == "git grep" {
        let (dir, rest) = git_parts(&cmd);
        (dir.or_else(|| cmd.dir.clone()), &rest[1.min(rest.len())..])
    } else {
        (cmd.dir.clone(), &cmd.args[..])
    };
    // A flag given alone or in a cluster of single-letter flags (`-rn`).
    let flag = |short: char, long: &[&str]| {
        args.iter().any(|a| {
            long.contains(&a.as_str())
                || (a.starts_with('-')
                    && !a.starts_with("--")
                    && a[1..].bytes().all(|b| b.is_ascii_alphabetic())
                    && a.contains(short))
        })
    };
    let files_only = flag('l', &["--files-with-matches", "--name-only"]);
    // Without line numbers (or file names) a `path:N:` line is matched text: ag and ack
    // number lines unasked, the others only with `-n`.
    let numbered =
        matches!(via.as_str(), "ag" | "ack") || flag('n', &["--line-number", "--vimgrep"]);
    if flag('h', &["--no-filename"]) || !(files_only || numbered) {
        return Some((via, Vec::new()));
    }
    // One file searched, not recursively: grep prints no path, only `N:text` lines.
    let operands_given = grep_operands(args);
    let one_file = match operands_given.as_slice() {
        [] if cmd.piped && piped_from.is_some() && !files_only => piped_from.clone(),
        [only]
            if via != "git grep"
                && !files_only
                && !flag('r', &["--recursive"])
                && !flag('R', &["--dereference-recursive"])
                && !flag('H', &["--with-filename"])
                && !only.ends_with('/')
                && !only.contains('*')
                && Path::new(only.as_str()).extension().is_some() =>
        {
            Some(only.clone())
        }
        _ => None,
    };
    let parsed = match &one_file {
        Some(file) => hits::parse_one(output, file),
        None => hits::parse(output, files_only),
    };
    let hits = parsed
        .into_iter()
        .map(|f| placed(f, dir.as_deref()))
        .collect();
    Some((via, hits))
}

/// A `git worktree add` in a command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeAdd {
    /// The directory git ran in, from `git -C` or an earlier `cd`, as written; `None` for the
    /// shell's own.
    pub dir: Option<String>,
    /// The new worktree's path, as written (relative to `dir`).
    pub path: String,
    /// The branch it checks out: `-b`/`-B`'s new branch, else a branch named after the path.
    pub branch: Option<String>,
}

/// A branch a command line switched a checkout to (`git checkout -b x`, `git switch -c x`,
/// `git checkout x`, `git switch x`), with the directory git ran in, as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchSwitch {
    pub dir: Option<String>,
    pub branch: String,
}

/// Whether `name` can be a local branch's name as an operand: not a commit id, a remote or
/// full ref, `HEAD`, or a file name (`x.rs`).
fn branch_like(name: &str) -> bool {
    let hex = name.len() >= 7 && name.chars().all(|c| c.is_ascii_hexdigit());
    let file = name.rsplit_once('.').is_some_and(|(_, ext)| {
        (1..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric())
    });
    !(hex
        || file
        || name == "HEAD"
        || name.contains(['$', '`', '*', '~', '^', ':'])
        || name.starts_with("origin/")
        || name.starts_with("refs/")
        || name.starts_with('-'))
}

/// The branch switches in `line`.
pub fn branch_switches(line: &str) -> Vec<BranchSwitch> {
    let mut out = Vec::new();
    for (cmd, _) in commands(line) {
        if cmd.program != "git" {
            continue;
        }
        let (dir, rest) = git_parts(&cmd);
        let sub = rest.first().map(String::as_str);
        if !matches!(sub, Some("checkout" | "switch")) {
            continue;
        }
        let args = &rest[1..];
        let new = args
            .iter()
            .position(|a| {
                matches!(
                    a.as_str(),
                    "-b" | "-B" | "-c" | "-C" | "--create" | "--force-create"
                )
            })
            .and_then(|i| args.get(i + 1));
        let named = new.or_else(|| {
            // `git checkout x` / `git switch x`: one operand, no `--` (that names files), not a
            // detach, and shaped like a branch.
            let ops: Vec<&String> = args.iter().filter(|a| !a.starts_with('-')).collect();
            (!args
                .iter()
                .any(|a| a == "--" || a == "--detach" || a == "-d")
                && ops.len() == 1
                && branch_like(ops[0]))
            .then(|| ops[0])
        });
        if let Some(b) = named.filter(|b| !b.contains(['$', '`', '*'])) {
            out.push(BranchSwitch {
                dir: dir.or_else(|| cmd.dir.clone()),
                branch: b.clone(),
            });
        }
    }
    out
}

/// Each `git worktree add` in `line`.
pub fn worktree_adds(line: &str) -> Vec<WorktreeAdd> {
    let mut out = Vec::new();
    for (cmd, _) in commands(line) {
        if cmd.program != "git" {
            continue;
        }
        let (dir, rest) = git_parts(&cmd);
        if rest.first().map(String::as_str) != Some("worktree")
            || rest.get(1).map(String::as_str) != Some("add")
        {
            continue;
        }
        let valued = ["-b", "-B", "--reason", "--orphan"];
        let args = &rest[2..];
        let ops = operands(args, &valued);
        if let Some(path) = ops.first().cloned() {
            let branch = args
                .iter()
                .position(|a| a == "-b" || a == "-B")
                .and_then(|i| args.get(i + 1).cloned())
                // `git worktree add <path> <branch>` checks out an existing branch (a commit
                // or a remote branch is detached).
                .or_else(|| ops.get(1).filter(|b| branch_like(b)).cloned())
                .filter(|_| !args.iter().any(|a| a == "--detach" || a == "-d"));
            out.push(WorktreeAdd {
                dir: dir.or_else(|| cmd.dir.clone()),
                path,
                branch,
            });
        }
    }
    out
}

/// A git command's directory (`-C`, joined to an earlier `cd` target and to earlier `-C`s)
/// and the words from its subcommand on.
fn git_parts(cmd: &Command) -> (Option<String>, &[String]) {
    let args = &cmd.args;
    let mut dir: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "-C" => {
                if let Some(d) = args.get(i + 1) {
                    dir = Some(match &dir {
                        Some(prev) if !d.starts_with('/') && !d.starts_with('~') => {
                            format!("{prev}/{d}")
                        }
                        _ => cmd.at(d),
                    });
                }
                i += 2;
            }
            "-c" | "--git-dir" | "--work-tree" | "--namespace" => i += 2,
            _ if a.starts_with('-') => i += 1,
            _ => break,
        }
    }
    (dir, &args[i.min(args.len())..])
}

/// The words of the program a simple command runs: shell grammar (`do`, `then`, subshell
/// parentheses), leading assignments and wrappers (`sudo -u x`, `timeout 5`) taken off; `None` when
/// it runs nothing (`done`, `for …`).
fn command_words(mut words: Vec<String>, within: &[Within]) -> Option<Vec<String>> {
    strip_subshell(&mut words);
    // `do cmd`, `then cmd` run `cmd`.
    while words.first().is_some_and(|w| {
        matches!(
            w.as_str(),
            "do" | "then" | "else" | "elif" | "if" | "while" | "until" | "!" | "{" | "("
        )
    }) {
        words.remove(0);
    }
    // `for …`, `done`, `fi` run nothing.
    if words.first().is_some_and(|w| {
        matches!(
            w.as_str(),
            "for" | "case" | "select" | "function" | "done" | "fi" | "esac" | "}" | ")" | ";;"
        ) || w.ends_with("()")
    }) {
        return None;
    }
    // Only words at the front have been dropped.
    let within = &within[within.len() - words.len()..];
    strip_prefixes(&mut words, within);
    (!words.is_empty()).then_some(words)
}

/// A subshell's parentheses: `(cd a && make)`.
fn strip_subshell(words: &mut [String]) {
    if let Some(first) = words.first_mut()
        && first.len() > 1
        && first.starts_with('(')
    {
        first.remove(0);
    }
    if let Some(last) = words.last_mut()
        && last.len() > 1
        && last.ends_with(')')
        && !last.contains('(')
    {
        last.pop();
    }
}

/// Leading assignments (`FOO=1 cmd`) and wrappers, with their options and arguments. When it
/// can't be told which word is the program, the command is a run of `unknown`: none of its
/// words are kept, only its redirections.
fn strip_prefixes(words: &mut Vec<String>, within: &[Within]) {
    match wrappers::program(words, within) {
        Program::At(i) => {
            words.drain(..i);
        }
        Program::Absent => words.clear(),
        Program::Unclear => {
            let (_, targets) = split_redirects(words);
            *words = vec!["unknown".to_owned()];
            for target in targets {
                words.extend([">".to_owned(), target]);
            }
        }
    }
}

/// One simple command, ready to classify.
struct Command {
    /// The program's name, without its directory.
    program: String,
    /// Its arguments, without redirections.
    args: Vec<String>,
    /// Whether it reads the previous command's output.
    piped: bool,
    /// The directory an earlier `cd` moved to.
    dir: Option<String>,
    /// The body of a heredoc it reads.
    heredoc: Option<String>,
}

impl Command {
    /// `path` as seen from where the command runs.
    fn at(&self, path: &str) -> String {
        match &self.dir {
            Some(d) if !path.starts_with('/') && !path.starts_with('~') => format!("{d}/{path}"),
            _ => path.to_owned(),
        }
    }

    fn read(&self, path: &str, start_line: Option<usize>, end_line: Option<usize>) -> Act {
        read(self.at(path), start_line, end_line, &self.program)
    }

    fn search(&self, via: &str, pattern: Option<String>, path: Option<&String>) -> Act {
        Act::Search {
            via: via.to_owned(),
            pattern,
            path: path.map(|p| self.at(p)),
        }
    }

    fn edit(&self, path: &str, via: &str) -> Act {
        Act::Edit {
            path: self.at(path),
            via: via.to_owned(),
        }
    }

    fn run(&self) -> Act {
        Act::Run {
            program: self.program.clone(),
        }
    }
}

/// What a command did, by its program.
fn program_acts(cmd: &Command) -> Vec<Act> {
    let args = &cmd.args;
    match (cmd.program.as_str(), args.first().map(String::as_str)) {
        ("cat" | "bat" | "less" | "more" | "nl" | "tac", _) => operands(args, &[])
            .iter()
            .map(|p| cmd.read(p, None, None))
            .collect(),
        ("head", _) => head(cmd),
        ("tail", _) => operands(args, &["-n", "-c"])
            .iter()
            .map(|p| cmd.read(p, None, None))
            .collect(),
        ("sed", _) => sed(cmd),
        ("awk" | "gawk", _) => operands(args, &["-F", "-v", "-f"])
            .iter()
            .skip(1)
            .map(|p| cmd.read(p, None, None))
            .collect(),
        ("grep" | "egrep" | "fgrep" | "rg" | "ag" | "ack", _) => vec![grep(cmd)],
        ("find" | "fd" | "fdfind", _) => vec![find(cmd)],
        ("ls" | "tree", _) => vec![cmd.search(&cmd.program, None, operands(args, &[]).first())],
        ("git", Some("grep")) => {
            let rest = operands(&args[1..], &["-e"]);
            let pattern = option_value(args, &["-e"]).or_else(|| rest.first().cloned());
            vec![cmd.search("git grep", pattern, rest.get(1))]
        }
        ("git", Some("ls-files")) => vec![cmd.search("git ls-files", None, None)],
        (p, _) if is_python(p) => python(cmd),
        ("cp" | "mv", _) => copy(cmd),
        ("perl", _) => perl(cmd),
        ("apply_patch" | "patch", _) | ("git", Some("apply")) if cmd.heredoc.is_some() => {
            patch(cmd)
        }
        ("tee", _) => operands(args, &[])
            .iter()
            .map(|p| cmd.edit(p, "tee"))
            .collect(),
        _ => vec![cmd.run()],
    }
}

/// A copy or a move changes its destination (restoring a backup is an edit), when it names a
/// file rather than a directory.
fn copy(cmd: &Command) -> Vec<Act> {
    let ops = operands(&cmd.args, &["-t", "--target-directory", "-S", "--suffix"]);
    match ops.as_slice() {
        [_, .., dest] if Path::new(dest.as_str()).extension().is_some() => {
            vec![cmd.edit(dest, &cmd.program)]
        }
        _ => vec![cmd.run()],
    }
}

/// `perl -i -pe '…' f`, `perl -0pi -e '…' f`: edits its files in place; otherwise a run.
fn perl(cmd: &Command) -> Vec<Act> {
    let in_place = cmd
        .args
        .iter()
        .any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains('i'));
    if !in_place {
        return vec![cmd.run()];
    }
    let (mut files, mut skip, mut script_seen) = (Vec::new(), false, false);
    for a in &cmd.args {
        if skip {
            (skip, script_seen) = (false, true);
        } else if a.starts_with('-') {
            skip = a.ends_with('e') || a.ends_with('E');
        } else if !script_seen {
            script_seen = true; // the script itself, given without -e
        } else {
            files.push(cmd.edit(a, "perl"));
        }
    }
    if files.is_empty() {
        files.push(cmd.run());
    }
    files
}

/// A patch from a heredoc (`apply_patch <<'PATCH'`, `git apply <<EOF`, `patch -p1 <<EOF`):
/// edits the files it names.
fn patch(cmd: &Command) -> Vec<Act> {
    let via = if cmd.program == "git" {
        "git apply"
    } else {
        cmd.program.as_str()
    };
    let targets = patch_targets(cmd.heredoc.as_deref().unwrap_or(""));
    if targets.is_empty() {
        return vec![cmd.run()];
    }
    targets.iter().map(|p| cmd.edit(p, via)).collect()
}

/// `python`, `python3`, `python3.12`.
fn is_python(program: &str) -> bool {
    program == "python"
        || program
            .strip_prefix("python3")
            .is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// A Python run, and the files its script reads and writes (with via `python`) when the
/// script is on the command line: `-c '…'`, or a heredoc when it runs standard input
/// (`python3 - <<'EOF'`, `python3 <<EOF`). The run comes first and stays, so its output
/// stays counted as a run's.
fn python(cmd: &Command) -> Vec<Act> {
    let mut acts = vec![cmd.run()];
    let args = &cmd.args;
    let mut script = None;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "-c" => {
                script = args.get(i + 1);
                break;
            }
            "-W" | "-X" => i += 2,
            _ if a.starts_with("-m") => break,
            "-" => {
                script = cmd.heredoc.as_ref();
                break;
            }
            _ if a.starts_with('-') => i += 1,
            _ => break,
        }
    }
    if i >= args.len() {
        script = cmd.heredoc.as_ref();
    }
    if let Some(script) = script {
        acts.extend(script_accesses(cmd, script));
    }
    acts
}

/// `head -n 20`, `head -n20`, or the old `head -20`: lines 1 to N (10 by default).
fn head(cmd: &Command) -> Vec<Act> {
    let args = &cmd.args;
    let old_style = || {
        args.iter()
            .find(|a| {
                a.len() > 1 && a.starts_with('-') && a[1..].bytes().all(|c| c.is_ascii_digit())
            })
            .map(|a| a[1..].to_owned())
    };
    let n = option_value(args, &["-n"])
        .or_else(old_style)
        .and_then(|v| v.trim_start_matches('-').parse().ok())
        .unwrap_or(10);
    operands(args, &["-n", "-c"])
        .iter()
        .map(|p| cmd.read(p, Some(1), Some(n)))
        .collect()
}

/// `sed -n 'A,Bp' f` reads lines A to B; `sed -i … f` edits f.
fn sed(cmd: &Command) -> Vec<Act> {
    let args = &cmd.args;
    let in_place = args
        .iter()
        .any(|a| a.starts_with("-i") || a == "--in-place");
    let mut rest = operands(args, &["-e", "-f"]);
    let script = if args.iter().any(|a| a == "-e") {
        option_value(args, &["-e"])
    } else if rest.is_empty() {
        None
    } else {
        Some(rest.remove(0))
    };
    let (start, end) = script.as_deref().map(sed_range).unwrap_or((None, None));
    rest.iter()
        .map(|p| {
            if in_place {
                cmd.edit(p, "sed -i")
            } else {
                cmd.read(p, start, end)
            }
        })
        .collect()
}

/// The flags of grep and its relatives that take a value.
const GREP_VALUED: &[&str] = &[
    "-e",
    "--regexp",
    "-A",
    "-B",
    "-C",
    "-m",
    "-g",
    "--glob",
    "-t",
    "--type",
    "--include",
    "--exclude",
    "-f",
];

/// A search, or a filter on another command's output: with no file to search, grep reads its
/// input (unless recursive), and rg or ag read a pipe when fed one.
fn grep(cmd: &Command) -> Act {
    let args = &cmd.args;
    let mut rest = operands(args, GREP_VALUED);
    let pattern = option_value(args, &["-e", "--regexp"])
        .or_else(|| (!rest.is_empty()).then(|| rest.remove(0)));
    let recursive = args.iter().any(|a| {
        a == "--recursive"
            || (a.starts_with('-') && !a.starts_with("--") && (a.contains('r') || a.contains('R')))
    });
    let filters = rest.is_empty()
        && match cmd.program.as_str() {
            "grep" | "egrep" | "fgrep" => !recursive,
            _ => cmd.piped,
        };
    if filters {
        cmd.run()
    } else {
        cmd.search(&cmd.program, pattern, rest.first())
    }
}

/// `find DIR -name P`, or `fd P`.
fn find(cmd: &Command) -> Act {
    let args = &cmd.args;
    let is_find = cmd.program == "find";
    let pattern = option_value(args, &["-name", "-iname", "-path"]).or_else(|| {
        (!is_find)
            .then(|| operands(args, &[]).into_iter().next())
            .flatten()
    });
    let path = args.first().filter(|a| is_find && !a.starts_with('-'));
    cmd.search(&cmd.program, pattern, path)
}

fn read(path: String, start_line: Option<usize>, end_line: Option<usize>, via: &str) -> Act {
    Act::Read {
        path,
        start_line,
        end_line,
        via: via.to_owned(),
    }
}

/// Arguments without redirections, and the files output is redirected to (`> f`, `>> f`).
fn split_redirects(args: &[String]) -> (Vec<String>, Vec<String>) {
    let mut kept = Vec::new();
    let mut targets = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let is_redirect = a.starts_with('>')
            || a.starts_with('<')
            || (a.len() > 1 && a.as_bytes()[0].is_ascii_digit() && a[1..].starts_with('>'));
        if is_redirect {
            let writes = a.contains('>') && !a.contains('&');
            let to_stderr = a.starts_with('2');
            if let Some(target) = args.get(i + 1)
                && !a.contains('&')
            {
                if writes && !to_stderr && target != "/dev/null" {
                    targets.push(target.clone());
                }
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        kept.push(a.clone());
        i += 1;
    }
    (kept, targets)
}

/// The value given to one of `flags` (`-n 20`, `-n20`, `--regexp=x`).
fn option_value(args: &[String], flags: &[&str]) -> Option<String> {
    for (i, a) in args.iter().enumerate() {
        for f in flags {
            if a == f {
                return args.get(i + 1).cloned();
            }
            if let Some(v) = a.strip_prefix(&format!("{f}=")) {
                return Some(v.to_owned());
            }
            if f.len() == 2 && a.starts_with(f) && a.len() > 2 && !f.starts_with("--") {
                return Some(a[2..].to_owned());
            }
        }
    }
    None
}

/// Arguments that aren't flags, skipping the values of `valued` flags.
fn operands(args: &[String], valued: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut flags_done = false;
    while i < args.len() {
        let a = &args[i];
        if !flags_done && a == "--" {
            flags_done = true;
        } else if !flags_done && a.starts_with('-') && a.len() > 1 {
            if valued.contains(&a.as_str()) {
                i += 1;
            }
        } else {
            out.push(a.clone());
        }
        i += 1;
    }
    out
}

/// The lines `sed -n 'A,Bp'` (or `'Ap'`) prints.
fn sed_range(script: &str) -> (Option<usize>, Option<usize>) {
    let s = script.trim().trim_end_matches(['p', ';', 'q']);
    let (a, b) = match s.split_once(',') {
        Some((a, b)) => (a, b),
        None => (s, s),
    };
    match (a.trim().parse(), b.trim().parse()) {
        (Ok(a), Ok(b)) => (Some(a), Some(b)),
        (Ok(a), Err(_)) if b.trim() == "$" => (Some(a), None),
        _ => (None, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks() {
        assert_eq!(
            check("cargo test --offline"),
            Some(("test", "cargo".into()))
        );
        assert_eq!(
            check("cd x && cargo clippy -- -D warnings"),
            Some(("lint", "cargo".into()))
        );
        assert_eq!(
            check("cargo build && cargo test"),
            Some(("test", "cargo".into()))
        );
        assert_eq!(
            check("python -m pytest tests/ -x"),
            Some(("test", "python".into()))
        );
        assert_eq!(check("npm run test:unit"), Some(("test", "npm".into())));
        assert_eq!(check("npx tsc --noEmit"), Some(("build", "npx".into())));
        assert_eq!(check("go vet ./..."), Some(("build", "go".into())));
        assert_eq!(check("cargo fmt"), None);
        assert_eq!(check("grep -rn test src"), None);
        assert_eq!(check("ls tests"), None);
        assert!(check_failed(
            "running 3 tests\ntest result: FAILED. 2 passed; 1 failed"
        ));
        assert!(check_failed("error[E0308]: mismatched types"));
        assert!(check_failed("====== 1 failed, 3 passed in 0.5s ======"));
        assert!(check_failed("--- FAIL: TestX (0.00s)"));
        assert!(check_failed(
            "src/a.ts(3,1): error TS2304: Cannot find name"
        ));
        assert!(!check_failed("test result: ok. 12 passed; 0 failed"));
        assert!(!check_failed("====== 4 passed in 0.5s ======"));
        assert!(!check_failed("Finished `dev` profile"));
    }

    fn r(path: &str, s: Option<usize>, e: Option<usize>, via: &str) -> Act {
        read(path.into(), s, e, via)
    }

    #[test]
    fn splitting() {
        assert_eq!(
            split("cd a && cat 'b c' | grep -n \"x y\"; ls 2>&1"),
            [
                vec!["cd", "a"],
                vec!["cat", "b c"],
                vec!["grep", "-n", "x y"],
                vec!["ls", "2>&1"]
            ]
        );
        assert_eq!(
            split("echo hi > out.txt"),
            [vec!["echo", "hi", ">", "out.txt"]]
        );
    }

    #[test]
    fn filtering_output_is_not_searching() {
        assert_eq!(
            classify("git log --oneline | grep fix"),
            [
                Act::Run {
                    program: "git".into()
                },
                Act::Run {
                    program: "grep".into()
                }
            ]
        );
        assert_eq!(
            classify("cargo test 2>&1 | rg FAILED"),
            [
                Act::Run {
                    program: "cargo".into()
                },
                Act::Run {
                    program: "rg".into()
                }
            ]
        );
        // Searching files still is.
        assert_eq!(
            classify("grep -rn route ."),
            [Act::Search {
                via: "grep".into(),
                pattern: Some("route".into()),
                path: Some(".".into())
            }]
        );
        assert_eq!(
            classify("rg route"),
            [Act::Search {
                via: "rg".into(),
                pattern: Some("route".into()),
                path: None
            }]
        );
    }

    #[test]
    fn heredocs_and_shell_grammar() {
        // The heredoc body is input to cat, not commands.
        assert_eq!(
            split("cat > f.txt <<'EOF'\nfor x in y\nrm -rf /\nEOF\nls src"),
            [vec!["cat", ">", "f.txt"], vec!["ls", "src"]]
        );
        assert_eq!(
            classify("for f in a b; do cat \"$f\"; done"),
            [r("$f", None, None, "cat")]
        );
        assert_eq!(
            classify("if true; then make; fi"),
            [
                Act::Run {
                    program: "true".into()
                },
                Act::Run {
                    program: "make".into()
                }
            ]
        );
        // Inside double quotes, a backslash before another character stays.
        assert_eq!(
            split(r#"grep "\-\-kind\|x" f"#),
            [vec!["grep", r"\-\-kind\|x", "f"]]
        );
        assert_eq!(
            classify("(cd crates && cat a.rs)"),
            [r("crates/a.rs", None, None, "cat")]
        );
        // Non-ASCII text in a command doesn't trip the redirection check.
        assert_eq!(
            classify("echo → done"),
            [Act::Run {
                program: "echo".into()
            }]
        );
    }

    #[test]
    fn reads_with_ranges() {
        assert_eq!(classify("cat src/a.rs"), [r("src/a.rs", None, None, "cat")]);
        assert_eq!(
            classify("sed -n '40,90p' src/a.rs"),
            [r("src/a.rs", Some(40), Some(90), "sed")]
        );
        assert_eq!(
            classify("sed -n 12p a.py"),
            [r("a.py", Some(12), Some(12), "sed")]
        );
        assert_eq!(
            classify("head -n 30 x.go"),
            [r("x.go", Some(1), Some(30), "head")]
        );
        assert_eq!(
            classify("head -20 x.go"),
            [r("x.go", Some(1), Some(20), "head")]
        );
        assert_eq!(
            classify("tail -n 5 log.txt"),
            [r("log.txt", None, None, "tail")]
        );
    }

    #[test]
    fn searches() {
        assert_eq!(
            classify("rg -n 'fn route' crates --type rust"),
            [Act::Search {
                via: "rg".into(),
                pattern: Some("fn route".into()),
                path: Some("crates".into())
            }]
        );
        assert_eq!(
            classify("grep -rn -e foo src"),
            [Act::Search {
                via: "grep".into(),
                pattern: Some("foo".into()),
                path: Some("src".into())
            }]
        );
        assert_eq!(
            classify("find . -name '*.rs'"),
            [Act::Search {
                via: "find".into(),
                pattern: Some("*.rs".into()),
                path: Some(".".into())
            }]
        );
    }

    #[test]
    fn wrapper_option_values_are_not_the_command() {
        let run = |program: &str| Act::Run {
            program: program.to_owned(),
        };
        let mut wrong = Vec::new();
        for (line, want) in [
            ("sudo -u bob cargo test", vec![run("cargo")]),
            ("timeout -s KILL 10 pytest", vec![run("pytest")]),
            ("env -u X npm test", vec![run("npm")]),
            (
                "sudo -nu bob cat src/a.rs",
                vec![r("src/a.rs", None, None, "cat")],
            ),
            (
                "ls | xargs -n 1 make",
                vec![
                    Act::Search {
                        via: "ls".into(),
                        pattern: None,
                        path: None,
                    },
                    run("make"),
                ],
            ),
            ("\"/home/bob/My Tools/run\" x", vec![run("run")]),
            ("REV=$(git rev-parse HEAD) make", vec![run("make")]),
            // Unclear: a run of nothing known, and its redirection still writes.
            ("sudo --frobnicate bob cat src/a.rs", vec![run("unknown")]),
            (
                "env -S 'cat src/a.rs' > out.log",
                vec![
                    Act::Edit {
                        path: "out.log".into(),
                        via: "unknown >".into(),
                    },
                    run("unknown"),
                ],
            ),
        ] {
            let got = classify(line);
            if got != want {
                wrong.push(format!("{line:?}: {got:?}"));
            }
        }
        for (line, want) in [
            ("sudo -u bob cargo test", ("test", "cargo")),
            ("timeout -s KILL 10 pytest", ("test", "pytest")),
            ("env -u X npm test", ("test", "npm")),
        ] {
            let got = check(line);
            if got != Some((want.0, want.1.to_owned())) {
                wrong.push(format!("check {line:?}: {got:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn literal_and_nested_quotes_do_not_move_where_a_value_ends() {
        let run = |program: &str| Act::Run {
            program: program.to_owned(),
        };
        for line in [
            r"sudo -p 'a`b' make 'x`y' hunter2",
            r"sudo -p 'a$(b' make 'x)y' hunter2",
            r"sudo -p '$(' make ')' hunter2",
            r"A='x`y' make 'p`q' hunter2",
            r"sudo -p a\`b make x\`y hunter2",
            r#"A="\$(" make ")" hunter2"#,
            r#"sudo -p "$(echo "a b) hunter2 c")" make"#,
            r#"A="$(cat "my hunter2 file")" make"#,
        ] {
            assert_eq!(classify(line), [run("make")], "{line}");
        }
        // A separator inside nested quotes is text: no command starts there.
        assert_eq!(
            classify(r#"sudo -p "$(echo "x | hunter2 y")" make"#),
            [run("unknown"), run("unknown")]
        );
        // What is cut off inside quotes is text, even where it looks like an assignment.
        assert_eq!(
            classify(r##"nice -n a make "$(echo "# ;b=" \()x" hunter2"##),
            [run("make"), run("unknown")]
        );
        // An assignment alone runs nothing: the `)` its value ends in is not a subshell's.
        assert_eq!(classify("T=$(mktemp -d)"), []);
        // A line of a heredoc inside quotes is text, though the split cuts there.
        let body = "A=\"$(cat <<'EOF'\nx \"\nhunter2\nEOF\n)\" make";
        for act in classify(body) {
            assert!(
                [run("unknown"), run("cat"), run("make")].contains(&act),
                "{act:?}"
            );
        }
        // A `(` in `${…}` is text.
        assert_eq!(
            classify(r#"A="$(echo "${U:-(}; hunter2 y")" make"#),
            [run("unknown"), run("unknown")]
        );
        // Commands after a quoted message are still read.
        let message = "git commit -m \"$(cat <<'EOF'\nit's (done\nEOF\n)\" && cargo test";
        assert_eq!(classify(message), [run("git"), run("cargo")], "{message}");
    }

    #[test]
    fn what_stands_in_an_extglob_pattern_is_no_command() {
        let run = |program: &str| Act::Run {
            program: program.to_owned(),
        };
        for glob in ['@', '?', '*', '+', '!'] {
            for line in [
                format!("sudo -p {glob}(a|hunter2|b) make"),
                format!("sudo -p {glob}(a b|hunter2) make"),
                format!("x {glob}(a;hunter2;b)"),
                format!("x {glob}((a|hunter2|b))"),
                format!("x {glob}(a|$(y)|hunter2|b)"),
                format!("echo ${{v#{glob}(a|hunter2|b)}}"),
            ] {
                for act in classify(&line) {
                    assert!(
                        [run("unknown"), run("x"), run("echo"), run("y")].contains(&act),
                        "{line}: {act:?}"
                    );
                }
            }
        }
        // The commands after the pattern's line are read.
        assert_eq!(
            classify("x !(a|hunter2); make"),
            [run("x"), run("unknown"), run("make")]
        );
        // None of these brackets starts a pattern.
        for line in [
            "! (cd a && make)",
            "[ -d a ] && (cd a && make)",
            "[[ $x =~ (a|b) ]] && make",
            "true *;(make)",
            "true *|(make)",
            "true *&&(make)",
            "true $((2*(3+1))) && make",
            // A shift, not a heredoc whose body would take the rest.
            "true $((a*(1<<2)))\n2)))\nmake",
        ] {
            let acts = classify(line);
            let allowed = [
                run("true"),
                run("make"),
                run("unknown"),
                run("[["),
                run("["),
            ];
            assert!(acts.contains(&run("make")), "{line}: {acts:?}");
            assert!(acts.iter().all(|a| allowed.contains(a)), "{line}: {acts:?}");
        }
    }

    #[test]
    fn what_stands_in_a_parameter_expansion_is_no_command() {
        let run = |program: &str| Act::Run {
            program: program.to_owned(),
        };
        for value in [
            "${v#a|hunter2}",
            "${v#a|hunter2|b}",
            "${v:-a;hunter2}",
            "${v:-a;hunter2 b}",
            "${v:-a && hunter2}",
            "${v:-a && hunter2 b}",
            "${v/a|b/hunter2 c}",
        ] {
            for line in [
                format!("A={value} make"),
                format!("sudo -p {value} make"),
                format!("echo {value}"),
            ] {
                let allowed = [run("unknown"), run("echo"), run("make")];
                let acts = classify(&line);
                assert!(acts.iter().all(|a| allowed.contains(a)), "{line}: {acts:?}");
            }
        }
        // A `$(…)` or backticks in one still run their commands, and what follows the
        // expansion's line is read.
        for (line, want) in [
            ("echo ${v:-$(x; y | z )}", ["echo", "y", "z"]),
            ("echo ${v:-`x; y | z `}", ["echo", "y", "z"]),
            ("echo ${v:-a|hunter2}; make", ["echo", "unknown", "make"]),
        ] {
            assert_eq!(classify(line), want.map(run), "{line}");
        }
    }

    #[test]
    fn a_bracket_after_an_expansions_operator_opens_no_pattern() {
        let run = |program: &str| Act::Run {
            program: program.to_owned(),
        };
        for value in [
            "${v:+(}",
            "\"${v:+(}\"",
            "${v:+(}${w}",
            "${v:?(}",
            "${v:-*(}",
            "${v:-?(}",
            "${v:-!(}",
            "${v@(}",
            "${!v*(}",
        ] {
            let line = format!("echo {value} ; make");
            assert_eq!(classify(&line), ["echo", "make"].map(run), "{line}");
        }
    }

    #[test]
    fn cd_wrappers_pipes_and_edits() {
        assert_eq!(
            classify("cd crates/x && timeout 5 cat src/lib.rs | head -3"),
            [r("crates/x/src/lib.rs", None, None, "cat")]
        );
        assert_eq!(
            classify("sed -i 's/a/b/' src/a.rs"),
            [Act::Edit {
                path: "src/a.rs".into(),
                via: "sed -i".into()
            }]
        );
        assert_eq!(
            classify("cargo test 2>&1 > out.log"),
            [
                Act::Edit {
                    path: "out.log".into(),
                    via: "cargo >".into()
                },
                Act::Run {
                    program: "cargo".into()
                }
            ]
        );
        assert_eq!(
            classify("FOO=1 make build"),
            [Act::Run {
                program: "make".into()
            }]
        );
        assert_eq!(
            classify("ls 2>/dev/null"),
            [Act::Search {
                via: "ls".into(),
                pattern: None,
                path: None
            }]
        );
    }

    fn ed(path: &str, via: &str) -> Act {
        Act::Edit {
            path: path.into(),
            via: via.into(),
        }
    }

    #[test]
    fn edits_through_scripts_copies_perl_and_patches() {
        // A script written from a heredoc is run next: its writes count where it's written.
        let got = classify(
            "cd /testbed && cat > fix.py << 'EOF'\nwith open('django/forms/fields.py') as f:\n    s = f.read()\nopen('django/forms/fields.py', 'w').write(s)\nEOF",
        );
        assert!(got.contains(&ed("/testbed/fix.py", "cat >")), "{got:?}");
        assert!(
            got.contains(&ed("/testbed/django/forms/fields.py", "python")),
            "{got:?}"
        );
        assert_eq!(
            classify("cp django/x.py.backup django/x.py"),
            [ed("django/x.py", "cp")]
        );
        assert_eq!(
            classify("mv a b"),
            [Act::Run {
                program: "mv".into()
            }]
        );
        assert_eq!(
            classify("perl -0pi -e 's/a/b/' lib/m.py lib/n.py"),
            [ed("lib/m.py", "perl"), ed("lib/n.py", "perl")]
        );
        assert_eq!(
            classify("perl -ne 'print' a.py"),
            [Act::Run {
                program: "perl".into()
            }]
        );
        assert_eq!(
            classify(
                "cd /testbed && apply_patch <<'PATCH'\n*** Begin Patch\n*** Update File: django/utils/decorators.py\n@@\n-a\n+b\n*** Add File: tests/t.py\n+x\n*** End Patch\nPATCH"
            ),
            [
                ed("/testbed/django/utils/decorators.py", "apply_patch"),
                ed("/testbed/tests/t.py", "apply_patch")
            ]
        );
        assert_eq!(
            classify("git apply <<'EOF'\n--- a/x.py\n+++ b/x.py\n@@ -1 +1 @@\n-a\n+b\nEOF"),
            [ed("x.py", "git apply")]
        );
    }

    #[test]
    fn diffs_and_piped_greps_show_lines() {
        let out = "diff --git a/m.py b/m.py\n--- a/m.py\n+++ b/m.py\n@@ -10,4 +10,6 @@ def f():\n x\n+y\n@@ -40 +42 @@\n-a\n+b\n";
        let (via, hits) = search_hits("cd /testbed && git diff -- m.py", out).unwrap();
        assert_eq!(via, "git diff");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "/testbed/m.py");
        assert_eq!((hits[0].start_line, hits[0].end_line), (Some(10), Some(42)));
        // `cat F | grep -n` is a search of F, its hits F's lines.
        assert_eq!(
            classify("cat a/b.py | grep -n x"),
            [
                Act::Search {
                    via: "grep".into(),
                    pattern: None,
                    path: Some("a/b.py".into())
                },
                Act::Run {
                    program: "grep".into()
                }
            ]
        );
        let (_, hits) = search_hits("cat a/b.py | grep -n x", "12:x = 1\n30:  x()\n").unwrap();
        assert_eq!(hits[0].path, "a/b.py");
        assert_eq!((hits[0].start_line, hits[0].end_line), (Some(12), Some(30)));
        // One file, no path in the output.
        let (_, hits) =
            search_hits("grep -n -A 2 'def f' src/m.py", "5:def f():\n6-    pass\n").unwrap();
        assert_eq!(hits[0].path, "src/m.py");
        assert_eq!((hits[0].start_line, hits[0].end_line), (Some(5), Some(6)));
    }

    #[test]
    fn worktrees_and_branch_switches_name_their_branch() {
        let w = worktree_adds("git -C ~/src/x worktree add -b agent/x-1-fix ~/work/x1 origin/main");
        assert_eq!(w[0].branch.as_deref(), Some("agent/x-1-fix"));
        let w = worktree_adds("git worktree add --detach ~/work/x2 origin/main");
        assert_eq!(w[0].branch, None);
        let w = worktree_adds("git worktree add ~/work/x3 feature/y");
        assert_eq!(w[0].branch.as_deref(), Some("feature/y"));
        let s = branch_switches("cd ~/work/x && git checkout -b agent/z && git switch main");
        let got: Vec<(Option<&str>, &str)> = s
            .iter()
            .map(|b| (b.dir.as_deref(), b.branch.as_str()))
            .collect();
        assert_eq!(
            got,
            [(Some("~/work/x"), "agent/z"), (Some("~/work/x"), "main")]
        );
        assert!(branch_switches("git checkout src/a.rs").is_empty());
        assert!(branch_switches("git checkout 3fa9c1d2").is_empty());
        assert!(branch_switches("git checkout -- a").is_empty());
    }

    #[test]
    fn heredoc_bodies_go_with_their_command() {
        let cmds = lex::split_simple("python3 - <<'EOF' | tail -3\nprint(1)\nEOF\nls");
        let bodies: Vec<_> = cmds.iter().map(|c| c.heredoc.as_deref()).collect();
        assert_eq!(bodies, [Some("print(1)\n"), None, None]);
        assert_eq!(cmds[1].words, ["tail", "-3"]);
    }

    #[test]
    fn python_scripts() {
        let run = || Act::Run {
            program: "python3".into(),
        };
        let edit = |p: &str| Act::Edit {
            path: p.into(),
            via: "python".into(),
        };
        assert_eq!(
            classify(
                "cd crates/x && python3 - <<'EOF'\np = 'src/a.rs'\ns = open(p).read()\n\
                 open(p, 'w').write(s)\nEOF"
            ),
            [
                run(),
                r("crates/x/src/a.rs", None, None, "python"),
                edit("crates/x/src/a.rs")
            ]
        );
        assert_eq!(
            classify("python3 -c \"from pathlib import Path; Path('b.md').write_text('')\""),
            [run(), edit("b.md")]
        );
        assert_eq!(
            classify("python3 <<EOF\nopen('/r/c.toml', 'a')\nEOF"),
            [run(), edit("/r/c.toml")]
        );
        // There the heredoc is the script's input, not the script.
        assert_eq!(
            classify("python3 tool.py <<EOF\nopen('d', 'w')\nEOF"),
            [run()]
        );
        assert_eq!(
            classify("python3 -m json.tool <<EOF\nopen('d', 'w')\nEOF"),
            [run()]
        );
    }

    #[test]
    fn search_hits_from_output() {
        let hit = |path: &str, s: Option<usize>, e: Option<usize>, bytes: u64| Hit {
            path: path.into(),
            start_line: s,
            end_line: e,
            bytes,
        };
        let out = "src/a.rs:3:x\nsrc/a.rs-4-y\nsrc/b.rs:9:z\n";
        assert_eq!(
            search_hits("cd crates/k && rg -n -C1 route src | head", out),
            Some((
                "rg".into(),
                vec![
                    hit("crates/k/src/a.rs", Some(3), Some(4), 26),
                    hit("crates/k/src/b.rs", Some(9), Some(9), 13)
                ]
            ))
        );
        assert_eq!(
            search_hits("cd /r && git grep -n route", "a.rs:1:x\n"),
            Some(("git grep".into(), vec![hit("/r/a.rs", Some(1), Some(1), 9)]))
        );
        assert_eq!(
            search_hits("grep -rl route src", "src/a.rs\n"),
            Some(("grep".into(), vec![hit("src/a.rs", None, None, 9)]))
        );
        // Without line numbers a `path:N:` line is matched text; with `-h` there are no paths.
        assert_eq!(
            search_hits("grep -r 8080 src", "src/a.yaml:8080:80\n"),
            Some(("grep".into(), vec![]))
        );
        assert_eq!(
            search_hits("grep -rnh route src", out),
            Some(("grep".into(), vec![]))
        );
        // Two searches' output can't be told apart; a filter or a listing isn't one.
        assert_eq!(search_hits("rg -n a src; rg -n b src", out), None);
        assert_eq!(search_hits("ls src && rg -n a src", out), None);
        assert_eq!(search_hits("cargo test | grep -n FAIL", out), None);
        assert_eq!(search_hits("ls src", "src/a.rs:1:x\n"), None);
    }

    #[test]
    fn worktrees_added_and_directories() {
        let add = |dir: Option<&str>, path: &str, branch: Option<&str>| WorktreeAdd {
            dir: dir.map(str::to_owned),
            path: path.to_owned(),
            branch: branch.map(str::to_owned),
        };
        assert_eq!(
            worktree_adds("git worktree add -b topic ../w/topic main"),
            [add(None, "../w/topic", Some("topic"))]
        );
        assert_eq!(
            worktree_adds("cd /r/repo && git fetch -q && git worktree add /w/x -B b origin/main"),
            [add(Some("/r/repo"), "/w/x", Some("b"))]
        );
        assert_eq!(
            worktree_adds("git -C /r/repo -c a=b worktree add --detach w"),
            [add(Some("/r/repo"), "w", None)]
        );
        assert_eq!(
            worktree_adds("cd /r && git -C repo worktree add /w/y"),
            [add(Some("/r/repo"), "/w/y", None)]
        );
        assert!(worktree_adds("git worktree list && git worktree remove /w/x").is_empty());
        assert_eq!(
            directories("cd /a && git -C b status; cd c"),
            ["/a", "/a/b", "/a/c"]
        );
    }

    #[test]
    fn an_added_line_that_looks_like_a_header_is_no_patch_target() {
        assert_eq!(
            patch_targets(crate::diff_text::scratch::DIFF),
            ["a.py", "b.py"]
        );
        // `apply_patch`'s own format has no `+++ ` headers.
        let patch = "*** Begin Patch\n*** Update File: a.py\n@@\n--- old dash\n+++ new plus\n+++ b/c.py\n*** End Patch\n";
        assert_eq!(patch_targets(patch), ["a.py"]);
        // A patch written by hand, its counts wrong: the headers still count.
        let patch = "--- x.py\n+++ x.py\n@@ -1,9 +1,9 @@\n+++ y\n--- a/z.py\n+++ b/z.py\n@@ -1 +1 @@\n-a\n+b\n";
        assert_eq!(patch_targets(patch), ["x.py", "z.py"]);
    }
}
