//! Commands that run another command (`sudo`, `env`, `timeout`…): which of their options take
//! a value, so that a value is never read as the program.
//!
//! The options are those of each program's manual: sudo, GNU coreutils (`env`, `timeout`,
//! `nice`, `nohup`), GNU `time`, findutils `xargs` (with BSD's `-J`, `-R`, `-S`, and `env -P`),
//! and the shell's `command`, `exec` and `time`. An option that isn't listed makes the command
//! [`Program::Unclear`]: the next word may be its value.

use crate::mine::shell::Within;

/// Which word of a simple command names the program it runs.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Program {
    /// The word at this index.
    At(usize),
    /// No command is named (`A=1`, `env`, `sudo -v`).
    Absent,
    /// It can't be told: an option that isn't listed, a command inside a string (`env -S`),
    /// operands that aren't a command (`sudo -e`), or a value that never closes.
    Unclear,
}

struct Wrapper {
    name: &'static str,
    /// Short options with no value.
    flags: &'static str,
    /// Short options whose value is the rest of their word, or else the next word.
    valued: &'static str,
    /// Short options whose value, if any, is the rest of their word.
    optional: &'static str,
    /// Long options with no value, or one only after `=`.
    long: &'static [&'static str],
    /// Long options whose value is after `=`, or else the next word.
    long_valued: &'static [&'static str],
    /// How many arguments of its own come before the command.
    operands: usize,
}

const PLAIN: Wrapper = Wrapper {
    name: "",
    flags: "",
    valued: "",
    optional: "",
    long: &["help", "version"],
    long_valued: &[],
    operands: 0,
};

const WRAPPERS: &[Wrapper] = &[
    // `-e` (edit files) is left out: what follows it is file names.
    Wrapper {
        name: "sudo",
        flags: "ABbEHiKklNnPSsVv",
        valued: "aCcDghpRrTtUu",
        long: &[
            "askpass",
            "background",
            "bell",
            "help",
            "list",
            "login",
            "no-update",
            "non-interactive",
            "preserve-env",
            "preserve-groups",
            "remove-timestamp",
            "reset-timestamp",
            "set-home",
            "shell",
            "stdin",
            "validate",
            "version",
        ],
        long_valued: &[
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
        ..PLAIN
    },
    // `-S` (split a string into the command) is left out.
    Wrapper {
        name: "env",
        flags: "i0v",
        valued: "auCP",
        long: &[
            "block-signal",
            "debug",
            "default-signal",
            "help",
            "ignore-environment",
            "ignore-signal",
            "list-signal-handling",
            "null",
            "version",
        ],
        long_valued: &["argv0", "chdir", "unset"],
        ..PLAIN
    },
    Wrapper {
        name: "timeout",
        flags: "v",
        valued: "ks",
        long: &[
            "foreground",
            "help",
            "preserve-status",
            "verbose",
            "version",
        ],
        long_valued: &["kill-after", "signal"],
        operands: 1,
        ..PLAIN
    },
    Wrapper {
        name: "nice",
        valued: "n",
        long_valued: &["adjustment"],
        ..PLAIN
    },
    Wrapper {
        name: "nohup",
        ..PLAIN
    },
    Wrapper {
        name: "time",
        flags: "ahlpqVv",
        valued: "fo",
        long: &[
            "append",
            "help",
            "portability",
            "quiet",
            "verbose",
            "version",
        ],
        long_valued: &["format", "output"],
        ..PLAIN
    },
    Wrapper {
        name: "command",
        flags: "pVv",
        ..PLAIN
    },
    Wrapper {
        name: "exec",
        flags: "cl",
        valued: "a",
        ..PLAIN
    },
    Wrapper {
        name: "xargs",
        flags: "0oprtx",
        valued: "adEILnPsJRS",
        optional: "eil",
        long: &[
            "eof",
            "exit",
            "help",
            "interactive",
            "max-lines",
            "no-run-if-empty",
            "null",
            "open-tty",
            "replace",
            "show-limits",
            "verbose",
            "version",
        ],
        long_valued: &[
            "arg-file",
            "delimiter",
            "max-args",
            "max-chars",
            "max-procs",
            "process-slot-var",
        ],
        ..PLAIN
    },
];

/// The program of a simple command's `words`, after leading assignments and wrappers.
/// `within` says, for each word, what a shell is still inside where it ends.
pub(crate) fn program<S: AsRef<str>>(words: &[S], within: &[Within]) -> Program {
    // `env` and `sudo` take any `NAME=VALUE`, not only the names a shell would.
    let mut any_name = false;
    let mut i = 0;
    while i < words.len() {
        let word = words[i].as_ref();
        let next = if is_assignment(word, any_name) {
            past_value(words, within, i)
        } else if within[i] == Within::Quotes {
            // What was split off as a command is text inside quotes.
            None
        } else if let Some(wrapper) = WRAPPERS.iter().find(|w| w.name == word) {
            any_name = matches!(word, "env" | "sudo");
            wrapper.past_arguments(words, within, i + 1)
        } else if word.starts_with('-') {
            None
        } else {
            return Program::At(i);
        };
        match next {
            Some(next) => i = next,
            None => return Program::Unclear,
        }
    }
    Program::Absent
}

fn is_assignment(word: &str, any_name: bool) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    if any_name {
        return !name.is_empty() && !name.starts_with('-');
    }
    // `NAME=`, `NAME+=` and `NAME[i]=`.
    let name = name.strip_suffix('+').unwrap_or(name);
    let name = name.split_once('[').map_or(name, |(base, _)| base);
    !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// The index after the value that begins in word `start`: it goes on while a shell is still
/// inside its quotes or `$(…)`. `None` if it never closes, or if a redirection stands where
/// the value should: the value is then further on.
fn past_value<S: AsRef<str>>(words: &[S], within: &[Within], start: usize) -> Option<usize> {
    if words.get(start).is_some_and(|w| is_redirection(w.as_ref())) {
        return None;
    }
    let rest = within.get(start..).unwrap_or_default();
    match rest.iter().position(|w| *w == Within::Nothing) {
        Some(at) => Some(start + at + 1),
        // Nothing to close: an option at the end of the command, with no value.
        None => rest.is_empty().then_some(start),
    }
}

/// `>`, `2>&1`, `<`…
fn is_redirection(word: &str) -> bool {
    word.trim_start_matches(|c: char| c.is_ascii_digit())
        .starts_with(['<', '>'])
}

impl Wrapper {
    /// The index of the command this wrapper runs, its own arguments starting at `words[i]`;
    /// `None` when that can't be told.
    fn past_arguments<S: AsRef<str>>(
        &self,
        words: &[S],
        within: &[Within],
        mut i: usize,
    ) -> Option<usize> {
        while let Some(word) = words.get(i).map(AsRef::as_ref) {
            if word == "--" {
                i += 1;
                break;
            }
            // `env -` is `env -i`.
            if word == "-" && self.name == "env" {
                i += 1;
                continue;
            }
            if !word.starts_with('-') {
                break;
            }
            i = self.past_option(words, within, i)?;
        }
        for _ in 0..self.operands {
            i = past_value(words, within, i)?;
        }
        Some(i)
    }

    /// The index after the option at `words[i]` and its value.
    fn past_option<S: AsRef<str>>(
        &self,
        words: &[S],
        within: &[Within],
        i: usize,
    ) -> Option<usize> {
        let option = &words[i].as_ref()[1..];
        if let Some(long) = option.strip_prefix('-')
            && !long.starts_with(|c: char| c.is_ascii_digit())
        {
            let (name, joined) = match long.split_once('=') {
                Some((name, _)) => (name, true),
                None => (long, false),
            };
            return if self.long_valued.contains(&name) {
                past_value(words, within, if joined { i } else { i + 1 })
            } else if self.long.contains(&name) {
                past_value(words, within, i)
            } else {
                None
            };
        }
        // `nice -10`, `nice --10`.
        let number = option.trim_start_matches(['-', '+']);
        if self.name == "nice" && !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) {
            return Some(i + 1);
        }
        for (at, c) in option.char_indices() {
            if self.valued.contains(c) {
                let joined = at + c.len_utf8() < option.len();
                return past_value(words, within, if joined { i } else { i + 1 });
            }
            if self.optional.contains(c) {
                return past_value(words, within, i);
            }
            if !self.flags.contains(c) {
                return None;
            }
        }
        // A lone `-` is no option this knows.
        (!option.is_empty()).then_some(i + 1)
    }
}
