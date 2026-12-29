use footprint::{lang::Language, measure};
use std::path::Path;
#[test]
fn empty_names_have_no_share_and_conventional_short_names_are_not_opaque() {
    let measured = |code: &str| {
        let path = Path::new("sample.py");
        let (language, grammar) = Language::of(path).unwrap();
        serde_json::to_value(
            measure::measure_source(path, language, grammar, code.as_bytes()).unwrap(),
        )
        .unwrap()
    };
    let empty = measured("# comment only\n");
    assert!(empty["opaque_name_share"].is_null());
    assert_eq!(empty["name_scope_weight"], 0);
    let conventional = measured("def calculate(i, index):\n    return i + index\n");
    assert_eq!(conventional["opaque_name_share"], 0.0);
    assert_eq!(conventional["functions"][0]["opaque_name_share"], 0.0);
}
