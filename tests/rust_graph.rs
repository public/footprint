//! The Rust dependency graph of a small workspace (tests/fixtures/rust), edge by edge.

use std::collections::BTreeSet;
use std::path::PathBuf;

use footprint::graph::{self, Graph};
use footprint::measure::FileMetrics;
use footprint::walk::measure_all;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rust");

struct Fixture {
    files: Vec<FileMetrics>,
    graph: Graph,
}

impl Fixture {
    fn load() -> Self {
        let (files, skipped) = measure_all(&[PathBuf::from(ROOT)]);
        assert!(skipped.is_empty(), "{skipped:?}");
        let graph = graph::build(&files, 2);
        Fixture { files, graph }
    }

    fn id(&self, rel: &str) -> usize {
        let want = format!("{ROOT}/{rel}");
        self.files
            .iter()
            .position(|f| f.path == want)
            .unwrap_or_else(|| panic!("no file {rel}"))
    }

    fn rel(&self, id: usize) -> String {
        self.files[id].path[ROOT.len() + 1..].to_owned()
    }

    /// Every dependency edge, as relative paths.
    fn edges(&self) -> BTreeSet<(String, String)> {
        let mut out = BTreeSet::new();
        for (from, g) in self.graph.files.iter().enumerate() {
            for &to in &g.dependencies {
                out.insert((self.rel(from), self.rel(to)));
            }
        }
        out
    }
}

fn edge(a: &str, b: &str) -> (String, String) {
    (a.to_owned(), b.to_owned())
}

#[test]
fn edges_follow_uses_reexports_aliases_and_test_modules() {
    let fx = Fixture::load();
    assert_eq!(
        fx.edges(),
        BTreeSet::from([
            // `pub use kind::Kind`: a module in scope.
            edge("core/src/lib.rs", "core/src/kind.rs"),
            // `use crate::Ledger` is declared in lib.rs; `use crate::Kind` is re-exported there
            // from kind.rs, and followed.
            // Only lib.rs, though main.rs is a root of the same package too: lib.rs declares it.
            edge("core/src/store.rs", "core/src/lib.rs"),
            edge("core/src/store.rs", "core/src/kind.rs"),
            // The package's own binary reaches its library by name.
            edge("core/src/main.rs", "core/src/lib.rs"),
            // `use fx_core::store`: another workspace crate, by its library name.
            edge("app/src/main.rs", "core/src/store.rs"),
            edge("app/src/main.rs", "app/src/cmd.rs"),
            // `use crate::VERSION` declared in main.rs; `use store::Thing` through the alias.
            edge("app/src/cmd.rs", "app/src/main.rs"),
            edge("app/src/cmd.rs", "core/src/store.rs"),
            // `mod common;` in tests/it.rs is tests/common.rs.
            edge("app/tests/it.rs", "app/tests/common.rs"),
        ])
    );
}

#[test]
fn coupling_and_instability() {
    let fx = Fixture::load();
    let g = |rel: &str| fx.graph.files[fx.id(rel)].clone();

    let store = g("core/src/store.rs");
    assert_eq!((store.afferent, store.efferent), (2, 2));
    assert_eq!(store.instability, Some(0.5));

    // Depended on, depends on nothing: stable.
    assert_eq!(g("core/src/kind.rs").instability, Some(0.0));
    // Depends on others, nothing depends on it: unstable (ast-metrics would say 0).
    assert_eq!(g("app/tests/it.rs").instability, Some(1.0));
    // No edges at all.
    assert_eq!(g("core/src/orphan.rs").instability, None);
}

#[test]
fn libraries_and_std() {
    let fx = Fixture::load();
    let g = |rel: &str| fx.graph.files[fx.id(rel)].clone();
    assert_eq!(g("app/src/main.rs").libraries, ["serde"]);
    // `std` is the standard library, not a third-party one; `http` is the external crate
    // even though the crate root has a `mod http`, because the package isn't 2015.
    assert_eq!(g("core/src/store.rs").libraries, ["http"]);
    let unresolved: usize = fx.graph.files.iter().map(|f| f.unresolved).sum();
    assert_eq!(unresolved, 0);
}

#[test]
fn cycles() {
    let fx = Fixture::load();
    let cycles: Vec<Vec<String>> = fx
        .graph
        .cycles
        .iter()
        .map(|c| c.iter().map(|&i| fx.rel(i)).collect())
        .collect();
    assert_eq!(cycles, [["app/src/cmd.rs", "app/src/main.rs"]]);
    assert_eq!(fx.graph.files[fx.id("app/src/main.rs")].cycle_size, 2);
    assert_eq!(fx.graph.files[fx.id("core/src/store.rs")].cycle_size, 1);
}

#[test]
fn reach_counts_files_and_tokens_within_the_hops() {
    let fx = Fixture::load();
    let main = &fx.graph.files[fx.id("app/src/main.rs")];
    // 1 hop: cmd.rs, store.rs. 2 hops: lib.rs, kind.rs (from store.rs).
    assert_eq!(main.reach_files, 4);
    let tokens: u64 = [
        "app/src/cmd.rs",
        "core/src/store.rs",
        "core/src/lib.rs",
        "core/src/kind.rs",
    ]
    .iter()
    .map(|r| fx.files[fx.id(r)].lexical_tokens)
    .sum();
    assert_eq!(main.reach_tokens, tokens);
}

#[test]
fn files_no_mod_declares() {
    let fx = Fixture::load();
    let undeclared: Vec<String> = (0..fx.files.len())
        .filter(|&i| fx.graph.files[i].undeclared)
        .map(|i| fx.rel(i))
        .collect();
    // proofs.rs is declared through `#[path]`; crate roots and tests/common.rs need no `mod`.
    assert_eq!(undeclared, ["core/src/orphan.rs"]);
}
