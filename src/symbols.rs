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

/// The identifiers in `text`, in order, repeats included. Strings and comments are left out:
/// quoted strings, Python's triple-quoted ones, and template literals, whose `${…}` expressions
/// are code again (nested templates included); `//`, `/* */`, and `#` in Python.
pub fn identifiers(language: Language, text: &str) -> Vec<String> {
    let kw = keywords(language);
    let python = language.family() == Language::Python;
    let rust = language.family() == Language::Rust;
    let mut out = Vec::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut Vec<String>| {
        if !word.is_empty() {
            let w = std::mem::take(word);
            if !w.starts_with(|c: char| c.is_ascii_digit())
                && !kw.contains(&w.as_str())
                && !COMMON.contains(&w.as_str())
            {
                out.push(w);
            }
        }
    };
    // Where the scan is: code (the bottom), inside a template literal, or in a template's
    // `${…}` expression, which is code holding its own brace depth.
    enum At {
        Template,
        Expr(u32),
    }
    let chars: Vec<char> = text.chars().collect();
    let mut stack: Vec<At> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if let Some(At::Template) = stack.last() {
            match c {
                '\\' => i += 2,
                '`' => {
                    stack.pop();
                    i += 1;
                }
                '$' if next == Some('{') => {
                    stack.push(At::Expr(0));
                    i += 2;
                }
                _ => i += 1,
            }
            continue;
        }
        // In code.
        if (python && c == '#') || (!python && c == '/' && next == Some('/')) {
            flush(&mut word, &mut out);
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if !python && c == '/' && next == Some('*') {
            flush(&mut word, &mut out);
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        if c == '`' && !python && !rust {
            flush(&mut word, &mut out);
            stack.push(At::Template);
            i += 1;
            continue;
        }
        if let Some(At::Expr(depth)) = stack.last_mut() {
            if c == '{' {
                *depth += 1;
            } else if c == '}' {
                if *depth == 0 {
                    flush(&mut word, &mut out);
                    stack.pop();
                    i += 1;
                    continue;
                }
                *depth -= 1;
            }
        }
        if c == '"' || c == '\'' {
            flush(&mut word, &mut out);
            // A Rust lifetime ('a) isn't a string: no closing quote right after one char.
            if rust && c == '\'' && chars.get(i + 2) != Some(&'\'') && next != Some('\\') {
                i += 1;
                continue;
            }
            let triple = python && next == Some(c) && chars.get(i + 2) == Some(&c);
            i += if triple { 3 } else { 1 };
            while i < chars.len() {
                let d = chars[i];
                if d == '\\' {
                    i += 2;
                    continue;
                }
                if triple {
                    if d == c && chars.get(i + 1) == Some(&c) && chars.get(i + 2) == Some(&c) {
                        i += 3;
                        break;
                    }
                } else if d == c || d == '\n' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
        }
        i += 1;
    }
    flush(&mut word, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
