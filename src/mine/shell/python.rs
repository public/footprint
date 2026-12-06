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
//! control flow). A loop variable bound by nothing else takes each item in turn when it
//! iterates a literal list or tuple of them (`for f in ['a.py', 'b.py']:`, also in a
//! comprehension), and so do names bound from it. Anything else (f-strings, other loops,
//! function arguments, computed paths, a mode that isn't a literal) is skipped: a file named
//! here was very likely opened, one not named may still have been. After `os.chdir`,
//! relative paths are skipped too.

use std::collections::HashMap;

/// A file a script opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    Read(String),
    Write(String),
}

/// The files `script` reads and writes, in the order it names them, each once per kind.
pub fn accesses(script: &str) -> Vec<Access> {
    let toks = tokens(script);
    let counts = binding_counts(&toks);
    let chdir = (0..toks.len()).any(|i| {
        name_at(&toks, i, "os") && punct_at(&toks, i + 1, ".") && name_at(&toks, i + 2, "chdir")
    });
    let mut out: Vec<Access> = Vec::new();
    let env = bindings(&toks, &counts, HashMap::new());
    scan(&toks, &env, chdir, &mut out);
    // Once for each item of each literal loop, with its variable bound to that item.
    for (name, items) in literal_loops(&toks, &counts) {
        for item in items {
            let env = bindings(&toks, &counts, HashMap::from([(name.clone(), item)]));
            scan(&toks, &env, chdir, &mut out);
        }
    }
    out
}

/// Add the files the script opens, with names bound as `env` says, to `out`.
fn scan(toks: &[Tok], env: &HashMap<String, Val>, chdir: bool, out: &mut Vec<Access>) {
    for i in 0..toks.len() {
        if i > 0 && punct_at(toks, i - 1, ".") {
            continue;
        }
        let Some(access) = open_call(toks, i, env).or_else(|| path_method(toks, i, env)) else {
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

/// The names bound exactly once, to a path expression, with their values, starting from
/// `seed`.
fn bindings(
    toks: &[Tok],
    counts: &HashMap<String, usize>,
    seed: HashMap<String, Val>,
) -> HashMap<String, Val> {
    let mut env = seed;
    for (name, from, to) in simple_assignments(toks) {
        if counts.get(&name) != Some(&1) || env.contains_key(&name) {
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

/// The logical lines `toks[start..end]`, each ended by `Tok::End` or the script's end.
fn lines(toks: &[Tok]) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut start = 0;
    toks.iter().enumerate().filter_map(move |(i, t)| {
        let end = if *t == Tok::End {
            i
        } else if i + 1 == toks.len() {
            i + 1
        } else {
            return None;
        };
        let line = (start, end);
        start = i + 1;
        Some(line)
    })
}

/// Simple assignments `name = …`: the name, the index of the value's first token, its end.
fn simple_assignments(toks: &[Tok]) -> Vec<(String, usize, usize)> {
    lines(toks)
        .filter_map(|(start, end)| {
            let eqs = assignment_eqs(toks, start, end);
            match (eqs.as_slice(), toks.get(start)) {
                ([eq], Some(Tok::Name(n))) if *eq == start + 1 => Some((n.clone(), eq + 1, end)),
                _ => None,
            }
        })
        .collect()
}

/// How many times the script binds each name, in any way. A name bound more than once has no
/// single value.
fn binding_counts(toks: &[Tok]) -> HashMap<String, usize> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for (start, end) in lines(toks) {
        let eqs = assignment_eqs(toks, start, end);
        let Some(&last) = eqs.last() else {
            continue;
        };
        // Every name in every target is bound (`a, b = …`, `x[i] = …` count `x` and `i`).
        for i in start..last {
            if let Tok::Name(n) = &toks[i]
                && !(i > 0 && punct_at(toks, i - 1, "."))
            {
                *counts.entry(n.clone()).or_insert(0) += eqs.len();
            }
        }
    }
    for (i, t) in toks.iter().enumerate() {
        let Tok::Name(n) = t else {
            continue;
        };
        if let Some(Tok::Punct(p)) = toks.get(i + 1)
            && p.len() >= 2
            && p.ends_with('=')
            && !matches!(p.as_str(), "==" | "!=" | "<=" | ">=")
        {
            // `x += …`, `x := …`.
            *counts.entry(n.clone()).or_insert(0) += 2;
        }
        for name in keyword_bound(toks, i, n) {
            *counts.entry(name.to_owned()).or_insert(0) += 1;
        }
    }
    counts
}

/// The names a binding keyword at `i` (`for`, `as`, `def`, …) binds, up to where its bound
/// names end.
fn keyword_bound<'t>(toks: &'t [Tok], i: usize, keyword: &str) -> Vec<&'t str> {
    let stop = |j: usize| match keyword {
        "for" => name_at(toks, j, "in"),
        "as" => j > i + 1,
        "lambda" => punct_at(toks, j, ":"),
        // Through the parameters' closing parenthesis (annotations hold `:`).
        "def" | "class" => {
            punct_at(toks, j, "->") || punct_at(toks, j, ":") && j > 0 && punct_at(toks, j - 1, ")")
        }
        _ => false,
    };
    if !matches!(
        keyword,
        "for" | "as" | "lambda" | "def" | "class" | "global" | "nonlocal" | "del"
    ) {
        return Vec::new();
    }
    toks[i + 1..]
        .iter()
        .enumerate()
        .take_while(|&(k, t)| *t != Tok::End && !stop(i + 1 + k))
        .filter_map(|(_, t)| match t {
            Tok::Name(m) => Some(m.as_str()),
            _ => None,
        })
        .collect()
}

/// The `=` signs of one logical line `toks[start..end]` outside brackets.
fn assignment_eqs(toks: &[Tok], start: usize, end: usize) -> Vec<usize> {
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
    eqs
}

/// Loops `for name in [p, q]` (or `(p, q)`, or `p, q:`) whose variable nothing else binds,
/// over items that are all path expressions: the variable and the items.
fn literal_loops(toks: &[Tok], counts: &HashMap<String, usize>) -> Vec<(String, Vec<Val>)> {
    (0..toks.len())
        .filter_map(|i| {
            let Some(Tok::Name(name)) = toks.get(i + 1) else {
                return None;
            };
            let only_binding = counts.get(name) == Some(&1);
            (name_at(toks, i, "for") && name_at(toks, i + 2, "in") && only_binding)
                .then(|| literal_items(toks, i + 3))
                .flatten()
                .map(|items| (name.clone(), items))
        })
        .collect()
}

/// The items of a literal list or tuple of path expressions at `i`: bracketed, or bare and
/// ended by the loop's `:`.
fn literal_items(toks: &[Tok], i: usize) -> Option<Vec<Val>> {
    let (close, mut j) = if punct_at(toks, i, "[") {
        ("]", i + 1)
    } else if punct_at(toks, i, "(") {
        (")", i + 1)
    } else {
        (":", i)
    };
    let mut items = Vec::new();
    loop {
        let (val, next) = expr(toks, j, &HashMap::new())?;
        if !valid(&val.path) {
            return None;
        }
        items.push(val);
        if punct_at(toks, next, close) {
            return Some(items);
        }
        if !punct_at(toks, next, ",") {
            return None;
        }
        j = next + 1;
        if close != ":" && punct_at(toks, j, close) {
            return Some(items);
        }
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
        let script = "for f in files:\n    open(f, 'w')\n\
            for i, g in enumerate(['a.rs']):\n    open(g, 'w')\n\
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
    fn loops_over_literal_paths() {
        let script = "import pathlib\n\
            for file in ['m/a.py', 'm/b.py']:\n    path = pathlib.Path(file)\n\
            \x20   text = path.read_text()\n    path.write_text(text)\n\
            for name in ('c.rs', 'd.rs',):\n    open(os.path.join('src', name), 'w')\n\
            for t in 'e.toml', 'f.toml':\n    open(t)\n\
            [Path(x).write_text('') for x in ['g.md']]\n";
        assert_eq!(
            accesses(script),
            [
                r("m/a.py"),
                w("m/a.py"),
                r("m/b.py"),
                w("m/b.py"),
                w("src/c.rs"),
                w("src/d.rs"),
                r("e.toml"),
                r("f.toml"),
                w("g.md")
            ]
        );
    }

    #[test]
    fn loops_that_are_not_literal_are_skipped() {
        // A variable bound again, an item that isn't a path, two variables, a name iterated.
        let script = "for f in ['a.rs']:\n    open(f, 'w')\nf = 'b.rs'\n\
            for g in ['c.rs', s]:\n    open(g, 'w')\n\
            for h, k in [('d.rs', 'e.rs')]:\n    open(h, 'w')\n\
            for m in ['f.rs']:\n    pass\nfor m in ['g.rs']:\n    open(m, 'w')\n\
            for n in names:\n    open(n, 'w')\n";
        assert!(accesses(script).is_empty());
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
