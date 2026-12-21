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
use crate::passes::{At, Visitor};
use crate::testcode::Regions;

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
    /// Degrees of freedom in its exported interface (`crate::interface`): the sum over its
    /// exported functions and methods and its exported types' construction surfaces (public
    /// fields), the largest one, the boolean parameters among those functions, and the sum
    /// per exported interface item (`None` without any).
    pub interface_dof_sum: u32,
    pub interface_dof_max: u32,
    pub bool_params: u32,
    pub dof_per_export: Option<f64>,
    /// Its file name matches an item it declares (`store.rs` declaring `Store`); `None` for
    /// files named by convention (`mod.rs`, `lib.rs`, `__init__.py`, `index.ts`…).
    pub name_matches: Option<bool>,
    /// Comment lines per code line (inline tests left out): lines that are comments only,
    /// over lines that hold code (a line of code with a trailing comment counts as code). A
    /// doc comment's lines count here too; `doc_comment_density` says how many are docs.
    /// `None` for a file with no code lines.
    pub comment_density: Option<f64>,
    /// Doc-comment lines: Rust's `///`, `//!` and `/** ... */`, JSDoc `/** ... */`, and Python
    /// docstrings (the first string statement of a module, class or function); inline tests
    /// left out.
    pub doc_comment_lines: u32,
    /// Doc-comment lines as a share of its non-blank lines (inline tests left out): how much
    /// of the file is documentation, against `comment_density`, chatty comments. `None` for a
    /// file with no non-blank lines.
    pub doc_comment_density: Option<f64>,
    /// Comments whose words are mostly its next statement's identifiers: at least
    /// `RESTATING_MIN_WORDS` content words, `RESTATING_SHARE` or more of them in the code
    /// beside (a trailing comment) or directly after the comment (`// increment counter` over
    /// `counter += 1`). Doc comments directly above an exported item are left out
    /// (`documented_exports` covers them).
    pub restating_comments: u32,
    /// Comments naming a code-like identifier (in backticks, `snake_case`, `camelCase`, or
    /// followed by `(`) that isn't anywhere in the file or its imports: a name that is gone or
    /// was never here. A name of something in another file counts too, since this file doesn't
    /// mention it; read it as a candidate.
    pub stale_comments: u32,
    /// Type escapes, type assertions and type suppressions, each also per 100 code lines
    /// (`crate::typing`); inline tests left out.
    #[serde(flatten)]
    pub typing: crate::typing::TypeCounts,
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

/// What one line of a file is for the comment measures (1-based line `n` is `lines[n - 1]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineKind {
    /// Blank, or inside an inline test region: counted in neither comments nor code.
    pub skip: bool,
    /// Comment-only: its text outside comments and docstrings is whitespace (`#`, `//`, `/*`,
    /// a block comment's ` * ...`, `*/`, or a line of a Python docstring). A line holding code
    /// and a trailing comment is `code`, not `comment`.
    pub comment: bool,
    /// Doc-comment-only: a `///`, `//!`, `/** ... */` or JSDoc line, or a line of a Python
    /// docstring. A doc comment is a `comment` as well.
    pub doc: bool,
    /// The line holds code outside comments and docstrings.
    pub code: bool,
    /// Type escapes, assertions and suppressions that start on the line (`crate::typing`).
    pub type_escapes: u16,
    pub type_assertions: u16,
    pub type_suppressions: u16,
}

/// Comment lines per code line over the lines `start..=end` (1-based), for a function's own
/// density: `None` without code lines there.
pub fn comment_density(lines: &[LineKind], start: usize, end: usize) -> Option<f64> {
    let (mut comments, mut code) = (0usize, 0usize);
    for ln in start..=end {
        let Some(l) = lines.get(ln.saturating_sub(1)) else {
            break;
        };
        if l.skip {
            continue;
        }
        comments += usize::from(l.comment);
        code += usize::from(l.code);
    }
    (code > 0).then(|| comments as f64 / code as f64)
}

pub fn hazards(
    language: Language,
    tree: &Tree,
    code: &[u8],
    path: &Path,
    facts: &FileFacts,
    test_regions: &[(usize, usize)],
) -> Hazards {
    let none = std::collections::BTreeSet::new();
    hazards_with_lines(language, tree, code, path, facts, test_regions, &none).0
}

/// `hazards`, each line's kind (for a function's comment density as well as the file's), and
/// the exported functions' degrees of freedom (`crate::interface`). `sequential` is the
/// qualified methods that belong to a sequential pair (`crate::cohesion`).
pub fn hazards_with_lines<'a>(
    language: Language,
    tree: &Tree,
    code: &'a [u8],
    path: &Path,
    facts: &'a FileFacts,
    test_regions: &[(usize, usize)],
    sequential: &std::collections::BTreeSet<String>,
) -> (Hazards, Vec<LineKind>, Vec<crate::interface::FunctionDof>) {
    let exported_set: std::collections::HashSet<&str> =
        facts.exported.iter().map(String::as_str).collect();
    let mut pass = HazardPass::new(
        language,
        code,
        Regions::fixed(test_regions.to_vec()),
        &exported_set,
    );
    crate::passes::walk_one(tree.root_node(), &mut pass);
    pass.finish(path, facts, test_regions, sequential)
}

/// The pass behind [`hazards_with_lines`], for the combined walk: it counts the hazards node
/// by node, and [`HazardPass::finish`] adds what needs the whole file and its imports.
pub struct HazardPass<'a, 'e> {
    language: Language,
    code: &'a [u8],
    regions: Regions,
    exported: &'e std::collections::HashSet<&'e str>,
    interfaces: crate::interface::Collector,
    h: Hazards,
    gates: std::collections::BTreeSet<String>,
    comments: Vec<Comment<'a>>,
    docstrings: Vec<(usize, usize)>,
    names: std::collections::HashSet<&'a str>,
    typing: &'e crate::typing::Rules,
    type_kinds: Vec<(usize, crate::typing::Kind)>,
}

impl<'a, 'e> HazardPass<'a, 'e> {
    /// `exported` is the file's `FileFacts::exported`, known before the walk.
    pub fn new(
        language: Language,
        code: &'a [u8],
        regions: Regions,
        exported: &'e std::collections::HashSet<&'e str>,
    ) -> Self {
        HazardPass {
            language,
            code,
            regions,
            exported,
            interfaces: crate::interface::Collector::default(),
            h: Hazards::default(),
            gates: std::collections::BTreeSet::new(),
            comments: Vec::new(),
            docstrings: Vec::new(),
            names: std::collections::HashSet::new(),
            typing: crate::typing::Rules::standard(),
            type_kinds: Vec::new(),
        }
    }

    /// Count type escapes, assertions and suppressions by `rules` (the defaults otherwise).
    pub fn with_typing(mut self, rules: &'e crate::typing::Rules) -> Self {
        self.typing = rules;
        self
    }
}

impl<'t> Visitor<'t> for HazardPass<'_, '_> {
    fn enter(&mut self, at: &At<'t>) -> bool {
        let n = at.node;
        let code = self.code;
        let line = n.start_position().row + 1;
        if self.regions.contains(line) {
            return false;
        }
        let language = self.language;
        let kind = n.kind();
        if kind.contains("comment") && n.is_named() {
            self.comments.push(Comment {
                start: n.start_byte(),
                end: n.end_byte(),
                text: text(n, code),
            });
        } else if kind.contains("identifier") {
            self.names.insert(text(n, code));
        } else if kind.contains("string") {
            // Names the code spells only in strings (`"run_started"`, a config key or an env
            // var) are mentioned here as much as in an identifier: a comment on them isn't stale.
            self.names.extend(string_words(text(n, code)));
        }
        if language.family() == Language::Python
            && kind == "expression_statement"
            && is_docstring_stmt(n)
            && let Some(child) = n.named_child(0)
        {
            self.docstrings.push((child.start_byte(), child.end_byte()));
        }
        if n.is_named() {
            crate::interface::visit(language, n, code, self.exported, &mut self.interfaces);
        }
        let type_kinds = &mut self.type_kinds;
        crate::typing::visit(self.typing, language, at, code, &mut |k| {
            type_kinds.push((line, k));
        });
        count(language, n, at.depth == 1, code, &mut self.h);
        if let Some(g) = gate(language, n, code) {
            self.gates.insert(g);
        }
        true
    }
}

impl<'a> HazardPass<'a, '_> {
    /// The hazards, comment lines and interface degrees of freedom of the file walked.
    pub fn finish<'f>(
        self,
        path: &Path,
        facts: &'f FileFacts,
        test_regions: &[(usize, usize)],
        sequential: &std::collections::BTreeSet<String>,
    ) -> (Hazards, Vec<LineKind>, Vec<crate::interface::FunctionDof>)
    where
        'a: 'f,
    {
        let HazardPass {
            language,
            code,
            mut h,
            gates,
            mut comments,
            docstrings,
            names,
            interfaces,
            type_kinds,
            ..
        } = self;
        let mut names: std::collections::HashSet<&'f str> = names;
        // Names the file's imports bring in: a comment on one of them isn't stale.
        for i in &facts.imports {
            names.extend(string_words(&i.module));
            if !i.name.is_empty() && i.name != "*" {
                names.insert(i.name.as_str());
            }
            if let Some(b) = &i.binds {
                names.insert(b.as_str());
            }
        }
        names.extend(facts.reexports.iter().map(String::as_str));
        comments.sort_by_key(|c| c.start);
        let mut lines = comment_metrics(
            language,
            code,
            test_regions,
            &comments,
            &docstrings,
            facts,
            &names,
            &mut h,
        );
        for &(line, kind) in &type_kinds {
            if let Some(l) = lines.get_mut(line.saturating_sub(1)) {
                match kind {
                    crate::typing::Kind::Escape => l.type_escapes += 1,
                    crate::typing::Kind::Assertion => l.type_assertions += 1,
                    crate::typing::Kind::Suppression => l.type_suppressions += 1,
                }
            }
        }
        h.typing = crate::typing::TypeCounts::over(&lines, 1, lines.len());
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
        let dofs = crate::interface::finish(language, code, &mut h, interfaces, sequential);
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
        (h, lines, dofs)
    }
}

/// One comment node: its byte range in the file and its text.
struct Comment<'a> {
    start: usize,
    end: usize,
    text: &'a str,
}

/// Function words left out when comparing a comment with the code it describes.
const STOP: &[&str] = &[
    "a", "an", "the", "and", "or", "but", "of", "to", "in", "on", "at", "for", "from", "with",
    "by", "as", "is", "are", "was", "were", "be", "been", "being", "it", "its", "this", "that",
    "these", "those", "if", "then", "else", "when", "while", "so", "not", "no", "do", "does",
    "did", "has", "have", "had", "will", "would", "can", "could", "should", "may", "might", "we",
    "you", "they", "he", "she", "i", "here", "there", "which", "who", "what", "how", "why",
];

/// A comment counts as restating the code when it has at least this many content words…
pub const RESTATING_MIN_WORDS: usize = 2;
/// …and at least this share of them appears in the code's identifiers.
pub const RESTATING_SHARE: f64 = 0.6;

/// A doc comment node: Rust's `///` or `//!`, or `/** ... */` (Rust, TS/JS JSDoc), not the
/// empty `/**/`.
fn is_doc_comment(text: &str) -> bool {
    let t = text.trim_start();
    t.starts_with("///") || t.starts_with("//!") || (t.starts_with("/**") && t.len() > 4)
}

/// Whether a Python statement is a docstring: a lone string as the first statement of a
/// module, class or function body.
fn is_docstring_stmt(stmt: Node<'_>) -> bool {
    if stmt.named_child_count() != 1 {
        return false;
    }
    let Some(child) = stmt.named_child(0) else {
        return false;
    };
    if !matches!(child.kind(), "string" | "concatenated_string") {
        return false;
    }
    let Some(body) = stmt.parent() else {
        return false;
    };
    if !body.named_child(0).is_some_and(|c| c.id() == stmt.id()) {
        return false;
    }
    match body.kind() {
        "module" => true,
        "block" => body
            .parent()
            .is_some_and(|p| matches!(p.kind(), "function_definition" | "class_definition")),
        _ => false,
    }
}

/// Comment metrics, from the comment nodes and docstrings the walk collected and the file's
/// identifiers (`names`, plus its imports): one pass over the file's lines, no second walk.
/// Returns each line's kind.
#[allow(clippy::too_many_arguments)]
fn comment_metrics(
    language: Language,
    code: &[u8],
    test_regions: &[(usize, usize)],
    comments: &[Comment],
    docstrings: &[(usize, usize)],
    facts: &FileFacts,
    names: &std::collections::HashSet<&str>,
    h: &mut Hazards,
) -> Vec<LineKind> {
    let Ok(text) = std::str::from_utf8(code) else {
        return Vec::new();
    };
    struct Line<'a> {
        start: usize,
        end: usize,
        text: &'a str,
    }
    let mut lines: Vec<Line> = Vec::new();
    let mut off = 0;
    for l in text.split_inclusive('\n') {
        let body = l.strip_suffix('\n').unwrap_or(l);
        let body = body.strip_suffix('\r').unwrap_or(body);
        lines.push(Line {
            start: off,
            end: off + body.len(),
            text: body,
        });
        off += l.len();
    }
    if lines.is_empty() {
        return Vec::new();
    }
    let in_tests = |li: usize| -> bool {
        let line = li + 1;
        test_regions.iter().any(|&(a, b)| (a..=b).contains(&line))
    };
    let line_of = |byte: usize| -> usize {
        lines
            .partition_point(|l| l.start <= byte)
            .saturating_sub(1)
            .min(lines.len() - 1)
    };
    // Byte columns of comments (and docstrings, which mask code too) and of doc comments and
    // docstrings (which mark a comment-only line as documentation), per line.
    let mut spans: Vec<Vec<(usize, usize)>> = vec![Vec::new(); lines.len()];
    let mut doc_spans: Vec<Vec<(usize, usize)>> = vec![Vec::new(); lines.len()];
    let mut add_spans = |start: usize, end: usize, doc: bool| {
        if end <= start {
            return;
        }
        let first = line_of(start);
        let last = line_of(end - 1);
        for li in first..=last {
            let l = &lines[li];
            let a = start.max(l.start).min(l.end).saturating_sub(l.start);
            let b = end.min(l.end).max(l.start).saturating_sub(l.start);
            if b > a {
                spans[li].push((a, b));
                if doc {
                    doc_spans[li].push((a, b));
                }
            }
        }
    };
    for c in comments {
        add_spans(c.start, c.end, is_doc_comment(c.text));
    }
    for &(start, end) in docstrings {
        add_spans(start, end, true);
    }
    // The line's text outside comments and docstrings (those bytes become spaces).
    let text_outside = |li: usize, mask: &dyn Fn(usize, usize) -> bool| -> String {
        let l = &lines[li];
        let mut out = String::with_capacity(l.text.len());
        for (i, c) in l.text.char_indices() {
            if mask(li, i) {
                out.push(' ');
            } else {
                out.push(c);
            }
        }
        out
    };
    let code_text = |li: usize| -> String {
        text_outside(li, &|li, col| {
            spans[li].iter().any(|&(a, b)| a <= col && col < b)
        })
    };
    let has_code = |li: usize| -> bool { !code_text(li).trim().is_empty() };

    // Each line's kind; comment density (comment lines per code line) and doc comment lines.
    let mut kinds = vec![LineKind::default(); lines.len()];
    let (mut non_blank, mut comment_lines, mut doc_lines, mut code_lines) = (0usize, 0, 0, 0);
    for (li, line) in lines.iter().enumerate() {
        if line.text.trim().is_empty() {
            continue;
        }
        if in_tests(li) {
            kinds[li].skip = true;
            continue;
        }
        non_blank += 1;
        let code = has_code(li);
        let comment = !code;
        let doc = comment
            && line.text.char_indices().any(|(i, c)| {
                !c.is_whitespace() && doc_spans[li].iter().any(|&(a, b)| a <= i && i < b)
            });
        kinds[li] = LineKind {
            skip: false,
            comment,
            doc,
            code,
            ..LineKind::default()
        };
        comment_lines += usize::from(comment);
        doc_lines += usize::from(doc);
        code_lines += usize::from(code);
    }
    h.comment_density = (code_lines > 0).then(|| comment_lines as f64 / code_lines as f64);
    h.doc_comment_lines = doc_lines as u32;
    h.doc_comment_density = (non_blank > 0).then(|| doc_lines as f64 / non_blank as f64);

    // Doc comments directly above an exported item describe an interface: left out of
    // restating. Attributes and decorators may sit between the comment and the item.
    let exported: std::collections::HashSet<&str> =
        facts.exported.iter().map(String::as_str).collect();
    let exported_lines: std::collections::BTreeSet<usize> = facts
        .declared
        .iter()
        .filter(|d| exported.contains(d.name.as_str()))
        .map(|d| d.line)
        .collect();
    let above_exported = |last: usize| -> bool {
        let mut li = last + 1;
        while li < lines.len() {
            if in_tests(li) || lines[li].text.trim().is_empty() {
                return false;
            }
            let code = code_text(li);
            let t = code.trim();
            if t.is_empty() {
                // Another comment line (a run of `///` lines, say): keep looking.
                li += 1;
                continue;
            }
            if t.starts_with("#[") || t.starts_with("#![") || t.starts_with('@') {
                li += 1;
                continue;
            }
            return exported_lines.contains(&(li + 1));
        }
        false
    };
    // The statement starting at line `li`: that line and the following ones while a
    // parenthesis or bracket it opens is still open (up to 10 lines).
    let statement = |li: usize| -> String {
        let mut text = code_text(li);
        let mut depth = bracket_depth(&text).max(0);
        let mut j = li + 1;
        while depth > 0 && j < lines.len() && j < li + 10 {
            let more = code_text(j);
            depth += bracket_depth(&more);
            text.push(' ');
            text.push_str(&more);
            j += 1;
        }
        text
    };
    let mut restating = 0u32;
    for c in comments {
        if c.end <= c.start {
            continue;
        }
        let first = line_of(c.start);
        let last = line_of(c.end - 1);
        let doc = is_doc_comment(c.text) || language.family() == Language::Go;
        if doc && above_exported(last) {
            continue;
        }
        // The code it sits beside (on the same line, before it) or the statement directly
        // after it.
        let beside = {
            let l = &lines[first];
            let col = (c.start - l.start).min(l.text.len());
            l.text[..col].trim()
        };
        let code = if !beside.is_empty() {
            code_text(first)
        } else {
            match ((last + 1)..lines.len()).find(|&li| !in_tests(li) && has_code(li)) {
                Some(li) => statement(li),
                None => continue,
            }
        };
        let words: Vec<String> = crate::symbols::words(c.text)
            .into_iter()
            .filter(|w| !STOP.contains(&w.as_str()))
            .collect();
        if words.len() < RESTATING_MIN_WORDS {
            continue;
        }
        let code_words: std::collections::HashSet<String> =
            crate::symbols::identifiers(language, &code)
                .iter()
                .flat_map(|id| crate::symbols::words(id))
                .collect();
        let found = words.iter().filter(|w| code_words.contains(*w)).count();
        if found as f64 / words.len() as f64 >= RESTATING_SHARE {
            restating += 1;
        }
    }
    h.restating_comments = restating;
    h.stale_comments = comments
        .iter()
        .filter(|c| comment_is_stale(language, c.text, names))
        .count() as u32;
    kinds
}

/// Net count of `(` and `[` over `(` and `[` minus `)` and `]` in a piece of code.
fn bracket_depth(text: &str) -> i32 {
    text.chars().fold(0, |d, c| match c {
        '(' | '[' => d + 1,
        ')' | ']' => d - 1,
        _ => d,
    })
}

/// Whether a comment names a code-like identifier the file's code or imports don't mention.
fn comment_is_stale(
    language: Language,
    text: &str,
    names: &std::collections::HashSet<&str>,
) -> bool {
    comment_names(language, text)
        .iter()
        .any(|n| !names.contains(n.as_str()))
}

/// The code-like names a comment mentions: names in backticks (`extra_rows`, `readFile`, not
/// a path, a qualified name or a plain word), and outside them `snake_case` names and names
/// called with `(`. Capitalised prose words (`TypeScript`, `GitHub`, `kB`) aren't names.
fn comment_names(language: Language, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('`') {
        out.extend(plain_names(language, before));
        let Some((inside, tail)) = after.split_once('`') else {
            rest = after;
            break;
        };
        let inside = inside.trim();
        let inside = inside.strip_suffix("()").unwrap_or(inside).trim();
        if is_name(inside) && (shaped(inside) || hump(inside)) && !reserved(language, inside) {
            out.push(inside.to_owned());
        }
        rest = tail;
    }
    out.extend(plain_names(language, rest));
    out
}

/// Names written plainly in prose: `snake_case`, or called with `(`. A token in a path
/// (`app/__init__.py`, `models.py`, `a::b`, `x.y`) isn't one.
fn plain_names(language: Language, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut prev: Option<char> = None;
    for (i, c) in text.char_indices() {
        if c.is_alphanumeric() || c == '_' {
            if start.is_none() {
                start = Some(i);
            }
        } else if let Some(st) = start.take() {
            let pathy = matches!(prev, Some('/' | '.' | ':' | '-')) || matches!(c, '.' | '/');
            if !pathy {
                plain_name(language, &text[st..i], Some(c), &mut out);
            }
            prev = Some(c);
        } else {
            prev = Some(c);
        }
    }
    if let Some(st) = start
        && !matches!(prev, Some('/' | '.' | ':' | '-'))
    {
        plain_name(language, &text[st..], None, &mut out);
    }
    out
}

/// Keep `t` if it looks like code: two or more characters, not starting with a digit,
/// `snake_case` or called with `(`, and not a keyword or common word.
fn plain_name(language: Language, t: &str, after: Option<char>, out: &mut Vec<String>) {
    if t.chars().count() < 2
        || t.starts_with(|c: char| c.is_ascii_digit())
        || !(shaped(t) || after == Some('('))
        || reserved(language, t)
    {
        return;
    }
    out.push(t.to_owned());
}

/// `snake_case`: an underscore between word characters (not a lone `_` or a leading one).
fn shaped(t: &str) -> bool {
    t.split('_').filter(|p| !p.is_empty()).count() >= 2
}

/// `camelCase` (or `PascalCase`): a lower-case letter before an upper-case one.
fn hump(t: &str) -> bool {
    t.chars()
        .zip(t.chars().skip(1))
        .any(|(a, b)| a.is_lowercase() && b.is_uppercase())
}

/// The words in a string literal's text, as slices of it: names written only in strings.
fn string_words(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (i, c) in text.char_indices() {
        if c.is_alphanumeric() || c == '_' {
            if start.is_none() {
                start = Some(i);
            }
        } else if let Some(st) = start.take() {
            out.push(&text[st..i]);
        }
    }
    if let Some(st) = start {
        out.push(&text[st..]);
    }
    out
}

/// An identifier-shaped word: letters, digits or `_`, not starting with a digit.
fn is_name(t: &str) -> bool {
    !t.is_empty()
        && t.chars()
            .next()
            .is_some_and(|c| c.is_alphabetic() || c == '_')
        && t.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// A keyword or common word rather than a name: `symbols::identifiers` keeps names only.
fn reserved(language: Language, word: &str) -> bool {
    crate::symbols::identifiers(language, word).is_empty()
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

/// Whether a comment states a rule (`must`, `never`, `before calling`, `invariant`…).
pub(crate) fn is_rule_comment(text: &str) -> bool {
    let t = format!(" {} ", text.to_lowercase());
    RULE_WORDS.iter().any(|w| t.contains(w))
}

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
        if is_rule_comment(text(n, code)) {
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
    let mut pass = Globals::new(language, code, Regions::fixed(test_regions.to_vec()));
    crate::passes::walk_one(tree.root_node(), &mut pass);
    pass.finish()
}

/// The pass behind [`global_names`], for the combined walk.
pub struct Globals<'a> {
    language: Language,
    code: &'a [u8],
    regions: Regions,
    out: std::collections::BTreeSet<String>,
}

impl<'a> Globals<'a> {
    pub fn new(language: Language, code: &'a [u8], regions: Regions) -> Self {
        Globals {
            language,
            code,
            regions,
            out: std::collections::BTreeSet::new(),
        }
    }

    pub fn finish(self) -> Vec<String> {
        self.out.into_iter().collect()
    }
}

impl<'t> Visitor<'t> for Globals<'_> {
    fn enter(&mut self, at: &At<'t>) -> bool {
        let n = at.node;
        let line = n.start_position().row + 1;
        if self.regions.contains(line) {
            return false;
        }
        if !n.is_named() {
            return true;
        }
        let top = at.depth == 1;
        let mut h = Hazards::default();
        match (self.language, n.kind()) {
            (Language::Rust, "static_item") => {
                count(self.language, n, top, self.code, &mut h);
                if h.global_state > 0
                    && let Some(name) = n.child_by_field_name("name")
                {
                    self.out.insert(text(name, self.code).to_owned());
                }
            }
            (Language::Rust, "macro_invocation") => {
                count(self.language, n, top, self.code, &mut h);
                if h.global_state > 0 {
                    // `static NAME:` inside the macro's tokens.
                    let t = text(n, self.code);
                    for part in t.split("static").skip(1) {
                        let name: String = part
                            .trim_start()
                            .trim_start_matches("ref ")
                            .chars()
                            .take_while(|c| c.is_alphanumeric() || *c == '_')
                            .collect();
                        if !name.is_empty() {
                            self.out.insert(name);
                        }
                    }
                }
            }
            (Language::Python, "global_statement") => {
                let mut c = n.walk();
                for x in n.named_children(&mut c) {
                    self.out.insert(text(x, self.code).to_owned());
                }
            }
            (
                Language::TypeScript | Language::JavaScript,
                "variable_declaration" | "lexical_declaration",
            ) if top
                && (n.kind() == "variable_declaration"
                    || text(n, self.code).starts_with("let")) =>
            {
                let mut c = n.walk();
                for d in n.named_children(&mut c) {
                    if let Some(name) = d.child_by_field_name("name")
                        && name.kind() == "identifier"
                    {
                        self.out.insert(text(name, self.code).to_owned());
                    }
                }
            }
            (Language::Go, "var_declaration") if top => {
                for d in descendants_of(n) {
                    if d.kind() == "var_spec" {
                        let mut c = d.walk();
                        for name in d.children_by_field_name("name", &mut c) {
                            self.out.insert(text(name, self.code).to_owned());
                        }
                    }
                }
            }
            _ => {}
        }
        true
    }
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

    fn with_regions(path: &str, code: &str, regions: &[(usize, usize)]) -> Hazards {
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
            regions,
        )
    }

    #[test]
    fn comment_density_counts_trailing_comments_as_code() {
        // Rust: six non-blank lines, two comment-only (a block comment's lines), four with
        // code; the trailing comment on line 4 doesn't make a comment line.
        let code =
            "/* note\n * more */\nfn f() -> u8 {\n    let x = 1; // trailing\n    x + 1\n}\n";
        let h = of("a.rs", code);
        assert_eq!(h.comment_density, Some(2.0 / 4.0));
        assert_eq!(h.doc_comment_lines, 0);
        // TypeScript: a JSDoc line and a `//` line are comment-only, the trailing is code.
        let code = "/** Docs. */\nexport function f() {\n  // a note\n  return 1; // trailing\n}\n";
        let h = of("a.ts", code);
        // Five non-blank lines, two comment-only, three with code; one is a doc comment.
        assert_eq!(h.comment_density, Some(2.0 / 3.0));
        assert_eq!(h.doc_comment_lines, 1);
        // A file with no code lines or none at all has no density.
        assert_eq!(of("a.rs", "// only a comment\n").comment_density, None);
        let h = of("a.rs", "\n\n");
        assert_eq!((h.comment_density, h.doc_comment_density), (None, None));
    }

    #[test]
    fn doc_comments_are_counted_apart() {
        // Rust: `//!`, `///` and a `/** ... */` block; the plain `//` line is a comment, not
        // a doc comment.
        let code = "//! Module docs.\n// just a note\n/// Docs for f.\n/// More.\npub fn f() {}\n/** Block */\nfn g() {}\n";
        let h = of("a.rs", code);
        assert_eq!(h.doc_comment_lines, 4);
        // Seven non-blank lines, five comment-only (the four doc lines and the plain one).
        assert_eq!(h.comment_density, Some(5.0 / 2.0));
        assert_eq!(h.doc_comment_density, Some(4.0 / 7.0));
        // Python: docstrings of the module, a class and a method count; a string later in a
        // body is code, not a docstring.
        let code = "\"\"\"Module.\"\"\"\n\nclass A:\n    \"\"\"Class.\"\"\"\n\n    def m(self):\n        \"\"\"Method.\"\"\"\n        \"not a docstring\"\n        return 1\n";
        let h = of("a.py", code);
        // Three doc lines (comment-only), four lines of code.
        assert_eq!(h.doc_comment_lines, 3);
        assert_eq!(h.comment_density, Some(3.0 / 4.0));
        assert_eq!(h.doc_comment_density, Some(3.0 / 7.0));
        // TS/JS: JSDoc `/** ... */` lines are doc comments, a `/* ... */` block is not.
        let code = "/**\n * Docs.\n */\nexport const x = 1;\n/* block */\n";
        let h = of("a.ts", code);
        assert_eq!(h.doc_comment_lines, 3);
        // Go has no doc-comment syntax of its own: comments above an item aren't docs here.
        let h = of("a.go", "// Docs.\npackage a\n");
        assert_eq!(h.doc_comment_lines, 0);
        assert_eq!(h.doc_comment_density, Some(0.0));
    }

    #[test]
    fn restating_comments_say_the_next_statement_again() {
        // One content word is too few, though the code has `counter`.
        let code = "fn f() {\n    // counter\n    counter += 1;\n}\n";
        assert_eq!(of("a.rs", code).restating_comments, 0);
        // Three content words, two of them in the code: 2/3 is at least 60%.
        let code = "fn f() {\n    // load the config\n    load(config);\n}\n";
        assert_eq!(of("a.rs", code).restating_comments, 1);
        // One of three is below the share.
        let code = "fn f() {\n    // load the config\n    prepare(other);\n}\n";
        assert_eq!(of("a.rs", code).restating_comments, 0);
        // A trailing comment is compared with the code beside it.
        let code = "fn f() {\n    total += count; // add count to total\n}\n";
        assert_eq!(of("a.rs", code).restating_comments, 1);
        // Python, Go and TS/JS: the comment above the statement; camelCase splits into words.
        let code =
            "def f(items):\n    # count the items\n    count = len(items)\n    return count\n";
        assert_eq!(of("a.py", code).restating_comments, 1);
        let code = "package a\n\nfunc F() {\n\t// check the count\n\tcheck(count)\n}\n";
        assert_eq!(of("a.go", code).restating_comments, 1);
        let code = "function f(list) {\n  // read the file name\n  return readFileName(list);\n}\n";
        assert_eq!(of("a.ts", code).restating_comments, 1);
        let code = "const x = 1; // the unrelated note\n";
        assert_eq!(of("a.js", code).restating_comments, 0);
    }

    #[test]
    fn doc_comments_above_exports_are_left_out_of_restating() {
        // A doc comment that repeats the item's own name describes the interface, not the
        // code: left out above an exported item, counted above a private one.
        let code = "/// Load the config file.\npub fn load_config_file() {}\n";
        assert_eq!(of("a.rs", code).restating_comments, 0);
        let code = "/// Load the config file.\nfn load_config_file() {}\n";
        assert_eq!(of("a.rs", code).restating_comments, 1);
        // An attribute between the doc comment and the item doesn't change that.
        let code = "/// Load the config file.\n#[inline]\npub fn load_config_file() {}\n";
        assert_eq!(of("a.rs", code).restating_comments, 0);
        // A plain comment over an exported item still counts: it isn't a doc comment.
        let code = "// load the config file\npub fn load_config_file() {}\n";
        assert_eq!(of("a.rs", code).restating_comments, 1);
        // TS/JS: JSDoc above an exported function and a plain `//` comment above one.
        let code = "/** Load the config file. */\nexport function loadConfigFile() {}\n";
        assert_eq!(of("a.ts", code).restating_comments, 0);
        let code = "// load the config file\nexport function loadConfigFile() {}\n";
        assert_eq!(of("a.ts", code).restating_comments, 1);
        // Python docstrings of exported and private functions are documentation too.
        let code = "def load_config_file():\n    \"\"\"Load the config file.\"\"\"\n    return 1\n";
        assert_eq!(of("a.py", code).restating_comments, 0);
    }

    #[test]
    fn stale_comments_name_identifiers_the_file_lacks() {
        // Live: the name is an identifier in the file; plain prose isn't a name.
        let code =
            "// read_file reads it\nfn read_file() {}\n// the value, it is fine\nfn f() {}\n";
        assert_eq!(of("a.rs", code).stale_comments, 0);
        // Stale: the name is gone.
        let code = "// read_file stops it\nfn f() {}\n";
        assert_eq!(of("a.rs", code).stale_comments, 1);
        // Backticks, camelCase and a call: each names an identifier the file lacks; one it has
        // doesn't count, nor do a path or a keyword.
        let code = "// calls `missing_one()`\nfn f() {}\n// oldName and gone()\n// `f`, `if`, `src/a.rs`\nfn g() {}\n";
        assert_eq!(of("a.rs", code).stale_comments, 2);
        // An import brings the name in: not stale.
        let code = "use crate::x::old_name;\n// old_name is gone from here now\nfn f() {}\n";
        assert_eq!(of("a.rs", code).stale_comments, 0);
        let code = "import old_name\n# old_name was removed\n";
        assert_eq!(of("a.py", code).stale_comments, 0);
        // Go and TS/JS comment syntax.
        let code = "package a\n\n// F calls `old_name`\nfunc F() {}\n";
        assert_eq!(of("a.go", code).stale_comments, 1);
        let code = "/** Calls `oldName`. */\nexport function f() {\n  const oldName = 1;\n  return oldName;\n}\n";
        assert_eq!(of("a.ts", code).stale_comments, 0);
        let code = "/** Calls `oldName`. */\nexport function f() {}\n";
        assert_eq!(of("a.ts", code).stale_comments, 1);
    }

    #[test]
    fn inline_tests_leave_restating_and_stale_out() {
        // Lines 4..=7 are an inline test: the comment in it restates the next line and names a
        // missing identifier, and both are left out, as its lines are from the density.
        let code = "fn f() -> u8 { 1 }\n\nfn test_f() {\n    // return the count\n    // see `missing_name`\n    assert_eq!(return_the_count(1), 1);\n}\n";
        let h = with_regions("a.rs", code, &[(4, 7)]);
        assert_eq!(h.restating_comments, 0);
        assert_eq!(h.stale_comments, 0);
        // Without the region both count: `return` and `count` are words of `return_the_count`.
        let h = with_regions("a.rs", code, &[]);
        assert_eq!(h.restating_comments, 1);
        assert_eq!(h.stale_comments, 1);
    }
}
