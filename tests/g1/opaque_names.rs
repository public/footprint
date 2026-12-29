//! Opaque identifiers as measurements, not findings.
use footprint::{lang::Language, measure};
use std::path::Path;

fn measured(path: &str, code: &str) -> serde_json::Value {
    let path = Path::new(path);
    let (language, grammar) = Language::of(path).unwrap();
    serde_json::to_value(measure::measure_source(path, language, grammar, code.as_bytes()).unwrap())
        .unwrap()
}

#[test]
fn wider_scope_is_weighted_more_than_function_scope() {
    let wide = measured(
        "sample.py",
        "ab = value\ndef calculate():\n    return descriptive\n",
    );
    let local = measured(
        "sample.py",
        "descriptive = value\ndef calculate():\n    return ab\n",
    );
    assert!(
        wide["opaque_name_share"].as_f64().unwrap() > local["opaque_name_share"].as_f64().unwrap()
    );
}

#[test]
fn short_names_are_measured_per_file_and_function_in_each_language() {
    for (path, code) in [
        ("sample.py", "def calculate(ab):\n    return ab + ab\n"),
        ("sample.rs", "fn calculate(ab: i32) -> i32 { ab + ab }"),
        (
            "sample.go",
            "package sample\nfunc calculate(ab int) int { return ab + ab }",
        ),
        (
            "sample.ts",
            "function calculate(ab: number): number { return ab + ab; }",
        ),
    ] {
        let short = measured(path, code);
        let long = measured(path, &code.replace("ab", "meaningful_value"));
        let file_short = short["opaque_name_share"].as_f64().unwrap();
        let file_long = long["opaque_name_share"].as_f64().unwrap();
        assert!(file_short > file_long, "{path}: {short}");
        let fshort = short["functions"][0]["opaque_name_share"].as_f64().unwrap();
        let flong = long["functions"][0]["opaque_name_share"].as_f64().unwrap();
        assert!(fshort > flong, "{path}: {short}");
    }
}

#[test]
fn a_use_inside_a_function_weighs_one_in_test_and_production_files() {
    let code = "descriptive = value\ndef test_a():\n    return ab\n";
    for path in ["sample.py", "tests/test_sample.py"] {
        let file = measured(path, code);
        assert_eq!(file["name_scope_weight"], 7, "{path}: {file}");
        assert_eq!(file["opaque_name_share"], 1.0 / 7.0, "{path}: {file}");
    }
}

#[test]
fn function_scope_is_found_in_a_file_that_is_not_utf8() {
    let path = Path::new("latin.py");
    let (language, grammar) = Language::of(path).unwrap();
    let code = b"# caf\xe9\ndef calculate():\n    return ab\n";
    let file = measure::measure_source(path, language, grammar, code).unwrap();
    let file = serde_json::to_value(file).unwrap();
    assert_eq!(file["name_scope_weight"], 1, "{file}");
}
