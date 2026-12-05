//! The Go dependency graph of a small module (tests/fixtures/go), edge by edge.

mod common;

use std::collections::BTreeSet;

use common::{Fixture, edge};

#[test]
fn an_import_names_every_file_of_the_package() {
    let fx = Fixture::load("go");
    assert_eq!(
        fx.edges(),
        BTreeSet::from([
            edge("main.go", "api/api.go"),
            edge("main.go", "api/handlers.go"),
            edge("main.go", "internal/store/store.go"),
            edge("api/api.go", "internal/store/store.go"),
            edge("api/handlers.go", "internal/store/store.go"),
            // A `//go:build ignore` script imports, but isn't part of package api.
            edge("api/gen.go", "internal/store/store.go"),
            // A test file imports like any other, but is no package's target.
            edge("internal/store/store_test.go", "api/api.go"),
            edge("internal/store/store_test.go", "api/handlers.go"),
            // Another module of the same repository, by import path.
            edge("tools/gen.go", "api/api.go"),
            edge("tools/gen.go", "api/handlers.go"),
        ])
    );
}

#[test]
fn libraries_std_and_unresolved() {
    let fx = Fixture::load("go");
    let main = fx.file("main.go");
    // Named by the module go.mod requires, not the package imported.
    assert_eq!(
        main.libraries,
        ["github.com/pkg/errors", "golang.org/x/sync"]
    );
    // `example.com/fx/missing` is under the file's own module.
    assert_eq!(main.unresolved, 1);
    // `net/http` is the standard library.
    assert!(fx.file("api/handlers.go").libraries.is_empty());
}

#[test]
fn coupling_and_no_cycles() {
    let fx = Fixture::load("go");
    let store = fx.file("internal/store/store.go");
    assert_eq!((store.afferent, store.efferent), (4, 0));
    assert!(fx.cycles().is_empty());
    assert_eq!(fx.graph.reach(fx.id("main.go"), 2).len(), 3);
}
