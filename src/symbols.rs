//! Identifiers in source text, for measures of how many distinct names a change or a file
//! involves. A plain scan, not a parse: it reads changed lines, which aren't whole programs.
//! Comments, string literals and the language's keywords are left out.

use crate::lang::Language;

const COMMON: &[&str] = &[
    "true", "false", "null", "nil", "None", "True", "False", "self", "Self", "this",
];

fn keywords(language: Language) -> &'static [&'static str] {
    match language.family() {
        Language::Python => &[
            "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
            "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in",
            "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
            "with", "yield", "cls",
        ],
        Language::Rust => &[
            "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
            "extern", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
            "mut", "pub", "ref", "return", "static", "struct", "super", "trait", "type", "unsafe",
            "use", "where", "while",
        ],
        Language::Go => &[
            "break",
            "case",
            "chan",
            "const",
            "continue",
            "default",
            "defer",
            "else",
            "fallthrough",
            "for",
            "func",
            "go",
            "goto",
            "if",
            "import",
            "interface",
            "map",
            "package",
            "range",
            "return",
            "select",
            "struct",
            "switch",
            "type",
            "var",
        ],
        _ => &[
            "async",
            "await",
            "break",
            "case",
            "catch",
            "class",
            "const",
            "continue",
            "default",
            "delete",
            "do",
            "else",
            "export",
            "extends",
            "finally",
            "for",
            "from",
            "function",
            "if",
            "import",
            "in",
            "instanceof",
            "interface",
            "let",
            "new",
            "of",
            "return",
            "static",
            "super",
            "switch",
            "throw",
            "try",
            "type",
            "typeof",
            "var",
            "void",
            "while",
            "yield",
            "undefined",
        ],
    }
}

/// The words of `text`, lowercased, in order: split at everything that isn't a letter or
/// digit and at `camelCase` humps (`snake_case` and `camelCase` both give their words). Not
/// `identifiers`: this reads prose, a comment or a line of code alike, with nothing skipped.
pub fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut prev_lower = false;
    let flush = |word: &mut String, out: &mut Vec<String>| {
        if !word.is_empty() {
            out.push(std::mem::take(word).to_lowercase());
        }
    };
    for c in text.chars() {
        if c.is_alphanumeric() {
            if c.is_uppercase() && prev_lower {
                flush(&mut word, &mut out);
            }
            word.push(c);
            prev_lower = c.is_lowercase();
        } else {
            flush(&mut word, &mut out);
            prev_lower = false;
        }
    }
    flush(&mut word, &mut out);
    out
}

/// The identifiers in `text`, in order, repeats included. Strings and comments are left out:
/// quoted strings, Python's triple-quoted ones, and template literals, whose `${…}` expressions
/// are code again (nested templates included); `//`, `/* */`, and `#` in Python.
pub fn identifiers(language: Language, text: &str) -> Vec<String> {
    let mut s = Scan {
        chars: text.chars().collect(),
        i: 0,
        python: language.family() == Language::Python,
        rust: language.family() == Language::Rust,
        keywords: keywords(language),
        word: String::new(),
        out: Vec::new(),
        stack: Vec::new(),
    };
    while s.i < s.chars.len() {
        if matches!(s.stack.last(), Some(At::Template)) {
            s.template();
        } else {
            s.code();
        }
    }
    s.flush();
    s.out
}

/// Where a scan is besides code: inside a template literal, or in a template's `${…}`
/// expression, which is code holding its own brace depth.
enum At {
    Template,
    Expr(u32),
}

struct Scan {
    chars: Vec<char>,
    i: usize,
    python: bool,
    rust: bool,
    keywords: &'static [&'static str],
    word: String,
    out: Vec<String>,
    stack: Vec<At>,
}

impl Scan {
    fn at(&self, k: usize) -> Option<char> {
        self.chars.get(self.i + k).copied()
    }

    /// End the word being read, keeping it if it is a name.
    fn flush(&mut self) {
        let w = std::mem::take(&mut self.word);
        let name = !w.is_empty()
            && !w.starts_with(|c: char| c.is_ascii_digit())
            && !self.keywords.contains(&w.as_str())
            && !COMMON.contains(&w.as_str());
        if name {
            self.out.push(w);
        }
    }

    /// One step inside a template literal: its text is skipped, `${` opens code.
    fn template(&mut self) {
        match (self.at(0), self.at(1)) {
            (Some('\\'), _) => self.i += 2,
            (Some('`'), _) => {
                self.stack.pop();
                self.i += 1;
            }
            (Some('$'), Some('{')) => {
                self.stack.push(At::Expr(0));
                self.i += 2;
            }
            _ => self.i += 1,
        }
    }

    /// One step in code.
    fn code(&mut self) {
        let (c, next) = (self.chars[self.i], self.at(1));
        if self.comment(c, next) || self.brace(c) {
            return;
        }
        if c == '`' && !self.python && !self.rust {
            self.flush();
            self.stack.push(At::Template);
            self.i += 1;
        } else if c == '"' || c == '\'' {
            self.flush();
            self.quoted(c, next);
        } else if c.is_alphanumeric() || c == '_' {
            self.word.push(c);
            self.i += 1;
        } else {
            self.flush();
            self.i += 1;
        }
    }

    /// Skip a comment starting here, if one does.
    fn comment(&mut self, c: char, next: Option<char>) -> bool {
        let line = (self.python && c == '#') || (!self.python && c == '/' && next == Some('/'));
        let block = !self.python && c == '/' && next == Some('*');
        if !line && !block {
            return false;
        }
        self.flush();
        if line {
            while self.at(0).is_some_and(|d| d != '\n') {
                self.i += 1;
            }
        } else {
            self.i += 2;
            while self.at(1).is_some() && !(self.at(0) == Some('*') && self.at(1) == Some('/')) {
                self.i += 1;
            }
            self.i += 2;
        }
        true
    }

    /// Track braces in a template's `${…}`: its closing brace returns to the template.
    fn brace(&mut self, c: char) -> bool {
        let Some(At::Expr(depth)) = self.stack.last_mut() else {
            return false;
        };
        match c {
            '{' => *depth += 1,
            '}' if *depth == 0 => {
                self.stack.pop();
                self.flush();
                self.i += 1;
                return true;
            }
            '}' => *depth -= 1,
            _ => {}
        }
        false
    }

    /// Skip a quoted string starting here (Python's triple quotes may span lines; others end at
    /// the line). A Rust lifetime ('a) isn't a string.
    fn quoted(&mut self, c: char, next: Option<char>) {
        if self.rust && c == '\'' && self.at(2) != Some('\'') && next != Some('\\') {
            self.i += 1;
            return;
        }
        let triple = self.python && next == Some(c) && self.at(2) == Some(c);
        self.i += if triple { 3 } else { 1 };
        while let Some(d) = self.at(0) {
            if d == '\\' {
                self.i += 2;
            } else if triple && d == c && self.at(1) == Some(c) && self.at(2) == Some(c) {
                self.i += 3;
                return;
            } else if !triple && (d == c || d == '\n') {
                self.i += 1;
                return;
            } else {
                self.i += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_split_snake_and_camel_case() {
        assert_eq!(
            words("read_file x y: countUsers() // not this"),
            ["read", "file", "x", "y", "count", "users", "not", "this"]
        );
        assert_eq!(words("HTTPResponse"), ["httpresponse"]);
        assert_eq!(words("MAX_RETRIES=3"), ["max", "retries", "3"]);
        assert_eq!(words("  "), Vec::<String>::new());
    }

    #[test]
    fn names_without_keywords_strings_or_comments() {
        let ids = identifiers(
            Language::Python,
            "def f(x):\n    return g(x, \"y z\")  # h\n",
        );
        assert_eq!(ids, ["f", "x", "g", "x"]);
        let ids = identifiers(Language::Rust, "let n = items.len(); // count\n");
        assert_eq!(ids, ["n", "items", "len"]);
        // Multi-line strings and block comments.
        let ids = identifiers(
            Language::JavaScript,
            "x = `Every\nNo ${y}\nMiB`; /* a\nb */ z\n",
        );
        assert_eq!(ids, ["x", "y", "z"]);
        // Templates nest inside a template's expressions.
        let ids = identifiers(
            Language::JavaScript,
            "h`<p>${f(xs, x => h`<i>No ${x.name}</i>`)}</p>Every` + k\n",
        );
        assert_eq!(ids, ["h", "f", "xs", "x", "h", "x", "name", "k"]);
        let ids = identifiers(Language::Python, "d = \"\"\"Doc\nmore\"\"\"\ne = 1\n");
        assert_eq!(ids, ["d", "e"]);
        // A Rust lifetime isn't a string.
        let ids = identifiers(Language::Rust, "fn f<'a>(x: &'a str) {}\n");
        assert_eq!(ids, ["f", "a", "x", "a", "str"]);
    }
}
