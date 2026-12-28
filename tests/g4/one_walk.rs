//! `fp show --json` of a few fixture files is what it was before the per-file passes shared
//! one walk of the tree (fp-isp): every metric of the file, its functions and its facts, in
//! each language. The goldens in tests/golden/one_walk were written by the build before.

use std::process::Command;

const CASES: &[(&str, &str, &str)] = &[
    (
        "calc",
        "tests/fixtures/testlinks/rs",
        "tests/fixtures/testlinks/rs/src/calc.rs",
    ),
    (
        "event",
        "tests/fixtures/rust_uses",
        "tests/fixtures/rust_uses/demo/src/event.rs",
    ),
    ("go_main", "tests/fixtures/go", "tests/fixtures/go/main.go"),
    (
        "py_syntax",
        "tests/fixtures/python_forms",
        "tests/fixtures/python_forms/pkg/syntax.py",
    ),
    (
        "py_io",
        "tests/fixtures/python_forms",
        "tests/fixtures/python_forms/pkg/io.py",
    ),
    (
        "ts_main",
        "tests/fixtures/ts_cases/barrel",
        "tests/fixtures/ts_cases/barrel/main.ts",
    ),
];

#[test]
fn files_are_measured_as_before_the_passes_shared_a_walk() {
    for (name, root, file) in CASES {
        let out = Command::new(env!("CARGO_BIN_EXE_fp"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args([
                "show",
                "--json",
                "--no-history",
                "--no-agents",
                "--root",
                root,
                file,
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{name}: {out:?}");
        let golden = std::fs::read_to_string(format!(
            "{}/tests/golden/one_walk/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), golden, "{name}");
    }
}
