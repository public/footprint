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
#[derive(Clone, Debug, Serialize, serde::Deserialize)]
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
    /// Share of short, non-conventional identifier uses, weighted by their scope.
    #[serde(default)]
    pub opaque_name_share: Option<f64>,
    /// The denominator of `opaque_name_share`, for combining file measures.
    #[serde(default)]
    pub name_scope_weight: u64,
    /// Whether it is a test file by its language's conventions.
    pub is_test: bool,
    /// The lines its inline tests span (1-based, inclusive), for a file that isn't a test file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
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
    /// Lines of its functions that share tokens with a copy elsewhere (`crate::clones`), and
    /// their share of its lines; filled in once the project's files are all measured.
    pub duplicated_lines: u64,
    pub duplicated_share: f64,
    /// Its functions' normalised tokens, for the clone detector. Not part of the output.
    #[serde(skip)]
    pub clone_tokens: Vec<crate::clones::tokens::FnTokens>,
    /// Whether the detector ran over the project this file is in: the two measures above are 0
    /// when it did not, which is not a measure of 0. Not part of the output.
    #[serde(skip)]
    pub clones_run: bool,
    /// Its places of rules repeated in other functions (`crate::repeats`), the rules among them
    /// and the lines they cover; filled in with the clones. `None` (left out of the JSON) when the
    /// detector did not run, which is not a measured 0.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repeats: Vec<crate::repeats::Place>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeated_rules: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule_lines: Option<u64>,
    /// Whether the repeated-rule detector ran over the project this file is in. Not part of the
    /// output.
    #[serde(skip)]
    pub repeats_run: bool,
    /// Its definitions and what they use, for the dead-code sweep (`crate::dead`). Kept only
    /// where the clones are looked for, in the languages the sweep reads. Not part of the output.
    #[serde(skip)]
    pub dead_facts: Option<Box<crate::dead::Facts>>,
    /// The definitions nothing reaches from the roots, outermost only, with their confidence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dead: Vec<crate::dead::Dead>,
    /// Definitions that only tests reach (their roots left out).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub test_only: Vec<crate::dead::TestOnly>,
    /// The measures of `dead`; `None` (left out of the JSON) where the sweep did not run, which
    /// is not a measured 0. `dead_definitions` and `dead_density` count high and medium items
    /// only; low items (a string spells the name) are in `dead` and in `dead_low`, not counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dead_definitions: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dead_density: Option<f64>,
    /// The lines of dead code and the lines of code `dead_density` is the share of; for the
    /// project's own share. Not part of the output.
    #[serde(skip)]
    pub dead_code_lines: (u32, u32),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dead_high: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dead_medium: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dead_low: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_only_definitions: Option<u64>,
    /// Public API definitions of a Rust or Python library that nothing in the project uses.
    /// `None` (left out of the JSON) for TypeScript and Go, which do not have this measure;
    /// never part of `dead_definitions`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unused_api: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unused_api_items: Vec<crate::dead::UnusedApi>,
    /// Whether the sweep ran over the project this file is in. Not part of the output.
    #[serde(skip)]
    pub dead_run: bool,
    /// The first line where fp's parser couldn't make sense of its code, if it found one: what
    /// fp measured past it may be partial, so a clean result for the file isn't one fp can
    /// vouch for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parse_error: Option<usize>,
    /// Imports and declarations, for the dependency graph. Not part of the output.
    #[serde(skip)]
    pub facts: FileFacts,
}

/// The first line (1-based) where fp's parser couldn't make sense of `tree` (a syntax error or
/// a missing token), if any.
///
/// Only TypeScript's `in`/`out` variance modifiers are passed over (ts and tsx, not JavaScript
/// read with the TSX grammar): the grammar reads the first modifier word as the parameter's
/// `type_identifier` and flags the real name after it as an ERROR (or, after a simple `<in T>`
/// or `<out T>`, flags the name as a sibling of that parameter). Those errors are not faults:
/// ```text
/// type_parameters "<out O = unknown>"
///   <
///   type_parameter "out O = unknown"
///     type_identifier "out"
///     ERROR "O"
///       identifier "O"
///     default_type "= unknown"
///   >
/// ```
pub fn first_error_line(
    tree: &big_code_analysis::tree_sitter::Tree,
    language: Language,
    code: &[u8],
) -> Option<usize> {
    first_unpassed_error(tree.root_node(), language, code).map(|node| node.start_position().row + 1)
}

/// The first error or missing node in document order that is not a passed-over TypeScript
/// variance modifier. Walks with one cursor, so a deep tree can't overflow the stack and a
/// wide one costs its nodes, not their square.
fn first_unpassed_error<'t>(
    root: big_code_analysis::tree_sitter::Node<'t>,
    language: Language,
    code: &[u8],
) -> Option<big_code_analysis::tree_sitter::Node<'t>> {
    if !root.has_error() {
        return None;
    }
    let variance = language == Language::TypeScript;
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        if node.is_missing() {
            return Some(node);
        }
        if node.is_error() {
            if !(variance && is_variance_modifier_error(node, code)) {
                return Some(node);
            }
        } else if node.has_error() {
            // A normal node carrying an error: descend to its first child that does.
            let mut found = false;
            if cursor.goto_first_child() {
                loop {
                    if cursor.node().has_error() {
                        found = true;
                        break;
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
                if found {
                    continue;
                }
                cursor.goto_parent();
            }
            // The old walk reported a node that says it has an error though none of its
            // children does.
            return Some(node);
        }
        // A passed-over error (or a node without error): next error-bearing sibling, else
        // climb to the next ancestor with one.
        let mut moved = false;
        loop {
            while cursor.goto_next_sibling() {
                if cursor.node().has_error() {
                    moved = true;
                    break;
                }
            }
            if moved {
                break;
            }
            if !cursor.goto_parent() {
                return None;
            }
        }
    }
}

/// Whether `node` is the ERROR tree-sitter-typescript makes from a variance modifier:
/// either a child of `type_parameter` directly after its `in`/`out` `type_identifier`, or a
/// child of `type_parameters` directly after a `type_parameter` that ends with that
/// `type_identifier`. Its children are one identifier (the real name), or, after `in`, two
/// identifiers whose first is `out` (`<in out NAME>`).
fn is_variance_modifier_error(node: big_code_analysis::tree_sitter::Node, code: &[u8]) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    let modifier = match parent.kind() {
        "type_parameter" => {
            if !parent
                .parent()
                .is_some_and(|p| p.kind() == "type_parameters")
            {
                return false;
            }
            let Some(previous) = node.prev_sibling() else {
                return false;
            };
            if previous.kind() != "type_identifier" {
                return false;
            }
            variance_modifier(previous, code)
        }
        "type_parameters" => {
            let Some(previous) = node.prev_sibling() else {
                return false;
            };
            if previous.kind() != "type_parameter" {
                return false;
            }
            let Some(index) = previous.child_count().checked_sub(1) else {
                return false;
            };
            let Some(last) = previous.child(index as u32) else {
                return false;
            };
            if last.kind() != "type_identifier" {
                return false;
            }
            variance_modifier(last, code)
        }
        _ => return false,
    };
    let Some(modifier) = modifier else {
        return false;
    };
    match node.child_count() {
        1 => node
            .child(0)
            .is_some_and(|child| is_error_identifier(child, code)),
        2 => {
            if modifier != b"in" {
                return false;
            }
            let Some(first) = node.child(0) else {
                return false;
            };
            let Some(second) = node.child(1) else {
                return false;
            };
            is_error_identifier(first, code)
                && code
                    .get(first.byte_range())
                    .is_some_and(|text| text == b"out")
                && is_error_identifier(second, code)
        }
        _ => false,
    }
}

/// The variance modifier `node` spells, if it is `in` or `out`.
fn variance_modifier<'a>(
    node: big_code_analysis::tree_sitter::Node,
    code: &'a [u8],
) -> Option<&'a [u8]> {
    let text = code.get(node.byte_range())?;
    (text == b"in" || text == b"out").then_some(text)
}

/// A plain identifier child of an ERROR that can name a type parameter, with no error or
/// missing node of its own.
fn is_error_identifier(node: big_code_analysis::tree_sitter::Node, code: &[u8]) -> bool {
    node.kind() == "identifier"
        && !node.is_error()
        && !node.is_missing()
        && !node.has_error()
        && code
            .get(node.byte_range())
            .is_some_and(|name| !is_reserved_word(name))
}

/// Words ECMAScript reserves, those of strict mode and modules included: none can name a type parameter there.
fn is_reserved_word(name: &[u8]) -> bool {
    const RESERVED: &str = concat!(
        "await break case catch class const continue debugger default delete do else enum ",
        "export extends false finally for function if implements import in instanceof ",
        "interface let new null package private protected public return static super ",
        "switch this throw true try typeof var void while with yield"
    );
    std::str::from_utf8(name).is_ok_and(|name| RESERVED.split(' ').any(|word| word == name))
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// One function's (or method's) metrics.
#[derive(serde::Deserialize, Clone, Debug, Default, PartialEq, Serialize)]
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
    /// Share of short, non-conventional identifier uses in this function.
    #[serde(default)]
    pub opaque_name_share: Option<f64>,
    /// Comment lines per code line in the function's span, as `Hazards::comment_density` has
    /// it for the file (`None` without code lines in the span).
    #[serde(default)]
    pub comment_density: Option<f64>,
    /// Type escapes, assertions and suppressions in the function's span, and each per 100 code
    /// lines (`crate::typing`).
    #[serde(flatten)]
    pub typing: crate::typing::TypeCounts,
    /// Its degrees of freedom as an exported interface when it is one (0 for a private or
    /// unexported function, see `crate::interface`).
    #[serde(default)]
    pub interface_dof: u32,
    /// Lines of it that share tokens with a copy (`crate::clones`).
    pub duplicated_lines: u64,
    /// Its normalised tokens when the clone detector compares it, else 0.
    pub compared_tokens: usize,
    /// How many copies it has (`copies` lists the most similar).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub copy_count: usize,
    /// The functions it is a copy of, with where they are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub copies: Vec<crate::clones::Copy>,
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
        code,
        &testcode::TestRules::default()
            .with_clone_tokens(false)
            .inputs(language, grammar, path, path, true),
    )
}

/// `file`'s clone tokens again, each literal kept in its token's id (the tokens line up with
/// `file.clone_tokens`, one for one, and differ only where a literal's text does): `code` is the
/// source `file` was measured from.
pub fn clone_tokens_keeping_literals(
    file: &FileMetrics,
    language: Language,
    grammar: LANG,
    code: &[u8],
) -> Result<Vec<crate::clones::tokens::FnTokens>> {
    let ast = Ast::parse(Source::new(grammar, code).with_name(Some(file.path.clone())))
        .with_context(|| format!("parsing {}", file.path))?;
    let mut pass = crate::clones::tokens::Tokenise::new(language, code).keeping_literals();
    crate::passes::walk_one(ast.as_tree_sitter().root_node(), &mut pass);
    Ok(clone_tokens_of(&file.functions, pass.finish()))
}

/// What the passes that read a file's syntax tree found.
struct Walked {
    facts: imports::FileFacts,
    uses: Vec<(usize, String)>,
    blocks: Vec<(usize, u32)>,
    inline: testcode::InlineTests,
    literals: Vec<String>,
    globals: Vec<String>,
    hazards: crate::hazards::Hazards,
    lines: Vec<crate::hazards::LineKind>,
    dofs: Vec<crate::interface::FunctionDof>,
    clone_tokens: Vec<((usize, usize), crate::clones::tokens::FnTokens)>,
    dead_facts: Option<crate::dead::Facts>,
}

/// Every pass that reads a file's tree, in one walk of it (see [`crate::passes`]).
///
/// The passes that leave inline tests out find them in the same walk, before they reach the
/// code they hold. When a test region starts on a line a visited node is on already (an item
/// opening on the line of the `#[cfg(test)]` inside it), the walk is made again knowing them.
#[allow(clippy::too_many_arguments)]
fn walk_file(
    language: Language,
    tree: &big_code_analysis::tree_sitter::Tree,
    code: &[u8],
    role_path: &Path,
    is_test: bool,
    sequential: &std::collections::BTreeSet<String>,
    typing: &crate::typing::Rules,
    clone_tokens: bool,
) -> Walked {
    let walked = walk_once(
        language,
        tree,
        code,
        role_path,
        is_test,
        sequential,
        typing,
        clone_tokens,
        testcode::Regions::found(),
    );
    match walked {
        (walked, false) => walked,
        (walked, true) => {
            let known = testcode::Regions::fixed(walked.inline.regions.clone());
            walk_once(
                language,
                tree,
                code,
                role_path,
                is_test,
                sequential,
                typing,
                clone_tokens,
                known,
            )
            .0
        }
    }
}

/// One walk; whether it needs another with the test regions known.
#[allow(clippy::too_many_arguments)]
fn walk_once(
    language: Language,
    tree: &big_code_analysis::tree_sitter::Tree,
    code: &[u8],
    role_path: &Path,
    is_test: bool,
    sequential: &std::collections::BTreeSet<String>,
    typing: &crate::typing::Rules,
    clone_tokens: bool,
    regions: testcode::Regions,
) -> (Walked, bool) {
    use crate::passes::Visitor;
    let mut import_pass = imports::ImportPass::new(language, tree, code);
    let exported_names = import_pass.exported().to_vec();
    let exported: std::collections::HashSet<&str> =
        exported_names.iter().map(String::as_str).collect();
    let mut uses = locality::Uses::new(language, code);
    let mut blocks = nesting::Blocks::new(language);
    // A test file is all tests, and only Rust has tests inside files that aren't.
    let tests_inline = !is_test && language == Language::Rust;
    let mut inline_pass = testcode::InlineTestPass::new(code, regions.clone());
    let mut literals = crate::literals::Literals::new(language, code, regions.clone());
    let mut globals = crate::hazards::Globals::new(language, code, regions.clone());
    let mut hazard_pass =
        crate::hazards::HazardPass::new(language, code, regions.clone(), &exported)
            .with_typing(typing);
    let mut clone_pass = crate::clones::tokens::Tokenise::new(language, code);
    let dead_on = clone_tokens
        && matches!(
            language,
            Language::Python
                | Language::Rust
                | Language::TypeScript
                | Language::JavaScript
                | Language::Go
        );
    let mut dead_pass = crate::dead::facts::DeadPass::new(language, code);
    let mut visitors: Vec<&mut dyn Visitor<'_>> = vec![
        &mut import_pass,
        &mut uses,
        &mut blocks,
        &mut literals,
        &mut globals,
        &mut hazard_pass,
    ];
    if tests_inline {
        visitors.push(&mut inline_pass);
    }
    if clone_tokens {
        visitors.push(&mut clone_pass);
    }
    if dead_on {
        visitors.push(&mut dead_pass);
    }
    crate::passes::walk(tree.root_node(), &mut visitors);
    drop(visitors);
    let rerun = tests_inline && inline_pass.needs_known_regions();
    let inline = if tests_inline {
        inline_pass.finish()
    } else {
        testcode::InlineTests::default()
    };
    let facts = import_pass.finish();
    let (hazards, lines, dofs) = hazard_pass.finish(role_path, &facts, &inline.regions, sequential);
    let walked = Walked {
        uses: uses.finish(),
        blocks: blocks.finish(),
        literals: literals.finish(),
        globals: globals.finish(),
        facts,
        inline,
        hazards,
        lines,
        dofs,
        clone_tokens: clone_pass.finish(),
        dead_facts: dead_on.then(|| dead_pass.finish()),
    };
    (walked, rerun)
}

/// Measure one file. `role_path` is its path within the project being measured, which
/// decides whether it is a test file (`tests/` as a folder of the project, not of a
/// directory above it).
pub fn measure_file(
    path: &Path,
    role_path: &Path,
    code: &[u8],
    inputs: &testcode::MeasureInputs,
) -> Result<FileMetrics> {
    Ok(measure_file_inner(path, role_path, code, inputs, false)?.0)
}

/// Like [`measure_file`], and also the hazard spots from the same parse: measuring and
/// spotting a side costs one syntax tree. In a non-test file, spots exclude inline tests; in a
/// test file they may include them, but the caller does not use those spots.
pub fn measure_file_with_spots(
    path: &Path,
    role_path: &Path,
    code: &[u8],
    inputs: &testcode::MeasureInputs,
) -> Result<(FileMetrics, Vec<crate::hazards::Spot>)> {
    measure_file_inner(path, role_path, code, inputs, true)
}

fn measure_file_inner(
    path: &Path,
    role_path: &Path,
    code: &[u8],
    inputs: &testcode::MeasureInputs,
    with_spots: bool,
) -> Result<(FileMetrics, Vec<crate::hazards::Spot>)> {
    let testcode::MeasureInputs {
        language,
        grammar,
        is_test,
        header_counts: _,
        typing,
        clone_tokens: keep_tokens,
    } = *inputs;
    let display = path.to_string_lossy().into_owned();
    let ast = Ast::parse(Source::new(grammar, code).with_name(Some(display.clone())))
        .with_context(|| format!("parsing {display}"))?;
    let unit = ast
        .metrics(MetricsOptions::default())
        .with_context(|| format!("measuring {display}"))?;

    let mut functions = Vec::new();
    collect_functions(&unit, &mut Vec::new(), &mut functions);
    let types = crate::cohesion::types(language, ast.as_tree_sitter(), code);
    let sequential: std::collections::BTreeSet<String> = types
        .iter()
        .flat_map(|t| t.sequential_methods.iter().cloned())
        .collect();
    let walked = walk_file(
        language,
        ast.as_tree_sitter(),
        code,
        role_path,
        is_test,
        &sequential,
        typing,
        keep_tokens,
    );
    let Walked {
        mut facts,
        uses,
        blocks,
        inline,
        literals,
        globals,
        hazards,
        lines,
        dofs,
        clone_tokens,
        mut dead_facts,
    } = walked;
    let names = locality::Names::new(&uses, &facts);
    for f in &mut functions {
        let l = names.of(f.start_line, f.end_line);
        f.imported_names = l.imported_names;
        f.local_names = l.local_names;
        f.external_ratio = l.external_ratio;
        f.nesting = nesting::depth_in(&blocks, f.start_line, f.end_line);
        f.definition_span = l.definition_span;
    }
    let m = &unit.metrics;
    let total = m.tokens.tokens_sum();
    let test_tokens = if is_test {
        total
    } else {
        inline.tokens.min(total)
    };
    for f in &mut functions {
        f.is_test = is_test || inline.contains(f.start_line);
    }
    let clone_tokens = clone_tokens_of(&functions, clone_tokens);
    if let Some(d) = dead_facts.as_mut() {
        let code_in = |a: u32, b: u32| -> u32 {
            (a..=b)
                .filter(|&l| lines.get(l as usize - 1).is_some_and(|k| k.code && !k.skip))
                .count() as u32
        };
        for def in &mut d.defs {
            def.test |= is_test || inline.contains(def.start as usize);
            def.code_lines = code_in(def.start, def.end);
        }
        d.code_lines = lines.iter().filter(|k| k.code && !k.skip).count() as u32;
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
    facts.literals = literals;
    let own: std::collections::HashSet<&str> =
        facts.declared.iter().map(|d| d.name.as_str()).collect();
    let used: std::collections::BTreeSet<String> = uses
        .iter()
        .filter(|(line, _)| !inline.regions.iter().any(|&(a, b)| (a..=b).contains(line)))
        .filter(|(_, n)| !own.contains(n.as_str()))
        .map(|(_, n)| n.clone())
        .collect();
    facts.used = used.into_iter().collect();
    facts.globals = globals;
    for f in &mut functions {
        let start = uses.partition_point(|(line, _)| *line < f.start_line);
        let end = uses.partition_point(|(line, _)| *line <= f.end_line);
        let (opaque, total) =
            name_weights(uses[start..end].iter().map(|(_, name)| (name.as_str(), 1)));
        f.opaque_name_share = (total > 0).then(|| opaque as f64 / total as f64);
        f.comment_density = crate::hazards::comment_density(&lines, f.start_line, f.end_line);
        f.typing = crate::typing::TypeCounts::over(&lines, f.start_line, f.end_line);
        if let Some(d) = dofs
            .iter()
            .filter(|d| d.start_line <= f.start_line && f.start_line <= d.end_line)
            .filter(|d| {
                f.name == d.name
                    || f.name.ends_with(&format!(".{}", d.name))
                    || f.name.ends_with(&format!("::{}", d.name))
            })
            .min_by_key(|d| d.end_line - d.start_line)
        {
            f.interface_dof = d.dof;
        }
    }
    let in_inline = |line: &usize| inline.regions.iter().any(|&(a, b)| (a..=b).contains(line));
    let outside: Vec<&str> = uses
        .iter()
        .filter(|(l, _)| !in_inline(l))
        .map(|(_, n)| n.as_str())
        .collect();
    let name_uses = outside.len();
    // Weight occurrences outside function spans more heavily, including class bodies. This is
    // the lexical location of a use, not a resolved binding or a measure of its visibility.
    // Sized by the functions themselves: a file that is not UTF-8 has no `lines`.
    let last = functions.iter().map(|f| f.end_line).max().unwrap_or(0);
    let mut changes = vec![0i32; last + 2];
    for f in &functions {
        let start = f.start_line.min(last);
        let end = f.end_line + 1;
        changes[start] += 1;
        changes[end] -= 1;
    }
    let mut inside = 0;
    for change in &mut changes {
        inside += *change;
        *change = inside;
    }
    let (opaque, name_scope_weight) = name_weights(
        uses.iter()
            .filter(|(line, _)| !in_inline(line))
            .map(|(line, name)| {
                let weight = if changes.get(*line).is_some_and(|n| *n > 0) {
                    1
                } else {
                    3
                };
                (name.as_str(), weight)
            }),
    );
    let opaque_name_share =
        (name_scope_weight > 0).then(|| opaque as f64 / name_scope_weight as f64);
    let vocabulary = outside
        .iter()
        .collect::<std::collections::HashSet<_>>()
        .len();
    let spots = if with_spots {
        crate::hazards::spots(language, ast.as_tree_sitter(), code, &inline.regions)
    } else {
        Vec::new()
    };
    Ok((
        FileMetrics {
            parse_error: first_error_line(ast.as_tree_sitter(), language, code),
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
            opaque_name_share,
            name_scope_weight,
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
            clone_tokens,
            duplicated_lines: 0,
            duplicated_share: 0.0,
            clones_run: false,
            repeats: Vec::new(),
            repeated_rules: None,
            rule_lines: None,
            repeats_run: false,
            dead_facts: dead_facts.map(Box::new),
            dead: Vec::new(),
            test_only: Vec::new(),
            dead_definitions: None,
            dead_density: None,
            dead_code_lines: (0, 0),
            dead_high: None,
            dead_medium: None,
            dead_low: None,
            test_only_definitions: None,
            unused_api: None,
            unused_api_items: Vec::new(),
            dead_run: false,
            facts,
        },
        spots,
    ))
}

/// The tokens of each code function that has some, by its index in `functions`.
///
/// The tokeniser makes one entry for every function it meets, in document order, and the
/// function list is in document order too, so the functions that start and end on the same
/// rows (a one-line `fn a() {} fn b() {}`, curried arrows, a closure in a one-line function)
/// take the entries of that row pair in turn. When the two disagree on how many there are
/// (a kind of function one lists and the other doesn't), the longest sequence goes to the first
/// function instead: the outer one, which comes first.
fn clone_tokens_of(
    functions: &[FunctionMetrics],
    found: Vec<((usize, usize), crate::clones::tokens::FnTokens)>,
) -> Vec<crate::clones::tokens::FnTokens> {
    type Rows = (usize, usize);
    let mut entries: std::collections::HashMap<Rows, Vec<crate::clones::tokens::FnTokens>> =
        std::collections::HashMap::new();
    for (rows, t) in found {
        entries.entry(rows).or_default().push(t);
    }
    let key = |f: &FunctionMetrics| (f.start_line.saturating_sub(1), f.end_line.saturating_sub(1));
    let mut listed: std::collections::HashMap<Rows, usize> = std::collections::HashMap::new();
    for f in functions {
        *listed.entry(key(f)).or_default() += 1;
    }
    for (rows, tokens) in &mut entries {
        if listed.get(rows) == Some(&tokens.len()) {
            // In step: entry i is function i of this row pair; leave them in order.
            continue;
        }
        // Not in step: the longest first, popped from the end of an ascending list, and the
        // others (empty ones included) after it.
        tokens.sort_by_key(|t| t.ids.len());
    }
    let in_step: std::collections::HashSet<Rows> = entries
        .iter()
        .filter(|(rows, t)| listed.get(*rows) == Some(&t.len()))
        .map(|(rows, _)| *rows)
        .collect();
    let mut seen: std::collections::HashMap<Rows, usize> = std::collections::HashMap::new();
    let mut out = Vec::new();
    for (i, f) in functions.iter().enumerate() {
        let rows = key(f);
        let nth = seen.entry(rows).or_default();
        let taken = entries.get_mut(&rows).and_then(|t| {
            if in_step.contains(&rows) {
                let t = std::mem::take(&mut t[*nth]);
                Some(t)
            } else {
                t.pop()
            }
        });
        *nth += 1;
        if f.is_test {
            continue;
        }
        if let Some(mut t) = taken
            && (!t.ids.is_empty() || !t.subs.is_empty())
        {
            t.function = i;
            out.push(t);
        }
    }
    out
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

/// Sum identifier-use weights and the part carried by short, non-conventional names.
fn name_weights<'a>(names: impl Iterator<Item = (&'a str, u64)>) -> (u64, u64) {
    const CONVENTIONAL: &[&str] = &[
        "i", "j", "k", "x", "y", "z", "id", "db", "os", "sys", "re", "io", "ui", "ip", "ok", "on",
        "to", "of", "in", "as", "if", "is", "at", "or", "no", "up", "do",
    ];
    let mut opaque = 0;
    let mut total = 0;
    for (name, weight) in names {
        let name = name.trim_matches('_').to_lowercase();
        if name.is_empty() || matches!(name.as_str(), "self" | "cls") {
            continue;
        }
        total += weight;
        if name.chars().count() <= 2 && !CONVENTIONAL.contains(&name.as_str()) {
            opaque += weight;
        }
    }
    (opaque, total)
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
            opaque_name_share: None,
            comment_density: None,
            typing: crate::typing::TypeCounts::default(),
            interface_dof: 0,
            duplicated_lines: 0,
            compared_tokens: 0,
            copy_count: 0,
            copies: Vec::new(),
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

    #[test]
    fn a_syntax_error_is_kept_with_its_first_line() {
        assert_eq!(measure("ok.rs", "fn a() {}\n").parse_error, None);
        let broken = measure("bad.rs", "fn a() {}\n\nfn b( {\n    let x = ;\n}\n");
        assert_eq!(broken.parse_error, Some(3));
    }

    fn variance_source(ext: &str, decl: &str) -> String {
        let template = r#"export function before(a: number): number {
  if (a > 0) { return a + 1; }
  return 0;
}

export class Before {
  methodOne(a: number): number {
    try { return a + 1; } catch (e) {}
    return a;
  }
}

DECL

export function after(a: number): number {
  if (a === 1) return 1;
  if (a === 2) return 2;
  if (a === 3) return 3;
  if (a === 4) return 4;
  if (a === 5) return 5;
  if (a === 6) return 6;
  if (a === 7) return 7;
  if (a === 8) return 8;
  if (a === 9) return 9;
  if (a === 10) return 10;
  if (a === 11) return 11;
  return 0;
}

export function drops(a: number): number {
  try { a += 1; } catch (e) {}
  try { a += 2; } catch (e) {}
  try { a += 3; } catch (e) {}
  return a;
}

export class After {
  methodThree(y: number): number { if (y > 1) { return y; } return 0; }
  methodFour(y: number): number { try { return y + 1; } catch (e) {} return y; }
}
"#;
        let mut source = template.replace("DECL", decl);
        if ext == "tsx" {
            source.push_str("export function View() { return <div />; }\n");
        }
        source
    }

    #[test]
    fn typescript_variance_modifiers_are_passed_over() {
        let accepted = [
            (
                "ts",
                "export interface Foo<out O = unknown> { x: O; }",
                "export interface Foo<O = unknown> { x: O; }",
            ),
            (
                "ts",
                "export interface Foo<in O = unknown> { x: O; }",
                "export interface Foo<O = unknown> { x: O; }",
            ),
            (
                "ts",
                "export interface Foo<in out O = unknown> { x: O; }",
                "export interface Foo<O = unknown> { x: O; }",
            ),
            (
                "ts",
                "export interface Foo<in    out    O = unknown> { x: O; }",
                "export interface Foo<O = unknown> { x: O; }",
            ),
            (
                "ts",
                "export interface Foo<out T extends U> { x: T; }",
                "export interface Foo<T extends U> { x: T; }",
            ),
            (
                "ts",
                "export interface Foo<in A, out B = X> { a: A; b: B; }",
                "export interface Foo<A, B = X> { a: A; b: B; }",
            ),
            (
                "ts",
                "export type Box<out T> = { value: T };",
                "export type Box<T> = { value: T };",
            ),
            (
                "ts",
                "export class Box<out T> { value?: T; get(): T | undefined { return this.value; } }",
                "export class Box<T> { value?: T; get(): T | undefined { return this.value; } }",
            ),
            (
                "ts",
                "export class Pair<in out T> { value?: T; }",
                "export class Pair<T> { value?: T; }",
            ),
            (
                "ts",
                "export abstract class Base<in T> { abstract get(): T; }",
                "export abstract class Base<T> { abstract get(): T; }",
            ),
            (
                "ts",
                "export type Fn = <out T>(x: T) => T;",
                "export type Fn = <T>(x: T) => T;",
            ),
            (
                "ts",
                "export interface Foo<const out T> { x: T; }",
                "export interface Foo<const T> { x: T; }",
            ),
            (
                "ts",
                "export interface Foo<\n  out\n  T = unknown\n> {\n  x: T;\n}",
                "export interface Foo<\n     \n  T = unknown\n> {\n  x: T;\n}",
            ),
            (
                "ts",
                "export interface Foo<\n  in\n  out\n  T = unknown\n> {\n  x: T;\n}",
                "export interface Foo<\n    \n     \n  T = unknown\n> {\n  x: T;\n}",
            ),
            (
                "ts",
                "export interface Zod<out O = unknown, out I = unknown> extends Base { value: O; }",
                "export interface Zod<O = unknown, I = unknown> extends Base { value: O; }",
            ),
            (
                "tsx",
                "export interface Props<out T> { value: T }",
                "export interface Props<T> { value: T }",
            ),
        ];
        for (i, (ext, with, without)) in accepted.into_iter().enumerate() {
            let with_file = variance_source(ext, with);
            let without_file = variance_source(ext, without);
            let path = format!("case{i}.{ext}");
            let got = measure(&path, &with_file);
            let control = measure(&path, &without_file);
            assert_eq!(got.parse_error, None, "accepted form: {with}");
            assert_eq!(got.functions, control.functions, "functions for: {with}");
            assert_eq!(got.types, control.types, "types for: {with}");
            assert!(
                got.functions.iter().any(|f| f.name == "after"),
                "following function missing for: {with}"
            );
        }
    }

    #[test]
    fn typescript_variance_errors_that_do_not_fit_stay_reported() {
        let reported = [
            ("export interface Foo<in in T> { x: T; }", 1),
            ("export interface Foo<out in T> { x: T; }", 1),
            ("export interface Foo<foo T> { x: T; }", 1),
            ("export interface Foo<out T U> { x: T; }", 1),
            ("export interface Foo<out const T> { x: T; }", 1),
            ("const x = foo(<out\n", 1),
            ("export interface Foo<out /*c*/ O = unknown> { x: O; }", 1),
            ("export interface Foo<out // c\n  O = unknown> { x: O; }", 2),
            (
                "export interface Foo<in /*c*/ out O = unknown> { x: O; }",
                1,
            ),
            (
                "export interface Foo<in out /*c*/ O = unknown> { x: O; }",
                1,
            ),
        ];
        for (source, line) in reported {
            let got = measure("bad.ts", source);
            assert_eq!(got.parse_error, Some(line), "must stay reported: {source}");
        }
    }

    #[test]
    fn variance_modifier_names_that_are_reserved_words_stay_reported() {
        let params = [
            "<out const>",
            "<in const>",
            "<out in>",
            "<in in>",
            "<out const extends X>",
            "<out const = number>",
            "<out const, T>",
            "<out class>",
            "<in out const>",
        ];
        let templates = [
            ("interface", "export interface Foo{P} {}"),
            ("class", "export class Foo{P} {}"),
            ("type alias", "export type Foo{P} = {};"),
            ("function", "export function foo{P}(): void {}"),
            ("method", "export class Box { foo{P}(): void {} }"),
        ];
        for (construct, template) in templates {
            for params in params {
                let source = template.replace("{P}", params);
                assert_eq!(
                    measure("bad.ts", &source).parse_error,
                    Some(1),
                    "{construct}: {source}"
                );
            }
        }
        for word in [
            "await",
            "implements",
            "interface",
            "let",
            "package",
            "private",
            "protected",
            "public",
            "static",
            "yield",
        ] {
            for modifier in ["out", "in"] {
                let params = format!("<{modifier} {word}>");
                for (construct, template) in templates {
                    let source = template.replace("{P}", &params);
                    assert_eq!(
                        measure("bad.ts", &source).parse_error,
                        Some(1),
                        "{construct}: {source}"
                    );
                }
            }
        }
        assert_eq!(
            measure("out_out.ts", "export interface Foo<out out> { x: out; }").parse_error,
            None
        );
        // Base reports `<in out>` too (the parser's ERROR is on `in`, before the parameter),
        // so the reserved-word rule must not newly report it.
        assert_eq!(
            measure("in_out.ts", "export interface Foo<in out> { x: out; }").parse_error,
            Some(1)
        );
    }

    #[test]
    fn deeply_nested_broken_file_does_not_overflow_the_stack() {
        let n = 50_000;
        let source = format!("x = {}1 + {}\n", "(".repeat(n), ")".repeat(n));
        let (language, grammar) = Language::of(Path::new("deep.py")).unwrap();
        let ast =
            Ast::parse(Source::new(grammar, source.as_bytes()).with_name(Some("deep.py".into())))
                .unwrap();
        let mut cursor = ast.as_tree_sitter().root_node().walk();
        let (mut depth, mut max) = (1usize, 1usize);
        loop {
            if cursor.goto_first_child() {
                depth += 1;
                max = max.max(depth);
                continue;
            }
            loop {
                if cursor.goto_next_sibling() {
                    break;
                }
                if !cursor.goto_parent() {
                    assert!(max > n, "parser gave depth {max}, not a deep tree");
                    return assert_eq!(
                        first_error_line(ast.as_tree_sitter(), language, source.as_bytes()),
                        Some(1)
                    );
                }
                depth -= 1;
            }
        }
    }

    #[test]
    fn wide_file_with_a_late_error_reports_its_line() {
        let mut source = String::new();
        for i in 0..50_000 {
            source.push_str(&format!("fn f{i}() {{}}\n"));
        }
        source.push_str("fn bad( {\n");
        let got = measure("wide.rs", &source);
        assert_eq!(got.parse_error, Some(50_001));
    }

    #[test]
    fn variance_modifiers_are_only_passed_over_in_typescript() {
        let rust = measure("bad.rs", "struct Foo<out T> {\n    x: T,\n}\n");
        assert_eq!(rust.parse_error, Some(1), "Rust variance error");
        let js = measure("bad.js", "export interface Foo<out T> {\n  x: T;\n}\n");
        assert_eq!(js.parse_error, Some(1), "JavaScript variance error");
        let tsx = measure("ok.tsx", "export interface Foo<out T> { x: T }\n");
        assert_eq!(
            tsx.parse_error, None,
            "TSX variance modifier is passed over"
        );
    }

    #[test]
    fn first_error_after_a_variance_modifier_is_still_reported() {
        let after = measure(
            "after.ts",
            "export interface Foo<out O = unknown> { x: O; }\nexport function bad( { return 1; }\n",
        );
        assert_eq!(after.parse_error, Some(2));
        let before = measure(
            "before.ts",
            "export function bad( { return 1; }\nexport interface Foo<out O = unknown> { x: O; }\n",
        );
        assert_eq!(before.parse_error, Some(1));
        let default = measure(
            "default.ts",
            "export interface Foo<\n  out\n  O =\n    { x: = 1 }\n> { x: O; }\n",
        );
        assert_eq!(default.parse_error, Some(4));
        let missing = measure(
            "missing.ts",
            "export interface Foo<\n  out\n  O = Foo<>\n> { x: O; }\n",
        );
        assert_eq!(missing.parse_error, Some(3));
        for source in [
            "export interface Foo<out> { x: out; }",
            "export interface Foo<in> { x: in; }",
            "export interface Foo<inside, output> { x: inside; y: output; }",
        ] {
            assert_eq!(measure("named.ts", source).parse_error, None, "{source}");
        }
        for (path, source) in [
            ("bad.py", "def f(:\n    pass\n"),
            ("bad.rs", "fn f( {\n}\n"),
            ("bad.go", "func f( {\n}\n"),
        ] {
            assert_eq!(
                measure(path, source).parse_error,
                Some(1),
                "{path} real error"
            );
        }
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
    fn type_counts_per_file_and_function() {
        let f = measure(
            "a.ts",
            "function f(a: any) {\n  return a as Foo;\n}\n\nfunction g() {\n  // @ts-ignore\n  return 1;\n}\n",
        );
        // f spans four lines (three of code), g four (three of code).
        assert_eq!(f.functions[0].typing.type_escapes, 1);
        assert_eq!(f.functions[0].typing.type_assertions, 1);
        assert_eq!(f.functions[0].typing.type_suppressions, 0);
        assert_eq!(f.functions[1].typing.type_suppressions, 1);
        assert_eq!(f.functions[1].typing.type_escapes, 0);
        assert_eq!(
            f.functions[1].typing.type_suppressions_density,
            Some(100.0 / 3.0)
        );
        // The file: 6 code lines.
        assert_eq!(f.hazards.typing.type_escapes, 1);
        assert_eq!(f.hazards.typing.type_assertions, 1);
        assert_eq!(f.hazards.typing.type_suppressions, 1);
        assert_eq!(f.hazards.typing.type_escapes_density, Some(100.0 / 6.0));
        // A file with none has zero density, not none.
        let f = measure("a.ts", "function h() {\n  return 1;\n}\n");
        assert_eq!(f.hazards.typing.type_escapes_density, Some(0.0));
        assert_eq!(f.functions[0].typing.type_assertions_density, Some(0.0));
    }

    #[test]
    fn rust_inline_tests_are_left_out_of_type_counts() {
        let f = measure(
            "a.rs",
            "fn f() { unsafe { g(); } }\n\n#[cfg(test)]\nmod tests {\n    fn t() { unsafe { g(); } }\n}\n",
        );
        assert_eq!(f.hazards.typing.type_escapes, 1);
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
    fn dof_of(f: &FileMetrics, name: &str) -> u32 {
        f.functions
            .iter()
            .find(|g| g.name == name)
            .unwrap_or_else(|| panic!("no function {name} in {:?}", names(f)))
            .interface_dof
    }

    #[test]
    fn interface_dof_rust() {
        let f = measure(
            "m.rs",
            "pub fn deep(cfg: &Config) -> u8 { 1 }\n\npub fn save(doc: &Document, path: &str, overwrite: bool, fsync: bool, format: &str, backup: Option<u32>) {}\n\nfn hidden(x: bool) {}\n\npub struct Config {\n    pub port: u16,\n    host: String,\n}\n\nimpl Config {\n    pub fn new(port: u16) -> Self { Config { port, host: String::new() } }\n    pub fn verbose(mut self, on: bool) -> Self { self }\n    pub fn host_name(mut self, host: String) -> Self { self }\n}\n\n/// Must call init_store before use.\npub fn boot(x: u8) {}\n\npub fn init_store() {}\n\npub fn open_db(port: u16) {}\n\npub fn close_db() {}\n",
        );
        assert_eq!(dof_of(&f, "deep"), 1);
        assert_eq!(dof_of(&f, "save"), 11);
        assert_eq!(dof_of(&f, "hidden"), 0);
        assert_eq!(dof_of(&f, "Config.new"), 1);
        assert_eq!(dof_of(&f, "Config.verbose"), 2);
        assert_eq!(dof_of(&f, "Config.host_name"), 2);
        assert_eq!(dof_of(&f, "boot"), 3);
        assert_eq!(dof_of(&f, "init_store"), 0);
        assert_eq!(dof_of(&f, "open_db"), 3);
        assert_eq!(dof_of(&f, "close_db"), 2);
        assert_eq!(f.hazards.interface_dof_sum, 26);
        assert_eq!(f.hazards.interface_dof_max, 11);
        assert_eq!(f.hazards.bool_params, 3);
        assert!((f.hazards.dof_per_export.unwrap() - 2.6).abs() < 1e-12);
    }

    #[test]
    fn interface_dof_sequential_pair_adds_an_order_rule() {
        let f = measure(
            "m.rs",
            "pub struct Ready { flag: bool }\n\nimpl Ready {\n    pub fn set(&mut self, on: bool) { self.flag = on; }\n    pub fn check(&self) -> bool { if self.flag { true } else { false } }\n}\n",
        );
        assert_eq!(dof_of(&f, "Ready.set"), 4);
        assert_eq!(dof_of(&f, "Ready.check"), 2);
        // The exported struct's field is private: its own literal item is 0.
        assert_eq!(f.hazards.interface_dof_sum, 6);
        assert_eq!(f.hazards.interface_dof_max, 4);
        assert_eq!(f.hazards.bool_params, 1);
        assert!((f.hazards.dof_per_export.unwrap() - 2.0).abs() < 1e-12);
    }

    #[test]
    fn interface_dof_python() {
        let f = measure(
            "m.py",
            "def deep(cfg: Config):\n    pass\n\ndef save(doc, path: str, overwrite: bool, fsync: bool, format: str, backup: Optional[int] = None):\n    pass\n\ndef _hidden(x: bool):\n    pass\n\n# must call init_all before use\ndef boot(x: int):\n    pass\n\ndef init_all():\n    pass\n\nclass Options:\n    port: int = 80\n\n    def __init__(self, host: str = 'localhost', verbose: bool = False, *args, **kwargs):\n        self.other = 1\n\n    def run(self, doc: Doc):\n        pass\n\n    def mode(self, on: bool):\n        return self\n\n    def _private(self, x: bool):\n        pass\n",
        );
        assert_eq!(dof_of(&f, "deep"), 1);
        assert_eq!(dof_of(&f, "save"), 13);
        assert_eq!(dof_of(&f, "_hidden"), 0);
        assert_eq!(dof_of(&f, "boot"), 3);
        assert_eq!(dof_of(&f, "init_all"), 0);
        assert_eq!(dof_of(&f, "Options.__init__"), 12);
        assert_eq!(dof_of(&f, "Options.run"), 1);
        assert_eq!(dof_of(&f, "Options.mode"), 2);
        assert_eq!(dof_of(&f, "Options._private"), 0);
        assert_eq!(f.hazards.interface_dof_sum, 34);
        assert_eq!(f.hazards.interface_dof_max, 13);
        assert_eq!(f.hazards.bool_params, 4);
        assert!((f.hazards.dof_per_export.unwrap() - 4.25).abs() < 1e-12);
    }

    #[test]
    fn interface_dof_go() {
        let f = measure(
            "m.go",
            "package m\n\n// Must call Open before use.\nfunc Use(x int) {}\n\nfunc Open() {}\nfunc Close() {}\n\ntype Config struct {\n\tHost      string\n\tport      int\n\tOverwrite bool\n}\n\nfunc NewConfig(host string, overwrite bool) *Config { return nil }\n\nfunc deep(cfg *Config) {}\n\nfunc (c *Config) Save(doc *Document, path string, overwrite bool, backup ...uint32) error {\n\treturn nil\n}\n\nfunc (c *Config) Verbose(on bool) *Config { return c }\n",
        );
        assert_eq!(dof_of(&f, "Use"), 3);
        assert_eq!(dof_of(&f, "Open"), 2);
        assert_eq!(dof_of(&f, "Close"), 2);
        assert_eq!(dof_of(&f, "NewConfig"), 4);
        assert_eq!(dof_of(&f, "deep"), 0);
        assert_eq!(dof_of(&f, "Save"), 8);
        assert_eq!(dof_of(&f, "Verbose"), 2);
        assert_eq!(f.hazards.interface_dof_sum, 25);
        assert_eq!(f.hazards.interface_dof_max, 8);
        assert_eq!(f.hazards.bool_params, 3);
        assert!((f.hazards.dof_per_export.unwrap() - 25.0 / 7.0).abs() < 1e-12);
    }

    #[test]
    fn interface_dof_typescript() {
        let f = measure(
            "m.ts",
            "export function deep(cfg: Config): void {}\n\nexport function save(doc: Doc, path: string, overwrite: boolean, fsync: boolean, format: string, backup?: number): void {}\n\nfunction hidden(x: boolean) {}\n\n// must call initAll before use\nexport function boot(x: number): void {}\n\nexport function initAll(): void {}\n\nexport class Options {\n  port: number = 80;\n  private secret: string;\n  readonly mode?: number;\n  static count = 0;\n\n  constructor(host: string = 'localhost', private verbose: boolean = false) {\n    this.port = 80;\n  }\n\n  run(doc: Doc): void {}\n\n  setMode(mode: boolean): this { return this; }\n\n  private hiddenMethod(x: boolean) {}\n}\n\nexport const arrow = (a: number, b: boolean) => {};\n",
        );
        assert_eq!(dof_of(&f, "deep"), 1);
        assert_eq!(dof_of(&f, "save"), 11);
        assert_eq!(dof_of(&f, "hidden"), 0);
        assert_eq!(dof_of(&f, "boot"), 3);
        assert_eq!(dof_of(&f, "initAll"), 0);
        assert_eq!(dof_of(&f, "Options.constructor"), 6);
        assert_eq!(dof_of(&f, "Options.run"), 1);
        assert_eq!(dof_of(&f, "Options.setMode"), 2);
        assert_eq!(dof_of(&f, "Options.hiddenMethod"), 0);
        assert_eq!(dof_of(&f, "arrow"), 3);
        assert_eq!(f.hazards.interface_dof_sum, 31);
        assert_eq!(f.hazards.interface_dof_max, 11);
        assert_eq!(f.hazards.bool_params, 5);
        assert!((f.hazards.dof_per_export.unwrap() - 31.0 / 9.0).abs() < 1e-12);
    }

    /// Every pass in the combined walk gives what it gives walking alone, whatever the layout
    /// of the test items: the passes that leave tests out learn the test regions as the walk
    /// goes, and a region starting on a line already visited makes it walk again.
    #[test]
    fn the_combined_walk_agrees_with_each_pass_alone() {
        use big_code_analysis::tree_sitter::Parser;
        let cases = [
            "pub fn a() { let k = \"first_key\"; }\n#[cfg(test)]\nmod tests {\n    fn t() { let k = \"test_key\"; static mut X: u8 = 0; }\n}\nstatic mut G: u8 = 0;\n",
            // A region on the line an enclosing item opens on.
            "mod m { fn a() { let k = \"in_module\"; } #[test] fn t() { let k = \"in_test\"; } fn b() { let k = \"after_test\"; } }\n",
            // On the first line of the file.
            "#[cfg(test)] mod tests { fn t() { let k = \"in_test\"; } }\nfn b() { let k = \"outside_key\"; }\n",
            // After code on its line.
            "fn a() { let k = \"before_test\"; } #[test] fn t() { let k = \"in_test\"; }\nfn c() { let k = \"later_key\"; }\n",
        ];
        for code in cases {
            let (language, grammar) = Language::of(Path::new("a.rs")).unwrap();
            let mut parser = Parser::new();
            parser
                .set_language(&grammar.tree_sitter_language().unwrap())
                .unwrap();
            let tree = parser.parse(code, None).unwrap();
            let bytes = code.as_bytes();
            let none = std::collections::BTreeSet::new();
            let walked = walk_file(
                language,
                &tree,
                bytes,
                Path::new("a.rs"),
                false,
                &none,
                crate::typing::Rules::standard(),
                true,
            );

            let inline = testcode::inline_tests(language, &tree, bytes);
            let facts = imports::facts(language, &tree, bytes);
            assert_eq!(walked.facts, facts, "{code}");
            assert_eq!(walked.inline, inline, "{code}");
            assert_eq!(
                walked.uses,
                locality::uses(language, &tree, bytes),
                "{code}"
            );
            assert_eq!(walked.blocks, nesting::blocks(language, &tree), "{code}");
            assert_eq!(
                walked.literals,
                crate::literals::literals(language, &tree, bytes, &inline.regions),
                "{code}"
            );
            assert_eq!(
                walked.globals,
                crate::hazards::global_names(language, &tree, bytes, &inline.regions),
                "{code}"
            );
            let (hazards, lines, dofs) = crate::hazards::hazards_with_lines(
                language,
                &tree,
                bytes,
                Path::new("a.rs"),
                &facts,
                &inline.regions,
                &none,
            );
            assert_eq!(walked.hazards, hazards, "{code}");
            assert_eq!(walked.lines, lines, "{code}");
            assert_eq!(walked.dofs, dofs, "{code}");
            // Nothing in a test is a key of the file.
            assert!(
                !walked
                    .literals
                    .iter()
                    .any(|l| l.contains("test_key") || l.contains("in_test")),
                "{code}"
            );
        }
    }
}
