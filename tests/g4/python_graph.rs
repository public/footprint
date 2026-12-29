//! The Python dependency graph of a small project (tests/fixtures/python), edge by edge.

use crate::common;

use std::collections::BTreeSet;

use common::{Fixture, edge};

#[test]
fn edges_follow_absolute_relative_and_reexported_imports() {
    let fx = Fixture::load("python");
    assert_eq!(
        fx.edges(),
        BTreeSet::from([
            // `from .models import User` in a package.
            edge("src/app/__init__.py", "src/app/models.py"),
            // `from app import User` is re-exported by app/__init__.py from models.py, and
            // followed; `from . import models` is the submodule.
            edge("src/app/service.py", "src/app/models.py"),
            edge("src/app/service.py", "src/app/util/helpers.py"),
            // `from ..service import run`, two levels up.
            edge("src/app/util/helpers.py", "src/app/service.py"),
            // `import app.service`; `from app import VERSION` is defined in __init__.py.
            edge("src/app/cli.py", "src/app/service.py"),
            edge("src/app/cli.py", "src/app/__init__.py"),
            // A script outside the src/ layout, in a directory without __init__.py.
            edge("scripts/tool.py", "src/app/util/helpers.py"),
            // `import helper` from a script finds the module beside it.
            edge("scripts/tool.py", "scripts/helper.py"),
        ])
    );
}

#[test]
fn libraries_std_and_unresolved() {
    let fx = Fixture::load("python");
    let service = fx.file("src/app/service.py");
    assert_eq!(service.libraries, ["requests"]);
    // `app.missing` is under the project's own `app` package, so it is unresolved, not a
    // library.
    assert_eq!(service.unresolved, 1);
    // `os` and `dataclasses` are the standard library.
    assert!(fx.file("src/app/models.py").libraries.is_empty());
    assert_eq!(fx.file("src/app/models.py").unresolved, 0);
}

#[test]
fn cycles_and_coupling() {
    let fx = Fixture::load("python");
    assert_eq!(
        fx.cycles(),
        [["src/app/service.py", "src/app/util/helpers.py"]]
    );
    let models = fx.file("src/app/models.py");
    assert_eq!((models.afferent, models.efferent), (2, 0));
    assert!(fx.undeclared().is_empty());
}

#[test]
fn reach() {
    let fx = Fixture::load("python");
    let cli = fx.file("src/app/cli.py");
    // 1 hop: service.py, __init__.py. 2 hops: models.py, util/helpers.py.
    assert_eq!(fx.graph.reach(fx.id("src/app/cli.py"), 2).len(), 4);
    let tokens: u64 = [
        "src/app/service.py",
        "src/app/__init__.py",
        "src/app/models.py",
        "src/app/util/helpers.py",
    ]
    .iter()
    .map(|r| fx.tokens(r))
    .sum();
    assert_eq!(cli.reach_tokens, tokens);
}

// Cases borrowed from other tools' test suites (docs/research/04-borrowed-test-cases.md),
// as small layouts, rewritten (with two lines of tests/fixtures/python_forms copied from grimp):
// grimp and import-linter (BSD-2-Clause, Copyright (c) 2018 and 2019 David Seddon) and pydeps
// (BSD-2-Clause, Copyright (c) 2014 Bjorn). Which is which, file by file:
// third-party/sources.toml.

/// Namespace packages (directories without `__init__.py`) and no project marker
/// (tests/fixtures/python_namespace; grimp test_namespace_packages.py and test_scanning.py).
#[test]
fn namespace_packages() {
    let fx = Fixture::load("python_namespace");
    assert_eq!(
        fx.edges(),
        BTreeSet::from([
            // `from ....bar.beta import orange` climbs past the packages into `nested`, a
            // namespace directory.
            edge("nested/foo/alpha/green/one.py", "nested/bar/beta/orange.py"),
            // A single namespace portion: `import space.thing.two`, `from . import three`.
            edge("space/thing/one.py", "space/thing/two/__init__.py"),
            edge("space/thing/one.py", "space/thing/three.py"),
            edge("space/thing/two/green/alpha.py", "space/thing/two/blue.py"),
            edge("space/thing/two/green/alpha.py", "space/thing/three.py"),
            // One namespace split over two directories.
            edge(
                "locationtwo/mynamespace/blue/alpha.py",
                "locationone/mynamespace/green/alpha.py"
            ),
            edge(
                "locationtwo/mynamespace/blue/alpha.py",
                "locationtwo/mynamespace/blue/beta.py"
            ),
        ])
    );
    // Missing modules under the project's own namespace directory are unresolved; `nested`
    // isn't a library.
    let importer = fx.file("nested/portion/sub/importer.py");
    assert!(importer.libraries.is_empty(), "{:?}", importer.libraries);
    assert_eq!(importer.unresolved, 3);
    assert_eq!(fx.file("nested/foo/alpha/green/one.py").unresolved, 0);
}

/// PEP 420 namespace packages beside regular ones (tests/fixtures/python_pep420; pydeps
/// test_namespace_packages.py).
#[test]
fn pep420_namespace_packages() {
    let fx = Fixture::load("python_pep420");
    assert_eq!(
        fx.edges(),
        BTreeSet::from([
            edge("main.py", "pkg1/foo.py"),
            edge("main.py", "ns/foo.py"),
            edge("ns/foo.py", "ns/bar.py"),
            edge("ns/sub/baz.py", "ns/bar.py"),
            edge("src/myapp/main.py", "src/myapp/sub/helper.py"),
            edge("src/myapp/sub/helper.py", "src/myapp/sub/deeper/leaf.py"),
        ])
    );
}

/// Import statement forms (tests/fixtures/python_forms; grimp test_scanning.py,
/// test_lazy_imports.py, test_encoding_handling.py and its import parser's tests; pydeps;
/// import-linter's cycles asset).
#[test]
fn import_forms() {
    let fx = Fixture::load("python_forms");
    let edges = fx.edges();
    let from = |file: &str| -> BTreeSet<String> {
        edges
            .iter()
            .filter(|(a, _)| a == file)
            .map(|(_, b)| b.clone())
            .collect()
    };
    let set =
        |files: &[&str]| -> BTreeSet<String> { files.iter().map(|f| f.to_string()).collect() };
    // Relative imports written in a package's `__init__.py`.
    assert_eq!(
        from("pkg/one/__init__.py"),
        set(&["pkg/one/green.py", "pkg/two/yellow.py", "pkg/three.py"])
    );
    // PEP 810 lazy imports.
    assert_eq!(
        from("pkg/lazy.py"),
        set(&["pkg/three.py", "pkg/two/yellow.py"])
    );
    // A module named like the standard library's imports the standard library.
    assert!(from("pkg/io.py").is_empty());
    assert!(fx.file("pkg/io.py").libraries.is_empty());
    // A name defined in a package's `__init__.py`.
    assert_eq!(from("pkg/user.py"), set(&["pkg/skinny/__init__.py"]));
    // A t-string doesn't stop the file being read.
    assert_eq!(from("pkg/tstr.py"), set(&["pkg/three.py"]));
    // A non-ASCII name, in UTF-8 and in a file declaring another encoding.
    assert_eq!(from("pkg/enc/utf8.py"), set(&["pkg/enc/imported.py"]));
    assert_eq!(from("pkg/enc/sjis.py"), set(&["pkg/enc/imported.py"]));
    // Every statement form; none inside strings or comments.
    let mods: Vec<String> = (1..=9).map(|i| format!("pkg/mods/m{i}.py")).collect();
    assert_eq!(
        from("pkg/syntax.py"),
        mods.iter().cloned().collect::<BTreeSet<_>>()
    );
    // A marker inside a package (an old per-package `setup.py`) doesn't stop them.
    assert_eq!(
        from("pkg/legacy/a.py"),
        set(&["pkg/legacy/b.py", "pkg/three.py"])
    );
    // Relative imports stop below the project root.
    assert!(from("pkg/too_far.py").is_empty());
    assert_eq!(fx.file("pkg/too_far.py").unresolved, 2);
    // A cycle closed by an import inside a function.
    assert_eq!(fx.cycles(), [["pkg/cyc/five.py", "pkg/cyc/four.py"]]);
}

#[test]
fn a_files_interface_and_what_others_use_of_it() {
    let fx = Fixture::load("python");
    // models.py exports User, and __init__.py imports it by name.
    let models = fx.file("src/app/models.py");
    assert_eq!((models.exported_items, models.used_items), (1, 1));
}

/// Two packages named `pkg` in two project roots of one repository: an import inside a
/// project finds its own `pkg`, and an import outside both finds neither.
#[test]
fn same_named_packages_in_different_roots_do_not_link_to_each_other() {
    let fx = Fixture::load("python_monorepo");
    assert_eq!(
        fx.edges(),
        BTreeSet::from([
            edge("one/use.py", "one/pkg/__init__.py"),
            edge("two/use.py", "two/pkg/__init__.py"),
        ])
    );
    assert!(fx.file("one/use.py").libraries.is_empty());
    assert!(fx.file("two/use.py").libraries.is_empty());
    assert_eq!(fx.file("root.py").unresolved, 1);
    assert!(fx.file("root.py").libraries.is_empty());
}
