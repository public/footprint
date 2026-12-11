//! Counts from a file's syntax tree of things that may make code harder for an agent to change
//! safely (research note 12): where it can panic, where it drops errors, how much concurrency
//! and time or randomness it touches, how loosely it is typed, the rules its comments state,
//! how many of its exports say what they do, and whether its name says what it holds.
//!
//! Each is a plain count over the file's code (inline test regions left out), not a judgement:
//! a `panic!` can be right. They are measured to see which, if any, predict agents' cost.

use std::path::Path;

use big_code_analysis::tree_sitter::{Node, Tree};
use serde::{Deserialize, Serialize};

use crate::imports::FileFacts;
use crate::lang::Language;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hazards {
    /// Calls that can abort: Rust's `unwrap`, `expect`, `panic!`, `unreachable!`, `todo!`,
    /// `unimplemented!`; Python's `assert`; TS/JS `throw`; Go's `panic` and `log.Fatal`.
    pub panics: u32,
    /// Errors dropped: Rust's `let _ =` and a statement ending in `.ok()`; Python's bare
    /// `except:` or an `except` whose body is only `pass`; TS/JS's empty `catch`; Go's `_ =`.
    pub swallowed: u32,
    /// Concurrency: awaits, spawns, locks, channel sends and receives, `go` statements.
    pub concurrency: u32,
    /// Clock and randomness calls without injection: `now`, `sleep`, `random`, `rand`…
    pub time_random: u32,
    /// Loose types: TS/JS `any`, Go's `interface{}` and `any`, Rust's `serde_json::Value` and
    /// `dyn Any`, Python parameters without an annotation (besides `self` and `cls`).
    pub opaque_types: u32,
    /// Names looked up at run time, which grep can't follow: Python's `getattr`, `setattr`,
    /// `hasattr`, `import_module`, `__import__`, `eval`, `exec`; Go's reflection
    /// (`ValueOf`, `TypeOf`, `MethodByName`, `FieldByName`); TS/JS `eval`, `Reflect.*` and
    /// `new Function`. Rust has no such calls.
    pub dynamic_names: u32,
    /// Distinct build or run configurations its code depends on: Rust `cfg` predicates
    /// (`#[cfg(...)]`, `cfg!(...)`, `#[cfg_attr(...)]`), Go build constraints and
    /// `Getenv`/`LookupEnv` names, Python's `os.environ`/`getenv` keys and `sys.platform`,
    /// TS/JS `process.env` names. A local build covers one combination; CI may run another.
    pub config_gates: u32,
    /// Global mutable state: Rust's `static mut`, statics holding a lock, cell, lazy value or
    /// atomic, `lazy_static!` and `thread_local!`; Python's `global` statements; TS/JS
    /// module-level `let` and `var`; Go's package-level `var`s. State a function can depend on
    /// without it showing in what the function is passed.
    pub global_state: u32,
    /// External state: calls that read or write files, use sockets or the network, query a
    /// database, or run another process. Behaviour then depends on what is outside the code.
    pub io_files: u32,
    pub io_network: u32,
    pub io_database: u32,
    pub io_process: u32,
    /// Assertions against stored output anywhere in the file, tests included: snapshot
    /// macros and matchers (`insta`'s `assert_*snapshot!`, `expect!`, `toMatchSnapshot`,
    /// `toMatchInlineSnapshot`, `snapshot.assert_match`) and golden files (`.golden`, a
    /// `golden` helper). A correct change fails them until the stored output is updated.
    pub snapshots: u32,
    /// The share of its non-blank lines whose text (trimmed, eight or more characters)
    /// occurs more than once in it: repeated match arms, boilerplate. An exact-string edit
    /// whose old text isn't unique fails and is retried with more context. `None` for a file
    /// with no such lines.
    pub repeated_lines: Option<f64>,
    /// Lines longer than 200 characters, which an agent's read window and its exact-string
    /// edits handle badly.
    pub long_lines: u32,
    /// String literals of 200 or more characters drawn from base64 or hex: embedded data.
    pub blobs: u32,
    /// It uses generated code: Rust's `include!` of a build script's output, or an import of a
    /// generated module (`_pb2`, `.pb.`, `_pb`, `generated`).
    pub uses_generated: bool,
    /// Comments stating a rule (`must`, `never`, `always`, `before calling`, `invariant`…).
    pub rule_comments: u32,
    /// Of the items it exports, the share with a doc comment (`None` without exports).
    pub documented_exports: Option<f64>,
    /// Its file name matches an item it declares (`store.rs` declaring `Store`); `None` for
    /// files named by convention (`mod.rs`, `lib.rs`, `__init__.py`, `index.ts`…).
    pub name_matches: Option<bool>,
}

/// The counts for one file's `tree`, leaving out lines in `test_regions` (1-based, inclusive).
/// Where in a file one of the rework findings' hazards is (`fp plan --where`).
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Spot {
    pub line: usize,
    /// The finding it counts toward: `swallowed_errors`, `external_io` or `config_gates`.
    pub kind: &'static str,
    /// For I/O, which: `database`, `process`, `network`, `files`; for a gate, the gate.
    pub what: String,
    /// The start of the code there, on one line.
    pub code: String,
}

/// Every place `hazards` counts a discarded error, an I/O call or a configuration gate, found
/// by running the same detector on each node alone, outside `test_regions`.
pub fn spots(
    language: Language,
    tree: &Tree,
    code: &[u8],
    test_regions: &[(usize, usize)],
) -> Vec<Spot> {
    let mut out = Vec::new();
    let mut stack = vec![(tree.root_node(), 0u32)];
    while let Some((n, depth)) = stack.pop() {
        let line = n.start_position().row + 1;
        if test_regions.iter().any(|&(a, b)| (a..=b).contains(&line)) {
            continue;
        }
        let mut h = Hazards::default();
        count(language, n, depth == 1, code, &mut h);
        let shown = || {
            let t = text(n, code).lines().next().unwrap_or("").trim();
            let mut s: String = t.chars().take(80).collect();
            if t.chars().count() > 80 {
                s.push('…');
            }
            s
        };
        if h.swallowed > 0 {
            out.push(Spot {
                line,
                kind: "swallowed_errors",
                what: String::new(),
                code: shown(),
            });
        }
        for (k, what) in [
            (h.io_database, "database"),
            (h.io_process, "process"),
            (h.io_network, "network"),
            (h.io_files, "files"),
        ] {
            if k > 0 {
                out.push(Spot {
                    line,
                    kind: "external_io",
                    what: what.into(),
                    code: shown(),
                });
            }
        }
        if let Some(g) = gate(language, n, code) {
            out.push(Spot {
                line,
                kind: "config_gates",
                what: g,
                code: shown(),
            });
        }
        let mut c = n.walk();
        stack.extend(n.children(&mut c).map(|c| (c, depth + 1)));
    }
    out.sort_by(|a, b| (a.line, a.kind).cmp(&(b.line, b.kind)));
    out
}

pub fn hazards(
    language: Language,
    tree: &Tree,
    code: &[u8],
    path: &Path,
    facts: &FileFacts,
    test_regions: &[(usize, usize)],
) -> Hazards {
    let in_tests = |n: Node<'_>| {
        let line = n.start_position().row + 1;
        test_regions.iter().any(|&(a, b)| (a..=b).contains(&line))
    };
    let mut h = Hazards::default();
    let mut gates = std::collections::BTreeSet::new();
    let mut stack = vec![(tree.root_node(), 0u32)];
    while let Some((n, depth)) = stack.pop() {
        if in_tests(n) {
            continue;
        }
        count(language, n, depth == 1, code, &mut h);
        if let Some(g) = gate(language, n, code) {
            gates.insert(g);
        }
        let mut c = n.walk();
        stack.extend(n.children(&mut c).map(|c| (c, depth + 1)));
    }
    h.config_gates = gates.len() as u32;
    h.repeated_lines = std::str::from_utf8(code).ok().and_then(|t| {
        let lines: Vec<&str> = t.lines().map(str::trim).filter(|l| l.len() >= 8).collect();
        let mut seen: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
        for l in &lines {
            *seen.entry(l).or_default() += 1;
        }
        let repeated = lines.iter().filter(|l| seen[*l] > 1).count();
        (!lines.is_empty()).then(|| repeated as f64 / lines.len() as f64)
    });
    h.snapshots = std::str::from_utf8(code).map_or(0, |t| {
        const MARKS: &[&str] = &[
            "assert_snapshot!",
            "assert_debug_snapshot!",
            "assert_yaml_snapshot!",
            "assert_json_snapshot!",
            "assert_display_snapshot!",
            "expect![",
            "toMatchSnapshot(",
            "toMatchInlineSnapshot(",
            "snapshot.assert_match(",
            "assert_match_snapshot(",
            ".golden",
            "golden(",
        ];
        MARKS.iter().map(|m| t.matches(m).count() as u32).sum()
    });
    h.documented_exports = documented(code, facts);
    h.long_lines = std::str::from_utf8(code).map_or(0, |t| {
        t.lines().filter(|l| l.chars().count() > 200).count() as u32
    });
    h.uses_generated = facts.includes_generated
        || facts.imports.iter().any(|i| {
            let m = i.module.to_lowercase();
            m.contains("_pb2")
                || m.contains(".pb.")
                || m.ends_with("_pb")
                || m.contains("generated")
        });
    h.name_matches = name_matches(path, facts);
    h
}

/// The configuration a node depends on, if it is a gate (see `Hazards::config_gates`),
/// normalised so the same gate written twice counts once.
fn gate(language: Language, n: Node<'_>, code: &[u8]) -> Option<String> {
    if !n.is_named() {
        return None;
    }
    let t = text(n, code);
    let squash = |s: &str| s.split_whitespace().collect::<String>();
    match (language, n.kind()) {
        (Language::Rust, "attribute_item" | "inner_attribute_item") => {
            let inner = t.trim_start_matches("#!").trim_start_matches('#');
            let inner = inner.trim_start_matches('[').trim_end_matches(']');
            (inner.starts_with("cfg(") || inner.starts_with("cfg_attr(")).then(|| {
                squash(
                    inner
                        .strip_prefix("cfg_attr(")
                        .map_or(inner, |r| r.split(',').next().unwrap_or(r)),
                )
            })
        }
        (Language::Rust, "macro_invocation") => t.starts_with("cfg!").then(|| squash(t)),
        (Language::Go, "comment") => t
            .strip_prefix("//go:build")
            .map(|c| format!("build:{}", squash(c))),
        (Language::Go, "call_expression") => {
            let f = n.child_by_field_name("function").map(|f| text(f, code))?;
            matches!(f, "os.Getenv" | "os.LookupEnv").then(|| {
                let arg = n
                    .child_by_field_name("arguments")
                    .map_or("", |a| text(a, code));
                format!("env:{}", squash(arg))
            })
        }
        (Language::Python, "attribute") if t == "sys.platform" => Some("sys.platform".into()),
        (Language::Python, "subscript") if t.starts_with("os.environ[") => Some(squash(t)),
        (Language::Python, "call") => {
            let f = n.child_by_field_name("function").map(|f| text(f, code))?;
            matches!(f, "os.getenv" | "os.environ.get" | "getenv").then(|| {
                let arg = n
                    .child_by_field_name("arguments")
                    .and_then(|a| a.named_child(0))
                    .map_or("", |a| text(a, code));
                format!("env:{}", squash(arg))
            })
        }
        (Language::TypeScript | Language::JavaScript, "member_expression")
            if t.starts_with("process.env.") =>
        {
            Some(squash(t))
        }
        _ => None,
    }
}

fn text<'a>(n: Node<'_>, code: &'a [u8]) -> &'a str {
    n.utf8_text(code).unwrap_or("")
}

/// The name a call calls: the last segment of its callee (`b` in `a.b()`, `a::b()`, `b!()`).
fn callee<'a>(n: Node<'_>, code: &'a [u8]) -> Option<&'a str> {
    let f = n
        .child_by_field_name("function")
        .or_else(|| n.child_by_field_name("macro"))?;
    for field in ["field", "name", "attribute", "property"] {
        if let Some(x) = f.child_by_field_name(field) {
            return Some(text(x, code));
        }
    }
    let t = text(f, code);
    Some(t.rsplit(['.', ':']).next().unwrap_or(t))
}

const RULE_WORDS: &[&str] = &[
    " must ",
    " never ",
    " always ",
    "before calling",
    "invariant",
    "only after",
    " assumes ",
    "do not call",
    "don't call",
];

/// `top`: `n` is a direct child of the file's root (passed down, as `Node::parent` searches
/// from the root on every call).
fn count(language: Language, n: Node<'_>, top: bool, code: &[u8], h: &mut Hazards) {
    // Keywords are nodes too (Python's `await` expression holds an `await` token).
    if !n.is_named() {
        return;
    }
    let kind = n.kind();
    if matches!(
        kind,
        "string_literal"
            | "raw_string_literal"
            | "string"
            | "interpreted_string_literal"
            | "template_string"
    ) {
        let t = text(n, code);
        if t.len() >= 200
            && t.trim_matches(|c| matches!(c, '"' | '\'' | '`' | 'r' | '#' | 'b'))
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '-' | '_'))
        {
            h.blobs += 1;
        }
    }
    if kind.contains("comment") {
        let t = format!(" {} ", text(n, code).to_lowercase());
        if RULE_WORDS.iter().any(|w| t.contains(w)) {
            h.rule_comments += 1;
        }
        return;
    }
    let call = matches!(kind, "call_expression" | "call" | "macro_invocation");
    let name = if call { callee(n, code) } else { None };
    let is = |names: &[&str]| name.is_some_and(|c| names.contains(&c));
    if is(&[
        "now",
        "sleep",
        "random",
        "rand",
        "thread_rng",
        "randint",
        "randrange",
        "choice",
        "uniform",
        "shuffle",
        "monotonic",
        "perf_counter",
        "Now",
        "Sleep",
        "Intn",
        "Int63",
        "Float64",
    ]) {
        h.time_random += 1;
    }
    let dynamic = match language {
        Language::Python => is(&[
            "getattr",
            "setattr",
            "hasattr",
            "delattr",
            "import_module",
            "__import__",
            "eval",
            "exec",
        ]),
        Language::Go => is(&["ValueOf", "TypeOf", "MethodByName", "FieldByName"]),
        Language::TypeScript | Language::JavaScript => {
            is(&["eval"])
                || (call
                    && n.child_by_field_name("function")
                        .is_some_and(|f| text(f, code).starts_with("Reflect.")))
                || (kind == "new_expression"
                    && n.child_by_field_name("constructor")
                        .is_some_and(|c| text(c, code) == "Function"))
        }
        Language::Rust => false,
    };
    if dynamic {
        h.dynamic_names += 1;
    }
    let global = match language {
        Language::Rust => {
            (kind == "static_item"
                && ({
                    let mut c = n.walk();
                    n.children(&mut c).any(|x| x.kind() == "mutable_specifier")
                } || n.child_by_field_name("type").is_some_and(|t| {
                    let t = text(t, code);
                    [
                        "Mutex", "RwLock", "OnceLock", "OnceCell", "Lazy", "Atomic", "RefCell",
                        "Cell<",
                    ]
                    .iter()
                    .any(|w| t.contains(w))
                })))
                || (kind == "macro_invocation"
                    && n.child_by_field_name("macro")
                        .is_some_and(|m| matches!(text(m, code), "lazy_static" | "thread_local")))
        }
        Language::Python => kind == "global_statement",
        Language::TypeScript | Language::JavaScript => {
            top && (kind == "variable_declaration"
                || (kind == "lexical_declaration" && text(n, code).starts_with("let")))
        }
        Language::Go => top && kind == "var_declaration",
    };
    if global {
        h.global_state += 1;
    }
    if matches!(kind, "call_expression" | "call" | "new_expression")
        && let Some(f) = n
            .child_by_field_name("function")
            .or_else(|| n.child_by_field_name("constructor"))
    {
        let raw = text(f, code).split_whitespace().collect::<String>();
        let last = raw.rsplit(['.', ':']).next().unwrap_or("").to_owned();
        // A chained call (`fs::read(x).unwrap()`) holds the inner call in its callee's text:
        // only its own last segment is its own.
        let path = if raw.contains('(') { last.clone() } else { raw };
        let last = last.as_str();
        match io_kind(language, &path, last) {
            Some(Io::Files) => h.io_files += 1,
            Some(Io::Network) => h.io_network += 1,
            Some(Io::Database) => h.io_database += 1,
            Some(Io::Process) => h.io_process += 1,
            None => {}
        }
    }
    match language {
        Language::Rust => {
            if is(&[
                "unwrap",
                "expect",
                "panic",
                "unreachable",
                "todo",
                "unimplemented",
            ]) {
                h.panics += 1;
            }
            if is(&[
                "lock",
                "spawn",
                "spawn_blocking",
                "send",
                "recv",
                "try_recv",
                "channel",
            ]) || kind == "await_expression"
            {
                h.concurrency += 1;
            }
            // `let _ = writeln!(out, …)` is the idiom for formatting into a String, which
            // can't fail: not a discarded error.
            if kind == "let_declaration"
                && n.child_by_field_name("pattern")
                    .is_some_and(|p| text(p, code) == "_")
                && !n.child_by_field_name("value").is_some_and(|v| {
                    let t = text(v, code);
                    t.starts_with("write!(") || t.starts_with("writeln!(")
                })
            {
                h.swallowed += 1;
            }
            if kind == "expression_statement"
                && text(n, code).trim_end_matches(';').ends_with(".ok()")
            {
                h.swallowed += 1;
            }
            if matches!(kind, "scoped_type_identifier" | "dynamic_type") {
                let t = text(n, code);
                if t == "serde_json::Value" || t == "dyn Any" || t.starts_with("dyn Any ") {
                    h.opaque_types += 1;
                }
            }
        }
        Language::Python => {
            if kind == "assert_statement" {
                h.panics += 1;
            }
            if kind == "await"
                || is(&[
                    "Lock",
                    "RLock",
                    "Thread",
                    "create_task",
                    "gather",
                    "run_in_executor",
                    "Queue",
                ])
            {
                h.concurrency += 1;
            }
            if kind == "except_clause" {
                let mut c = n.walk();
                let parts: Vec<Node<'_>> = n.named_children(&mut c).collect();
                let bare = parts.iter().all(|p| p.kind() == "block");
                let only_pass = parts
                    .last()
                    .is_some_and(|b| b.kind() == "block" && text(*b, code).trim() == "pass");
                if bare || only_pass {
                    h.swallowed += 1;
                }
            }
            if kind == "parameters" {
                let mut c = n.walk();
                h.opaque_types += n
                    .named_children(&mut c)
                    .filter(|p| {
                        p.kind() == "identifier" && !matches!(text(*p, code), "self" | "cls")
                    })
                    .count() as u32;
            }
        }
        Language::TypeScript | Language::JavaScript => {
            if kind == "throw_statement" {
                h.panics += 1;
            }
            if kind == "await_expression" {
                h.concurrency += 1;
            }
            if kind == "catch_clause"
                && n.child_by_field_name("body")
                    .is_some_and(|b| b.named_child_count() == 0)
            {
                h.swallowed += 1;
            }
            if kind == "predefined_type" && text(n, code) == "any" {
                h.opaque_types += 1;
            }
        }
        Language::Go => {
            if is(&["panic", "Fatal", "Fatalf", "Fatalln"]) {
                h.panics += 1;
            }
            if matches!(kind, "go_statement" | "send_statement")
                || (kind == "unary_expression" && text(n, code).starts_with("<-"))
                || is(&["Lock", "RLock"])
            {
                h.concurrency += 1;
            }
            if kind == "assignment_statement"
                && n.child_by_field_name("left")
                    .is_some_and(|l| text(l, code) == "_")
            {
                h.swallowed += 1;
            }
            if (kind == "interface_type" && n.named_child_count() == 0)
                || (kind == "type_identifier" && text(n, code) == "any")
            {
                h.opaque_types += 1;
            }
        }
    }
}

/// The names of the mutable globals a file defines: those `Hazards::global_state` counts
/// (Rust statics, including those `lazy_static!` and `thread_local!` declare; the names Python
/// `global` statements name; TS/JS module-level `let` and `var`; Go package `var`s).
pub fn global_names(
    language: Language,
    tree: &Tree,
    code: &[u8],
    test_regions: &[(usize, usize)],
) -> Vec<String> {
    let mut out = std::collections::BTreeSet::new();
    let mut stack = vec![(tree.root_node(), 0u32)];
    while let Some((n, depth)) = stack.pop() {
        let line = n.start_position().row + 1;
        if test_regions.iter().any(|&(a, b)| (a..=b).contains(&line)) {
            continue;
        }
        let mut c = n.walk();
        stack.extend(n.children(&mut c).map(|c| (c, depth + 1)));
        if !n.is_named() {
            continue;
        }
        let top = depth == 1;
        let mut h = Hazards::default();
        match (language, n.kind()) {
            (Language::Rust, "static_item") => {
                count(language, n, top, code, &mut h);
                if h.global_state > 0
                    && let Some(name) = n.child_by_field_name("name")
                {
                    out.insert(text(name, code).to_owned());
                }
            }
            (Language::Rust, "macro_invocation") => {
                count(language, n, top, code, &mut h);
                if h.global_state > 0 {
                    // `static NAME:` inside the macro's tokens.
                    let t = text(n, code);
                    for part in t.split("static").skip(1) {
                        let name: String = part
                            .trim_start()
                            .trim_start_matches("ref ")
                            .chars()
                            .take_while(|c| c.is_alphanumeric() || *c == '_')
                            .collect();
                        if !name.is_empty() {
                            out.insert(name);
                        }
                    }
                }
            }
            (Language::Python, "global_statement") => {
                let mut c = n.walk();
                for x in n.named_children(&mut c) {
                    out.insert(text(x, code).to_owned());
                }
            }
            (
                Language::TypeScript | Language::JavaScript,
                "variable_declaration" | "lexical_declaration",
            ) if top
                && (n.kind() == "variable_declaration" || text(n, code).starts_with("let")) =>
            {
                let mut c = n.walk();
                for d in n.named_children(&mut c) {
                    if let Some(name) = d.child_by_field_name("name")
                        && name.kind() == "identifier"
                    {
                        out.insert(text(name, code).to_owned());
                    }
                }
            }
            (Language::Go, "var_declaration") if top => {
                for d in descendants_of(n) {
                    if d.kind() == "var_spec" {
                        let mut c = d.walk();
                        for name in d.children_by_field_name("name", &mut c) {
                            out.insert(text(name, code).to_owned());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out.into_iter().collect()
}

fn descendants_of(n: Node<'_>) -> Vec<Node<'_>> {
    let mut out = Vec::new();
    let mut stack = vec![n];
    while let Some(x) = stack.pop() {
        out.push(x);
        let mut c = x.walk();
        stack.extend(x.children(&mut c));
    }
    out
}

enum Io {
    Files,
    Network,
    Database,
    Process,
}

/// What a call reaches outside the code, from its callee's path (`std::fs::write`,
/// `self.conn.execute`) and last segment.
fn io_kind(language: Language, path: &str, last: &str) -> Option<Io> {
    let any = |words: &[&str]| words.iter().any(|w| path.contains(w));
    let ends = |words: &[&str]| words.iter().any(|w| path.ends_with(w));
    let named = |words: &[&str]| words.contains(&last);
    match language {
        Language::Rust => {
            if any(&["Command::new"]) {
                Some(Io::Process)
            } else if any(&[
                "rusqlite",
                "sqlx::",
                "postgres::",
                "diesel::",
                "Connection::open",
            ]) || named(&[
                "execute",
                "execute_batch",
                "query_row",
                "query_map",
                "prepare",
                "transaction",
            ]) {
                Some(Io::Database)
            } else if any(&[
                "TcpStream::",
                "TcpListener::",
                "UdpSocket::",
                "UnixStream::",
                "UnixListener::",
                "reqwest::",
                "hyper::",
            ]) || named(&["connect", "bind", "accept"])
            {
                Some(Io::Network)
            } else if any(&["fs::"]) || ends(&["File::open", "File::create", "OpenOptions::new"]) {
                Some(Io::Files)
            } else {
                None
            }
        }
        Language::Python => {
            if any(&["subprocess.", "os.system", "os.popen"]) {
                Some(Io::Process)
            } else if any(&["sqlite3.", "psycopg", "sqlalchemy", "pymysql"])
                || named(&["cursor", "execute", "executemany", "commit", "rollback"])
            {
                Some(Io::Database)
            } else if any(&[
                "socket.",
                "requests.",
                "urllib",
                "httpx.",
                "aiohttp",
                "http.client",
            ]) {
                Some(Io::Network)
            } else if path == "open"
                || path == "io.open"
                || any(&[
                    "os.remove",
                    "os.rename",
                    "os.makedirs",
                    "os.unlink",
                    "shutil.",
                ])
                || named(&[
                    "read_text",
                    "write_text",
                    "read_bytes",
                    "write_bytes",
                    "unlink",
                    "mkdir",
                ])
            {
                Some(Io::Files)
            } else {
                None
            }
        }
        Language::TypeScript | Language::JavaScript => {
            if any(&["child_process"])
                || named(&["execSync", "spawnSync", "execFile", "execFileSync"])
            {
                Some(Io::Process)
            } else if any(&["knex", "prisma.", "pg.", "sqlite", "mysql"]) {
                Some(Io::Database)
            } else if path == "fetch"
                || path == "WebSocket"
                || path == "XMLHttpRequest"
                || any(&[
                    "axios",
                    "http.request",
                    "https.request",
                    "http.get",
                    "https.get",
                    "net.connect",
                    "net.createServer",
                ])
            {
                Some(Io::Network)
            } else if path.starts_with("fs.")
                || path.starts_with("fsp.")
                || named(&[
                    "readFile",
                    "writeFile",
                    "readFileSync",
                    "writeFileSync",
                    "appendFile",
                    "mkdirSync",
                    "unlinkSync",
                ])
            {
                Some(Io::Files)
            } else {
                None
            }
        }
        Language::Go => {
            if path == "exec.Command" || path == "exec.CommandContext" {
                Some(Io::Process)
            } else if path == "sql.Open"
                || named(&[
                    "Query",
                    "QueryRow",
                    "QueryContext",
                    "Exec",
                    "ExecContext",
                    "Begin",
                    "BeginTx",
                ])
            {
                Some(Io::Database)
            } else if path.starts_with("net.") || path.starts_with("http.") {
                Some(Io::Network)
            } else if path.starts_with("os.")
                && named(&[
                    "Open",
                    "Create",
                    "OpenFile",
                    "ReadFile",
                    "WriteFile",
                    "Remove",
                    "RemoveAll",
                    "MkdirAll",
                    "Rename",
                ])
                || path.starts_with("ioutil.")
            {
                Some(Io::Files)
            } else {
                None
            }
        }
    }
}

/// Of the exported items, the share with a doc comment on the lines just above (past
/// attributes and decorators) or, in Python, a docstring as the first line of the body.
fn documented(code: &[u8], facts: &FileFacts) -> Option<f64> {
    let lines: Vec<&str> = std::str::from_utf8(code).ok()?.lines().collect();
    let exported: std::collections::HashSet<&str> =
        facts.exported.iter().map(String::as_str).collect();
    let items: Vec<usize> = facts
        .declared
        .iter()
        .filter(|d| exported.contains(d.name.as_str()))
        .map(|d| d.line)
        .collect();
    if items.is_empty() {
        return None;
    }
    let has_doc = |line: usize| {
        // Lines above, past attributes and decorators.
        let mut i = line.saturating_sub(1);
        while i > 0 {
            let t = lines.get(i - 1).map_or("", |l| l.trim());
            if t.starts_with("#[") || t.starts_with('@') {
                i -= 1;
                continue;
            }
            return t.starts_with("///")
                || t.starts_with("//!")
                || t.ends_with("*/")
                || t.starts_with("//")
                || t.starts_with('#') && !t.starts_with("#[")
                // A Python docstring opens the body.
                || lines.get(line).is_some_and(|n| {
                    let n = n.trim();
                    n.starts_with("\"\"\"") || n.starts_with("'''")
                });
        }
        false
    };
    let documented = items.iter().filter(|&&l| has_doc(l)).count();
    Some(documented as f64 / items.len() as f64)
}

/// Whether the file's stem names one of its declared items, ignoring case, `_` and `-`.
fn name_matches(path: &Path, facts: &FileFacts) -> Option<bool> {
    let stem = path.file_stem()?.to_str()?;
    if matches!(
        stem,
        "mod" | "lib" | "main" | "__init__" | "__main__" | "index" | "util" | "utils" | "types"
    ) {
        return None;
    }
    let norm = |s: &str| {
        s.chars()
            .filter(|c| *c != '_' && *c != '-')
            .collect::<String>()
            .to_lowercase()
    };
    let want = norm(stem.trim_end_matches(".test").trim_end_matches(".spec"));
    if facts.declared.is_empty() {
        return None;
    }
    Some(facts.declared.iter().any(|d| norm(&d.name) == want))
}

#[cfg(test)]
mod tests {
    use big_code_analysis::tree_sitter::Parser;

    use super::*;

    fn of(path: &str, code: &str) -> Hazards {
        let (language, grammar) = Language::of(Path::new(path)).unwrap();
        let mut parser = Parser::new();
        parser
            .set_language(&grammar.tree_sitter_language().unwrap())
            .unwrap();
        let tree = parser.parse(code, None).unwrap();
        let facts = crate::imports::facts(language, &tree, code.as_bytes());
        hazards(
            language,
            &tree,
            code.as_bytes(),
            Path::new(path),
            &facts,
            &[],
        )
    }

    #[test]
    fn rust() {
        // `let _ = writeln!` into a String isn't a discarded error; `remove_file`'s is.
        let code = "/// A store.\npub struct Store;\n// The caller must hold the lock.\npub fn get(m: &std::sync::Mutex<u8>) -> u8 {\n    let _ = std::fs::remove_file(\"x\");\n    let mut s = String::new();\n    let _ = writeln!(s, \"x\");\n    let g = m.lock().unwrap();\n    let _t = std::time::Instant::now();\n    let v: serde_json::Value = serde_json::json!(1);\n    *g\n}\n";
        let h = of("store.rs", code);
        assert_eq!(
            (
                h.panics,
                h.swallowed,
                h.concurrency,
                h.time_random,
                h.opaque_types,
                h.rule_comments
            ),
            (1, 1, 1, 1, 1, 1)
        );
        // Store is documented, get isn't (its comment is a rule, but a comment all the same).
        assert_eq!(h.documented_exports, Some(1.0));
        assert_eq!(h.name_matches, Some(true));
    }

    #[test]
    fn repeated_lines() {
        let code = "fn f(x: u8) -> u8 {\n    match x {\n        1 => return_value(1),\n        2 => return_value(1),\n        _ => return_value(1),\n    }\n}\n";
        // Three identical arms' right-hand sides differ by their patterns: no repeats; the
        // closing braces are under eight characters.
        assert_eq!(of("a.rs", code).repeated_lines, Some(0.0));
        let dup =
            "let total = sum(values);\nlet other = 1;\nlet total = sum(values);\nlet more__ = 2;\n";
        // `fn g() {` and the four lets: two of the five repeat.
        assert_eq!(
            of("a.rs", &format!("fn g() {{\n{dup}}}\n")).repeated_lines,
            Some(0.4)
        );
    }

    #[test]
    fn snapshots_and_golden_files() {
        let code = "#[test]\nfn a() { insta::assert_snapshot!(x()); }\n#[test]\nfn b() { let w = read(\"testdata/b.golden\"); }\n";
        assert_eq!(of("a.rs", code).snapshots, 2);
        assert_eq!(
            of("a.test.ts", "expect(f()).toMatchSnapshot();\n").snapshots,
            1
        );
    }

    #[test]
    fn external_state() {
        let rust = "fn f(c: &rusqlite::Connection) {\n    let t = std::fs::read_to_string(\"x\").unwrap();\n    std::process::Command::new(\"ls\");\n    c.execute(\"x\", []).unwrap();\n    let s = std::net::TcpStream::connect(\"a:1\");\n}\n";
        let h = of("a.rs", rust);
        assert_eq!(
            (h.io_files, h.io_network, h.io_database, h.io_process),
            (1, 1, 1, 1)
        );
        let py = "import requests, sqlite3, subprocess\ndef f():\n    open('x')\n    requests.get('u')\n    sqlite3.connect('d').cursor()\n    subprocess.run(['ls'])\n";
        let h = of("a.py", py);
        assert_eq!(
            (h.io_files, h.io_network, h.io_database, h.io_process),
            (1, 1, 2, 1)
        );
        let h = of(
            "a.ts",
            "async function f() { await fetch('u'); fs.readFileSync('x'); }\n",
        );
        assert_eq!((h.io_files, h.io_network), (1, 1));
        let go = "package m\n\nfunc f() {\n\tos.ReadFile(\"x\")\n\tnet.Dial(\"tcp\", \"a\")\n\tsql.Open(\"x\", \"y\")\n\texec.Command(\"ls\")\n}\n";
        let h = of("a.go", go);
        assert_eq!(
            (h.io_files, h.io_network, h.io_database, h.io_process),
            (1, 1, 1, 1)
        );
    }

    #[test]
    fn global_names_defined() {
        let names = |path: &str, code: &str| {
            let (language, grammar) = Language::of(Path::new(path)).unwrap();
            let mut parser = Parser::new();
            parser
                .set_language(&grammar.tree_sitter_language().unwrap())
                .unwrap();
            let tree = parser.parse(code, None).unwrap();
            global_names(language, &tree, code.as_bytes(), &[])
        };
        let rust = "static mut N: u8 = 0;\nstatic K: u8 = 1;\nthread_local! { static T: Cell<u8> = Cell::new(0); }\nlazy_static! { static ref M: Mutex<u8> = Mutex::new(0); }\n";
        assert_eq!(names("a.rs", rust), ["M", "N", "T"]);
        assert_eq!(names("a.py", "def f():\n    global A, B\n"), ["A", "B"]);
        assert_eq!(names("a.ts", "let s = 0;\nconst k = 1;\n"), ["s"]);
        assert_eq!(
            names("a.go", "package m\n\nvar (\n\tx int\n\ty int\n)\n"),
            ["x", "y"]
        );
    }

    #[test]
    fn global_state() {
        let rust = "static mut N: u8 = 0;\nstatic C: std::sync::OnceLock<u8> = std::sync::OnceLock::new();\nstatic K: u8 = 1;\nthread_local! { static T: u8 = 0; }\n";
        assert_eq!(of("a.rs", rust).global_state, 3);
        assert_eq!(
            of("a.py", "N = 0\ndef f():\n    global N\n    N += 1\n").global_state,
            1
        );
        assert_eq!(
            of(
                "a.ts",
                "let n = 0;\nconst k = 1;\nexport function f() { let local = 2; }\n"
            )
            .global_state,
            1
        );
        assert_eq!(
            of("a.go", "package m\n\nvar n int\nconst k = 1\n").global_state,
            1
        );
    }

    #[test]
    fn configuration_gates() {
        let rust = "#[cfg(test)]\nmod t {}\n#[cfg(feature = \"gvisor\")]\nfn a() { if cfg!(target_os = \"linux\") {} }\n#[cfg(feature=\"gvisor\")]\nfn b() {}\n";
        // test, the gvisor feature (twice, spaced differently) and target_os: three.
        assert_eq!(of("a.rs", rust).config_gates, 3);
        let py = "import os, sys\nA = os.environ.get('HOME')\nB = os.getenv('HOME')\nif sys.platform == 'win32':\n    pass\nC = os.environ['PATH']\n";
        assert_eq!(of("a.py", py).config_gates, 3);
        let go = "//go:build linux\n\npackage m\n\nimport \"os\"\n\nvar h = os.Getenv(\"HOME\")\n";
        assert_eq!(of("a.go", go).config_gates, 2);
        assert_eq!(
            of(
                "a.ts",
                "const a = process.env.TOKEN ?? process.env.TOKEN;\n"
            )
            .config_gates,
            1
        );
    }

    #[test]
    fn noise_and_generated_code() {
        let blob = "QUJD".repeat(60);
        let code = format!(
            "include!(concat!(env!(\"OUT_DIR\"), \"/gen.rs\"));\nconst B: &str = \"{blob}\";\nconst S: &str = \"{}\";\n",
            "word ".repeat(50)
        );
        let h = of("a.rs", &code);
        assert_eq!((h.blobs, h.long_lines, h.uses_generated), (1, 2, true));
    }

    #[test]
    fn python() {
        let code = "import time\n\ndef fetch(url, retries: int):\n    \"\"\"Fetch it.\"\"\"\n    assert retries\n    getattr(url, 'x')\n    try:\n        time.sleep(1)\n    except:\n        pass\n\nasync def run(self_like):\n    await fetch(1, 2)\n";
        let h = of("client.py", code);
        assert_eq!(
            (
                h.panics,
                h.swallowed,
                h.concurrency,
                h.time_random,
                h.opaque_types
            ),
            (1, 1, 1, 1, 2)
        );
        assert_eq!(h.documented_exports, Some(0.5));
        assert_eq!(h.dynamic_names, 1);
        assert_eq!(h.name_matches, Some(false));
    }

    #[test]
    fn typescript() {
        let code = "export async function load(x: any): Promise<void> {\n  try { await go(x); } catch (e) {}\n  if (Math.random() > 1) throw new Error('no');\n}\n";
        let h = of("load.ts", code);
        assert_eq!(
            (
                h.panics,
                h.swallowed,
                h.concurrency,
                h.time_random,
                h.opaque_types
            ),
            (1, 1, 1, 1, 1)
        );
        assert_eq!(h.name_matches, Some(true));
    }

    #[test]
    fn go() {
        let code = "package m\n\nfunc Run(c chan int, v interface{}) {\n\tgo work()\n\tc <- 1\n\t_ = <-c\n\ttime.Sleep(1)\n\tpanic(\"x\")\n}\n";
        let h = of("run.go", code);
        assert_eq!(
            (
                h.panics,
                h.swallowed,
                h.concurrency,
                h.time_random,
                h.opaque_types
            ),
            (1, 1, 3, 1, 1)
        );
    }
}
