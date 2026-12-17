//! Which files footprint reads, and as which language.

use std::path::Path;

use big_code_analysis::LANG;
use serde::{Deserialize, Serialize};

/// The languages footprint measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Python,
    TypeScript,
    /// Read with the TypeScript grammar (TSX, a superset of JavaScript and JSX), and resolved
    /// and linked to tests together with TypeScript: projects mix the two.
    JavaScript,
    Rust,
    Go,
}

impl Language {
    /// The language of a file, from its extension. `None` for files footprint doesn't read.
    pub fn of(path: &Path) -> Option<(Language, LANG)> {
        let ext = path.extension()?.to_str()?;
        Some(match ext {
            "py" | "pyi" => (Language::Python, LANG::Python),
            "ts" | "mts" | "cts" => (Language::TypeScript, LANG::Typescript),
            "tsx" => (Language::TypeScript, LANG::Tsx),
            "js" | "mjs" | "cjs" | "jsx" => (Language::JavaScript, LANG::Tsx),
            "rs" => (Language::Rust, LANG::Rust),
            "go" => (Language::Go, LANG::Go),
            _ => return None,
        })
    }

    /// The language whose parser, imports, resolver and test conventions it shares:
    /// JavaScript's are TypeScript's.
    pub fn family(self) -> Language {
        match self {
            Language::JavaScript => Language::TypeScript,
            other => other,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Language::Python => "python",
            Language::TypeScript => "typescript",
            Language::JavaScript => "javascript",
            Language::Rust => "rust",
            Language::Go => "go",
        }
    }

    /// Whether one line of source is comment-only: Python's `#`, or the others' `//`, `/*`,
    /// a block comment's continuation line (` * ...`, `*/`). A line of code with a trailing
    /// comment, or a Go/Rust dereference (`*ptr = 1`), isn't.
    pub fn comment_only(self, line: &str) -> bool {
        let t = line.trim();
        match self.family() {
            Language::Python => t.starts_with('#'),
            _ => {
                t.starts_with("//")
                    || t.starts_with("/*")
                    || t.starts_with("*/")
                    || t == "*"
                    || t.strip_prefix('*')
                        .is_some_and(|r| r.starts_with(char::is_whitespace))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_map_to_languages() {
        let lang = |p: &str| Language::of(Path::new(p)).map(|(l, _)| l);
        assert_eq!(lang("a/b.py"), Some(Language::Python));
        assert_eq!(lang("x.pyi"), Some(Language::Python));
        assert_eq!(lang("x.ts"), Some(Language::TypeScript));
        assert_eq!(lang("x.tsx"), Some(Language::TypeScript));
        assert_eq!(lang("x.rs"), Some(Language::Rust));
        assert_eq!(lang("x.go"), Some(Language::Go));
        assert_eq!(lang("x.js"), Some(Language::JavaScript));
        assert_eq!(lang("x.mjs"), Some(Language::JavaScript));
        assert_eq!(Language::JavaScript.family(), Language::TypeScript);
        assert_eq!(lang("x.json"), None);
        assert_eq!(lang("Makefile"), None);
    }

    #[test]
    fn comment_only_lines() {
        for l in [
            "// a note",
            "/// doc",
            "/* block",
            " * more",
            "*/",
            "  // x",
        ] {
            assert!(Language::Rust.comment_only(l), "{l}");
            assert!(Language::Go.comment_only(l), "{l}");
            assert!(Language::TypeScript.comment_only(l), "{l}");
        }
        for l in ["let x = 1; // not alone", "*ptr = 1;", "x", "", "http://x"] {
            assert!(!Language::Rust.comment_only(l), "{l}");
        }
        assert!(Language::Python.comment_only("  # a note"));
        assert!(Language::Python.comment_only("#!shebang"));
        assert!(!Language::Python.comment_only("x = 1  # not alone"));
        assert!(!Language::Python.comment_only("x = '# not a comment'"));
    }

    #[test]
    fn tsx_uses_the_tsx_grammar() {
        assert_eq!(
            Language::of(Path::new("x.tsx")).map(|(_, g)| g),
            Some(LANG::Tsx)
        );
    }
}
