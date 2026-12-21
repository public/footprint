//! How a file gets around its type checker, as three counts kept apart because they mean
//! different things:
//!
//! - **type escapes**: a type or call that gives checking up: TypeScript's `any`, `Function`,
//!   `Object`, `{}` and `as unknown as T`; Python's `Any`, `object` parameters and
//!   `typing.cast`; Go's `interface{}`, `any` and `unsafe.Pointer`; Rust's `transmute`,
//!   `dyn Any`, `downcast*` and `unsafe` blocks.
//! - **type assertions**: the programmer says what the checker can't see: TypeScript's `x as T`
//!   (not `as const`) and `x!`; Go's `x.(T)` without the ok form; Rust's numeric `as` casts.
//!   (Rust's `unwrap` and `expect` are `Hazards::panics`, not here.)
//! - **type suppressions**: the checker told to be quiet: `@ts-ignore`, `@ts-expect-error`,
//!   `@ts-nocheck` and `eslint-disable` of `no-explicit-any` or `no-unsafe-*`; Python's
//!   `# type: ignore`, `# pyright: ignore` and `# mypy: ignore-errors`; Go's `//nolint`; Rust's
//!   `#[allow(...)]`.
//!
//! Each is counted over the file's code (inline tests left out), per function, and as a density
//! per 100 code lines. The defaults are the language's own conventions; a project changes them
//! in `footprint.toml`'s `[typing.<language>]`. Nothing here says a count is bad: they are
//! measured to see which, if any, predict agents' cost.

use std::path::Path;
use std::sync::LazyLock;

use big_code_analysis::tree_sitter::Node;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::config::{Typing, TypingLanguage};
use crate::lang::Language;
use crate::passes::{At, Visitor};

/// Which of the three counts an occurrence is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Escape,
    Assertion,
    Suppression,
}

/// The three counts, and each per 100 code lines, of a file or a function. The densities are
/// `None` without code lines.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TypeCounts {
    pub type_escapes: u32,
    pub type_assertions: u32,
    pub type_suppressions: u32,
    pub type_escapes_density: Option<f64>,
    pub type_assertions_density: Option<f64>,
    pub type_suppressions_density: Option<f64>,
}

impl TypeCounts {
    /// The counts over the lines `start..=end` (1-based) of a file's line kinds, with the
    /// densities over the code lines there.
    pub fn over(lines: &[crate::hazards::LineKind], start: usize, end: usize) -> TypeCounts {
        let mut c = TypeCounts::default();
        let mut code = 0usize;
        for ln in start..=end {
            let Some(l) = lines.get(ln.saturating_sub(1)) else {
                break;
            };
            if l.skip {
                continue;
            }
            c.type_escapes += u32::from(l.type_escapes);
            c.type_assertions += u32::from(l.type_assertions);
            c.type_suppressions += u32::from(l.type_suppressions);
            code += usize::from(l.code);
        }
        let per100 = |n: u32| (code > 0).then(|| f64::from(n) * 100.0 / code as f64);
        c.type_escapes_density = per100(c.type_escapes);
        c.type_assertions_density = per100(c.type_assertions);
        c.type_suppressions_density = per100(c.type_suppressions);
        c
    }
}

/// What a language counts, compiled from its defaults and the project's overrides.
#[derive(Clone, Debug)]
struct LanguageRules {
    escape_types: Vec<String>,
    param_escape_types: Vec<String>,
    escape_calls: Vec<String>,
    assertion_types: Vec<String>,
    suppressions: Vec<Regex>,
}

/// Every language's rules.
#[derive(Clone, Debug)]
pub struct Rules {
    python: LanguageRules,
    typescript: LanguageRules,
    rust: LanguageRules,
    go: LanguageRules,
}

static DEFAULT: LazyLock<Rules> =
    LazyLock::new(|| Rules::new(&Typing::default()).expect("the default typing rules compile"));

impl Default for Rules {
    fn default() -> Self {
        DEFAULT.clone()
    }
}

impl Rules {
    /// The defaults, shared.
    pub fn standard() -> &'static Rules {
        &DEFAULT
    }

    pub fn new(config: &Typing) -> anyhow::Result<Rules> {
        Ok(Rules {
            python: compile("python", &config.python, &PYTHON)?,
            typescript: compile("typescript", &config.typescript, &TYPESCRIPT)?,
            rust: compile("rust", &config.rust, &RUST)?,
            go: compile("go", &config.go, &GO)?,
        })
    }

    fn of(&self, language: Language) -> &LanguageRules {
        match language {
            Language::Python => &self.python,
            Language::TypeScript | Language::JavaScript => &self.typescript,
            Language::Rust => &self.rust,
            Language::Go => &self.go,
        }
    }
}

fn compile(
    name: &str,
    over: &TypingLanguage,
    d: &LanguageDefaults,
) -> anyhow::Result<LanguageRules> {
    let pick = |o: &Option<Vec<String>>, d: &[&str]| -> Vec<String> {
        o.clone()
            .unwrap_or_else(|| d.iter().map(|s| (*s).to_owned()).collect())
    };
    let squashed = |o: &Option<Vec<String>>, d: &[&str]| -> Vec<String> {
        pick(o, d).iter().map(|t| squash(t)).collect()
    };
    let suppressions = pick(&over.suppressions, d.suppressions)
        .iter()
        .map(|r| {
            Regex::new(r)
                .map_err(|e| anyhow::anyhow!("[typing.{name}] suppressions: bad regex `{r}`: {e}"))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(LanguageRules {
        escape_types: squashed(&over.escape_types, d.escape_types),
        param_escape_types: squashed(&over.param_escape_types, d.param_escape_types),
        escape_calls: squashed(&over.escape_calls, d.escape_calls),
        assertion_types: squashed(&over.assertion_types, d.assertion_types),
        suppressions,
    })
}

/// A language's built-in conventions.
struct LanguageDefaults {
    escape_types: &'static [&'static str],
    param_escape_types: &'static [&'static str],
    escape_calls: &'static [&'static str],
    assertion_types: &'static [&'static str],
    suppressions: &'static [&'static str],
}

const PYTHON: LanguageDefaults = LanguageDefaults {
    escape_types: &["Any", "typing.Any", "t.Any"],
    param_escape_types: &["object"],
    escape_calls: &["cast", "typing.cast", "t.cast"],
    assertion_types: &[],
    suppressions: &[
        r"#\s*type:\s*ignore",
        r"#\s*pyright:\s*ignore",
        r"#\s*mypy:\s*ignore-errors",
    ],
};

const TYPESCRIPT: LanguageDefaults = LanguageDefaults {
    escape_types: &["any", "Function", "Object", "{}"],
    param_escape_types: &[],
    escape_calls: &[],
    assertion_types: &[],
    suppressions: &[
        r"@ts-(ignore|expect-error|nocheck)\b",
        r"eslint-disable[^\n]*(no-explicit-any|no-unsafe-)",
    ],
};

const GO: LanguageDefaults = LanguageDefaults {
    escape_types: &["any", "interface{}", "unsafe.Pointer"],
    param_escape_types: &[],
    escape_calls: &[],
    assertion_types: &[],
    suppressions: &[r"^//\s*nolint\b", r"\S\s*//\s*nolint\b"],
};

const RUST: LanguageDefaults = LanguageDefaults {
    escape_types: &["dyn Any"],
    param_escape_types: &[],
    escape_calls: &[
        "transmute",
        "mem::transmute",
        "std::mem::transmute",
        "core::mem::transmute",
        "transmute_copy",
        "mem::transmute_copy",
        "std::mem::transmute_copy",
        ".downcast",
        ".downcast_ref",
        ".downcast_mut",
    ],
    assertion_types: &[
        "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
        "f32", "f64",
    ],
    suppressions: &[r"^#!?\[\s*allow\s*\("],
};

/// Whitespace out, except one space between two word characters (`dyn Any`, not `dynAny`).
fn squash(text: &str) -> String {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::with_capacity(text.len());
    let mut pending = false;
    for c in text.chars() {
        if c.is_whitespace() {
            pending = true;
            continue;
        }
        if pending && word(c) && out.chars().last().is_some_and(word) {
            out.push(' ');
        }
        pending = false;
        out.push(c);
    }
    out
}

/// Whether the squashed `text` is `entry`, or `entry` with more bounds (`dyn Any+Send`).
fn is_type(entry: &str, text: &str) -> bool {
    text == entry || text.strip_prefix(entry).is_some_and(|r| r.starts_with('+'))
}

fn text(n: Node<'_>, code: &[u8]) -> String {
    squash(n.utf8_text(code).unwrap_or(""))
}

/// The occurrences in the node `at` itself (not its descendants), reported to `emit`.
pub fn visit(
    rules: &Rules,
    language: Language,
    at: &At<'_>,
    code: &[u8],
    emit: &mut dyn FnMut(Kind),
) {
    let n = at.node;
    let kind = n.kind();
    let r = rules.of(language);
    if kind.contains("comment") && n.is_named() {
        let t = n.utf8_text(code).unwrap_or("");
        if r.suppressions.iter().any(|re| re.is_match(t)) {
            emit(Kind::Suppression);
        }
        return;
    }
    if !n.is_named() {
        return;
    }
    match language.family() {
        Language::TypeScript | Language::JavaScript => typescript(r, n, kind, code, emit),
        Language::Python => python(r, n, kind, code, emit),
        Language::Go => go(r, n, kind, code, emit),
        Language::Rust => rust(r, n, kind, code, emit),
    }
}

fn typescript(r: &LanguageRules, n: Node<'_>, kind: &str, code: &[u8], emit: &mut dyn FnMut(Kind)) {
    match kind {
        "predefined_type" | "type_identifier" | "object_type" => {
            let t = text(n, code);
            if r.escape_types.iter().any(|e| is_type(e, &t)) {
                emit(Kind::Escape);
            }
        }
        "as_expression" => {
            if is_double_cast(n, code) {
                emit(Kind::Escape);
            } else if inner_unknown_cast(n, code) {
                // The `x as unknown` half of `x as unknown as T`: counted with the whole.
            } else if !is_as_const(n, code) {
                emit(Kind::Assertion);
            }
        }
        "type_assertion" | "non_null_expression" => emit(Kind::Assertion),
        _ => {}
    }
}

/// The type an `as` expression casts to.
fn as_type(n: Node<'_>) -> Option<Node<'_>> {
    let mut c = n.walk();
    n.named_children(&mut c).nth(1)
}

fn is_as_const(n: Node<'_>, code: &[u8]) -> bool {
    as_type(n).is_none_or(|t| text(t, code) == "const")
        || n.utf8_text(code)
            .is_ok_and(|t| t.trim_end().ends_with(" const"))
}

/// `(x as unknown) as T`: an `as` over an `as unknown`.
fn is_double_cast(n: Node<'_>, code: &[u8]) -> bool {
    n.named_child(0)
        .is_some_and(|v| v.kind() == "as_expression" && casts_to_unknown(v, code))
}

/// `x as unknown` that is itself the value of an `as`.
fn inner_unknown_cast(n: Node<'_>, code: &[u8]) -> bool {
    casts_to_unknown(n, code)
        && n.parent().is_some_and(|p| {
            p.kind() == "as_expression" && p.named_child(0).is_some_and(|c| c.id() == n.id())
        })
}

fn casts_to_unknown(n: Node<'_>, code: &[u8]) -> bool {
    as_type(n).is_some_and(|t| text(t, code) == "unknown")
}

fn python(r: &LanguageRules, n: Node<'_>, kind: &str, code: &[u8], emit: &mut dyn FnMut(Kind)) {
    match kind {
        // An annotation: each escape type in it, outside the annotations nested in it (those
        // are visited on their own).
        "type" => {
            if r.escape_types.iter().any(|e| text(n, code) == *e) {
                emit(Kind::Escape);
                return;
            }
            let mut stack = vec![n];
            while let Some(x) = stack.pop() {
                let mut c = x.walk();
                for child in x.named_children(&mut c) {
                    if child.kind() == "type" {
                        continue;
                    }
                    if matches!(child.kind(), "identifier" | "attribute")
                        && r.escape_types.iter().any(|e| text(child, code) == *e)
                    {
                        emit(Kind::Escape);
                        continue;
                    }
                    stack.push(child);
                }
            }
        }
        "typed_parameter" | "typed_default_parameter" => {
            if let Some(t) = n.child_by_field_name("type")
                && r.param_escape_types.iter().any(|e| text(t, code) == *e)
            {
                emit(Kind::Escape);
            }
        }
        "call" => {
            if let Some(f) = n.child_by_field_name("function")
                && r.escape_calls.iter().any(|e| text(f, code) == *e)
            {
                emit(Kind::Escape);
            }
        }
        _ => {}
    }
}

fn go(r: &LanguageRules, n: Node<'_>, kind: &str, code: &[u8], emit: &mut dyn FnMut(Kind)) {
    match kind {
        "type_identifier" | "interface_type" | "qualified_type" | "selector_expression" => {
            let t = text(n, code);
            if r.escape_types.iter().any(|e| is_type(e, &t)) {
                emit(Kind::Escape);
            }
        }
        "type_assertion_expression" if !go_ok_form(n) => emit(Kind::Assertion),
        _ => {}
    }
}

/// `v, ok := x.(T)`, `v, ok = x.(T)` and `var v, ok = x.(T)`: the assertion that can't panic.
fn go_ok_form(n: Node<'_>) -> bool {
    let Some(values) = n.parent().filter(|p| p.kind() == "expression_list") else {
        return false;
    };
    let Some(stmt) = values.parent() else {
        return false;
    };
    let count = |field: &str| {
        let mut c = stmt.walk();
        stmt.children_by_field_name(field, &mut c)
            .map(|l| {
                if l.kind() == "expression_list" {
                    l.named_child_count()
                } else {
                    1
                }
            })
            .sum::<usize>()
    };
    match stmt.kind() {
        "short_var_declaration" | "assignment_statement" => count("left") >= 2,
        "var_spec" => count("name") >= 2,
        _ => false,
    }
}

fn rust(r: &LanguageRules, n: Node<'_>, kind: &str, code: &[u8], emit: &mut dyn FnMut(Kind)) {
    match kind {
        "dynamic_type" | "scoped_type_identifier" | "type_identifier" => {
            let t = text(n, code);
            if r.escape_types.iter().any(|e| is_type(e, &t)) {
                emit(Kind::Escape);
            }
        }
        "unsafe_block" => emit(Kind::Escape),
        "call_expression" => {
            let Some(mut f) = n.child_by_field_name("function") else {
                return;
            };
            if f.kind() == "generic_function"
                && let Some(g) = f.child_by_field_name("function")
            {
                f = g;
            }
            let hit = if f.kind() == "field_expression" {
                f.child_by_field_name("field").is_some_and(|m| {
                    let name = format!(".{}", text(m, code));
                    r.escape_calls.contains(&name)
                })
            } else {
                r.escape_calls.contains(&text(f, code))
            };
            if hit {
                emit(Kind::Escape);
            }
        }
        "type_cast_expression" => {
            if let Some(t) = n.child_by_field_name("type")
                && r.assertion_types.contains(&text(t, code))
            {
                emit(Kind::Assertion);
            }
        }
        "attribute_item" | "inner_attribute_item" => {
            let t = n.utf8_text(code).unwrap_or("");
            if r.suppressions.iter().any(|re| re.is_match(t)) {
                emit(Kind::Suppression);
            }
        }
        _ => {}
    }
}

/// Counts (escapes, assertions, suppressions) for a stretch of added lines read as a fragment
/// of source (a change's `+` lines): what they bring in, inline tests in them left out. A
/// fragment that cuts a construct in two may miss it.
pub fn added(rules: &Rules, language: Language, path: &Path, text: &str) -> (u32, u32, u32) {
    use big_code_analysis::{Ast, Source};
    let Some((_, grammar)) = Language::of(path).filter(|(l, _)| *l == language) else {
        return (0, 0, 0);
    };
    // As it stands first; when that doesn't parse (a class member, a statement in a body),
    // as the inside of the language's usual enclosing block, whichever parses cleanly.
    let wrappers: &[(&str, &str)] = match language.family() {
        Language::TypeScript | Language::JavaScript => &[
            ("", ""),
            ("class W {\n", "\n}"),
            ("function w() {\n", "\n}"),
        ],
        Language::Python => &[("", ""), ("if 1:\n", "\n")],
        Language::Go => &[("", ""), ("package w\nfunc w() {\n", "\n}")],
        Language::Rust => &[("", ""), ("impl W {\n", "\n}"), ("fn w() {\n", "\n}")],
    };
    let mut best: Option<(usize, (u32, u32, u32))> = None;
    for (head, tail) in wrappers {
        let source = format!("{head}{text}{tail}");
        let Ok(ast) = Ast::parse(Source::new(grammar, source.as_bytes())) else {
            continue;
        };
        let tree = ast.as_tree_sitter();
        let errors = usize::from(tree.root_node().has_error());
        if best.as_ref().is_some_and(|(e, _)| *e <= errors) {
            continue;
        }
        let regions = crate::testcode::inline_tests(language, tree, source.as_bytes()).regions;
        let mut pass = CountPass {
            rules,
            language,
            code: source.as_bytes(),
            regions,
            found: [0; 3],
        };
        crate::passes::walk_one(tree.root_node(), &mut pass);
        best = Some((errors, (pass.found[0], pass.found[1], pass.found[2])));
        if errors == 0 {
            break;
        }
    }
    best.map_or((0, 0, 0), |(_, found)| found)
}

struct CountPass<'a> {
    rules: &'a Rules,
    language: Language,
    code: &'a [u8],
    regions: Vec<(usize, usize)>,
    found: [u32; 3],
}

impl<'t> Visitor<'t> for CountPass<'_> {
    fn enter(&mut self, at: &At<'t>) -> bool {
        let line = at.node.start_position().row + 1;
        if self.regions.iter().any(|&(a, b)| (a..=b).contains(&line)) {
            return false;
        }
        let found = &mut self.found;
        visit(self.rules, self.language, at, self.code, &mut |k| {
            found[k as usize] += 1;
        });
        true
    }
}

/// Whether a project runs strict type checking, by the configuration at its root.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Strictness {
    /// Present when the project has TypeScript or JavaScript code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub typescript: Option<Strict>,
    /// Present when the project has Python code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub python: Option<Strict>,
}

/// One language's answer: whether it is strict, and the settings that make it so (a file and
/// the key in it).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Strict {
    pub strict: bool,
    pub by: Vec<String>,
}

impl Strictness {
    /// Reads the configuration files in `roots` for the languages in `present`.
    pub fn detect(roots: &[&Path], present: &[Language]) -> Strictness {
        let has = |l: Language| present.iter().any(|p| p.family() == l);
        let strict = |by: Vec<String>| Strict {
            strict: !by.is_empty(),
            by,
        };
        Strictness {
            typescript: has(Language::TypeScript)
                .then(|| strict(roots.iter().flat_map(|r| typescript_strict(r)).collect())),
            python: has(Language::Python)
                .then(|| strict(roots.iter().flat_map(|r| python_strict(r)).collect())),
        }
    }
}

/// `strict` or `noImplicitAny` in a tsconfig at `root`, or in one it extends.
fn typescript_strict(root: &Path) -> Vec<String> {
    let mut by = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return by;
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("tsconfig") && n.ends_with(".json"))
        .collect();
    names.sort();
    for name in names {
        if let Some(key) = tsconfig_strict(&root.join(&name), 0) {
            by.push(format!("{name}: {key}"));
        }
    }
    by
}

fn tsconfig_strict(path: &Path, depth: usize) -> Option<String> {
    let json: serde_json::Value = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&crate::resolve::typescript::strip_jsonc(&t)).ok())?;
    let options = json.get("compilerOptions");
    let flag = |k: &str| options.and_then(|o| o.get(k)).and_then(|v| v.as_bool());
    // A project's own setting wins over what it extends, and `strict: false` turns it off.
    if flag("noImplicitAny") == Some(true) {
        return Some("noImplicitAny".into());
    }
    match flag("strict") {
        Some(true) => return Some("strict".into()),
        Some(false) => return None,
        None => {}
    }
    if flag("noImplicitAny") == Some(false) || depth >= 5 {
        return None;
    }
    let dir = path.parent().unwrap_or(Path::new(""));
    let parents: Vec<String> = match json.get("extends") {
        Some(serde_json::Value::String(s)) => vec![s.clone()],
        Some(serde_json::Value::Array(a)) => a
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    };
    parents
        .iter()
        .filter(|p| p.starts_with('.'))
        .rev()
        .find_map(|p| {
            let mut file = dir.join(p);
            if !file.is_file() {
                let mut s = file.into_os_string();
                s.push(".json");
                file = s.into();
            }
            tsconfig_strict(&file, depth + 1)
        })
}

/// mypy's `strict` or a `disallow_any_*` flag, and pyright's strict mode, in `pyproject.toml`,
/// `mypy.ini`, `.mypy.ini`, `setup.cfg`, `tox.ini` or `pyrightconfig.json` at `root`.
fn python_strict(root: &Path) -> Vec<String> {
    let mut by = Vec::new();
    let read = |name: &str| std::fs::read_to_string(root.join(name)).ok();
    let pyright = |mode: Option<&str>, paths: Option<&serde_json::Value>| {
        mode == Some("strict") || paths.is_some_and(|s| s.as_array().is_some_and(|a| !a.is_empty()))
    };
    if let Some(t) = read("pyproject.toml")
        && let Ok(doc) = toml::from_str::<toml::Table>(&t)
    {
        let tool = doc.get("tool").and_then(|t| t.as_table());
        if let Some(m) = tool.and_then(|t| t.get("mypy")).and_then(|m| m.as_table())
            && let Some(k) = m.iter().find_map(|(k, v)| mypy_flag(k, v.as_bool()))
        {
            by.push(format!("pyproject.toml: tool.mypy.{k}"));
        }
        if let Some(p) = tool
            .and_then(|t| t.get("pyright"))
            .and_then(|m| m.as_table())
        {
            let paths = p.get("strict").and_then(|s| serde_json::to_value(s).ok());
            if pyright(
                p.get("typeCheckingMode").and_then(|v| v.as_str()),
                paths.as_ref(),
            ) {
                by.push("pyproject.toml: tool.pyright strict".into());
            }
        }
    }
    for name in ["mypy.ini", ".mypy.ini", "setup.cfg", "tox.ini"] {
        if let Some(t) = read(name)
            && let Some(k) = ini_mypy_strict(&t)
        {
            by.push(format!("{name}: mypy {k}"));
        }
    }
    if let Some(t) = read("pyrightconfig.json")
        && let Ok(j) =
            serde_json::from_str::<serde_json::Value>(&crate::resolve::typescript::strip_jsonc(&t))
        && pyright(
            j.get("typeCheckingMode").and_then(|v| v.as_str()),
            j.get("strict"),
        )
    {
        by.push("pyrightconfig.json: strict".into());
    }
    by
}

fn mypy_flag(key: &str, value: Option<bool>) -> Option<String> {
    (value == Some(true) && (key == "strict" || key.starts_with("disallow_any_")))
        .then(|| key.to_owned())
}

/// The first strict flag in an ini file's `[mypy]` section (not `[mypy-pkg]` overrides).
fn ini_mypy_strict(text: &str) -> Option<String> {
    let mut in_mypy = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_mypy = l == "[mypy]";
        } else if in_mypy && let Some((k, v)) = l.split_once('=') {
            let on = matches!(
                v.trim().to_lowercase().as_str(),
                "true" | "1" | "yes" | "on"
            );
            if let Some(k) = mypy_flag(k.trim(), Some(on)) {
                return Some(k);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(name: &str, src: &str) -> (u32, u32, u32) {
        let path = Path::new(name);
        let (language, _) = Language::of(path).unwrap();
        added(Rules::standard(), language, path, src)
    }

    #[test]
    fn typescript_constructs() {
        // (escapes, assertions, suppressions)
        assert_eq!(counts("a.ts", "let a: any = 1;"), (1, 0, 0));
        assert_eq!(counts("a.ts", "let a = x as any;"), (1, 1, 0));
        assert_eq!(counts("a.ts", "let a = <any>x;"), (1, 1, 0));
        assert_eq!(counts("a.ts", "let a: any[] = [];"), (1, 0, 0));
        assert_eq!(counts("a.ts", "let a: Map<string, any> = m;"), (1, 0, 0));
        assert_eq!(counts("a.ts", "let a = x as unknown as T;"), (1, 0, 0));
        assert_eq!(counts("a.ts", "let a: Function = f;"), (1, 0, 0));
        assert_eq!(counts("a.ts", "let a: Object = f;"), (1, 0, 0));
        assert_eq!(counts("a.ts", "let a: {} = f;"), (1, 0, 0));
        assert_eq!(counts("a.ts", "let a = x as T;"), (0, 1, 0));
        assert_eq!(counts("a.ts", "let a = x!;"), (0, 1, 0));
        assert_eq!(counts("a.ts", "let a = x!.y!;"), (0, 2, 0));
        // Not counted: `as const`, `unknown`, a typed object, a plain comparison.
        assert_eq!(counts("a.ts", "let a = ['x'] as const;"), (0, 0, 0));
        assert_eq!(
            counts("a.ts", "let a: unknown = 1; let b: { x: number } = c;"),
            (0, 0, 0)
        );
        assert_eq!(counts("a.ts", "let a = x !== y;"), (0, 0, 0));
    }

    #[test]
    fn typescript_suppressions() {
        assert_eq!(counts("a.ts", "// @ts-ignore\nlet a = 1;"), (0, 0, 1));
        assert_eq!(
            counts("a.ts", "// @ts-expect-error: why\nlet a = 1;"),
            (0, 0, 1)
        );
        assert_eq!(counts("a.ts", "// @ts-nocheck\n"), (0, 0, 1));
        assert_eq!(
            counts(
                "a.ts",
                "// eslint-disable-next-line @typescript-eslint/no-explicit-any\nlet a = 1;"
            ),
            (0, 0, 1)
        );
        assert_eq!(
            counts(
                "a.ts",
                "/* eslint-disable @typescript-eslint/no-unsafe-call */\nlet a = 1;"
            ),
            (0, 0, 1)
        );
        // Other lint rules and ordinary comments are not type suppressions.
        assert_eq!(
            counts("a.ts", "// eslint-disable-next-line no-console\nlet a = 1;"),
            (0, 0, 0)
        );
        assert_eq!(
            counts("a.ts", "// the any type is bad\nlet a = 1;"),
            (0, 0, 0)
        );
    }

    #[test]
    fn javascript_reads_as_typescript() {
        let p = Path::new("a.js");
        assert_eq!(
            added(
                Rules::standard(),
                Language::JavaScript,
                p,
                "// @ts-ignore\nlet a = b!;"
            ),
            (0, 1, 1)
        );
    }

    #[test]
    fn python_constructs() {
        assert_eq!(counts("a.py", "def f(a: Any): pass"), (1, 0, 0));
        assert_eq!(counts("a.py", "def f() -> Any: pass"), (1, 0, 0));
        assert_eq!(counts("a.py", "def f(a: dict[str, Any]): pass"), (1, 0, 0));
        assert_eq!(counts("a.py", "def f(a: typing.Any): pass"), (1, 0, 0));
        assert_eq!(counts("a.py", "x: Optional[Any] = None"), (1, 0, 0));
        assert_eq!(counts("a.py", "def f(a: object): pass"), (1, 0, 0));
        assert_eq!(counts("a.py", "y = cast(int, x)"), (1, 0, 0));
        assert_eq!(counts("a.py", "y = typing.cast(int, x)"), (1, 0, 0));
        // Not counted: concrete types, `object` as a return type, a method called cast.
        assert_eq!(
            counts("a.py", "def f(a: int, b: dict[str, int]) -> object: pass"),
            (0, 0, 0)
        );
        assert_eq!(counts("a.py", "y = x.cast(int)"), (0, 0, 0));
        assert_eq!(counts("a.py", "x = 1  # type: ignore"), (0, 0, 1));
        assert_eq!(
            counts("a.py", "x = 1  # type: ignore[attr-defined]"),
            (0, 0, 1)
        );
        assert_eq!(
            counts("a.py", "x = 1  # pyright: ignore[reportGeneralTypeIssues]"),
            (0, 0, 1)
        );
        assert_eq!(counts("a.py", "# mypy: ignore-errors\nx = 1"), (0, 0, 1));
        assert_eq!(counts("a.py", "x = 1  # type: int"), (0, 0, 0));
    }

    #[test]
    fn go_constructs() {
        assert_eq!(
            counts("a.go", "package m\nfunc f(x interface{}) {}"),
            (1, 0, 0)
        );
        assert_eq!(counts("a.go", "package m\nfunc f(x any) {}"), (1, 0, 0));
        assert_eq!(counts("a.go", "package m\nvar p unsafe.Pointer"), (1, 0, 0));
        assert_eq!(
            counts(
                "a.go",
                "package m\nfunc f(x any) { q := unsafe.Pointer(&x); _ = q }"
            ),
            (2, 0, 0)
        );
        assert_eq!(
            counts("a.go", "package m\nfunc f(x I) { w := x.(string); _ = w }"),
            (0, 1, 0)
        );
        assert_eq!(
            counts(
                "a.go",
                "package m\nfunc f(x I) string { return x.(string) }"
            ),
            (0, 1, 0)
        );
        // The ok form, and a type switch, can't panic.
        for src in [
            "package m\nfunc f(x I) { v, ok := x.(string); _, _ = v, ok }",
            "package m\nfunc f(x I) { var v, ok = x.(string); _, _ = v, ok }",
            "package m\nfunc f(x I) { var v string\nvar ok bool\nv, ok = x.(string); _, _ = v, ok }",
            "package m\nfunc f(x I) { switch x.(type) { case int: } }",
            "package m\nfunc f(x I) { if v, ok := x.(string); ok { _ = v } }",
        ] {
            assert_eq!(counts("a.go", src), (0, 0, 0), "{src}");
        }
        assert_eq!(
            counts("a.go", "package m\nfunc f() {\n\tx() //nolint:errcheck\n}"),
            (0, 0, 1)
        );
        assert_eq!(
            counts("a.go", "package m\n//nolint\nfunc f() {}"),
            (0, 0, 1)
        );
        assert_eq!(
            counts("a.go", "package m\n// not nolint here\nfunc f() {}"),
            (0, 0, 0)
        );
        // An interface with methods is not the empty one.
        assert_eq!(
            counts("a.go", "package m\ntype S interface{ String() string }"),
            (0, 0, 0)
        );
    }

    #[test]
    fn rust_constructs() {
        let one = |src: &str| assert_eq!(counts("a.rs", src), (1, 0, 0), "{src}");
        one("fn f() { let a: Box<dyn Any> = b; }");
        one("fn f() { let a: Box<dyn Any + Send> = b; }");
        one("fn f() { unsafe { g(); } }");
        one("fn f() { let a = mem::transmute::<A, B>(b); }");
        one("fn f() { let a = std::mem::transmute(b); }");
        one("fn f() { let a = b.downcast_ref::<T>(); }");
        one("fn f() { let a = b.downcast::<T>(); }");
        assert_eq!(
            counts("a.rs", "fn f() { let a = b as u8; let c = d as f64; }"),
            (0, 2, 0)
        );
        assert_eq!(counts("a.rs", "#[allow(dead_code)]\nfn f() {}"), (0, 0, 1));
        assert_eq!(
            counts("a.rs", "#![allow(clippy::all)]\nfn f() {}"),
            (0, 0, 1)
        );
        // unwrap and expect are hazards' panics; a pointer cast and other attributes aren't
        // numeric casts or suppressions; `dyn Display` is a typed trait object.
        for src in [
            "fn f() { a.unwrap(); b.expect(\"x\"); }",
            "fn f() { let a = b as *const u8; let c = d as Foo; }",
            "#[derive(Debug)]\n#[cfg(unix)]\nfn f(a: &dyn Display) {}",
            "fn f() { let a = b.downcast_to(); }",
        ] {
            assert_eq!(counts("a.rs", src), (0, 0, 0), "{src}");
        }
    }

    #[test]
    fn fragments_that_cut_a_block_are_read_inside_one() {
        // A class member and a statement in a body, as a diff's added lines are.
        assert_eq!(
            counts(
                "a.ts",
                "  foo: any;\n  bar(a: any, b: T) {\n    return b!;\n  }\n"
            ),
            (2, 1, 0)
        );
        assert_eq!(
            counts("a.go", "\tv := x.(string)\n\tvar p unsafe.Pointer\n"),
            (1, 1, 0)
        );
        assert_eq!(
            counts(
                "a.py",
                "    x: Any = 1\n    y = cast(int, z)  # type: ignore\n"
            ),
            (2, 0, 1)
        );
        assert_eq!(
            counts("a.rs", "    let a = b as u8;\n    unsafe { f() }\n"),
            (1, 1, 0)
        );
    }

    #[test]
    fn inline_tests_are_left_out() {
        let src = "fn f() { unsafe { g(); } }\n#[cfg(test)]\nmod tests {\n    fn t() { unsafe { g(); } let a = b as u8; }\n}\n";
        assert_eq!(counts("a.rs", src), (1, 0, 0));
    }

    #[test]
    fn config_replaces_defaults_per_language() {
        let config: Typing = toml::from_str(
            "[typescript]\nescape_types = [\"any\"]\nsuppressions = ['@ts-ignore']\n\n[go]\nescape_types = [\"interface{}\"]\n",
        )
        .unwrap();
        let rules = Rules::new(&config).unwrap();
        let n = |lang: Language, name: &str, src: &str| added(&rules, lang, Path::new(name), src);
        // `Function` is no longer an escape; a ts-expect-error no longer a suppression.
        assert_eq!(
            n(
                Language::TypeScript,
                "a.ts",
                "let a: Function = f; let b: any = 1;"
            ),
            (1, 0, 0)
        );
        assert_eq!(
            n(
                Language::TypeScript,
                "a.ts",
                "// @ts-expect-error\nlet a = 1;"
            ),
            (0, 0, 0)
        );
        assert_eq!(
            n(
                Language::Go,
                "a.go",
                "package m\nfunc f(x any, y interface{}) {}"
            ),
            (1, 0, 0)
        );
        // Python's defaults stay.
        assert_eq!(
            n(Language::Python, "a.py", "def f(a: Any): pass"),
            (1, 0, 0)
        );
        let bad: Typing = toml::from_str("[rust]\nsuppressions = [\"(\"]\n").unwrap();
        assert!(Rules::new(&bad).is_err());
    }

    #[test]
    fn strictness_is_read_from_the_projects_configuration() {
        let dir = std::env::temp_dir().join(format!("fp-strict-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let put = |n: &str, t: &str| std::fs::write(dir.join(n), t).unwrap();
        let both = [Language::TypeScript, Language::Python];
        let s = Strictness::detect(&[&dir], &both);
        assert_eq!(s.typescript.as_ref().map(|s| s.strict), Some(false));
        assert_eq!(s.python.as_ref().map(|s| s.strict), Some(false));
        // Only the languages the project has.
        assert_eq!(
            Strictness::detect(&[&dir], &[Language::Rust]),
            Strictness::default()
        );
        put(
            "tsconfig.json",
            "{ // c\n \"extends\": \"./base.json\", \"compilerOptions\": {} }",
        );
        put(
            "base.json",
            "{ \"compilerOptions\": { \"strict\": true, } }",
        );
        put(
            "pyproject.toml",
            "[tool.mypy]\ndisallow_any_explicit = true\n",
        );
        let s = Strictness::detect(&[&dir], &both);
        assert_eq!(s.typescript.unwrap().by, ["tsconfig.json: strict"]);
        assert_eq!(
            s.python.unwrap().by,
            ["pyproject.toml: tool.mypy.disallow_any_explicit"]
        );
        put(
            "tsconfig.json",
            "{ \"compilerOptions\": { \"noImplicitAny\": true } }",
        );
        put(
            "pyproject.toml",
            "[tool.pyright]\ntypeCheckingMode = \"strict\"\n",
        );
        let s = Strictness::detect(&[&dir], &both);
        assert_eq!(s.typescript.unwrap().by, ["tsconfig.json: noImplicitAny"]);
        assert!(s.python.unwrap().strict);
        put(
            "tsconfig.json",
            "{ \"compilerOptions\": { \"strict\": false } }",
        );
        put("pyproject.toml", "[tool.mypy]\nstrict = false\n");
        put("mypy.ini", "[mypy]\nstrict = True\n[mypy-x.*]\nfoo = 1\n");
        let s = Strictness::detect(&[&dir], &both);
        assert!(!s.typescript.unwrap().strict);
        assert_eq!(s.python.unwrap().by, ["mypy.ini: mypy strict"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
