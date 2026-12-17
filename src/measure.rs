//! Per-file and per-function metrics, from one parse of each file.

use std::path::Path;

use anyhow::{Context, Result};
use big_code_analysis::prelude::*;

use crate::nesting;
use serde::Serialize;

use crate::imports::{self, FileFacts};
use crate::lang::Language;
use crate::locality;
use crate::testcode;

/// One file's metrics.
#[derive(Clone, Debug, Serialize)]
pub struct FileMetrics {
    pub path: String,
    pub language: Language,
    pub bytes: u64,
    /// Source lines: every line from the first to the last.
    pub sloc: u64,
    /// Lexical tokens (the parser's leaves), not LLM tokens: what reading the whole file costs.
    pub lexical_tokens: u64,
    /// Of those, the tokens of code (not tests).
    pub code_tokens: u64,
    /// Of those, the tokens of tests: all of them for a test file, else its inline tests
    /// (Rust's `#[cfg(test)]` and `#[test]` items).
    pub test_tokens: u64,
    /// Distinct names its code uses (identifiers that name something defined elsewhere or here,
    /// outside its inline tests), and how many uses there are: their ratio is how diverse its
    /// names are.
    #[serde(default)]
    pub vocabulary: usize,
    #[serde(default)]
    pub name_uses: usize,
    /// Whether it is a test file by its language's conventions.
    pub is_test: bool,
    /// The lines its inline tests span (1-based, inclusive), for a file that isn't a test file.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub test_regions: Vec<(usize, usize)>,
    /// The highest cognitive complexity of any of its code functions: its worst spot. (A sum
    /// over functions would be size again.)
    pub max_cognitive: u64,
    /// The same over its test functions.
    pub max_test_cognitive: u64,
    /// The most branches (cyclomatic complexity) in any of its code functions.
    pub max_branches: u64,
    /// The deepest block nesting in any of its code functions.
    pub max_nesting: u32,
    /// Its types with two or more instance methods, and LCOM4 for each (`crate::cohesion`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub types: Vec<crate::cohesion::TypeCohesion>,
    /// The most disconnected method groups in any of its types (LCOM4); 0 without types.
    pub max_lcom4: usize,
    /// Statefulness from its types (`crate::cohesion`, research note 14): sequential coupling
    /// pairs and those whose reader branches on the member, summed over its types; the most
    /// state flowing through one method; and its methods that change the instance.
    pub sequential_pairs: usize,
    pub guarded_pairs: usize,
    pub max_state_flow: usize,
    pub mutating_methods: usize,
    /// Pairs of its functions whose names differ only by a paired verb (`open_x`/`close_x`,
    /// `start`/`stop`, `lock`/`unlock`, `begin`/`commit`, `connect`/`disconnect`...): an
    /// order callers must keep, by name (cargo-coupling's heuristic; research note 14).
    pub paired_operations: usize,
    /// Counts of panics, dropped errors, concurrency, clocks, loose types, rule comments,
    /// documented exports and name agreement (`crate::hazards`).
    pub hazards: crate::hazards::Hazards,
    pub functions: Vec<FunctionMetrics>,
    /// Imports and declarations, for the dependency graph. Not part of the output.
    #[serde(skip)]
    pub facts: FileFacts,
}

/// One function's (or method's) metrics.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FunctionMetrics {
    /// The function's name, qualified by the classes, impls or modules around it.
    pub name: String,
    pub start_line: usize,
    pub end_line: usize,
    /// Lines the function spans.
    pub sloc: u64,
    /// It is a test: in a test file, or in one of a file's inline test regions.
    pub is_test: bool,
    /// Lexical tokens in the function, nested functions included.
    pub lexical_tokens: u64,
    pub params: u64,
    pub cyclomatic: u64,
    pub cognitive: u64,
    /// The most control blocks open around any point in it (`crate::nesting`).
    pub nesting: u32,
    /// Distinct names it uses that an import of the file brings in.
    pub imported_names: usize,
    /// Distinct names it uses that the file declares at top level.
    pub local_names: usize,
    /// imported / (imported + local); `None` when it uses neither.
    pub external_ratio: Option<f64>,
    /// Mean lines from the function to the top-level definitions of the local names it uses.
    pub definition_span: Option<f64>,
    /// Comment lines per code line in the function's span, as `Hazards::comment_density` has
    /// it for the file (`None` without code lines in the span).
    #[serde(default)]
    pub comment_density: Option<f64>,
}

/// Measure one file's source.
pub fn measure_source(
    path: &Path,
    language: Language,
    grammar: LANG,
    code: &[u8],
) -> Result<FileMetrics> {
    measure_file(
        path,
        path,
        language,
        grammar,
        code,
        &testcode::TestRules::default(),
    )
}

/// Measure one file. `role_path` is its path within the project being measured, which
/// decides whether it is a test file (`tests/` as a folder of the project, not of a
/// directory above it).
pub fn measure_file(
    path: &Path,
    role_path: &Path,
    language: Language,
    grammar: LANG,
    code: &[u8],
    tests: &testcode::TestRules,
) -> Result<FileMetrics> {
    let display = path.to_string_lossy().into_owned();
    let ast = Ast::parse(Source::new(grammar, code).with_name(Some(display.clone())))
        .with_context(|| format!("parsing {display}"))?;
    let unit = ast
        .metrics(MetricsOptions::default())
        .with_context(|| format!("measuring {display}"))?;

    let mut functions = Vec::new();
    collect_functions(&unit, &mut Vec::new(), &mut functions);
    let mut facts = imports::facts(language, ast.as_tree_sitter(), code);
    let uses = locality::uses(language, ast.as_tree_sitter(), code);
    let names = locality::Names::new(&uses, &facts);
    let blocks = nesting::blocks(language, ast.as_tree_sitter());
    let types = crate::cohesion::types(language, ast.as_tree_sitter(), code);
    for f in &mut functions {
        let l = names.of(f.start_line, f.end_line);
        f.imported_names = l.imported_names;
        f.local_names = l.local_names;
        f.external_ratio = l.external_ratio;
        f.nesting = nesting::depth_in(&blocks, f.start_line, f.end_line);
        f.definition_span = l.definition_span;
    }
    let m = &unit.metrics;
    let is_test = tests.is_test_file(language, role_path);
    let inline = if is_test {
        testcode::InlineTests::default()
    } else {
        testcode::inline_tests(language, ast.as_tree_sitter(), code)
    };
    let total = m.tokens.tokens_sum();
    let test_tokens = if is_test {
        total
    } else {
        inline.tokens.min(total)
    };
    for f in &mut functions {
        f.is_test = is_test || inline.contains(f.start_line);
    }
    let worst = |tests: bool| {
        functions
            .iter()
            .filter(|f| f.is_test == tests)
            .map(|f| f.cognitive)
            .max()
            .unwrap_or(0)
    };
    let (max_cognitive, max_test_cognitive) = (worst(false), worst(true));
    facts.literals =
        crate::literals::literals(language, ast.as_tree_sitter(), code, &inline.regions);
    let own: std::collections::HashSet<&str> =
        facts.declared.iter().map(|d| d.name.as_str()).collect();
    let used: std::collections::BTreeSet<String> = uses
        .iter()
        .filter(|(line, _)| !inline.regions.iter().any(|&(a, b)| (a..=b).contains(line)))
        .filter(|(_, n)| !own.contains(n.as_str()))
        .map(|(_, n)| n.clone())
        .collect();
    facts.used = used.into_iter().collect();
    facts.globals =
        crate::hazards::global_names(language, ast.as_tree_sitter(), code, &inline.regions);
    let (hazards, lines) = crate::hazards::hazards_with_lines(
        language,
        ast.as_tree_sitter(),
        code,
        role_path,
        &facts,
        &inline.regions,
    );
    for f in &mut functions {
        f.comment_density = crate::hazards::comment_density(&lines, f.start_line, f.end_line);
    }
    let in_inline = |line: &usize| inline.regions.iter().any(|&(a, b)| (a..=b).contains(line));
    let outside: Vec<&str> = uses
        .iter()
        .filter(|(l, _)| !in_inline(l))
        .map(|(_, n)| n.as_str())
        .collect();
    let name_uses = outside.len();
    let vocabulary = outside
        .iter()
        .collect::<std::collections::HashSet<_>>()
        .len();
    Ok(FileMetrics {
        hazards,
        path: display,
        language,
        bytes: code.len() as u64,
        sloc: m.loc.sloc(),
        lexical_tokens: total,
        code_tokens: total - test_tokens,
        test_tokens,
        vocabulary,
        name_uses,
        is_test,
        test_regions: inline.regions,
        max_cognitive,
        max_test_cognitive,
        max_branches: functions
            .iter()
            .filter(|f| !f.is_test)
            .map(|f| f.cyclomatic)
            .max()
            .unwrap_or(0),
        max_lcom4: types.iter().map(|t| t.groups).max().unwrap_or(0),
        sequential_pairs: types.iter().map(|t| t.sequential_pairs).sum(),
        guarded_pairs: types.iter().map(|t| t.guarded_pairs).sum(),
        max_state_flow: types.iter().map(|t| t.max_state_flow).max().unwrap_or(0),
        mutating_methods: types.iter().map(|t| t.mutating).sum(),
        paired_operations: paired_operations(functions.iter().map(|f| f.name.as_str())),
        types,
        max_nesting: functions
            .iter()
            .filter(|f| !f.is_test)
            .map(|f| f.nesting)
            .max()
            .unwrap_or(0),
        functions,
        facts,
    })
}

/// Verbs that come in pairs, one undoing or ending what the other starts.
const PAIRED: &[(&str, &str)] = &[
    ("open", "close"),
    ("start", "stop"),
    ("lock", "unlock"),
    ("begin", "commit"),
    ("begin", "end"),
    ("acquire", "release"),
    ("connect", "disconnect"),
    ("subscribe", "unsubscribe"),
    ("attach", "detach"),
    ("register", "unregister"),
    ("mount", "unmount"),
    ("setup", "teardown"),
    ("enter", "exit"),
    ("init", "shutdown"),
    ("enable", "disable"),
    ("pause", "resume"),
    ("claim", "release"),
];

/// How many verb pairs `names` (functions, `Type.method` or plain) hold with the same rest
/// of the name in the same scope: `open_stream` and `close_stream`, `Conn.start` and
/// `Conn.stop`. Words split on `_` and on lower-to-upper case changes.
fn paired_operations<'a>(names: impl Iterator<Item = &'a str>) -> usize {
    operation_pairs(names).len()
}

/// The verb pairs `paired_operations` counts, as the two functions' names, first verb first.
pub fn operation_pairs<'a>(names: impl Iterator<Item = &'a str>) -> Vec<(String, String)> {
    let words = |s: &str| -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = String::new();
        let mut prev_lower = false;
        for c in s.chars() {
            if (c == '_' || (c.is_uppercase() && prev_lower)) && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            if c != '_' {
                cur.push(c.to_ascii_lowercase());
            }
            prev_lower = c.is_lowercase() || c.is_ascii_digit();
        }
        if !cur.is_empty() {
            out.push(cur);
        }
        out
    };
    // (scope, first word, rest of the name) -> the name
    let keys: std::collections::BTreeMap<(String, String, String), &str> = names
        .filter_map(|n| {
            let (scope, last) = n.rsplit_once('.').unwrap_or(("", n));
            let w = words(last);
            let (first, rest) = w.split_first()?;
            Some(((scope.to_owned(), first.clone(), rest.join("_")), n))
        })
        .collect();
    let mut pairs = Vec::new();
    for ((scope, first, rest), name) in &keys {
        for (a, b) in PAIRED {
            if first == a
                && let Some(other) = keys.get(&(scope.clone(), (*b).to_owned(), rest.clone()))
            {
                pairs.push(((*name).to_owned(), (*other).to_owned()));
                break;
            }
        }
    }
    pairs
}

/// Walk the space tree, recording every function with its enclosing names.
fn collect_functions<'a>(
    space: &'a FuncSpace,
    scope: &mut Vec<&'a str>,
    out: &mut Vec<FunctionMetrics>,
) {
    let named = space.kind != SpaceKind::Unit;
    let name = space.name.as_deref().unwrap_or("<anonymous>");
    if named {
        scope.push(name);
    }
    if space.kind == SpaceKind::Function {
        let m = &space.metrics;
        out.push(FunctionMetrics {
            name: scope.join("."),
            start_line: space.start_line,
            end_line: space.end_line,
            sloc: m.loc.sloc(),
            lexical_tokens: m.tokens.tokens_sum(),
            params: m.nargs.own_args(),
            cyclomatic: m.cyclomatic.cyclomatic(),
            cognitive: m.cognitive.cognitive(),
            nesting: 0,
            imported_names: 0,
            local_names: 0,
            external_ratio: None,
            definition_span: None,
            comment_density: None,
            is_test: false,
        });
    }
    for child in &space.spaces {
        collect_functions(child, scope, out);
    }
    if named {
        scope.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measure(path: &str, code: &str) -> FileMetrics {
        let (language, grammar) = Language::of(Path::new(path)).unwrap();
        measure_source(Path::new(path), language, grammar, code.as_bytes()).unwrap()
    }

    fn names(f: &FileMetrics) -> Vec<&str> {
        f.functions.iter().map(|f| f.name.as_str()).collect()
    }

    #[test]
    fn python_functions_and_methods() {
        let f = measure(
            "m.py",
            "def top(a, b):\n    if a:\n        return b\n    return a\n\nclass C:\n    def method(self, x):\n        return x\n",
        );
        assert_eq!(f.language, Language::Python);
        assert_eq!(names(&f), ["top", "C.method"]);
        let top = &f.functions[0];
        assert_eq!(top.params, 2);
        assert_eq!(top.cyclomatic, 2);
        assert_eq!((top.start_line, top.end_line), (1, 4));
        assert!(f.lexical_tokens > top.lexical_tokens);
    }

    #[test]
    fn typescript_functions() {
        let f = measure(
            "m.ts",
            "export function add(a: number, b: number): number {\n  return a + b;\n}\nclass K { run(x: string) { if (x) { return 1; } return 0; } }\n",
        );
        assert_eq!(names(&f), ["add", "K.run"]);
        assert_eq!(f.functions[0].params, 2);
        assert_eq!(f.functions[1].cyclomatic, 2);
    }

    #[test]
    fn rust_functions_in_impls() {
        let f = measure(
            "m.rs",
            "fn free(a: u8) -> u8 { a }\nstruct S;\nimpl S {\n    fn m(&self, x: u8) -> u8 { if x > 0 { 1 } else { 0 } }\n}\n",
        );
        assert_eq!(names(&f), ["free", "S.m"]);
        assert_eq!(f.functions[1].cyclomatic, 2);
    }

    #[test]
    fn go_functions_and_methods() {
        let f = measure(
            "m.go",
            "package m\n\nfunc Add(a, b int) int {\n\treturn a + b\n}\n\ntype T struct{}\n\nfunc (t T) Run(x int) int {\n\tif x > 0 {\n\t\treturn 1\n\t}\n\treturn 0\n}\n",
        );
        assert_eq!(f.functions.len(), 2);
        assert_eq!(f.functions[0].params, 2);
        assert_eq!(f.functions[1].cyclomatic, 2);
    }

    #[test]
    fn paired_operations_by_name() {
        let names = [
            "Conn.open",
            "Conn.close",
            "open_stream",
            "close_stream",
            "startServer",
            "stopServer",
            "start",
            "lock_table",
            "Other.close",
        ];
        // Conn.open/close, open/close_stream, start/stopServer; lone start, lock_table, and
        // Other.close (no open in Other).
        assert_eq!(paired_operations(names.iter().copied()), 3);
    }

    #[test]
    fn file_totals_add_up() {
        let f = measure(
            "m.py",
            "def a():\n    pass\n\ndef b(x):\n    if x:\n        pass\n",
        );
        assert_eq!(f.max_cognitive, 1);
        assert_eq!(f.max_branches, 2);
        assert_eq!(f.code_tokens, f.lexical_tokens);
        assert_eq!(f.sloc, 6);
        assert_eq!(f.bytes, 52);
    }
    #[test]
    fn function_comment_density() {
        let f = measure(
            "a.rs",
            "fn f() {\n    // count the items\n    let count = 1;\n    count\n}\n",
        );
        // The function's span is lines 1..=5: one comment line, four with code.
        assert_eq!(f.functions[0].comment_density, Some(0.25));
        assert_eq!(f.hazards.comment_density, Some(0.25));
        // A function with no comment line has zero density, not none.
        let f = measure("a.rs", "fn g() {\n    let x = 1;\n}\n");
        assert_eq!(f.functions[0].comment_density, Some(0.0));
    }
}
