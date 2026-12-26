//! Build scripts: the names their string literals use.
//!
//! A build script writes Rust code (`format!("m{stem}::STEP")`) that the crate includes, so a
//! definition only that code names looks unused to a by-name sweep. A string literal of a crate's
//! build script counts as a use of the names that stand in code position in it:
//!
//! - every segment of a `::` path (`crate::table::Foo::new()`); a segment that touches a `{..}`
//!   placeholder is no name (`m{stem}::STEP` names `STEP`, not `m`);
//! - a name followed by `{{` or ` {` (`Migration {{ version: 1 }}`);
//! - a name directly followed by `(` or `!(` (`run()`).
//!
//! Other words are prose and are not uses. Known limits: a script split over several files is
//! not followed (only the file Cargo.toml names, or `build.rs`, is read); neither is a
//! `build = [...]` list, text read with `include_str!`, or a name built from pieces; and
//! `name(` in a message keeps `name` alive.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq)]
enum Tok {
    Id(String),
    /// `::`
    Path,
    /// A format placeholder: `{}`, `{stem}`, `{x:?}`.
    Hole,
    /// `{{`
    Brace2,
    Ch(char),
}

/// The `}` that closes a placeholder whose body starts at `from`: one word or nothing, then `}`,
/// or `:` and a spec up to `}`. A format spec has no `{` (widths use `$`), so the search gives up
/// at one, at a line break, and at the first character that is no part of a word before the `:`:
/// no stretch is read twice, and a literal of many unclosed `{` costs time in step with its size.
fn placeholder_end(c: &[char], from: usize) -> Option<usize> {
    let mut colon = false;
    for (j, &x) in c.iter().enumerate().skip(from) {
        match x {
            '}' => return Some(j),
            '{' | '\n' => return None,
            ':' => colon = true,
            _ if !colon && !(x.is_alphanumeric() || x == '_') => return None,
            _ => {}
        }
    }
    None
}

fn lex(s: &str) -> Vec<(Tok, bool)> {
    // Each token with whether white space came right before it.
    let c: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let mut gap = false;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            gap = true;
            i += 1;
            continue;
        }
        let tok = if ch.is_alphabetic() || ch == '_' {
            let j = (i..c.len())
                .find(|&j| !(c[j].is_alphanumeric() || c[j] == '_'))
                .unwrap_or(c.len());
            let t = Tok::Id(c[i..j].iter().collect());
            i = j;
            t
        } else if ch.is_ascii_digit() {
            // A number is not a name (`0x1F`, `3u8`).
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            Tok::Ch('0')
        } else if ch == ':' && c.get(i + 1) == Some(&':') {
            i += 2;
            Tok::Path
        } else if ch == '{' && c.get(i + 1) == Some(&'{') {
            i += 2;
            Tok::Brace2
        } else if ch == '{' {
            // A placeholder: an argument that is one word (or nothing), then maybe `:spec`.
            let end = placeholder_end(&c, i + 1);
            let hole = end.filter(|&e| {
                let body: String = c[i + 1..e].iter().collect();
                let arg = body.split(':').next().unwrap_or("");
                arg.chars().all(|x| x.is_alphanumeric() || x == '_')
            });
            match hole {
                Some(e) => {
                    i = e + 1;
                    Tok::Hole
                }
                None => {
                    i += 1;
                    Tok::Ch('{')
                }
            }
        } else {
            i += 1;
            Tok::Ch(ch)
        };
        out.push((tok, gap));
        gap = false;
    }
    out
}

/// A Rust string's text with each `\` at the end of a line joined to the next line without its
/// leading white space (an escaped backslash stays as it is).
pub fn join_lines(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.peek() {
            Some('\n' | '\r') => {
                while it.peek().is_some_and(|x| x.is_whitespace()) {
                    it.next();
                }
            }
            Some(&n) => {
                out.push(c);
                out.push(n);
                it.next();
            }
            None => out.push(c),
        }
    }
    out
}

/// Adds the names that the text of one string literal uses (see the module).
pub fn names(text: &str, out: &mut Vec<String>) {
    if !text.contains("::") && !text.contains('(') && !text.contains('{') {
        return;
    }
    let t = lex(text);
    let tok = |i: usize| t.get(i).map(|(k, _)| k);
    let glued = |i: usize| t.get(i).is_some_and(|(_, gap)| !gap);
    for (i, (k, _)) in t.iter().enumerate() {
        let Tok::Id(name) = k else { continue };
        let before_hole = i > 0 && tok(i - 1) == Some(&Tok::Hole) && glued(i);
        let after_hole = tok(i + 1) == Some(&Tok::Hole) && glued(i + 1);
        if before_hole || after_hole {
            continue;
        }
        let in_path = (i > 0 && tok(i - 1) == Some(&Tok::Path) && glued(i))
            || (tok(i + 1) == Some(&Tok::Path) && glued(i + 1));
        let brace = match tok(i + 1) {
            Some(Tok::Brace2) => true,
            Some(Tok::Ch('{')) => !glued(i + 1),
            _ => false,
        };
        let call = match tok(i + 1) {
            Some(Tok::Ch('(')) => glued(i + 1),
            Some(Tok::Ch('!')) => glued(i + 1) && tok(i + 2) == Some(&Tok::Ch('(')) && glued(i + 2),
            _ => false,
        };
        if in_path || brace || call {
            out.push(name.clone());
        }
    }
}

/// How a manifest names its build script.
#[derive(Clone, Debug, PartialEq)]
enum Build {
    Default,
    Off,
    Path(String),
}

/// The packages of a tree, read from their Cargo.toml (when the tree is on disk).
///
/// Paths are the ones the measurement has (`walk::tidy`: relative to the working directory, or
/// absolute); they are made absolute here, and a manifest is looked for from the file's directory
/// upwards, no higher than `top` (the repository's root, or the measured directory outside one).
pub struct Packages {
    top: Option<PathBuf>,
    /// The tops of the run's other roots (each its repository's root, else the root itself): the
    /// nearest top that holds a file is where its manifest search stops.
    others: Vec<PathBuf>,
    cwd: PathBuf,
    /// Directory to the nearest package: its directory and `build`.
    memo: HashMap<PathBuf, Option<(PathBuf, Build)>>,
}

impl Packages {
    pub fn new(top: Option<&Path>, others: &[PathBuf]) -> Self {
        Packages {
            top: top.map(crate::history::spelled),
            others: others.iter().map(|o| crate::history::spelled(o)).collect(),
            cwd: std::env::current_dir().unwrap_or_default(),
            memo: HashMap::new(),
        }
    }

    fn abs(&self, path: &str) -> PathBuf {
        crate::history::spelled(&self.cwd.join(path))
    }

    /// The package a directory belongs to (nearest Cargo.toml with a `[package]`), and how it
    /// names its build script. `None` without a tree or a manifest.
    fn of(&mut self, dir: &Path) -> Option<(PathBuf, Build)> {
        if let Some(r) = self.memo.get(dir) {
            return r.clone();
        }
        // No tree to ask (no first root): no manifest.
        self.top.as_ref()?;
        // The top of the tree the directory is in: of the run's roots' tops that hold it (the
        // first root's, and each other root's) the nearest, else its own repository's.
        let top = match self
            .top
            .iter()
            .chain(&self.others)
            .filter(|t| dir.starts_with(t))
            .max_by_key(|t| t.components().count())
        {
            Some(t) => t.clone(),
            None => crate::history::repo_of(dir)?,
        };
        if !dir.starts_with(&top) {
            return None;
        }
        let own = std::fs::read_to_string(dir.join("Cargo.toml"))
            .ok()
            .and_then(|t| t.parse::<toml::Table>().ok())
            .and_then(|v| {
                let p = v.get("package")?.as_table()?.clone();
                Some(match p.get("build") {
                    Some(toml::Value::Boolean(false)) => Build::Off,
                    Some(toml::Value::String(s)) => Build::Path(s.clone()),
                    // `true` and a list (not followed) read as the default script.
                    _ => Build::Default,
                })
            })
            .map(|b| (dir.to_path_buf(), b));
        let r = match own {
            Some(x) => Some(x),
            None if dir == top => None,
            None => match dir.parent() {
                Some(up) => self.of(up),
                None => None,
            },
        };
        self.memo.insert(dir.to_path_buf(), r.clone());
        r
    }

    /// The directory of the package whose build script is `path`, if it is one.
    pub fn script_of(&mut self, path: &str) -> Option<PathBuf> {
        let file = self.abs(path);
        let dir = file.parent()?.to_path_buf();
        match self.of(&dir) {
            Some((pd, Build::Default)) => (file == pd.join("build.rs")).then_some(pd),
            Some((pd, Build::Path(p))) => {
                (file == crate::resolve::normalise(&pd.join(p))).then_some(pd)
            }
            Some((_, Build::Off)) => None,
            // Without a tree to ask (no root): the file name decides. With one and no manifest
            // above the file, it is no package's script.
            None if self.top.is_none() => {
                (file.file_name().is_some_and(|n| n == "build.rs")).then_some(dir)
            }
            None => None,
        }
    }

    /// Whether the file at `path` belongs to the package in `pdir` (and not to one inside it).
    pub fn in_package(&mut self, path: &str, pdir: &Path) -> bool {
        let file = self.abs(path);
        if !file.starts_with(pdir) {
            return false;
        }
        let Some(dir) = file.parent() else {
            return false;
        };
        match self.of(dir) {
            Some((pd, _)) => pd == pdir,
            None => self.top.is_none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn got(s: &str) -> Vec<String> {
        let mut v = Vec::new();
        names(s, &mut v);
        v
    }

    #[test]
    fn path_segments_but_not_placeholders() {
        assert_eq!(got("m{stem}::STEP"), ["STEP"]);
        assert_eq!(
            got("crate::table::Foo::new()"),
            ["crate", "table", "Foo", "new"]
        );
        assert_eq!(got("x: m{a}::{b}::C"), ["C"]);
    }

    #[test]
    fn brace_and_call_positions() {
        assert_eq!(got("Migration {{ version: {num} }}"), ["Migration"]);
        assert_eq!(got("Row { a }"), ["Row"]);
        assert_eq!(got("run() and go!(x)"), ["run", "go"]);
    }

    #[test]
    fn many_unclosed_braces_cost_time_in_step_with_the_text() {
        // Quadratic before: every `{` looked for a `}` to the end of the text (95 s at 340 KB).
        // The work runs on a thread, so a rule that is lost fails the test within the wait
        // instead of hanging it.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let t = std::time::Instant::now();
            for text in [
                "{ ".repeat(500_000),
                "{a ".repeat(350_000),
                "{a:".repeat(350_000),
            ] {
                let _ = got(&text);
            }
            let _ = tx.send(t.elapsed());
        });
        let took = rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("the scan of unclosed braces is not linear: no answer in 30 s");
        assert!(took < std::time::Duration::from_secs(10), "{took:?}");
    }

    #[test]
    fn a_placeholder_is_a_word_then_maybe_a_spec_up_to_the_brace() {
        assert_eq!(got("{a:>8} x::Y"), ["x", "Y"]);
        assert_eq!(got("m{a:?}::Z"), ["Z"]);
        // Not placeholders: the braces are text.
        assert_eq!(got("{a b} x::Y"), ["x", "Y"]);
        assert_eq!(got("{a:\n} x::Y"), ["x", "Y"]);
    }

    #[test]
    fn a_backslash_at_the_end_of_a_line_joins_the_next_line() {
        assert_eq!(join_lines("a\\\n   ::b"), "a::b");
        assert_eq!(join_lines("a\\\r\n  b"), "ab");
        assert_eq!(join_lines("a\\\\\n b"), "a\\\\\n b");
    }

    #[test]
    fn prose_is_not_a_use() {
        assert!(got("the migrate function writes {name} to the table").is_empty());
        assert!(got("run migrate first {x}").is_empty());
        assert!(got("a ( b").is_empty());
    }
}
