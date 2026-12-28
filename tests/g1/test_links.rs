//! Tests as code with their own role: which functions and files are tests, how big each part
//! is, and which tests test which code (tests/fixtures/testlinks).

use crate::common;

use common::Fixture;

fn tested_by(fx: &Fixture, rel: &str) -> Vec<String> {
    fx.file(rel).tested_by.iter().map(|&t| fx.rel(t)).collect()
}

#[test]
fn rust_inline_tests_are_a_region_of_their_file() {
    let fx = Fixture::load("testlinks");
    let calc = &fx.files[fx.id("rs/src/calc.rs")];
    assert!(!calc.is_test);
    assert_eq!(calc.test_regions, [(5, 13)]);
    assert!(calc.test_tokens > 0 && calc.code_tokens > 0);
    assert_eq!(calc.code_tokens + calc.test_tokens, calc.lexical_tokens);
    let roles: Vec<(&str, bool)> = calc
        .functions
        .iter()
        .map(|f| (f.name.as_str(), f.is_test))
        .collect();
    assert_eq!(roles, [("add", false), ("adds", true)]);
    assert!(fx.file("rs/src/calc.rs").inline_tests);
    assert!(!fx.file("rs/src/untested.rs").inline_tests);
}

#[test]
fn python_tests_link_by_import_and_by_name() {
    let fx = Fixture::load("testlinks");
    // tests/test_geometry.py imports it; pkg/test_shapes.py is named after it.
    assert_eq!(
        tested_by(&fx, "py/pkg/shapes.py"),
        ["py/pkg/test_shapes.py", "py/tests/test_geometry.py"]
    );
    let shapes = fx.file("py/pkg/shapes.py");
    assert_eq!((shapes.afferent, shapes.test_dependents), (0, 1));
    assert!(tested_by(&fx, "py/pkg/lonely.py").is_empty());
    assert!(fx.files[fx.id("py/tests/test_geometry.py")].is_test);
}

#[test]
fn typescript_tests_link_from_tests_directories() {
    let fx = Fixture::load("testlinks");
    assert_eq!(
        tested_by(&fx, "ts/src/greet.ts"),
        ["ts/src/__tests__/greet.test.ts"]
    );
    assert!(tested_by(&fx, "ts/src/lonely.ts").is_empty());
}

#[test]
fn go_tests_test_their_package_without_importing_it() {
    let fx = Fixture::load("testlinks");
    assert_eq!(tested_by(&fx, "go/tl.go"), ["go/tl_test.go"]);
    let test = &fx.files[fx.id("go/tl_test.go")];
    assert!(test.is_test);
    assert!(test.functions.iter().all(|f| f.is_test));
    assert_eq!(test.code_tokens, 0);
}

#[test]
fn rust_tests_that_run_a_binary_test_its_modules() {
    let fx = Fixture::load("testlinks");
    // tests/runs.rs runs the binary with CARGO_BIN_EXE_rs: main.rs and the `cli` it declares.
    assert_eq!(tested_by(&fx, "rs/src/main.rs"), ["rs/tests/runs.rs"]);
    assert_eq!(tested_by(&fx, "rs/src/cli.rs"), ["rs/tests/runs.rs"]);
    assert!(tested_by(&fx, "rs/src/untested.rs").is_empty());
}

#[test]
fn affected_tests_follow_dependents_at_any_distance() {
    let fx = Fixture::load("testlinks");
    let affected = |rel: &str| -> Vec<String> {
        fx.graph
            .affected_tests(&fx.files, fx.id(rel))
            .into_iter()
            .map(|t| fx.rel(t))
            .collect()
    };
    assert_eq!(
        affected("py/pkg/shapes.py"),
        ["py/pkg/test_shapes.py", "py/tests/test_geometry.py"]
    );
    assert!(affected("py/pkg/lonely.py").is_empty());
    // A Rust file's own inline tests are affected by changing it.
    assert_eq!(affected("rs/src/calc.rs"), ["rs/src/calc.rs"]);
    assert_eq!(affected("rs/src/cli.rs"), ["rs/tests/runs.rs"]);
    let g = fx.file("py/pkg/shapes.py");
    assert_eq!(g.affected_tests, 2);
    assert!(g.affected_test_tokens > 0);
}

#[test]
fn tests_named_for_code_test_the_nearest_file_of_that_name() {
    let fx = Fixture::load("testlinks");
    // Google's `x_test.ts`, with the code one directory down (`internal/`).
    assert!(fx.files[fx.id("ts/src/widgets/button_test.ts")].is_test);
    assert_eq!(
        tested_by(&fx, "ts/src/widgets/internal/button.ts"),
        ["ts/src/widgets/button_test.ts"]
    );
    // A mirrored top-level tests/ tree: the only widget.py in the repository.
    assert_eq!(
        tested_by(&fx, "py/pkg/sub/widget.py"),
        ["py/tests/test_widget.py"]
    );
    // A Rust integration test named for a module of its crate.
    assert_eq!(tested_by(&fx, "rs/src/parse.rs"), ["rs/tests/parse.rs"]);
}

#[test]
fn a_test_of_a_thin_wrapper_tests_what_it_wraps() {
    let fx = Fixture::load("testlinks");
    // test/card.test.ts imports the element wrapper only; two card.ts files tie by name.
    assert_eq!(
        tested_by(&fx, "ts/src/elements/card.ts"),
        ["ts/test/card.test.ts"]
    );
    assert_eq!(
        tested_by(&fx, "ts/src/components/card.ts"),
        ["ts/test/card.test.ts"]
    );
}

#[test]
fn javascript_is_read_with_typescript() {
    let fx = Fixture::load("testlinks");
    let lang = |rel: &str| fx.files[fx.id(rel)].language;
    assert_eq!(
        lang("js/lib/rules.js"),
        footprint::lang::Language::JavaScript
    );
    assert_eq!(
        lang("js/lib/summary.ts"),
        footprint::lang::Language::TypeScript
    );
    // A CommonJS test requiring the code tests it.
    assert_eq!(tested_by(&fx, "js/lib/rules.js"), ["js/tests/rules.js"]);
    // TypeScript importing JavaScript resolves.
    let deps: Vec<String> = fx
        .file("js/lib/summary.ts")
        .dependencies
        .iter()
        .map(|&d| fx.rel(d))
        .collect();
    assert_eq!(deps, ["js/lib/report.mjs"]);
}
