//! The Python dependency graph of a small project (tests/fixtures/python), edge by edge.

mod common;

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
    assert_eq!(models.instability, Some(0.0));
    assert!(fx.undeclared().is_empty());
}

#[test]
fn reach() {
    let fx = Fixture::load("python");
    let cli = fx.file("src/app/cli.py");
    // 1 hop: service.py, __init__.py. 2 hops: models.py, util/helpers.py.
    assert_eq!(cli.reach_files, 4);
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
