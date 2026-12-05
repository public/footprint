//! Load a fixture directory and read its dependency graph by relative path.
// Each test crate uses a different part of this helper.
#![allow(dead_code)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use footprint::graph::{self, FileGraph, Graph};
use footprint::measure::FileMetrics;
use footprint::walk::measure_all;

pub struct Fixture {
    root: String,
    pub files: Vec<FileMetrics>,
    pub graph: Graph,
}

impl Fixture {
    /// Measure `tests/fixtures/<name>` and build its graph, following two hops.
    pub fn load(name: &str) -> Self {
        let root = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
        let (files, skipped) = measure_all(&[PathBuf::from(&root)]);
        assert!(skipped.is_empty(), "{skipped:?}");
        let graph = graph::build(&files, 2);
        Fixture { root, files, graph }
    }

    pub fn id(&self, rel: &str) -> usize {
        let want = format!("{}/{rel}", self.root);
        self.files
            .iter()
            .position(|f| f.path == want)
            .unwrap_or_else(|| panic!("no file {rel}"))
    }

    pub fn id_of(&self, path: &str) -> usize {
        self.files.iter().position(|f| f.path == path).unwrap()
    }

    pub fn rel(&self, id: usize) -> String {
        self.files[id].path[self.root.len() + 1..].to_owned()
    }

    pub fn file(&self, rel: &str) -> &FileGraph {
        &self.graph.files[self.id(rel)]
    }

    pub fn tokens(&self, rel: &str) -> u64 {
        self.files[self.id(rel)].lexical_tokens
    }

    /// Every dependency edge, as relative paths.
    pub fn edges(&self) -> BTreeSet<(String, String)> {
        let mut out = BTreeSet::new();
        for (from, g) in self.graph.files.iter().enumerate() {
            for &to in &g.dependencies {
                out.insert((self.rel(from), self.rel(to)));
            }
        }
        out
    }

    pub fn cycles(&self) -> Vec<Vec<String>> {
        self.graph
            .cycles
            .iter()
            .map(|c| c.iter().map(|&i| self.rel(i)).collect())
            .collect()
    }

    pub fn undeclared(&self) -> Vec<String> {
        (0..self.files.len())
            .filter(|&i| self.graph.files[i].undeclared)
            .map(|i| self.rel(i))
            .collect()
    }
}

pub fn edge(a: &str, b: &str) -> (String, String) {
    (a.to_owned(), b.to_owned())
}
