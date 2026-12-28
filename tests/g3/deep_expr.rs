//! A deeply nested test expression is measured without overflowing the stack.

use crate::common;

use common::Fixture;

#[test]
fn deeply_nested_test_expression_is_measured() {
    let fx = Fixture::load("deep_expr");
    let deep = fx
        .files
        .iter()
        .find(|f| f.path.ends_with("deep.rs"))
        .unwrap();
    assert!(!deep.is_test);
    assert_eq!(deep.parse_error, None);
    assert!(deep.test_tokens > 0);
    assert!(deep.functions.iter().any(|f| f.name == "deep" && f.is_test));
}
