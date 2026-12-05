//! Shell commands an agent ran, read as reads, searches and edits.
//!
//! Agents read much of their code through the shell (`cat`, `sed -n`, `grep`) rather than a
//! read tool, so a miner that only counts tool calls misses most of it. This reads a command
//! line well enough to say which files it read (with line ranges where the command gives
//! them), what it searched for, and which files it changed. It isn't a shell: it splits on
//! quotes, pipes and command separators, and knows the common programs. Anything else is a
//! plain `run` of its program, counted so the share left unread is visible.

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

/// Split a command line into simple commands (separated by `|`, `&&`, `||`, `;` and
/// newlines), each a list of words with quotes removed. Redirections stay as words (`>`,
/// `>>`, `<`, `2>&1`). Heredoc bodies and `$(…)` contents are not interpreted.
pub fn split(line: &str) -> Vec<Vec<String>> {
    split_piped(line)
        .into_iter()
        .map(|(words, _)| words)
        .collect()
}

/// As `split`, with each command marked when it reads the previous one's output (it follows a
/// single `|`).
pub fn split_piped(line: &str) -> Vec<(Vec<String>, bool)> {
    let mut commands: Vec<(Vec<String>, bool)> = Vec::new();
    // Whether the command being read follows a `|`.
    let mut piped = false;
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut has_word = false;
    let mut chars = line.chars().peekable();
    // A heredoc's delimiter, once `<<WORD` is seen: its body (the lines after this one, up to
    // the delimiter) is input, not commands.
    let mut heredoc: Option<String> = None;
    let flush_word = |word: &mut String, has_word: &mut bool, words: &mut Vec<String>| {
        if *has_word {
            words.push(std::mem::take(word));
            *has_word = false;
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                has_word = true;
                for n in chars.by_ref() {
                    if n == '\'' {
                        break;
                    }
                    word.push(n);
                }
            }
            '"' => {
                has_word = true;
                while let Some(n) = chars.next() {
                    match n {
                        '"' => break,
                        // In double quotes a backslash only escapes $ ` " \ and a newline.
                        '\\' => match chars.next() {
                            Some(e @ ('$' | '`' | '"' | '\\')) => word.push(e),
                            Some('\n') => {}
                            Some(e) => {
                                word.push('\\');
                                word.push(e);
                            }
                            None => word.push('\\'),
                        },
                        _ => word.push(n),
                    }
                }
            }
            '\\' => {
                if let Some(n) = chars.next()
                    && n != '\n'
                {
                    word.push(n);
                    has_word = true;
                }
            }
            ' ' | '\t' => flush_word(&mut word, &mut has_word, &mut words),
            '\n' | ';' => {
                flush_word(&mut word, &mut has_word, &mut words);
                if !words.is_empty() {
                    commands.push((std::mem::take(&mut words), piped));
                }
                piped = false;
                if c == '\n'
                    && let Some(delimiter) = heredoc.take()
                {
                    // Skip the body, through the delimiter's line.
                    loop {
                        let mut body_line = String::new();
                        for n in chars.by_ref() {
                            if n == '\n' {
                                break;
                            }
                            body_line.push(n);
                        }
                        if body_line.trim() == delimiter || chars.peek().is_none() {
                            break;
                        }
                    }
                }
            }
            '|' | '&' => {
                // `|`, `||`, `&&` end a command; `&` alone backgrounds it; `2>&1` stays a word.
                if c == '&' && word.ends_with('>') {
                    word.push(c);
                    has_word = true;
                    continue;
                }
                let doubled = chars.peek() == Some(&c);
                if doubled {
                    chars.next();
                }
                flush_word(&mut word, &mut has_word, &mut words);
                if !words.is_empty() {
                    commands.push((std::mem::take(&mut words), piped));
                }
                piped = c == '|' && !doubled;
                continue;
            }
            '<' if chars.peek() == Some(&'<') => {
                chars.next();
                if chars.peek() == Some(&'<') {
                    // A here-string (`<<<`): its word follows, as for any redirection.
                    chars.next();
                    flush_word(&mut word, &mut has_word, &mut words);
                    words.push("<<<".into());
                    continue;
                }
                if chars.peek() == Some(&'-') {
                    chars.next();
                }
                while chars.peek() == Some(&' ') {
                    chars.next();
                }
                let mut delimiter = String::new();
                while let Some(&n) = chars.peek() {
                    if n.is_whitespace() || matches!(n, ';' | '|' | '&' | '>' | '<') {
                        break;
                    }
                    if n != '\'' && n != '"' {
                        delimiter.push(n);
                    }
                    chars.next();
                }
                if !delimiter.is_empty() {
                    heredoc = Some(delimiter);
                }
            }
            '>' | '<' => {
                // A redirection is its own word, with any digits before it (`2>`).
                let digits = !word.is_empty() && word.chars().all(|d| d.is_ascii_digit());
                if !digits {
                    flush_word(&mut word, &mut has_word, &mut words);
                }
                word.push(c);
                if chars.peek() == Some(&'>') {
                    word.push(chars.next().unwrap());
                }
                if chars.peek() == Some(&'&') {
                    word.push(chars.next().unwrap());
                    while let Some(&d) = chars.peek() {
                        if d.is_ascii_digit() || d == '-' {
                            word.push(d);
                            chars.next();
                        } else {
                            break;
                        }
                    }
                }
                has_word = true;
                flush_word(&mut word, &mut has_word, &mut words);
            }
            _ => {
                word.push(c);
                has_word = true;
            }
        }
    }
    flush_word(&mut word, &mut has_word, &mut words);
    if !words.is_empty() {
        commands.push((words, piped));
    }
    commands
}

/// Words that run another command (`sudo cat x`, `timeout 5 grep …`), and how many arguments
/// of their own they take before it.
fn wrapper_args(word: &str) -> Option<usize> {
    match word {
        "sudo" | "nice" | "nohup" | "time" | "command" | "exec" | "env" | "xargs" => Some(0),
        "timeout" => Some(1),
        _ => None,
    }
}

/// What each simple command in `line` did. `cd` changes the directory later relative paths
/// are read from: the returned paths are as written, joined to the `cd` target when one came
/// before.
pub fn classify(line: &str) -> Vec<Act> {
    let mut acts = Vec::new();
    let mut dir: Option<String> = None;
    for (mut words, piped) in split_piped(line) {
        // A subshell's parentheses: `(cd a && make)`.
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
        // Shell grammar: `do cmd`, `then cmd` run `cmd`; `for …`, `done`, `fi` run nothing.
        while words.first().is_some_and(|w| {
            matches!(
                w.as_str(),
                "do" | "then" | "else" | "elif" | "if" | "while" | "until" | "!" | "{" | "("
            )
        }) {
            words.remove(0);
        }
        if words.first().is_some_and(|w| {
            matches!(
                w.as_str(),
                "for" | "case" | "select" | "function" | "done" | "fi" | "esac" | "}" | ")" | ";;"
            ) || w.ends_with("()")
        }) {
            continue;
        }
        // Leading assignments (`FOO=1 cmd`) and wrappers.
        while let Some(first) = words.first() {
            if first.contains('=') && !first.starts_with('-') && !first.starts_with('=') {
                words.remove(0);
            } else if let Some(n) = wrapper_args(first) {
                words.remove(0);
                // Their flags, and the arguments they take.
                while words.first().is_some_and(|w| w.starts_with('-')) {
                    words.remove(0);
                }
                for _ in 0..n.min(words.len()) {
                    words.remove(0);
                }
            } else {
                break;
            }
        }
        let Some(first) = words.first().cloned() else {
            continue;
        };
        let program = first.rsplit('/').next().unwrap_or(&first).to_owned();
        let at = |p: &str| match &dir {
            Some(d) if !p.starts_with('/') && !p.starts_with('~') => format!("{d}/{p}"),
            _ => p.to_owned(),
        };
        let (args, redirects) = split_redirects(&words[1..]);
        for target in redirects {
            acts.push(Act::Edit {
                path: at(&target),
                via: format!("{program} >"),
            });
        }
        match program.as_str() {
            "cd" => {
                dir = args.first().map(|d| at(d));
            }
            "cat" | "bat" | "less" | "more" | "nl" | "tac" => {
                for p in operands(&args, &[]) {
                    acts.push(read(at(&p), None, None, &program));
                }
            }
            "head" => {
                // `head -n 20`, `head -n20`, or the old `head -20`.
                let n = option_value(&args, &["-n"])
                    .or_else(|| {
                        args.iter()
                            .find(|a| {
                                a.len() > 1
                                    && a.starts_with('-')
                                    && a[1..].chars().all(|c| c.is_ascii_digit())
                            })
                            .map(|a| a[1..].to_owned())
                    })
                    .and_then(|v| v.trim_start_matches('-').parse().ok());
                for p in operands(&args, &["-n", "-c"]) {
                    acts.push(read(at(&p), Some(1), Some(n.unwrap_or(10)), "head"));
                }
            }
            "tail" => {
                for p in operands(&args, &["-n", "-c"]) {
                    acts.push(read(at(&p), None, None, "tail"));
                }
            }
            "sed" => {
                let in_place = args
                    .iter()
                    .any(|a| a == "-i" || a.starts_with("-i") || a == "--in-place");
                let script_given_by_e = args.iter().any(|a| a == "-e");
                let mut rest = operands(&args, &["-e", "-f"]);
                let script = if script_given_by_e {
                    option_value(&args, &["-e"])
                } else if rest.is_empty() {
                    None
                } else {
                    Some(rest.remove(0))
                };
                for p in rest {
                    if in_place {
                        acts.push(Act::Edit {
                            path: at(&p),
                            via: "sed -i".into(),
                        });
                    } else {
                        let (start, end) = script.as_deref().map(sed_range).unwrap_or((None, None));
                        acts.push(read(at(&p), start, end, "sed"));
                    }
                }
            }
            "awk" | "gawk" => {
                let mut rest = operands(&args, &["-F", "-v", "-f"]);
                if !rest.is_empty() {
                    rest.remove(0);
                }
                for p in rest {
                    acts.push(read(at(&p), None, None, &program));
                }
            }
            "grep" | "egrep" | "fgrep" | "rg" | "ag" | "ack" => {
                let explicit = option_value(&args, &["-e", "--regexp"]);
                let mut rest = operands(
                    &args,
                    &[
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
                    ],
                );
                let pattern = explicit.or_else(|| (!rest.is_empty()).then(|| rest.remove(0)));
                // With no file to search, grep reads its input (unless recursive), and rg or ag
                // read a pipe when fed one: a filter on another command's output, not a search.
                let recursive = args.iter().any(|a| {
                    a == "-r"
                        || a == "-R"
                        || a == "--recursive"
                        || (a.starts_with('-')
                            && !a.starts_with("--")
                            && (a.contains('r') || a.contains('R')))
                });
                let filters = rest.is_empty()
                    && match program.as_str() {
                        "grep" | "egrep" | "fgrep" => !recursive,
                        _ => piped,
                    };
                if filters {
                    acts.push(Act::Run {
                        program: program.clone(),
                    });
                    continue;
                }
                let path = rest.first().map(|p| at(p));
                acts.push(Act::Search {
                    via: program.clone(),
                    pattern,
                    path,
                });
            }
            "find" | "fd" | "fdfind" => {
                let pattern = option_value(&args, &["-name", "-iname", "-path"]).or_else(|| {
                    (program != "find")
                        .then(|| operands(&args, &[]).into_iter().next())
                        .flatten()
                });
                let path = if program == "find" {
                    args.first().filter(|a| !a.starts_with('-')).map(|p| at(p))
                } else {
                    None
                };
                acts.push(Act::Search {
                    via: program.clone(),
                    pattern,
                    path,
                });
            }
            "ls" | "tree" => {
                let path = operands(&args, &[]).first().map(|p| at(p));
                acts.push(Act::Search {
                    via: program.clone(),
                    pattern: None,
                    path,
                });
            }
            "git" if matches!(args.first().map(String::as_str), Some("grep")) => {
                let rest = operands(&args[1..], &["-e"]);
                acts.push(Act::Search {
                    via: "git grep".into(),
                    pattern: option_value(&args, &["-e"]).or_else(|| rest.first().cloned()),
                    path: rest.get(1).map(|p| at(p)),
                });
            }
            "git" if matches!(args.first().map(String::as_str), Some("ls-files")) => {
                acts.push(Act::Search {
                    via: "git ls-files".into(),
                    pattern: None,
                    path: None,
                });
            }
            "tee" => {
                for p in operands(&args, &[]) {
                    acts.push(Act::Edit {
                        path: at(&p),
                        via: "tee".into(),
                    });
                }
            }
            _ => acts.push(Act::Run { program }),
        }
    }
    acts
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
}
