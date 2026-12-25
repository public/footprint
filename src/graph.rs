//! The file dependency graph and the metrics read from it.
//!
//! Follows ast-metrics' `FileDependencyAnalyzer` (internal/analyzer/file_dependency_analyzer.go):
//! every import is resolved by its language's resolver into edges between analysed files, or
//! counted as a library. Afferent and efferent coupling are per file, as there. Departures
//! from it:
//!
//! - No instability: it is Ce / (Ca + Ce), derivable from the two counts, and a ratio that
//!   can make spurious correlations (see docs/research/01-agent-cost-of-code.md).
//! - Rust `mod x;` edges don't count as dependencies: a parent module doesn't need its
//!   children to be understood. They are used only to find files no `mod` declares.
//! - Rust imports inside test code (`#[cfg(test)]`, `#[test]`) are test edges
//!   (`FileGraph::test_dependencies`), kept out of the production edges and the measures read from them
//!   (coupling, cycles, reach, two-way, rebuild radius); they still select the importing file's
//!   tests. `used_items`, `unresolved` and `passes_on` count them as they count test files'.
//! - Cycles are strongly connected components of files (ast-metrics finds them only between
//!   communities of files), and reach is the forward N-hop closure from each file.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use petgraph::algo::tarjan_scc;
use petgraph::graph::{DiGraph, NodeIndex};
use rayon::prelude::*;
use serde::Serialize;

use crate::imports::ImportKind;
use crate::measure::FileMetrics;
use crate::resolve::{self, FileId, Target};

/// One file's place in the dependency graph.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct FileGraph {
    /// Files this one depends on, as indexes into the files.
    pub dependencies: Vec<FileId>,
    /// Files this one imports only in its test code (Rust's `#[cfg(test)]` modules and
    /// `#[test]` functions), none of them in `dependencies`: what its tests need, not what its
    /// code does. A change to them still affects its tests.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub test_dependencies: Vec<FileId>,
    /// Code files that depend on this one (Ca).
    pub afferent: usize,
    /// Test files, and files importing it only in their test code, that depend on this one:
    /// what a change to it can break.
    pub test_dependents: usize,
    /// Test files that test it: those that import it, a Go package's `_test.go` files, and a
    /// Python or TypeScript test named after it (`test_x.py`, `x.test.ts`).
    pub tested_by: Vec<FileId>,
    /// It has tests inside it (Rust's `#[cfg(test)]`).
    pub inline_tests: bool,
    /// Files this one depends on (Ce).
    pub efferent: usize,
    /// Third-party libraries imported, by top-level name.
    pub libraries: Vec<String>,
    /// Imports that look like the project's own code but name no analysed file.
    pub unresolved: usize,
    /// Files in this file's dependency cycle, itself included; 1 when it is in none.
    pub cycle_size: usize,
    /// Lexical tokens in the files reachable within `hops` dependency edges, itself excluded:
    /// what reading them whole costs. (`Graph::reach` lists them.)
    pub reach_tokens: u64,
    /// The code tokens among those, their tests left out.
    pub reach_code_tokens: u64,
    /// The language requires the file to be declared (Rust `mod`), and nothing declares it:
    /// it isn't compiled, unless a build script or `include!` brings it in.
    pub undeclared: bool,
    /// Tests that depend on it, at any distance: test files, and files with inline tests
    /// (itself too, when it has them). These are the tests a change to it can affect.
    /// (`Graph::affected_tests` lists them.)
    pub affected_tests: usize,
    /// The test tokens in those files.
    pub affected_test_tokens: u64,
    /// Its interface: the names it declares that other files may use (`FileFacts::exported`),
    /// and how many of those other files import by name. A whole-module import (`import m`,
    /// `use crate::m;` then `m::f`) names nothing, so `used_items` is a lower bound.
    pub exported_items: usize,
    pub used_items: usize,
    /// Key-like string literals it shares with a code file no path in the graph links it to,
    /// either way (a config key, an event name, a header both sides spell out), and particular
    /// numbers it shares with any other code file: ties an agent can't find by imports.
    /// Literals in more than 5 files are common words, not ties, and aren't counted.
    pub shared_literals: usize,
    pub shared_numbers: usize,
    /// Names its code uses that two or more other code files declare at top level: a grep for
    /// the definition finds several. And the mean number of code files declaring each name it
    /// uses that some file declares (`None` when it uses none): how many definitions a lookup
    /// turns up on average. Methods aren't top-level declarations, so `new` or `run` count
    /// only where a file declares them as functions.
    pub ambiguous_names: usize,
    pub name_ambiguity: Option<f64>,
    /// How far its tests are: 0 for inline tests or a test in the same directory, else the
    /// directory steps to its nearest linked test file (a mirrored `tests/` tree counts as
    /// beside it); `None` untested. And the size, in tokens, of its smallest test (inline or
    /// linked): the least an agent runs and reads to check a change. And how many of its tests
    /// (linked test files, and itself for inline tests) assert against stored output.
    pub test_distance: Option<usize>,
    /// Packages (the nearest directory above a file holding a package manifest) that hold it
    /// or a code file depending on it at any distance: those a change makes rebuild, and whose
    /// tests a careful agent runs.
    pub rebuild_packages: usize,
    /// Mutable globals defined in another code file that its code uses by name, where it can
    /// see that file (it imports it, or shares its Go package directory), and the other code
    /// files it shares a mutable global with, defining or using it (Offutt's common coupling;
    /// research note 14). Uses through a path (`crate::state::N`) aren't seen.
    pub foreign_globals: usize,
    pub common_coupled: usize,
    pub narrowest_test_tokens: Option<u64>,
    pub golden_tests: usize,
    /// Files that embed this one (`include_str!` and the like): a change to it changes their
    /// build, so their tests are among those it can affect. Not a reading dependency.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub included_by: Vec<FileId>,
    /// Files whose tests a change to it can reach without their importing it: those that
    /// embed it; the module declaring it, when it holds `impl` blocks (methods reached through
    /// the parent's types); files of other crates using its crate, when it is a crate root
    /// (re-exports resolve past it); the crate roots, when it is the package's `build.rs`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reached_by: Vec<FileId>,
    /// It is compiled only under this `cfg` (`kani`), which no plain test build sets: every
    /// `mod` declaring it, or one of its parent modules, is behind it. No test a plain test
    /// run builds can be affected by it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub only_under: Option<String>,
    /// It is compiled only into its crate's own tests (`#[cfg(test)] mod x;`, or a child of
    /// such a module): test code, though not in a test file.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub test_only: bool,
    /// Files it declares as its modules (Rust's `mod x;`): its children in the module tree,
    /// not dependencies.
    #[serde(skip)]
    pub modules: Vec<FileId>,
}

/// The dependency graph of a set of files.
#[derive(Clone, Debug, Serialize)]
pub struct Graph {
    /// How many edges reach follows.
    pub hops: usize,
    /// One entry per file, in the same order as the files.
    pub files: Vec<FileGraph>,
    /// Dependency cycles (two files or more), each as file indexes, largest first.
    pub cycles: Vec<Vec<FileId>>,
}

/// One file's imports, resolved.
struct Resolved {
    /// Files it reads from.
    targets: BTreeSet<FileId>,
    /// Files it imports only in test code (`Import::test_only`).
    test_targets: BTreeSet<FileId>,
    /// Files whose names it imports and passes on (see `FileFacts::reexports`).
    passes_on: BTreeSet<FileId>,
    /// Files it declares (Rust `mod`), each with the `cfg` that keeps it out of test builds.
    declares: Vec<(FileId, Option<String>, bool)>,
    libraries: BTreeSet<String>,
    unresolved: usize,
    /// Names it imports from other files, with each file they resolve to.
    names: Vec<(FileId, String)>,
}

pub fn build(files: &[FileMetrics], hops: usize, tests: &crate::config::Tests) -> Graph {
    let resolvers = resolve::scoped(files);

    let mut uses: Vec<BTreeSet<FileId>> = vec![BTreeSet::new(); files.len()];
    // Files each file imports only in its test code.
    let mut test_uses: Vec<BTreeSet<FileId>> = vec![BTreeSet::new(); files.len()];
    let mut declared: Vec<bool> = vec![false; files.len()];
    // The files each file declares as its modules (Rust's `mod x;`).
    let mut module_files: Vec<Vec<FileId>> = vec![Vec::new(); files.len()];
    let mut out: Vec<FileGraph> = vec![FileGraph::default(); files.len()];
    // Per file, each `mod` declaring it: the `cfg` keeping it out of test builds, if any.
    let mut gates: Vec<Vec<Option<String>>> = vec![Vec::new(); files.len()];
    let mut passes_on: Vec<BTreeSet<FileId>> = vec![BTreeSet::new(); files.len()];
    let mut test_gates: Vec<Vec<bool>> = vec![Vec::new(); files.len()];
    // Per file, the names other files import from it.
    let mut imported_names: Vec<BTreeSet<String>> = vec![BTreeSet::new(); files.len()];

    let per_file: Vec<Resolved> = files
        .par_iter()
        .enumerate()
        .map(|(id, file)| {
            let mut targets = BTreeSet::new();
            let mut test_targets = BTreeSet::new();
            let mut passes_on = BTreeSet::new();
            let mut declares = Vec::new();
            let mut libraries = BTreeSet::new();
            let mut unresolved = 0;
            let mut names = Vec::new();
            if let Some(resolver) = resolvers.get(&file.language.family()) {
                for import in &file.facts.imports {
                    match (resolver.resolve(id, import), import.kind) {
                        (Target::Files(f), ImportKind::Use) => {
                            let in_tests = import.test_only && !file.is_test;
                            let passed = import
                                .binds
                                .as_ref()
                                .or(Some(&import.name))
                                .is_some_and(|b| file.facts.reexports.contains(b));
                            if passed {
                                passes_on.extend(f.iter().copied().filter(|&t| t != id));
                            }
                            if !import.name.is_empty() && import.name != "*" {
                                names.extend(
                                    f.iter()
                                        .filter(|&&t| t != id)
                                        .map(|&t| (t, import.name.clone())),
                                );
                            }
                            let into = if in_tests {
                                &mut test_targets
                            } else {
                                &mut targets
                            };
                            into.extend(f.into_iter().filter(|&t| t != id))
                        }
                        (Target::Files(f), ImportKind::Declare) => declares.extend(
                            f.into_iter()
                                .map(|t| (t, import.only_under.clone(), import.test_only)),
                        ),
                        (Target::Library(name), _) => {
                            libraries.insert(name);
                        }
                        (Target::Std(_) | Target::Elsewhere, _) => {}
                        (Target::Unresolved, _) if !import.in_code => unresolved += 1,
                        (Target::Unresolved, _) => {}
                    }
                }
            }
            Resolved {
                targets,
                test_targets,
                passes_on,
                declares,
                libraries,
                unresolved,
                names,
            }
        })
        .collect();

    for (
        id,
        Resolved {
            targets,
            test_targets,
            passes_on: passed,
            declares,
            libraries,
            unresolved,
            names,
        },
    ) in per_file.into_iter().enumerate()
    {
        for (t, name) in names {
            imported_names[t].insert(name);
        }
        test_uses[id] = test_targets.difference(&targets).copied().collect();
        uses[id] = targets;
        passes_on[id] = passed;
        for (d, gate, for_tests) in declares {
            if d != id {
                declared[d] = true;
                module_files[id].push(d);
                gates[d].push(gate);
                test_gates[d].push(for_tests);
            }
        }
        out[id].libraries = libraries.into_iter().collect();
        out[id].unresolved = unresolved;
    }
    for (id, file) in files.iter().enumerate() {
        let exported: BTreeSet<&str> = file.facts.exported.iter().map(String::as_str).collect();
        out[id].exported_items = exported.len();
        out[id].used_items = exported
            .iter()
            .filter(|n| imported_names[id].contains(**n))
            .count();
    }

    // Compiled only under a cfg: every declaration of it is gated, or its declaring module is.
    for (id, g) in gates.iter().enumerate() {
        if !g.is_empty() && g.iter().all(Option::is_some) {
            out[id].only_under = g[0].clone();
        }
    }
    let mut stack: Vec<FileId> = (0..files.len())
        .filter(|&i| out[i].only_under.is_some())
        .collect();
    while let Some(m) = stack.pop() {
        let gate = out[m].only_under.clone();
        for &child in &module_files[m] {
            if out[child].only_under.is_none() {
                out[child].only_under = gate.clone();
                stack.push(child);
            }
        }
    }
    for (id, g) in test_gates.iter().enumerate() {
        out[id].test_only = !g.is_empty() && g.iter().all(|&t| t);
    }
    let mut stack: Vec<FileId> = (0..files.len()).filter(|&i| out[i].test_only).collect();
    while let Some(m) = stack.pop() {
        for &child in &module_files[m] {
            if !out[child].test_only {
                out[child].test_only = true;
                stack.push(child);
            }
        }
    }
    // A file compiled only into its crate's tests (`#[cfg(test)] mod support;`) is test code: what
    // it imports is a test edge, as in a test file.
    for id in 0..files.len() {
        if out[id].test_only && !files[id].is_test {
            let moved = std::mem::take(&mut uses[id]);
            test_uses[id].extend(moved);
        }
    }
    for (embedder, embedded) in includes(files) {
        if embedder != embedded {
            out[embedded].included_by.push(embedder);
            out[embedded].reached_by.push(embedder);
        }
    }
    for (parent, children) in module_files.iter().enumerate() {
        for &child in children {
            if files[child].facts.has_impls {
                out[child].reached_by.push(parent);
            }
        }
        out[parent].modules = children.clone();
    }
    let roots: Vec<Vec<FileId>> = (0..files.len())
        .map(|i| {
            resolvers
                .get(&files[i].language.family())
                .map(|r| r.crate_roots(i))
                .unwrap_or_default()
        })
        .collect();
    for (from, targets) in uses.iter().enumerate() {
        for &to in targets {
            if roots[to].iter().any(|r| roots[from].contains(r)) {
                continue;
            }
            for &root in &roots[to] {
                if root != to && root != from {
                    out[root].reached_by.push(from);
                }
            }
        }
    }
    for (id, f) in files.iter().enumerate() {
        let path = std::path::Path::new(&f.path);
        if f.language == crate::lang::Language::Rust
            && path.file_name().is_some_and(|n| n == "build.rs")
            && let Some(dir) = path.parent()
        {
            for root in ["src/lib.rs", "src/main.rs"] {
                let want = resolve::normalise(&dir.join(root));
                if let Some(r) = files
                    .iter()
                    .position(|g| resolve::normalise(std::path::Path::new(&g.path)) == want)
                {
                    out[id].reached_by.push(r);
                }
            }
        }
    }
    for g in &mut out {
        g.reached_by.sort_unstable();
        g.reached_by.dedup();
    }

    let mut graph: DiGraph<FileId, ()> = DiGraph::with_capacity(files.len(), 0);
    let nodes: Vec<NodeIndex> = (0..files.len()).map(|id| graph.add_node(id)).collect();
    for (from, targets) in uses.iter().enumerate() {
        out[from].efferent = targets.len();
        out[from].dependencies = targets.iter().copied().collect();
        for &to in targets {
            if files[from].is_test {
                out[to].test_dependents += 1;
                out[to].tested_by.push(from);
            } else {
                out[to].afferent += 1;
            }
            graph.add_edge(nodes[from], nodes[to], ());
        }
        out[from].test_dependencies = test_uses[from].iter().copied().collect();
        for &to in &test_uses[from] {
            out[to].test_dependents += 1;
        }
    }
    for (test, subject) in conventional_tests(files, tests) {
        out[subject].tested_by.push(test);
        // A test that runs a Rust binary runs every module the binary declares.
        if files[test].language == crate::lang::Language::Rust {
            let mut stack = module_files[subject].clone();
            let mut seen = BTreeSet::from([subject]);
            while let Some(m) = stack.pop() {
                if seen.insert(m) {
                    out[m].tested_by.push(test);
                    stack.extend(&module_files[m]);
                }
            }
        }
    }
    // A test of a thin wrapper tests what the wrapper passes on: a small file (by default at
    // most 150 tokens of code and one function: `[tests]` in `footprint.toml`) that imports a name and exports it again or extends it
    // (`define('x-card', Card); export { Card }`, `export class MdIconButton extends
    // IconButton`). One hop.
    let wrapped: Vec<(FileId, Vec<FileId>)> = (0..files.len())
        .filter(|&w| {
            !files[w].is_test
                && files[w].functions.len() <= tests.wrapper_max_functions
                && files[w].code_tokens <= tests.wrapper_max_tokens
                && !out[w].tested_by.is_empty()
                && !passes_on[w].is_empty()
        })
        .map(|w| (w, out[w].tested_by.clone()))
        .collect();
    for (w, tests) in wrapped {
        for &code in &passes_on[w] {
            if !files[code].is_test {
                out[code].tested_by.extend(tests.iter().copied());
            }
        }
    }
    for (id, g) in out.iter_mut().enumerate() {
        g.tested_by.sort_unstable();
        g.tested_by.dedup();
        g.inline_tests = !files[id].test_regions.is_empty();
    }

    // A module that includes generated code may declare any file in its own directory: the
    // declarations are in the build script's output, which isn't read.
    let generated_dirs: Vec<std::path::PathBuf> = files
        .iter()
        .filter(|f| f.facts.includes_generated)
        .filter_map(|f| module_dir(&f.path))
        .collect();
    for (id, f) in files.iter().enumerate() {
        if generated_dirs
            .iter()
            .any(|d| std::path::Path::new(&f.path).parent() == Some(d.as_path()))
        {
            declared[id] = true;
        }
    }
    for (id, g) in out.iter_mut().enumerate() {
        g.cycle_size = 1;
        g.undeclared = !declared[id]
            && resolvers
                .get(&files[id].language.family())
                .is_some_and(|r| r.needs_declaration(id));
    }

    let mut cycles: Vec<Vec<FileId>> = tarjan_scc(&graph)
        .into_iter()
        .filter(|scc| scc.len() > 1)
        .map(|scc| {
            let mut ids: Vec<FileId> = scc.into_iter().map(|n| graph[n]).collect();
            ids.sort_unstable();
            ids
        })
        .collect();
    cycles.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
    for cycle in &cycles {
        for &id in cycle {
            out[id].cycle_size = cycle.len();
        }
    }

    let reach: Vec<(u64, u64)> = (0..files.len())
        .into_par_iter()
        .map(|id| {
            let reached = reachable(&uses, id, hops);
            (
                reached.iter().map(|&r| files[r].lexical_tokens).sum(),
                reached.iter().map(|&r| files[r].code_tokens).sum(),
            )
        })
        .collect();
    for (g, (tokens, code)) in out.iter_mut().zip(reach) {
        g.reach_tokens = tokens;
        g.reach_code_tokens = code;
    }

    let dependents = dependents(&uses, &out);
    let affected: Vec<(usize, u64)> = (0..files.len())
        .into_par_iter()
        .map(|id| {
            let tests = affected_tests(files, &dependents, id, out[id].only_under.is_some());
            (
                tests.len(),
                tests.iter().map(|&t| files[t].test_tokens).sum(),
            )
        })
        .collect();
    for (g, (n, tokens)) in out.iter_mut().zip(affected) {
        g.affected_tests = n;
        g.affected_test_tokens = tokens;
    }

    shared_literals(files, &mut out);
    name_ambiguity(files, &mut out);
    test_reach(files, &mut out, tests);
    rebuild_packages(files, &mut out);
    global_sharing(files, &mut out);

    Graph {
        hops,
        files: out,
        cycles,
    }
}

/// Fill `foreign_globals` and `common_coupled` (see `FileGraph`), for code files.
fn global_sharing(files: &[FileMetrics], out: &mut [FileGraph]) {
    let mut definers: HashMap<&str, Vec<FileId>> = HashMap::new();
    for (id, f) in files.iter().enumerate().filter(|(_, f)| !f.is_test) {
        for g in &f.facts.globals {
            definers.entry(g.as_str()).or_default().push(id);
        }
    }
    // Each global is its name in its defining file: two files each defining a `failed` share
    // nothing.
    let mut sharing: HashMap<(&str, FileId), BTreeSet<FileId>> = definers
        .iter()
        .flat_map(|(g, ds)| ds.iter().map(move |&d| ((*g, d), BTreeSet::from([d]))))
        .collect();
    let dir = |p: &str| p.rsplit_once('/').map_or("", |(d, _)| d).to_owned();
    // A name is the global only where the user can see its definer: it imports the definer's
    // file, or (Go) shares its package directory. Same names elsewhere are other things.
    let sees = |u: FileId, d: FileId| {
        out[u].dependencies.contains(&d)
            || (files[u].language == crate::lang::Language::Go
                && files[d].language == crate::lang::Language::Go
                && dir(&files[u].path) == dir(&files[d].path))
    };
    let mut foreign = vec![0usize; files.len()];
    for (id, f) in files.iter().enumerate().filter(|(_, f)| !f.is_test) {
        for u in &f.facts.used {
            let Some(defs) = definers.get(u.as_str()) else {
                continue;
            };
            if defs.contains(&id) {
                continue;
            }
            let seen: Vec<FileId> = defs.iter().copied().filter(|&d| sees(id, d)).collect();
            if seen.is_empty() {
                continue;
            }
            foreign[id] += 1;
            for d in seen {
                sharing.entry((u.as_str(), d)).or_default().insert(id);
            }
        }
    }
    let mut partners: Vec<BTreeSet<FileId>> = vec![BTreeSet::new(); files.len()];
    for set in sharing.values().filter(|s| s.len() > 1) {
        for &a in set {
            partners[a].extend(set.iter().copied().filter(|&b| b != a));
        }
    }
    for (id, g) in out.iter_mut().enumerate() {
        g.foreign_globals = foreign[id];
        g.common_coupled = partners[id].len();
    }
}

/// Fill `rebuild_packages` (see `FileGraph`), for code files.
fn rebuild_packages(files: &[FileMetrics], out: &mut [FileGraph]) {
    const MANIFESTS: &[&str] = &[
        "Cargo.toml",
        "package.json",
        "go.mod",
        "pyproject.toml",
        "setup.py",
    ];
    let mut package_of_dir: HashMap<std::path::PathBuf, Option<std::path::PathBuf>> =
        HashMap::new();
    let mut package = |path: &str| -> Option<std::path::PathBuf> {
        let mut dir = std::path::Path::new(path).parent();
        let mut seen = Vec::new();
        let found = loop {
            let Some(d) = dir else { break None };
            if let Some(p) = package_of_dir.get(d) {
                break p.clone();
            }
            seen.push(d.to_path_buf());
            if MANIFESTS.iter().any(|m| d.join(m).is_file()) {
                break Some(d.to_path_buf());
            }
            dir = d.parent();
        };
        for d in seen {
            package_of_dir.insert(d, found.clone());
        }
        found
    };
    let packages: Vec<Option<std::path::PathBuf>> =
        files.iter().map(|f| package(&f.path)).collect();
    let mut dependents: Vec<Vec<FileId>> = vec![Vec::new(); files.len()];
    for (from, g) in out.iter().enumerate() {
        for &to in &g.dependencies {
            dependents[to].push(from);
        }
    }
    for id in 0..files.len() {
        if files[id].is_test {
            continue;
        }
        let mut seen: HashSet<FileId> = HashSet::from([id]);
        let mut stack = vec![id];
        while let Some(f) = stack.pop() {
            for &d in &dependents[f] {
                if !files[d].is_test && seen.insert(d) {
                    stack.push(d);
                }
            }
        }
        let set: HashSet<&std::path::PathBuf> =
            seen.iter().filter_map(|&f| packages[f].as_ref()).collect();
        out[id].rebuild_packages = set.len();
    }
}

/// Fill `test_distance`, `narrowest_test_tokens` and `golden_tests` (see `FileGraph`).
fn test_reach(files: &[FileMetrics], out: &mut [FileGraph], config: &crate::config::Tests) {
    let dir = |p: &str| p.rsplit_once('/').map_or("", |(d, _)| d).to_owned();
    for (id, f) in files.iter().enumerate() {
        if f.is_test {
            continue;
        }
        let g = &out[id];
        let inline = g.inline_tests;
        let mut distance = inline.then_some(0);
        let mut narrowest = inline.then_some(f.test_tokens);
        let mut golden = usize::from(inline && f.hazards.snapshots > 0);
        for &t in &g.tested_by {
            // From where the two paths part, so a mirrored tree is seen at its top.
            let (td, cd) = (dir(&files[t].path), dir(&f.path));
            let common: usize = td
                .split('/')
                .zip(cd.split('/'))
                .take_while(|(x, y)| x == y)
                .map(|(x, _)| x.len() + 1)
                .sum();
            let rest = |p: &str| p.get(common.min(p.len())..).unwrap_or("").to_owned();
            let d = steps(&rest(&td), &rest(&cd), &config.mirror_dirs);
            distance = Some(distance.map_or(d, |x: usize| x.min(d)));
            let tokens = files[t].test_tokens;
            narrowest = Some(narrowest.map_or(tokens, |x: u64| x.min(tokens)));
            golden += usize::from(files[t].hazards.snapshots > 0);
        }
        let g = &mut out[id];
        g.test_distance = distance;
        g.narrowest_test_tokens = narrowest;
        g.golden_tests = golden;
    }
}

/// Fill `ambiguous_names` and `name_ambiguity` (see `FileGraph`), for code files.
fn name_ambiguity(files: &[FileMetrics], out: &mut [FileGraph]) {
    let mut declaring: HashMap<&str, usize> = HashMap::new();
    for f in files.iter().filter(|f| !f.is_test) {
        let names: BTreeSet<&str> = f.facts.declared.iter().map(|d| d.name.as_str()).collect();
        for n in names {
            *declaring.entry(n).or_default() += 1;
        }
    }
    for (f, g) in files.iter().zip(out.iter_mut()) {
        if f.is_test {
            continue;
        }
        let counts: Vec<usize> = f
            .facts
            .used
            .iter()
            .filter_map(|n| declaring.get(n.as_str()).copied())
            .collect();
        g.ambiguous_names = counts.iter().filter(|&&c| c >= 2).count();
        g.name_ambiguity =
            (!counts.is_empty()).then(|| counts.iter().sum::<usize>() as f64 / counts.len() as f64);
    }
}

/// Fill `shared_literals` and `shared_numbers` (see `FileGraph`), for code files.
fn shared_literals(files: &[FileMetrics], out: &mut [FileGraph]) {
    let mut by: HashMap<&str, Vec<FileId>> = HashMap::new();
    for (id, f) in files.iter().enumerate() {
        if f.is_test {
            continue;
        }
        for l in &f.facts.literals {
            by.entry(l.as_str()).or_default().push(id);
        }
    }
    let mut reach: HashMap<FileId, HashSet<FileId>> = HashMap::new();
    let mut reaches = |out: &[FileGraph], from: FileId, to: FileId| -> bool {
        reach
            .entry(from)
            .or_insert_with(|| {
                let mut seen = HashSet::new();
                let mut stack = vec![from];
                while let Some(f) = stack.pop() {
                    for &d in &out[f].dependencies {
                        if seen.insert(d) {
                            stack.push(d);
                        }
                    }
                }
                seen
            })
            .contains(&to)
    };
    let mut strings = vec![0usize; files.len()];
    let mut numbers = vec![0usize; files.len()];
    for (lit, ids) in &by {
        if ids.len() < 2 || ids.len() > 5 {
            continue;
        }
        for &a in ids {
            if lit.starts_with("n:") {
                numbers[a] += 1;
            } else if ids
                .iter()
                .any(|&b| b != a && !reaches(out, a, b) && !reaches(out, b, a))
            {
                strings[a] += 1;
            }
        }
    }
    for (g, (s, n)) in out.iter_mut().zip(strings.into_iter().zip(numbers)) {
        g.shared_literals = s;
        g.shared_numbers = n;
    }
}

/// For each file, the files that depend on it.
struct Dependents {
    /// By import, by embedding it, or as its tests by convention: a change to it reaches them,
    /// and goes on through them.
    rev: Vec<BTreeSet<FileId>>,
    /// Files importing it only in their test code: a change to it, or to what it reaches,
    /// affects their tests. It goes on only through test edges and test files (tests use helpers in
    /// other files' test code), never through production edges (their code doesn't use it).
    test_rev: Vec<BTreeSet<FileId>>,
    /// Files compiled only into their crate's tests (`#[cfg(test)] mod x;`): test code, though
    /// not test files.
    test_only: Vec<bool>,
}

fn dependents(uses: &[BTreeSet<FileId>], graph: &[FileGraph]) -> Dependents {
    let mut test_rev: Vec<BTreeSet<FileId>> = vec![BTreeSet::new(); uses.len()];
    for (from, g) in graph.iter().enumerate() {
        for &to in &g.test_dependencies {
            test_rev[to].insert(from);
        }
    }
    let mut rev: Vec<BTreeSet<FileId>> = vec![BTreeSet::new(); uses.len()];
    for (from, targets) in uses.iter().enumerate() {
        for &to in targets {
            rev[to].insert(from);
        }
    }
    for (subject, g) in graph.iter().enumerate() {
        rev[subject].extend(g.tested_by.iter().copied());
        rev[subject].extend(g.reached_by.iter().copied());
    }
    Dependents {
        rev,
        test_rev,
        test_only: graph.iter().map(|g| g.test_only).collect(),
    }
}

/// Pairs (embedding file, embedded file) for every literal `include_str!`-like path that names
/// a measured file.
fn includes(files: &[FileMetrics]) -> Vec<(FileId, FileId)> {
    use std::path::Path;
    let index: std::collections::HashMap<std::path::PathBuf, FileId> = files
        .iter()
        .enumerate()
        .map(|(i, f)| (resolve::normalise(Path::new(&f.path)), i))
        .collect();
    let mut out = Vec::new();
    for (i, f) in files.iter().enumerate() {
        let dir = Path::new(&f.path).parent().unwrap_or(Path::new(""));
        for rel in &f.facts.included {
            if let Some(&t) = index.get(&resolve::normalise(&dir.join(rel))) {
                out.push((i, t));
            }
        }
    }
    out
}

/// The tests that depend on `file` at any distance, sorted: test files, and files with inline
/// tests, `file` itself included when it has them. None when the file is compiled only
/// under a `cfg` no test build sets (`off`).
fn affected_tests(
    files: &[FileMetrics],
    dependents: &Dependents,
    file: FileId,
    off: bool,
) -> Vec<FileId> {
    if off {
        return Vec::new();
    }
    let has_tests = |i: FileId| files[i].is_test || !files[i].test_regions.is_empty();
    let reached = reachable(&dependents.rev, file, usize::MAX);
    // A file importing one of them (or `file`) only in its tests has those tests affected; see
    // below for how far it goes on.
    let mut tests: BTreeSet<FileId> = reached
        .iter()
        .chain([&file])
        .flat_map(|&r| dependents.test_rev[r].iter().copied())
        .chain(reached.iter().copied())
        .filter(|&i| has_tests(i))
        .collect();
    // Tests can use a helper in another file's test code, which imports what is under test: from
    // a file reached through a test edge, go on through test edges and test files only, never
    // through production edges (a safe over-approximation: a test can't be missed).
    let mut stack: Vec<FileId> = reached
        .iter()
        .chain([&file])
        .flat_map(|&r| dependents.test_rev[r].iter().copied())
        .collect();
    let mut seen: BTreeSet<FileId> = stack.iter().copied().collect();
    while let Some(t) = stack.pop() {
        let next = dependents.test_rev[t].iter().copied().chain(
            dependents.rev[t]
                .iter()
                .copied()
                .filter(|&d| files[d].is_test || dependents.test_only[d]),
        );
        for d in next {
            if seen.insert(d) {
                stack.push(d);
            }
        }
    }
    tests.extend(seen.into_iter().filter(|&i| has_tests(i)));
    tests.remove(&file);
    if has_tests(file) && !files[file].is_test {
        tests.insert(file);
    }
    let tests: Vec<FileId> = tests.into_iter().collect();
    tests
}

impl Graph {
    /// The tests a change to `file` can affect (see `FileGraph::affected_tests`).
    pub fn affected_tests(&self, files: &[FileMetrics], file: FileId) -> Vec<FileId> {
        let uses: Vec<BTreeSet<FileId>> = self
            .files
            .iter()
            .map(|g| g.dependencies.iter().copied().collect())
            .collect();
        affected_tests(
            files,
            &dependents(&uses, &self.files),
            file,
            self.files[file].only_under.is_some(),
        )
    }

    /// The tests a change to each file can affect, every file at once.
    pub fn all_affected_tests(&self, files: &[FileMetrics]) -> Vec<Vec<FileId>> {
        let uses: Vec<BTreeSet<FileId>> = self
            .files
            .iter()
            .map(|g| g.dependencies.iter().copied().collect())
            .collect();
        let rev = dependents(&uses, &self.files);
        (0..files.len())
            .into_par_iter()
            .map(|i| affected_tests(files, &rev, i, self.files[i].only_under.is_some()))
            .collect()
    }

    /// Files reachable from `file` within `hops` dependency edges, `file` excluded, sorted.
    pub fn reach(&self, file: FileId, hops: usize) -> Vec<FileId> {
        let edges: Vec<BTreeSet<FileId>> = self
            .files
            .iter()
            .map(|g| g.dependencies.iter().copied().collect())
            .collect();
        reachable(&edges, file, hops)
    }

    /// Files that depend on `file`, sorted.
    pub fn dependents(&self, file: FileId) -> Vec<FileId> {
        (0..self.files.len())
            .filter(|&i| self.files[i].dependencies.contains(&file))
            .collect()
    }
}

/// Directory steps between two directories (`a/b` and `a/c/d`: 3), or fewer when the test's
/// tree mirrors the code's: each path without its first directory, and the test's without
/// leading `mirror_dirs` (by default `unit`, `integration`, `functional`, `e2e`: `tests/core/`
/// and `src/core/`, `tests/unit/core/` and `pkg/core/` are 0 apart).
fn steps(test: &str, code: &str, mirror_dirs: &[String]) -> usize {
    let parts = |p: &str| -> Vec<String> {
        p.split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let raw = |a: &[String], b: &[String]| {
        let common = a.iter().zip(b).take_while(|(x, y)| x == y).count();
        a.len() + b.len() - 2 * common
    };
    let (a, b) = (parts(test), parts(code));
    let direct = raw(&a, &b);
    let (Some((_, ra)), Some((_, rb))) = (a.split_first(), b.split_first()) else {
        return direct;
    };
    let skip = ra
        .iter()
        .take_while(|p| mirror_dirs.iter().any(|m| m == *p))
        .count();
    direct.min(raw(&ra[skip..], rb))
}

/// Tests linked to code by convention rather than by import, as (test, code) pairs: a Go
/// package's `_test.go` files test its other files (they share the package, so there is no
/// import); `test_x.py` or `x_test.py` tests `x.py`; `x.test.ts` or `x.spec.ts`
/// (or `x_test.ts`, `x_spec.ts`) tests `x.ts`; a Rust test file named for a module tests it:
/// each the nearest code file of that name (see `namesake`); a Rust test that runs one
/// of its crate's binaries tests that binary's root file.
fn conventional_tests(
    files: &[FileMetrics],
    config: &crate::config::Tests,
) -> Vec<(FileId, FileId)> {
    use std::collections::HashMap;
    use std::path::Path;

    use crate::lang::Language;

    let dir_of = |f: &FileMetrics| {
        Path::new(&f.path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    // Code files by directory.
    let mut by_dir: HashMap<(String, Language), Vec<FileId>> = HashMap::new();
    for (id, f) in files.iter().enumerate() {
        if !f.is_test {
            by_dir
                .entry((dir_of(f), f.language.family()))
                .or_default()
                .push(id);
        }
    }
    // Code files by name (stem) and language, with their directories.
    let mut named: HashMap<(String, Language), Vec<(FileId, String)>> = HashMap::new();
    for (id, f) in files.iter().enumerate() {
        if !f.is_test
            && let Some(stem) = Path::new(&f.path).file_stem().and_then(|s| s.to_str())
        {
            named
                .entry((stem.to_owned(), f.language.family()))
                .or_default()
                .push((id, dir_of(f)));
        }
    }
    // The code file a test in `dir` named for `subject` tests: the nearest of that name (fewest
    // directory steps apart, see `steps`; at most 3, no tie), or for Python and TypeScript the
    // only one in the repository. Rust's and Python's generic file names never match.
    let namesake = |dir: &str, subject: &str, language: Language| -> Option<FileId> {
        // Rust's module and crate files, and Python's package files, are named for nothing.
        let generic = config.generic_names.iter().any(|g| g == subject);
        if subject.is_empty() || (language != Language::TypeScript && generic) {
            return None;
        }
        let cands = named.get(&(subject.to_owned(), language))?;
        let mut by_distance: Vec<(usize, FileId)> = cands
            .iter()
            .map(|(id, d)| (steps(dir, d, &config.mirror_dirs), *id))
            .collect();
        by_distance.sort_unstable();
        match by_distance.as_slice() {
            [(d, id)] if *d <= config.max_steps || language != Language::Rust => Some(*id),
            [(d, id), (next, _), ..] if *d <= config.max_steps && d < next => Some(*id),
            _ => None,
        }
    };
    let by_path: HashMap<&Path, FileId> = files
        .iter()
        .enumerate()
        .map(|(id, f)| (Path::new(f.path.as_str()), id))
        .collect();
    let mut out = Vec::new();
    for (id, f) in files.iter().enumerate() {
        if !f.is_test {
            continue;
        }
        let dir = dir_of(f);
        let name = Path::new(&f.path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        match f.language.family() {
            Language::Go => {
                for &code in by_dir.get(&(dir, Language::Go)).into_iter().flatten() {
                    out.push((id, code));
                }
            }
            Language::Python => {
                let stem = name.strip_suffix(".py").unwrap_or(name);
                let subject = stem
                    .strip_prefix("test_")
                    .or_else(|| stem.strip_suffix("_test"));
                out.extend(
                    subject
                        .and_then(|s| namesake(&dir, s, Language::Python))
                        .map(|c| (id, c)),
                );
            }
            Language::TypeScript | Language::JavaScript => {
                let stem = Path::new(name)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("");
                let subject = [".test.", ".spec."]
                    .iter()
                    .find_map(|m| name.split_once(m).map(|(s, _)| s))
                    .or_else(|| stem.strip_suffix("_test"))
                    .or_else(|| stem.strip_suffix("_spec"));
                out.extend(
                    subject
                        .and_then(|s| namesake(&dir, s, Language::TypeScript))
                        .map(|c| (id, c)),
                );
            }
            Language::Rust => {
                // A test file named for a module (`src/tests/nodes.rs`, `tests/integration/udp.rs`)
                // tests the nearest module of that name, within its crate.
                let stem = Path::new(name)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("");
                let stem = stem.strip_suffix("_tests").unwrap_or(stem);
                out.extend(namesake(&dir, stem, Language::Rust).map(|c| (id, c)));
                for name in &f.facts.runs {
                    if let Some(code) = binary_root(&by_path, &f.path, name) {
                        out.push((id, code));
                    }
                }
            }
        }
    }
    out
}

/// The root file of the binary `name` in the crate holding `test`: `src/bin/<name>.rs`,
/// `src/bin/<name>/main.rs`, else `src/main.rs`.
fn binary_root(
    by_path: &std::collections::HashMap<&std::path::Path, FileId>,
    test: &str,
    name: &str,
) -> Option<FileId> {
    use std::path::Path;
    let krate = Path::new(test).ancestors().skip(1).find(|d| {
        let manifest = if d.as_os_str().is_empty() {
            Path::new("Cargo.toml").to_path_buf()
        } else {
            d.join("Cargo.toml")
        };
        manifest.is_file()
    })?;
    [
        format!("src/bin/{name}.rs"),
        format!("src/bin/{name}/main.rs"),
        "src/main.rs".to_owned(),
    ]
    .iter()
    .find_map(|candidate| by_path.get(krate.join(candidate).as_path()).copied())
}

/// The directory a Rust module file's child modules live in: its own directory for `mod.rs`,
/// `lib.rs` and `main.rs`, else the directory named after it (`a/b.rs` -> `a/b/`).
fn module_dir(path: &str) -> Option<std::path::PathBuf> {
    let p = std::path::Path::new(path);
    let parent = p.parent()?;
    let stem = p.file_stem()?.to_str()?;
    Some(if matches!(stem, "mod" | "lib" | "main") {
        parent.to_path_buf()
    } else {
        parent.join(stem)
    })
}

/// Files reachable from `start` within `hops` edges, `start` excluded.
fn reachable(edges: &[BTreeSet<FileId>], start: FileId, hops: usize) -> Vec<FileId> {
    let mut depth: BTreeMap<FileId, usize> = BTreeMap::from([(start, 0)]);
    let mut queue = VecDeque::from([start]);
    while let Some(at) = queue.pop_front() {
        let d = depth[&at];
        if d == hops {
            continue;
        }
        for &next in &edges[at] {
            if let std::collections::btree_map::Entry::Vacant(e) = depth.entry(next) {
                e.insert(d + 1);
                queue.push_back(next);
            }
        }
    }
    depth.remove(&start);
    depth.into_keys().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edges(list: &[&[FileId]]) -> Vec<BTreeSet<FileId>> {
        list.iter().map(|t| t.iter().copied().collect()).collect()
    }

    #[test]
    fn reach_stops_at_the_hop_limit() {
        // 0 -> 1 -> 2 -> 3, and 0 -> 2
        let e = edges(&[&[1, 2], &[2], &[3], &[]]);
        assert_eq!(reachable(&e, 0, 1), [1, 2]);
        assert_eq!(reachable(&e, 0, 2), [1, 2, 3]);
        assert_eq!(reachable(&e, 1, 1), [2]);
        assert_eq!(reachable(&e, 3, 5), Vec::<FileId>::new());
    }

    #[test]
    fn reach_survives_cycles() {
        let e = edges(&[&[1], &[0]]);
        assert_eq!(reachable(&e, 0, 10), [1]);
    }
}

#[cfg(test)]
mod steps_tests {
    #[test]
    fn steps_count_directory_moves_and_see_mirrored_trees() {
        let m = crate::config::Tests::default().mirror_dirs;
        let steps = |a: &str, b: &str| super::steps(a, b, &m);
        assert_eq!(steps("a/b", "a/c/d"), 3);
        assert_eq!(steps("src/x", "src/x"), 0);
        assert_eq!(
            steps("tests/telemetry/watchdog", "src/telemetry/watchdog"),
            0
        );
        assert_eq!(steps("tests/unit/core", "bandit/core"), 0);
        assert_eq!(steps("iconbutton", "iconbutton/internal"), 1);
        assert_eq!(steps("crates/a/tests/integration", "crates/b/src"), 5);
    }
}
