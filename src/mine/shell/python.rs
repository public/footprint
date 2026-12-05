//! The files an inline Python script opens (`python3 - <<'EOF'`, `python3 -c '…'`).
//!
//! Agents often edit through a short script: read a file, replace text, write it back. This
//! finds the files such a script reads and writes when the script names them plainly:
//!
//! - `open(p)`, `open(p, 'w')`, `open(p, mode='a')` (and `io.open`, `codecs.open`): a write
//!   when the mode has `w`, `a`, `x` or `+`, a read when it is absent or only `r`, `b`, `t`;
//! - `Path(p).write_text(…)`, `.write_bytes`, `.read_text`, `.read_bytes` and `.open(mode)`,
//!   on `Path(…)` or a name bound to one.
//!
//! `p` is a string literal, `Path(…)`, `os.path.join(…)` or `Path / …` of those, or a name
//! the script binds exactly once, to one of them (anywhere in the script: it doesn't follow
//! control flow). Anything else (f-strings, loop variables, function arguments, computed
//! paths, a mode that isn't a literal) is skipped: a file named here was very likely opened,
//! one not named may still have been. After `os.chdir`, relative paths are skipped too.

use std::collections::{HashMap, HashSet};

/// A file a script opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    Read(String),
    Write(String),
}

/// The files `script` reads and writes, in the order it names them, each once per kind.
pub fn accesses(script: &str) -> Vec<Access> {
    let toks = tokens(script);
    let env = bindings(&toks);
    let chdir = (0..toks.len()).any(|i| {
        name_at(&toks, i, "os") && punct_at(&toks, i + 1, ".") && name_at(&toks, i + 2, "chdir")
    });
    let mut out: Vec<Access> = Vec::new();
    for i in 0..toks.len() {
        if i > 0 && punct_at(&toks, i - 1, ".") {
            continue;
        }
        let Some(access) = open_call(&toks, i, &env).or_else(|| path_method(&toks, i, &env)) else {
            continue;
        };
        let path = match &access {
            Access::Read(p) | Access::Write(p) => p,
        };
        if (chdir && !path.starts_with('/')) || out.contains(&access) {
            continue;
        }
        out.push(access);
    }
    out
}

/// A token of Python source, as far as finding paths needs.
#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Name(String),
    /// A string literal's value; `None` when it isn't a plain literal (an f-string, bytes, or
    /// one with escapes).
    Str(Option<String>),
    Punct(String),
    /// The end of a logical line (a newline outside brackets, or `;`).
    End,
    /// A number or anything else.
    Other,
}

fn name_at(toks: &[Tok], i: usize, name: &str) -> bool {
    matches!(toks.get(i), Some(Tok::Name(n)) if n == name)
}

fn punct_at(toks: &[Tok], i: usize, p: &str) -> bool {
    matches!(toks.get(i), Some(Tok::Punct(q)) if q == p)
}

/// Operators of more than one character, longest first.
const OPERATORS: &[&str] = &[
    "**=", "//=", ">>=", "<<=", "...", "==", "!=", "<=", ">=", ":=", "+=", "-=", "*=", "/=", "%=",
    "&=", "|=", "^=", "@=", "->", "**", "//", "<<", ">>",
];

fn tokens(src: &str) -> Vec<Tok> {
    let chars: Vec<char> = src.chars().collect();
    let mut toks = Vec::new();
    let mut depth = 0usize;
    let mut i = 0;
    let end = |toks: &mut Vec<Tok>| {
        if !matches!(toks.last(), None | Some(Tok::End)) {
            toks.push(Tok::End);
        }
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '#' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '\n' {
            if depth == 0 {
                end(&mut toks);
            }
            i += 1;
        } else if c == '\\' && chars.get(i + 1) == Some(&'\n') {
            i += 2;
        } else if c.is_whitespace() {
            i += 1;
        } else if c == '\'' || c == '"' {
            let (value, next) = string(&chars, i, "");
            toks.push(Tok::Str(value));
            i = next;
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let prefix = word.to_ascii_lowercase();
            if matches!(chars.get(i), Some('\'' | '"'))
                && matches!(
                    prefix.as_str(),
                    "r" | "u" | "b" | "f" | "rb" | "br" | "fr" | "rf"
                )
            {
                let (value, next) = string(&chars, i, &prefix);
                toks.push(Tok::Str(value));
                i = next;
            } else {
                toks.push(Tok::Name(word));
            }
        } else if c.is_ascii_digit() {
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '.') {
                i += 1;
            }
            toks.push(Tok::Other);
        } else if c == ';' && depth == 0 {
            end(&mut toks);
            i += 1;
        } else {
            let rest: String = chars[i..chars.len().min(i + 3)].iter().collect();
            let op = OPERATORS
                .iter()
                .find(|o| rest.starts_with(**o))
                .map_or_else(|| c.to_string(), |o| (*o).to_owned());
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth = depth.saturating_sub(1),
                _ => {}
            }
            i += op.chars().count();
            toks.push(Tok::Punct(op));
        }
    }
    toks
}

/// A string literal starting at its opening quote `start`: its value (see `Tok::Str`) and
/// the index after it.
fn string(chars: &[char], start: usize, prefix: &str) -> (Option<String>, usize) {
    let q = chars[start];
    let triple = chars.get(start + 1) == Some(&q) && chars.get(start + 2) == Some(&q);
    let mut i = start + if triple { 3 } else { 1 };
    let mut value = String::new();
    let mut plain = !prefix.contains('f') && !prefix.contains('b');
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' {
            plain = false;
            i += 2;
            continue;
        }
        if c == q {
            if !triple {
                return (plain.then_some(value), i + 1);
            }
            if chars.get(i + 1) == Some(&q) && chars.get(i + 2) == Some(&q) {
                return (plain.then_some(value), i + 3);
            }
        }
        if c == '\n' && !triple {
            break;
        }
        value.push(c);
        i += 1;
    }
    (None, i)
}

/// A path value, and whether it is a `Path` (so `/` joins it and it has `.write_text`).
#[derive(Clone, Debug)]
struct Val {
    path: String,
    is_path: bool,
}

/// The names bound exactly once, to a path expression, with their values.
fn bindings(toks: &[Tok]) -> HashMap<String, Val> {
    let mut once: HashMap<String, usize> = HashMap::new();
    // Simple assignments `name = …`: (name, index of the value's first token, its end).
    let mut simple: Vec<(String, usize, usize)> = Vec::new();
    let mut start = 0;
    for (i, t) in toks.iter().enumerate() {
        if *t == Tok::End || i + 1 == toks.len() {
            let end = if *t == Tok::End { i } else { i + 1 };
            assignment(toks, start, end, &mut once, &mut simple);
            start = i + 1;
        }
    }
    // Every other way to bind a name makes it ambiguous: the names from such a keyword up to
    // where its bound names end.
    let mut ambiguous: HashSet<String> = HashSet::new();
    for (i, t) in toks.iter().enumerate() {
        let Tok::Name(n) = t else {
            continue;
        };
        let stop = |j: usize| match n.as_str() {
            "for" => name_at(toks, j, "in"),
            "as" => j > i + 1,
            "lambda" => punct_at(toks, j, ":"),
            // Through the parameters' closing parenthesis (annotations hold `:`).
            "def" | "class" => {
                punct_at(toks, j, "->")
                    || punct_at(toks, j, ":") && j > 0 && punct_at(toks, j - 1, ")")
            }
            "global" | "nonlocal" | "del" => false,
            _ => true,
        };
        if matches!(
            n.as_str(),
            "for" | "as" | "lambda" | "def" | "class" | "global" | "nonlocal" | "del"
        ) {
            let mut j = i + 1;
            while j < toks.len() && toks[j] != Tok::End && !stop(j) {
                if let Tok::Name(m) = &toks[j] {
                    ambiguous.insert(m.clone());
                }
                j += 1;
            }
        } else if let Some(Tok::Punct(p)) = toks.get(i + 1)
            && p.len() >= 2
            && p.ends_with('=')
            && !matches!(p.as_str(), "==" | "!=" | "<=" | ">=")
        {
            // `x += …`, `x := …`.
            ambiguous.insert(n.clone());
        }
    }
    let mut env: HashMap<String, Val> = HashMap::new();
    for (name, from, to) in simple {
        if once.get(&name) != Some(&1) || ambiguous.contains(&name) {
            continue;
        }
        if let Some((val, next)) = expr(toks, from, &env)
            && next == to
            && valid(&val.path)
        {
            env.insert(name, val);
        }
    }
    env
}

/// Count the names one logical line `toks[start..end]` assigns, and note it when it is
/// `name = value`.
fn assignment(
    toks: &[Tok],
    start: usize,
    end: usize,
    once: &mut HashMap<String, usize>,
    simple: &mut Vec<(String, usize, usize)>,
) {
    let mut depth = 0i32;
    let mut eqs = Vec::new();
    for (i, t) in toks.iter().enumerate().take(end).skip(start) {
        if let Tok::Punct(p) = t {
            match p.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth -= 1,
                "=" if depth == 0 => eqs.push(i),
                _ => {}
            }
        }
    }
    let Some(&first) = eqs.first() else {
        return;
    };
    // Every name in every target is bound (`a, b = …`, `x[i] = …` count `x` and `i`).
    let last = *eqs.last().unwrap_or(&first);
    for i in start..last {
        if let Tok::Name(n) = &toks[i]
            && !(i > 0 && punct_at(toks, i - 1, "."))
        {
            *once.entry(n.clone()).or_insert(0) += if eqs.len() > 1 { 2 } else { 1 };
        }
    }
    if eqs.len() == 1
        && first == start + 1
        && let Tok::Name(n) = &toks[start]
    {
        simple.push((n.clone(), first + 1, end));
    }
}

/// A path that could be a file's: not empty, and nothing a shell or Python would have
/// expanded (`$`, a backquote, `~`).
fn valid(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('~')
        && !path.contains(['$', '`', '\n', '\0', '*', '{', '}'])
}

fn join(a: &str, b: &str) -> String {
    if b.starts_with('/') {
        b.to_owned()
    } else {
        format!("{}/{b}", a.trim_end_matches('/'))
    }
}

/// A path expression at `i`, and the index after it: an atom, then any `/ atom` while the
/// value is a `Path`.
fn expr(toks: &[Tok], i: usize, env: &HashMap<String, Val>) -> Option<(Val, usize)> {
    let (mut val, mut j) = atom(toks, i, env)?;
    while val.is_path && punct_at(toks, j, "/") {
        let (rhs, next) = atom(toks, j + 1, env)?;
        val = Val {
            path: join(&val.path, &rhs.path),
            is_path: true,
        };
        j = next;
    }
    Some((val, j))
}

/// A literal, a resolved name, `Path(…)`, `os.path.join(…)`, `str(…)` or `(…)`.
fn atom(toks: &[Tok], i: usize, env: &HashMap<String, Val>) -> Option<(Val, usize)> {
    match toks.get(i)? {
        Tok::Str(Some(s)) => Some((
            Val {
                path: s.clone(),
                is_path: false,
            },
            i + 1,
        )),
        Tok::Punct(p) if p == "(" => {
            let (val, j) = expr(toks, i + 1, env)?;
            punct_at(toks, j, ")").then_some((val, j + 1))
        }
        Tok::Name(n) => {
            let path_class = |k: usize| {
                matches!(toks.get(k), Some(Tok::Name(c)) if matches!(c.as_str(), "Path" | "PurePath" | "PosixPath"))
                    && punct_at(toks, k + 1, "(")
            };
            let call_of = |k: usize, is_path: bool| {
                let (val, j) = expr(toks, k, env)?;
                punct_at(toks, j, ")").then_some((
                    Val {
                        path: val.path,
                        is_path,
                    },
                    j + 1,
                ))
            };
            if path_class(i) {
                return call_of(i + 2, true);
            }
            if n == "pathlib" && punct_at(toks, i + 1, ".") && path_class(i + 2) {
                return call_of(i + 4, true);
            }
            if n == "str" && punct_at(toks, i + 1, "(") {
                return call_of(i + 2, false);
            }
            if n == "os"
                && punct_at(toks, i + 1, ".")
                && name_at(toks, i + 2, "path")
                && punct_at(toks, i + 3, ".")
                && name_at(toks, i + 4, "join")
                && punct_at(toks, i + 5, "(")
            {
                let mut j = i + 6;
                let mut path = String::new();
                loop {
                    let (part, next) = expr(toks, j, env)?;
                    path = if path.is_empty() {
                        part.path
                    } else {
                        join(&path, &part.path)
                    };
                    if punct_at(toks, next, ",") {
                        j = next + 1;
                    } else if punct_at(toks, next, ")") {
                        return Some((
                            Val {
                                path,
                                is_path: false,
                            },
                            next + 1,
                        ));
                    } else {
                        return None;
                    }
                }
            }
            env.get(n).map(|v| (v.clone(), i + 1))
        }
        _ => None,
    }
}

/// The arguments of a call whose `(` is at `open`: each argument's keyword, if any, and its
/// token range. `None` when the call doesn't close.
#[allow(clippy::type_complexity)]
fn arguments(toks: &[Tok], open: usize) -> Option<Vec<(Option<&str>, usize, usize)>> {
    let mut args = Vec::new();
    let mut depth = 0i32;
    let mut start = open + 1;
    for (i, t) in toks.iter().enumerate().skip(open + 1) {
        match t {
            Tok::Punct(p) if matches!(p.as_str(), "(" | "[" | "{") => depth += 1,
            Tok::Punct(p) if matches!(p.as_str(), ")" | "]" | "}") => {
                if depth == 0 {
                    if i > start {
                        args.push(argument(toks, start, i));
                    }
                    return Some(args);
                }
                depth -= 1;
            }
            Tok::Punct(p) if p == "," && depth == 0 => {
                args.push(argument(toks, start, i));
                start = i + 1;
            }
            Tok::End => return None,
            _ => {}
        }
    }
    None
}

fn argument(toks: &[Tok], start: usize, end: usize) -> (Option<&str>, usize, usize) {
    match (toks.get(start), toks.get(start + 1)) {
        (Some(Tok::Name(k)), Some(Tok::Punct(p))) if p == "=" && start + 1 < end => {
            (Some(k.as_str()), start + 2, end)
        }
        _ => (None, start, end),
    }
}

/// Whether a literal mode writes (`Some(true)`), only reads (`Some(false)`), or isn't one.
fn mode_writes(toks: &[Tok], range: Option<(usize, usize)>) -> Option<bool> {
    let Some((start, end)) = range else {
        return Some(false);
    };
    match toks.get(start) {
        Some(Tok::Str(Some(m))) if end == start + 1 => {
            if m.contains(['w', 'a', 'x', '+']) {
                Some(true)
            } else if !m.is_empty() && m.chars().all(|c| matches!(c, 'r' | 'b' | 't' | 'U')) {
                Some(false)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// The mode argument of an `open` call, if it has one: the positional one at `position`, or
/// `mode=`.
fn mode_range(args: &[(Option<&str>, usize, usize)], position: usize) -> Option<(usize, usize)> {
    args.iter()
        .filter(|(keyword, ..)| keyword.is_none())
        .nth(position)
        .or_else(|| args.iter().find(|(keyword, ..)| *keyword == Some("mode")))
        .map(|&(_, start, end)| (start, end))
}

fn access(path: String, writes: bool) -> Option<Access> {
    if !valid(&path) {
        return None;
    }
    Some(if writes {
        Access::Write(path)
    } else {
        Access::Read(path)
    })
}

/// `open(p, mode)`, `io.open(…)` or `codecs.open(…)` at `i`.
fn open_call(toks: &[Tok], i: usize, env: &HashMap<String, Val>) -> Option<Access> {
    let paren = if name_at(toks, i, "open") {
        i + 1
    } else if (name_at(toks, i, "io") || name_at(toks, i, "codecs"))
        && punct_at(toks, i + 1, ".")
        && name_at(toks, i + 2, "open")
    {
        i + 3
    } else {
        return None;
    };
    if !punct_at(toks, paren, "(") {
        return None;
    }
    let args = arguments(toks, paren)?;
    let &(None, start, end) = args.first()? else {
        return None;
    };
    let (val, next) = expr(toks, start, env)?;
    if next != end {
        return None;
    }
    let writes = mode_writes(toks, mode_range(&args, 1))?;
    access(val.path, writes)
}

/// `p.write_text(…)`, `.write_bytes`, `.read_text`, `.read_bytes` or `.open(mode)` on a
/// `Path` at `i`.
fn path_method(toks: &[Tok], i: usize, env: &HashMap<String, Val>) -> Option<Access> {
    let (val, j) = atom(toks, i, env)?;
    if !val.is_path || !punct_at(toks, j, ".") || !punct_at(toks, j + 2, "(") {
        return None;
    }
    let Some(Tok::Name(method)) = toks.get(j + 1) else {
        return None;
    };
    let writes = match method.as_str() {
        "write_text" | "write_bytes" => true,
        "read_text" | "read_bytes" => false,
        "open" => {
            let args = arguments(toks, j + 2)?;
            mode_writes(toks, mode_range(&args, 0))?
        }
        _ => return None,
    };
    access(val.path, writes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(p: &str) -> Access {
        Access::Write(p.into())
    }
    fn r(p: &str) -> Access {
        Access::Read(p.into())
    }

    #[test]
    fn read_modify_write() {
        let script = "import re\n\
            p = 'src/a.rs'\n\
            s = open(p).read()\n\
            s = s.replace('x', 'y')\n\
            open(p, 'w').write(s)\n";
        assert_eq!(accesses(script), [r("src/a.rs"), w("src/a.rs")]);
    }

    #[test]
    fn pathlib() {
        let script = "from pathlib import Path\n\
            p = Path(\"docs/x.md\")\n\
            t = p.read_text()\n\
            p.write_text(t.replace('a', 'b'))\n\
            Path('b.toml').write_bytes(b'')\n\
            base = Path('/r/repo')\n\
            (base / 'src' / 'c.rs').write_text('')\n\
            q = pathlib.Path(os.path.join('d', 'e.txt'))\n\
            with q.open('a') as f: pass\n";
        assert_eq!(
            accesses(script),
            [
                r("docs/x.md"),
                w("docs/x.md"),
                w("b.toml"),
                w("/r/repo/src/c.rs"),
                w("d/e.txt")
            ]
        );
    }

    #[test]
    fn modes() {
        let script = "open('a', mode='w')\nopen('b', 'rb')\nopen('c', 'r+')\n\
            open('d', encoding='utf-8')\nopen('e', 'x')\nio.open('f', 'a')\nopen('g', m)\n";
        assert_eq!(
            accesses(script),
            [w("a"), r("b"), w("c"), r("d"), w("e"), w("f")]
        );
    }

    #[test]
    fn unresolved_paths_are_skipped() {
        let script = "for f in ['a.rs', 'b.rs']:\n    open(f, 'w')\n\
            p = 'x.rs'\np = 'y.rs'\nopen(p, 'w')\n\
            def g(q: str, path: str) -> None:\n    open(path, 'w')\npath = 'z.rs'\n\
            open(f'{d}/a.rs', 'w')\nopen('a' + s, 'w')\nopen(sys.argv[1])\n\
            os.open('k', os.O_RDONLY)\ngzip.open('l.gz', 'w')\n\
            n = 'n.rs'.strip()\nopen(n, 'w')\n\
            with open('o.rs') as fh, open('o2', 'w') as fh: pass\n\
            open('$HOME/a', 'w')\nopen('a\\\\b', 'w')\n";
        // Only the plain literal opens survive.
        assert_eq!(accesses(script), [r("o.rs"), w("o2")]);
    }

    #[test]
    fn strings_comments_and_chdir() {
        let script = "# open('a', 'w')\n\
            s = '''open('b', 'w')'''\n\
            print(\"open('c', 'w')\")\n\
            open('/abs/d', 'w')\nos.chdir('x')\nopen('rel', 'w')\n";
        assert_eq!(accesses(script), [w("/abs/d")]);
    }

    #[test]
    fn methods_need_a_path() {
        // A string has no write_text, and other receivers are unknown.
        let script = "'a'.write_text('')\nself.p.write_text('')\n\
            Path('a').parent.write_text('')\nx = Path('b')\nx.unlink()\n";
        assert!(accesses(script).is_empty());
    }
}
