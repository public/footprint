//! The file dependency graph and the metrics read from it.
//!
//! Follows ast-metrics' `FileDependencyAnalyzer` (internal/analyzer/file_dependency_analyzer.go):
//! every import is resolved by its language's resolver into edges between analysed files, or
//! counted as a library. Afferent and efferent coupling and instability are per file, as there.
//! Departures from it:
//!
//! - Instability is `None` when a file has no edges at all, and 1.0 for a file that depends on
//!   others but nothing depends on (ast-metrics leaves that at 0, which reads as stable).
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
    /// Files that depend on this one (Ca).
    pub afferent: usize,
    /// Files this one depends on (Ce).
    pub efferent: usize,
    /// Ce / (Ca + Ce): 0 is depended on and depends on nothing, 1 the reverse. `None` when the
    /// file has neither.
    pub instability: Option<f64>,
    /// Third-party libraries imported, by top-level name.
    pub libraries: Vec<String>,
    /// Imports that look like the project's own code but name no analysed file.
    pub unresolved: usize,
    /// Files in this file's dependency cycle, itself included; 1 when it is in none.
    pub cycle_size: usize,
    /// Files reachable within `hops` dependency edges, itself excluded.
    pub reach_files: usize,
    /// Lexical tokens in those files: the code an agent may need to read to edit this one.
    pub reach_tokens: u64,
    /// The language requires the file to be declared (Rust `mod`), and nothing declares it:
    /// it isn't compiled, unless a build script or `include!` brings it in.
    pub undeclared: bool,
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
                        (Target::Unresolved, _) => unresolved += 1,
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
            out[to].afferent += 1;
            graph.add_edge(nodes[from], nodes[to], ());
        }
    }

    for (id, g) in out.iter_mut().enumerate() {
        let total = g.afferent + g.efferent;
        g.instability = (total > 0).then(|| g.efferent as f64 / total as f64);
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

    let reach: Vec<(usize, u64)> = (0..files.len())
        .into_par_iter()
        .map(|id| {
            let reached = reachable(&uses, id, hops);
            (
                reached.len(),
                reached.iter().map(|&r| files[r].lexical_tokens).sum(),
            )
        })
        .collect();
    for (g, (n, tokens)) in out.iter_mut().zip(reach) {
        g.reach_files = n;
        g.reach_tokens = tokens;
    }

    Graph {
        hops,
        files: out,
        cycles,
    }
}

impl Graph {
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
