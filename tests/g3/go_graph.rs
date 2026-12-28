//! The Go dependency graph of a small module (tests/fixtures/go), edge by edge.

use crate::common;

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

// Cases borrowed from other tools' test suites (docs/research/04-borrowed-test-cases.md),
// as small layouts: golang-tools' go/packages tests (BSD-3-Clause, Copyright 2009 The Go
// Authors; the cases only, plus three lines of vendor/modules.txt) and goda's alpha.test module
// (MIT, Copyright (c) 2018 Egon Elbre), whose files tests/fixtures/go_alpha are COPIED. Which is
// which, file by file: third-party/sources.toml.

/// A module path without a dot (golang-tools TestIssue70394): its packages aren't the
/// standard library, so a missing one is unresolved; `math` still is.
#[test]
fn dotless_module_path() {
    let fx = Fixture::load("go_dotless");
    assert_eq!(fx.edges(), BTreeSet::from([edge("b/b.go", "a/a.go")]));
    let b = fx.file("b/b.go");
    assert_eq!(b.unresolved, 1);
    assert!(b.libraries.is_empty());
}

/// Files a build constraint keeps out of every build are no package's targets; any other
/// constraint or GOOS suffix keeps the file (one graph across platforms).
#[test]
fn build_constraints() {
    let fx = Fixture::load("go_build");
    assert_eq!(
        fx.edges(),
        BTreeSet::from([
            edge("main.go", "p/p.go"),
            edge("main.go", "p/p_windows.go"),
            edge("main.go", "p/linux.go"),
            edge("main.go", "p/notignore.go"),
            edge("main.go", "p/plusor.go"),
        ])
    );
}

/// goda's alpha.test golden graph (internal/graph/testdata/edges.golden) and in-degrees
/// (internal/cut/testdata/cut.golden).
#[test]
fn goda_alpha_module() {
    let fx = Fixture::load("go_alpha");
    assert_eq!(
        fx.edges(),
        BTreeSet::from([
            edge("cmd/client/main.go", "rpc/rpc.go"),
            edge("cmd/client/main.go", "service/service.go"),
            edge("cmd/server/main.go", "database/database.go"),
            edge("cmd/server/main.go", "service/service.go"),
            edge("database/migration/migration.go", "database/database.go"),
            edge("rpc/rpc.go", "rpc/rpcconn/conn.go"),
            edge("service/service.go", "database/database.go"),
            edge("service/service.go", "rpc/rpc.go"),
            edge("tool/migrate/main.go", "database/migration/migration.go"),
        ])
    );
    let afferent = |f: &str| fx.file(f).afferent;
    assert_eq!(afferent("database/database.go"), 3);
    assert_eq!(afferent("rpc/rpc.go"), 2);
    assert_eq!(afferent("service/service.go"), 2);
    assert_eq!(afferent("database/migration/migration.go"), 1);
    assert_eq!(afferent("rpc/rpcconn/conn.go"), 1);
    assert_eq!(
        fx.file("service/service.go").libraries,
        ["github.com/loov/plot"]
    );
    assert_eq!(fx.file("database/migration/migration.go").unresolved, 0);
}

/// Several modules in one repository (golang-tools): a workspace, a replaced `/v2` module, a
/// module nested in another (not one of its packages), cgo, and in-package and external tests.
#[test]
fn modules_in_one_repository() {
    let fx = Fixture::load("go_modules");
    assert_eq!(
        fx.edges(),
        BTreeSet::from([
            edge("app/main.go", "app/cgo/c.go"),
            edge("app/main.go", "extra/v2/geez/help.go"),
            edge("app/main.go", "lib/util/u.go"),
            edge("app/cgo/x_test.go", "app/cgo/c.go"),
            edge("outer/x.go", "outer/inner/y/y.go"),
        ])
    );
    // A required module vendored into `vendor/` is still a library; `example.com/library` is
    // not under `example.com/lib` (a path prefix only at a `/`).
    assert_eq!(
        fx.file("app/main.go").libraries,
        ["b.com/b", "example.com/library/x"]
    );
    // `example.com/outer/inner/y` is in the nested module, not a package of outer.
    assert_eq!(fx.file("outer/x.go").unresolved, 1);
    let tested_by: Vec<String> = fx
        .file("app/cgo/c.go")
        .tested_by
        .iter()
        .map(|&t| fx.rel(t))
        .collect();
    assert_eq!(tested_by, ["app/cgo/c_test.go", "app/cgo/x_test.go"]);
}
