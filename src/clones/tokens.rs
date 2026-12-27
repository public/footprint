//! A function's body as a sequence of token ids, normalised so that a copy with other local
//! names and other literals reads the same.
//!
//! Kept: keywords and punctuation, called names (functions, methods, macros), public fields
//! (after a dot, not starting with `_`), type and class names, and names that start with an
//! upper-case letter (constants). Blanked to one symbol: every other identifier (locals,
//! parameters) and every string, number and character literal. Research note 32 found that
//! blanking every name makes functions of one shape look alike (20% of all pairs in a clean
//! app); keeping those names left 0.6%.
//!
//! A token is a `u32` (a hash of its text, or of its kind), with the row it is on relative to
//! the function's first line, so that an index of many files stays compact.

use big_code_analysis::tree_sitter::Node;

use crate::lang::Language;

/// One function's normalised tokens.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct FnTokens {
    /// Which of the file's functions (`FileMetrics::functions`).
    pub function: usize,
    pub ids: Vec<u32>,
    /// The line of each token, counted from the function's first line (saturating).
    pub rows: Vec<u16>,
    /// The function's repeated-rule candidates (`crate::repeats`), when they were collected.
    pub subs: Vec<crate::repeats::subtrees::Sub>,
}

/// A kept name's id has this bit set; no other token's does.
pub const NAMED: u32 = 1 << 31;

/// The ids of blanked names, literals and the punctuation that only holds data together
/// (`, : ; { } [ ] ( )`) have this bit set: a function that is mostly such tokens is a table,
/// not logic.
pub const DATA: u32 = 1 << 30;

/// The id of the symbol that stands for every blanked name.
pub const BLANK_NAME: u32 = DATA | 1;
/// The id of the symbol that stands for every literal.
pub const LITERAL: u32 = DATA | 2;

fn hash(text: &[u8], salt: u8) -> u32 {
    // FNV-1a; ids 0 to 15 are reserved.
    let mut h: u32 = 0x811c_9dc5 ^ u32::from(salt);
    for &b in text {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    (h & !(NAMED | DATA)).max(16)
}

pub fn literal_kind(language: Language, kind: &str) -> bool {
    match language {
        Language::Rust => matches!(
            kind,
            "string_literal"
                | "raw_string_literal"
                | "char_literal"
                | "integer_literal"
                | "float_literal"
                | "byte_string_literal"
        ),
        Language::Python => matches!(kind, "string" | "concatenated_string" | "integer" | "float"),
        Language::TypeScript | Language::JavaScript => {
            matches!(kind, "string" | "template_string" | "number" | "regex")
        }
        Language::Go => matches!(
            kind,
            "interpreted_string_literal"
                | "raw_string_literal"
                | "rune_literal"
                | "int_literal"
                | "float_literal"
                | "imaginary_literal"
        ),
    }
}

fn is_identifier(kind: &str) -> bool {
    matches!(
        kind,
        "identifier"
            | "field_identifier"
            | "property_identifier"
            | "type_identifier"
            | "shorthand_property_identifier"
            | "shorthand_property_identifier_pattern"
            | "private_property_identifier"
            | "statement_identifier"
            | "label_identifier"
    )
}

/// Whether `node` (an identifier) is a name worth keeping.
fn keep_name(node: Node<'_>, text: &str) -> bool {
    if node.kind() == "type_identifier" || text.chars().next().is_some_and(char::is_uppercase) {
        return true;
    }
    let Some(parent) = node.parent() else {
        return false;
    };
    // A called name: `f(x)`, `Path::f(x)`, `m!(..)`.
    let callee = |n: Node<'_>| {
        n.parent().is_some_and(|p| {
            ["function", "macro"]
                .iter()
                .any(|f| p.child_by_field_name(f) == Some(n))
        })
    };
    if callee(node) {
        return true;
    }
    // A field or method after a dot or a path: `a.b`, `a.m(x)`, `Type::m(x)`.
    let member = ["attribute", "field", "property", "name"]
        .iter()
        .any(|f| parent.child_by_field_name(f) == Some(node))
        && matches!(
            parent.kind(),
            "attribute"
                | "field_expression"
                | "member_expression"
                | "selector_expression"
                | "scoped_identifier"
                | "scoped_type_identifier"
                | "field_access"
        );
    if !member {
        return false;
    }
    callee(parent) || !text.starts_with('_')
}

/// The function `node`'s tokens, for the function at index `function` of its file. The
/// signature is left out (its names and parameters are what a copy changes first), and so are
/// comments and a Python docstring.
pub fn tokens(language: Language, node: Node<'_>, code: &[u8], function: usize) -> FnTokens {
    tokens_with(language, node, code, function, false)
}

/// `tokens`, with each literal's text kept in its id when `keep_literals` (one token for each
/// token of the blanked form, so the two line up): for telling an edited number from none.
pub fn tokens_with(
    language: Language,
    node: Node<'_>,
    code: &[u8],
    function: usize,
    keep_literals: bool,
) -> FnTokens {
    let body = node.child_by_field_name("body").unwrap_or(node);
    let first_row = node.start_position().row;
    let docstring = (language == Language::Python)
        .then(|| body.named_child(0))
        .flatten()
        .filter(|f| {
            f.kind() == "expression_statement"
                && f.named_child_count() == 1
                && f.named_child(0).is_some_and(|s| s.kind() == "string")
        });
    let mut out = FnTokens {
        function,
        ..Default::default()
    };
    let mut stack = vec![body];
    while let Some(n) = stack.pop() {
        let kind = n.kind();
        if docstring == Some(n) || kind.contains("comment") {
            continue;
        }
        if literal_kind(language, kind) {
            let id = if keep_literals {
                hash(&code[n.byte_range()], 3) | DATA
            } else {
                LITERAL
            };
            push(&mut out, id, n, first_row);
        } else if n.child_count() == 0 {
            if n.is_missing() {
                continue;
            }
            let id = if is_identifier(kind) {
                let text = n.utf8_text(code).unwrap_or("");
                if keep_name(n, text) {
                    hash(text.as_bytes(), 1) | NAMED
                } else {
                    BLANK_NAME
                }
            } else if matches!(
                kind,
                "string_content" | "escape_sequence" | "string_fragment"
            ) {
                LITERAL
            } else if matches!(kind, "," | ":" | ";" | "{" | "}" | "[" | "]" | "(" | ")") {
                hash(kind.as_bytes(), 2) | DATA
            } else {
                hash(kind.as_bytes(), 2)
            };
            push(&mut out, id, n, first_row);
        } else {
            let mut cursor = n.walk();
            let kids: Vec<_> = n.children(&mut cursor).collect();
            stack.extend(kids.into_iter().rev());
        }
    }
    out
}

/// Node kinds that are a function: what the clone detector compares.
pub fn is_function(language: Language, kind: &str) -> bool {
    match language {
        Language::Rust => matches!(kind, "function_item" | "closure_expression"),
        Language::Python => matches!(kind, "function_definition" | "lambda"),
        Language::TypeScript | Language::JavaScript => matches!(
            kind,
            "function_declaration"
                | "function_expression"
                | "function"
                | "arrow_function"
                | "method_definition"
                | "generator_function_declaration"
                | "generator_function"
                | "class_static_block"
        ),
        Language::Go => matches!(
            kind,
            "function_declaration" | "method_declaration" | "func_literal"
        ),
    }
}

/// Functions shorter than this (in bytes) can't hold [`super::MIN_TOKENS`] tokens: a token
/// takes at least one byte.
const MIN_BYTES: usize = super::MIN_TOKENS;

/// The pass that tokenises every function in the combined walk of a file, in document order
/// (an outer function before the ones inside it). Each result is keyed by the function's first
/// and last row (0-based), which is how the file's function list finds it (`FnTokens::function`
/// is set then); a function too short to compare has an empty one.
pub struct Tokenise<'a> {
    language: Language,
    code: &'a [u8],
    out: Vec<((usize, usize), FnTokens)>,
    /// Where the functions being walked are in `out`, innermost last.
    open: Vec<usize>,
    paths: crate::repeats::subtrees::Paths,
    keep_literals: bool,
}

impl<'a> Tokenise<'a> {
    pub fn new(language: Language, code: &'a [u8]) -> Self {
        Tokenise {
            keep_literals: false,
            language,
            code,
            out: Vec::new(),
            open: Vec::new(),
            paths: crate::repeats::paths(),
        }
    }

    /// Keep each literal's text in its token (see [`tokens_with`]).
    pub fn keeping_literals(mut self) -> Self {
        self.keep_literals = true;
        self
    }

    pub fn finish(self) -> Vec<((usize, usize), FnTokens)> {
        self.out
    }
}

impl Tokenise<'_> {
    fn is_fn(&self, n: Node<'_>) -> bool {
        n.is_named() && is_function(self.language, n.kind()) && n.kind() != "lambda"
    }

    /// The candidate subtrees of the expression that starts at `at`, if it is the outermost of
    /// its run, go to the innermost function it is in.
    fn repeats(&mut self, at: &crate::passes::At<'_>) {
        let Some(&slot) = self.open.last() else {
            return;
        };
        let mut ex = crate::repeats::subtrees::Extract {
            language: self.language,
            code: self.code,
            paths: self.paths,
            out: Vec::new(),
        };
        if !ex.is_expression(at.node) || at.parent.is_some_and(|p| ex.is_expression(p)) {
            return;
        }
        ex.candidates(at.node);
        self.out[slot].1.subs.append(&mut ex.out);
    }
}

impl<'t> crate::passes::Visitor<'t> for Tokenise<'_> {
    fn wants_exit(&self) -> bool {
        true
    }

    fn exit(&mut self, node: Node<'t>) {
        if self.is_fn(node) {
            self.open.pop();
        }
    }

    fn enter(&mut self, at: &crate::passes::At<'t>) -> bool {
        let n = at.node;
        if !self.is_fn(n) {
            self.repeats(at);
            return true;
        }
        // A Python lambda has no function of its own in the file's list; its tokens are read as
        // part of the function it is in.
        // (`function` the keyword is a node of kind "function" too, but an unnamed one.)
        if n.is_named() && is_function(self.language, n.kind()) && n.kind() != "lambda" {
            let mut t = FnTokens::default();
            if n.byte_range().len() >= MIN_BYTES {
                t = tokens_with(self.language, n, self.code, 0, self.keep_literals);
                if t.ids.len() < super::MIN_TOKENS {
                    t = FnTokens::default();
                }
            }
            // One entry for every function, in document order, empty when it is too short: the
            // file's function list is matched to them by position among the functions that
            // start and end on the same rows.
            self.open.push(self.out.len());
            self.out
                .push(((n.start_position().row, n.end_position().row), t));
        }
        // A function inside a function is read as part of the outer one and as its own.
        true
    }
}

fn push(out: &mut FnTokens, id: u32, n: Node<'_>, first_row: usize) {
    out.ids.push(id);
    let row = n.start_position().row.saturating_sub(first_row);
    out.rows.push(row.min(usize::from(u16::MAX)) as u16);
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use big_code_analysis::tree_sitter::Parser;

    use super::*;

    /// The tokens of the first function-like node of `code` in `path`'s language.
    fn of(path: &str, code: &str) -> FnTokens {
        let (language, grammar) = Language::of(Path::new(path)).unwrap();
        let mut parser = Parser::new();
        parser
            .set_language(&grammar.tree_sitter_language().unwrap())
            .unwrap();
        let tree = parser.parse(code, None).unwrap();
        let root = tree.root_node();
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            if n.is_named() && is_function(language, n.kind()) {
                return tokens(language, n, code.as_bytes(), 0);
            }
            let mut c = n.walk();
            let kids: Vec<_> = n.children(&mut c).collect();
            stack.extend(kids.into_iter().rev());
        }
        panic!("no function in {code}");
    }

    #[test]
    fn renamed_locals_and_literals_read_the_same() {
        let a = of(
            "a.py",
            "def f(x, y):\n    total = x + 1\n    for i in y:\n        total += g(i, 'a')\n    return total\n",
        );
        let b = of(
            "a.py",
            "def h(p, q):\n    s = p + 99\n    for k in q:\n        s += g(k, 'zzz')\n    return s\n",
        );
        assert_eq!(a.ids, b.ids);
        assert!(a.ids.len() > 15);
    }

    #[test]
    fn called_names_and_public_fields_are_kept() {
        let a = of("a.py", "def f(x):\n    return x.open(1) + x.size\n");
        let b = of("a.py", "def f(x):\n    return x.close(1) + x.size\n");
        let c = of("a.py", "def f(x):\n    return x.open(1) + x.length\n");
        let d = of("a.py", "def f(x):\n    return x.open(1) + x._size\n");
        let e = of("a.py", "def f(x):\n    return x.open(1) + x._other\n");
        assert_ne!(a.ids, b.ids);
        assert_ne!(a.ids, c.ids);
        assert_ne!(a.ids, d.ids);
        assert_eq!(d.ids, e.ids);
    }

    #[test]
    fn docstring_and_comments_are_left_out() {
        let a = of(
            "a.py",
            "def f(x):\n    \"\"\"Doc.\"\"\"\n    # c\n    return x\n",
        );
        let b = of("a.py", "def f(x):\n    return x\n");
        assert_eq!(a.ids, b.ids);
    }

    #[test]
    fn rows_count_from_the_first_line() {
        let a = of("a.rs", "fn f() {\n    a();\n\n    b();\n}\n");
        assert_eq!(*a.rows.first().unwrap(), 0);
        assert_eq!(*a.rows.last().unwrap(), 4);
    }
}
