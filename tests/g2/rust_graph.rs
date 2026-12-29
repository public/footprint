//! The Rust dependency graph of a small workspace (tests/fixtures/rust), edge by edge.

use crate::common;

use std::collections::BTreeSet;

use common::{Fixture, edge};

#[test]
fn edges_follow_uses_reexports_aliases_and_test_modules() {
    let fx = Fixture::load("rust");
    assert_eq!(
        fx.edges(),
        BTreeSet::from([
            // `pub use kind::Kind`: a module in scope.
            edge("core/src/lib.rs", "core/src/kind.rs"),
            // `use crate::Ledger` is declared in lib.rs; `use crate::Kind` is re-exported there
            // from kind.rs, and followed. Only lib.rs, though main.rs is a root of the same
            // package too: lib.rs declares it.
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
fn coupling() {
    let fx = Fixture::load("rust");
    let store = fx.file("core/src/store.rs");
    assert_eq!((store.afferent, store.efferent), (2, 2));
    let kind = fx.file("core/src/kind.rs");
    assert_eq!((kind.afferent, kind.efferent), (2, 0));
    let it = fx.file("app/tests/it.rs");
    assert_eq!((it.afferent, it.efferent), (0, 1));
    let orphan = fx.file("core/src/orphan.rs");
    assert_eq!((orphan.afferent, orphan.efferent), (0, 0));
}

#[test]
fn libraries_and_std() {
    let fx = Fixture::load("rust");
    assert_eq!(fx.file("app/src/main.rs").libraries, ["serde"]);
    // `std` is the standard library, not a third-party one; `http` is the external crate
    // even though the crate root has a `mod http`, because the package isn't 2015.
    assert_eq!(fx.file("core/src/store.rs").libraries, ["http"]);
    let unresolved: usize = fx.graph.files.iter().map(|f| f.unresolved).sum();
    assert_eq!(unresolved, 0);
}

#[test]
fn cycles() {
    let fx = Fixture::load("rust");
    assert_eq!(fx.cycles(), [["app/src/cmd.rs", "app/src/main.rs"]]);
    assert_eq!(fx.file("app/src/main.rs").cycle_size, 2);
    assert_eq!(fx.file("core/src/store.rs").cycle_size, 1);
}

#[test]
fn reach_counts_files_and_tokens_within_the_hops() {
    let fx = Fixture::load("rust");
    let main = fx.file("app/src/main.rs");
    // 1 hop: cmd.rs, store.rs. 2 hops: lib.rs, kind.rs (from store.rs).
    assert_eq!(fx.graph.reach(fx.id("app/src/main.rs"), 2).len(), 4);
    let tokens: u64 = [
        "app/src/cmd.rs",
        "core/src/store.rs",
        "core/src/lib.rs",
        "core/src/kind.rs",
    ]
    .iter()
    .map(|r| fx.tokens(r))
    .sum();
    assert_eq!(main.reach_tokens, tokens);
}

#[test]
fn files_no_mod_declares() {
    let fx = Fixture::load("rust");
    // proofs.rs is declared through `#[path]`; crate roots and tests/common.rs need no `mod`.
    assert_eq!(fx.undeclared(), ["core/src/orphan.rs"]);
}

#[test]
fn paths_written_in_code_are_dependencies() {
    // net/conn.rs imports nothing: it names crate::config::Config, crate::store::spool_add
    // and super::helper in its code.
    let fx = Fixture::load("rust_inline");
    assert_eq!(
        fx.edges(),
        BTreeSet::from([
            edge("src/net/conn.rs", "src/config.rs"),
            edge("src/net/conn.rs", "src/store.rs"),
            edge("src/net/conn.rs", "src/net/mod.rs"),
        ])
    );
}

#[test]
fn a_module_including_generated_code_declares_its_directory() {
    // migrations/mod.rs includes the build script's output, which declares m0001.
    let fx = Fixture::load("rust_inline");
    assert!(fx.undeclared().is_empty(), "{:?}", fx.undeclared());
}

#[test]
fn manifest_targets_renamed_dependencies_and_copies_of_one_crate() {
    // tests/fixtures/rust_manifest: `[lib] path`, `[[bin]] path`, `renamed = { package =
    // "util", path = … }`, and two packages named `dup` that each dependent names by path.
    let fx = Fixture::load("rust_manifest");
    assert_eq!(
        fx.edges(),
        BTreeSet::from([
            edge("app/src/main.rs", "util/src/lib.rs"),
            edge("app/src/main.rs", "odd/lib.rs"),
            edge("app/src/main.rs", "copies/two/dup/src/lib.rs"),
            edge("other/src/lib.rs", "copies/one/dup/src/lib.rs"),
            edge("odd/lib.rs", "odd/inner.rs"),
            edge("tools/src/gen_main.rs", "tools/src/local.rs"),
            // A binary or test named like the package's library still reaches the library.
            edge("util/src/bin/util.rs", "util/src/lib.rs"),
            edge("util/tests/util.rs", "util/src/lib.rs"),
            edge("util/tests/other.rs", "util/src/lib.rs"),
        ])
    );
    assert!(fx.undeclared().is_empty(), "{:?}", fx.undeclared());
    assert_eq!(fx.file("app/src/main.rs").libraries, ["serde"]);
    // `stock = { package = "dup", version = "1" }` is the registry's dup, not either copy.
    assert_eq!(fx.file("other/src/lib.rs").libraries, ["stock"]);
    // Undeclared and ambiguous between the two copies: neither.
    assert_eq!(fx.file("plain/src/lib.rs").libraries, ["dup"]);
    let unresolved: usize = fx.graph.files.iter().map(|f| f.unresolved).sum();
    assert_eq!(unresolved, 0);
}

#[test]
fn inline_modules_are_names_in_scope() {
    // app/src/lib.rs has an inline `mod util` while the package depends on the util crate;
    // `right::twice()` and `left::deep::bottom()` start with the name of an inline module
    // declared in the same scope, and `use gauge::read` names an inline module declared beside
    // it. None of them leaves the file, and none is a library.
    let fx = Fixture::load("rust_scope");
    let lib = fx.id("app/src/lib.rs");
    assert!(fx.graph.files[lib].dependencies.is_empty());
    assert_eq!(fx.graph.files[lib].libraries, ["chrono"]);
    // Every path resolves: to an inline module of the file itself, not to nothing.
    assert_eq!(fx.graph.files[lib].unresolved, 0);
    assert_eq!(fx.file("app/src/main.rs").dependencies, [lib]);
}

#[test]
fn path_attributes_place_modules() {
    // rust-analyzer's mod_resolution cases, rewritten (the same attributes, bodies fp's):
    // `#[path]` on a file module, inside an inline module (relative to its directory, the file's stem included for a non-mod.rs
    // file), on an inline module (its children's directory), and the children of a file loaded
    // through `#[path]` (in that file's directory, used through the declared name).
    let fx = Fixture::load("rust_scope");
    let edges: BTreeSet<_> = fx
        .edges()
        .into_iter()
        .filter(|(from, _)| from.starts_with("paths/"))
        .collect();
    assert_eq!(
        edges,
        BTreeSet::from([
            edge("paths/src/lib.rs", "paths/src/bar/baz/foo.rs"),
            edge("paths/src/lib.rs", "paths/src/n/qwe.rs"),
            edge("paths/src/lib.rs", "paths/src/module/submod.rs"),
            edge("paths/src/module/submod.rs", "paths/src/n/qwe.rs"),
            edge("paths/src/deep.rs", "paths/src/deep/inner/leaf.rs"),
        ])
    );
    assert!(fx.undeclared().is_empty(), "{:?}", fx.undeclared());
    let unresolved: usize = fx.graph.files.iter().map(|f| f.unresolved).sum();
    assert_eq!(unresolved, 0);
}

#[test]
fn uses_fp_agrees_on_with_other_tools() {
    // Cases from ast-metrics' and cargo-modules' suites (docs/research/04-borrowed-test-cases.md,
    // R7, R9-R13, R17, R20, orphans, issue 222) as one workspace; the layout is fp's own.
    let fx = Fixture::load("rust_uses");
    assert_eq!(
        fx.edges(),
        BTreeSet::from([
            // Two modules re-exporting each other: resolving terminates (R9).
            edge("demo/src/a.rs", "demo/src/b.rs"),
            edge("demo/src/b.rs", "demo/src/a.rs"),
            edge("demo/src/event.rs", "demo/src/a.rs"),
            // Re-exported twice, followed to where it is declared (R7).
            edge("demo/src/event.rs", "demo/src/node/parse.rs"),
            edge("demo/src/lib.rs", "demo/src/node/parse.rs"),
            edge("demo/src/node.rs", "demo/src/node/parse.rs"),
            // An item declared beside an aliased import of the same name (R12).
            edge("demo/src/app.rs", "demo/src/error.rs"),
            edge("demo/src/error.rs", "demo/src/parser.rs"),
            // Groups, nested groups, `self` and aliases (R10, R11).
            edge("demo/src/app.rs", "demo/src/model/mod.rs"),
            edge("demo/src/app.rs", "demo/src/model/inner.rs"),
            edge("demo/src/app.rs", "demo/src/util.rs"),
            // The crate name is `[package]`'s, not a `name` key before it (R17).
            edge("demo/src/app.rs", "core/src/lib.rs"),
            // `pub(crate) use` and `pub(super) use` (R13).
            edge("demo/src/m/a.rs", "demo/src/m/b.rs"),
            edge("demo/src/m/c.rs", "demo/src/m/b.rs"),
            // A path dependency in a directory not named for its package (issue 222's case).
            edge("demo/src/lib.rs", "extras/src/lib.rs"),
        ])
    );
    assert_eq!(fx.cycles(), [["demo/src/a.rs", "demo/src/b.rs"]]);
    // Files under a declared module that nothing declares, and a file named `_`.
    assert_eq!(
        fx.undeclared(),
        [
            "demo/src/_.rs",
            "demo/src/strays/loose.rs",
            "demo/src/strays/pair/mod.rs"
        ]
    );
    assert!(fx.graph.files.iter().all(|f| f.libraries.is_empty()));
    let unresolved: usize = fx.graph.files.iter().map(|f| f.unresolved).sum();
    assert_eq!(unresolved, 0);
}

#[test]
fn a_change_rebuilds_its_package_and_those_depending_on_it() {
    let fx = Fixture::load("rust");
    // app's files depend on core's store.rs: a change there rebuilds both packages.
    assert_eq!(fx.file("core/src/store.rs").rebuild_packages, 2);
    // Nothing outside app depends on app's own files.
    assert_eq!(fx.file("app/src/cmd.rs").rebuild_packages, 1);
}

#[test]
fn reexport_hubs_pass_edges_through_to_the_defining_file() {
    // tests/fixtures/rust_hub: lib.rs re-exports items (`pub use`, an alias, a group, a glob)
    // that its modules use back through `crate::`.
    let fx = Fixture::load("rust_hub");
    assert_eq!(
        fx.edges(),
        BTreeSet::from([
            edge("src/alpha.rs", "src/gamma.rs"),
            edge("src/alpha.rs", "src/kinds.rs"),
            edge("src/beta.rs", "src/shapes.rs"),
            // Defined in lib.rs itself, so the edge stays.
            edge("src/delta.rs", "src/lib.rs"),
            // `crate::Kind::Plain` in code: the item is followed, not the root.
            edge("src/gamma.rs", "src/kinds.rs"),
            // `use crate::Second`, an alias for beta.rs's `Beta`.
            edge("src/shapes.rs", "src/beta.rs"),
            edge("src/lib.rs", "src/alpha.rs"),
            edge("src/lib.rs", "src/beta.rs"),
            edge("src/lib.rs", "src/gamma.rs"),
            edge("src/lib.rs", "src/kinds.rs"),
            edge("src/lib.rs", "src/shapes.rs"),
        ])
    );
    // The two modules that really use each other are still a cycle; lib.rs is in none.
    assert_eq!(fx.cycles(), [["src/beta.rs", "src/shapes.rs"]]);
    assert_eq!(fx.file("src/lib.rs").cycle_size, 1);
    // alpha.rs reaches gamma.rs and kinds.rs, not the other modules lib.rs declares.
    assert_eq!(fx.graph.reach(fx.id("src/alpha.rs"), 2).len(), 2);
}

#[test]
fn super_super_from_an_inline_test_module_resolves_as_a_test_edge() {
    // `use super::super::parser::Error` in event.rs's `mod tests` (R20): resolved, kept apart.
    let fx = Fixture::load("rust_uses");
    let event = fx.file("demo/src/event.rs");
    assert_eq!(event.test_dependencies, [fx.id("demo/src/parser.rs")]);
}

#[test]
fn imports_inside_test_code_are_test_edges_not_production_ones() {
    // a.rs imports b.rs only in its `#[cfg(test)]` module, and b.rs imports a.rs. d.rs imports
    // b.rs in its code and again in its tests: that stays a production edge.
    let fx = Fixture::load("rust_test_imports");
    assert_eq!(
        fx.edges(),
        BTreeSet::from([
            edge("src/b.rs", "src/a.rs"),
            edge("src/c.rs", "src/a.rs"),
            edge("src/d.rs", "src/b.rs"),
            // `#[cfg(any(test, feature = "extra"))]` is built in production when the feature
            // is on: a production edge.
            edge("src/i.rs", "src/b.rs"),
        ])
    );
    let (a, b) = (fx.file("src/a.rs"), fx.file("src/b.rs"));
    assert_eq!(a.test_dependencies, [fx.id("src/b.rs")]);
    assert_eq!((a.efferent, a.cycle_size), (0, 1));
    assert!(fx.cycles().is_empty());
    // b.rs: code files depending on it: d.rs only; tests importing it only in tests: a.rs, e.rs.
    // support.rs (`#[cfg(test)] mod support;`) and h.rs (`#![cfg(test)]` in a module) are tests
    // too.
    assert_eq!((b.afferent, b.test_dependents), (2, 7));
    assert!(fx.file("src/d.rs").test_dependencies.is_empty());
}

#[test]
fn a_file_compiled_only_into_tests_and_an_inner_cfg_test_import_as_test_edges() {
    let fx = Fixture::load("rust_test_imports");
    let (support, h) = (fx.file("src/support.rs"), fx.file("src/h.rs"));
    assert!(support.test_only);
    assert!(support.dependencies.is_empty());
    assert_eq!(
        support.test_dependencies,
        [fx.id("src/a.rs"), fx.id("src/b.rs")]
    );
    // A child module of a test-only file is test code too.
    let inner = fx.file("src/support/inner.rs");
    assert!(inner.test_only && inner.dependencies.is_empty());
    assert_eq!(inner.test_dependencies, [fx.id("src/b.rs")]);
    // `#![cfg(test)]` at the top of a file, and `cfg(any(kani, test))`, are test code.
    for rel in ["src/k.rs", "src/j.rs"] {
        let f = fx.file(rel);
        assert!(f.dependencies.is_empty(), "{rel}");
        assert_eq!(f.test_dependencies, [fx.id("src/b.rs")], "{rel}");
    }
    assert_eq!(h.test_dependencies, [fx.id("src/b.rs")]);
    assert!(h.dependencies.is_empty());
    assert_eq!(fx.file("src/a.rs").efferent, 0);
    assert_eq!(fx.file("src/a.rs").afferent, 2);
}

#[test]
fn a_change_to_a_test_import_selects_the_importing_tests_and_goes_no_further() {
    let fx = Fixture::load("rust_test_imports");
    let names = |rel: &str| -> Vec<String> {
        fx.graph
            .affected_tests(&fx.files, fx.id(rel))
            .into_iter()
            .map(|i| fx.rel(i))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    };
    // a.rs's tests import b.rs: they are affected. c.rs's tests aren't: c.rs uses a.rs's code,
    // which doesn't use b.rs.
    assert_eq!(
        names("src/b.rs"),
        [
            "src/a.rs", "src/d.rs", "src/e.rs", "src/f.rs", "src/h.rs", "src/i.rs"
        ]
    );
    assert_eq!(fx.file("src/b.rs").affected_tests, 6);
    // A change to a.rs reaches b.rs and d.rs through code; c.rs's own tests too.
    assert_eq!(
        names("src/a.rs"),
        [
            "src/a.rs", "src/c.rs", "src/d.rs", "src/e.rs", "src/f.rs", "src/h.rs", "src/i.rs"
        ]
    );
}

#[test]
fn binaries_in_src_bin_have_their_own_module_trees() {
    // Two binaries in the same package each declare their own `util` module with the same
    // item; neither reaches the other's `util`.
    let fx = Fixture::load("rust_bins");
    assert_eq!(
        fx.edges(),
        BTreeSet::from([
            edge("src/bin/one/main.rs", "src/bin/one/util.rs"),
            edge("src/bin/two/main.rs", "src/bin/two/util.rs"),
        ])
    );
    assert!(fx.undeclared().is_empty(), "{:?}", fx.undeclared());
}
