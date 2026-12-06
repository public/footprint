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
//! - Cycles are strongly connected components of files (ast-metrics finds them only between
//!   communities of files), and reach is the forward N-hop closure from each file.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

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
    /// Code files that depend on this one (Ca).
    pub afferent: usize,
    /// Test files that depend on this one: what a change to it can break.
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
    /// Files it declares (Rust `mod`).
    declares: Vec<FileId>,
    libraries: BTreeSet<String>,
    unresolved: usize,
}

pub fn build(files: &[FileMetrics], hops: usize) -> Graph {
    let resolvers = resolve::scoped(files);

    let mut uses: Vec<BTreeSet<FileId>> = vec![BTreeSet::new(); files.len()];
    let mut declared: Vec<bool> = vec![false; files.len()];
    // The files each file declares as its modules (Rust's `mod x;`).
    let mut module_files: Vec<Vec<FileId>> = vec![Vec::new(); files.len()];
    let mut out: Vec<FileGraph> = vec![FileGraph::default(); files.len()];

    let per_file: Vec<Resolved> = files
        .par_iter()
        .enumerate()
        .map(|(id, file)| {
            let mut targets = BTreeSet::new();
            let mut declares = Vec::new();
            let mut libraries = BTreeSet::new();
            let mut unresolved = 0;
            if let Some(resolver) = resolvers.get(&file.language) {
                for import in &file.facts.imports {
                    match (resolver.resolve(id, import), import.kind) {
                        (Target::Files(f), ImportKind::Use) => {
                            targets.extend(f.into_iter().filter(|&t| t != id))
                        }
                        (Target::Files(f), ImportKind::Declare) => declares.extend(f),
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
                declares,
                libraries,
                unresolved,
            }
        })
        .collect();

    for (
        id,
        Resolved {
            targets,
            declares,
            libraries,
            unresolved,
        },
    ) in per_file.into_iter().enumerate()
    {
        uses[id] = targets;
        for d in declares {
            if d != id {
                declared[d] = true;
                module_files[id].push(d);
            }
        }
        out[id].libraries = libraries.into_iter().collect();
        out[id].unresolved = unresolved;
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
    }
    for (test, subject) in conventional_tests(files) {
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
                .get(&files[id].language)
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
            let tests = affected_tests(files, &dependents, id);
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

    Graph {
        hops,
        files: out,
        cycles,
    }
}

/// For each file, the files that depend on it: by import, or as its tests by convention.
fn dependents(uses: &[BTreeSet<FileId>], graph: &[FileGraph]) -> Vec<BTreeSet<FileId>> {
    let mut rev: Vec<BTreeSet<FileId>> = vec![BTreeSet::new(); uses.len()];
    for (from, targets) in uses.iter().enumerate() {
        for &to in targets {
            rev[to].insert(from);
        }
    }
    for (subject, g) in graph.iter().enumerate() {
        rev[subject].extend(g.tested_by.iter().copied());
    }
    rev
}

/// The tests that depend on `file` at any distance, sorted: test files, and files with inline
/// tests, `file` itself included when it has them.
fn affected_tests(
    files: &[FileMetrics],
    dependents: &[BTreeSet<FileId>],
    file: FileId,
) -> Vec<FileId> {
    let has_tests = |i: FileId| files[i].is_test || !files[i].test_regions.is_empty();
    let mut tests: Vec<FileId> = reachable(dependents, file, usize::MAX)
        .into_iter()
        .filter(|&i| has_tests(i))
        .collect();
    if has_tests(file) && !files[file].is_test {
        tests.push(file);
        tests.sort_unstable();
    }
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
        affected_tests(files, &dependents(&uses, &self.files), file)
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
            .map(|i| affected_tests(files, &rev, i))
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

/// Tests linked to code by convention rather than by import, as (test, code) pairs: a Go
/// package's `_test.go` files test its other files (they share the package, so there is no
/// import); `test_x.py` or `x_test.py` tests `x.py` beside it; `x.test.ts` or `x.spec.ts`
/// tests `x.ts` beside it or one directory up (from `__tests__/`); a Rust test that runs one
/// of its crate's binaries tests that binary's root file.
fn conventional_tests(files: &[FileMetrics]) -> Vec<(FileId, FileId)> {
    use std::collections::HashMap;
    use std::path::Path;

    use crate::lang::Language;

    let dir_of = |f: &FileMetrics| {
        Path::new(&f.path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    // Code files by directory, and by directory and file stem.
    let mut by_dir: HashMap<(String, Language), Vec<FileId>> = HashMap::new();
    let mut by_stem: HashMap<(String, String, Language), FileId> = HashMap::new();
    for (id, f) in files.iter().enumerate() {
        if f.is_test {
            continue;
        }
        let dir = dir_of(f);
        by_dir
            .entry((dir.clone(), f.language))
            .or_default()
            .push(id);
        if let Some(stem) = Path::new(&f.path).file_stem().and_then(|s| s.to_str()) {
            by_stem.insert((dir, stem.to_owned(), f.language), id);
        }
    }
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
        match f.language {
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
                if let Some(subject) = subject
                    && let Some(&code) = by_stem.get(&(dir, subject.to_owned(), Language::Python))
                {
                    out.push((id, code));
                }
            }
            Language::TypeScript => {
                let subject = [".test.", ".spec."]
                    .iter()
                    .find_map(|m| name.split_once(m).map(|(s, _)| s.to_owned()));
                if let Some(subject) = subject {
                    let parent = Path::new(&dir)
                        .parent()
                        .map(|p| p.to_string_lossy().into_owned());
                    for d in std::iter::once(dir.clone()).chain(parent) {
                        if let Some(&code) =
                            by_stem.get(&(d, subject.clone(), Language::TypeScript))
                        {
                            out.push((id, code));
                            break;
                        }
                    }
                }
            }
            Language::Rust => {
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
