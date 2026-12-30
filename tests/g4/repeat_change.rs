//! What a change did to the small repeated rules: a rule copied, moved, edited everywhere or
//! only in some places, and a literal edited in one place.

use footprint::change;

/// A function long enough to be a clone entry, with one rule and statements whose public field
/// names differ by `tag` (so no other rule repeats across functions).
fn rule_func(name: &str, tag: &str, rule: &str) -> String {
    format!(
        "def {name}(self):
    a = self.{tag}_alpha + self.{tag}_beta
    b = self.{tag}_gamma - self.{tag}_delta
    c = self.{tag}_epsilon * self.{tag}_zeta
    d = self.{tag}_eta / self.{tag}_theta
    e = self.{tag}_iota + self.{tag}_kappa
    total = {rule}
    return total + a + b + c + d + e
"
    )
}

const RULE: &str = "self.price * self.quantity";

fn run(parent: &[(&str, &str)], result: &[(&str, &str)]) -> change::Change {
    change::between(parent, result, Some("library")).unwrap()
}

#[test]
fn a_rule_copied_to_a_new_function_adds_the_new_place() {
    let parent = rule_func("f", "a", RULE);
    let result = format!(
        "{}\n{}",
        rule_func("f", "a", RULE),
        rule_func("g", "b", RULE)
    );
    let c = run(&[("a.py", &parent)], &[("a.py", &result)]);
    assert_eq!(c.repeats_added, 1, "{c:?}");
    assert_eq!(c.repeat_places_added.len(), 1, "{c:?}");
    assert_eq!(c.repeat_places_added[0].function, "g", "{c:?}");
    assert_eq!(c.repeat_places_added[0].pattern.len(), 16, "{c:?}");
    assert_eq!(c.repeats_missed, 0, "{c:?}");
    assert!(c.repeat_places_left_out.is_empty(), "{c:?}");
}

#[test]
fn a_rule_moved_with_its_function_to_another_file_adds_nothing() {
    let f = rule_func("f", "a", RULE);
    let g = rule_func("g", "b", RULE);
    let c = run(&[("a.py", &f), ("b.py", &g)], &[("a.py", &f), ("c.py", &g)]);
    assert_eq!(c.repeats_added, 0, "{c:?}");
    assert!(c.repeat_places_added.is_empty(), "{c:?}");
    assert_eq!(c.repeats_missed, 0, "{c:?}");
    assert!(c.repeat_places_left_out.is_empty(), "{c:?}");
}

#[test]
fn a_rule_moved_down_in_its_function_adds_nothing() {
    let before = rule_func("f", "a", RULE);
    let g = rule_func("g", "b", RULE);
    let after = before.replace(
        "    total = self.price * self.quantity\n    return total + a + b + c + d + e\n",
        "    return a + b + c + d + e + self.price * self.quantity\n",
    );
    let c = run(
        &[("a.py", &format!("{before}\n{g}"))],
        &[("a.py", &format!("{after}\n{g}"))],
    );
    assert_eq!(c.repeats_added, 0, "{c:?}");
    assert_eq!(c.repeats_missed, 0, "{c:?}");
}

#[test]
fn a_rule_edited_in_every_place_is_a_new_rule_and_misses_none() {
    let parent = format!(
        "{}\n{}",
        rule_func("f", "a", RULE),
        rule_func("g", "b", RULE)
    );
    let changed = "self.price + self.quantity";
    let result = format!(
        "{}\n{}",
        rule_func("f", "a", changed),
        rule_func("g", "b", changed)
    );
    let c = run(&[("a.py", &parent)], &[("a.py", &result)]);
    assert_eq!(c.repeats_added, 2, "{c:?}");
    let names: Vec<&str> = c
        .repeat_places_added
        .iter()
        .map(|p| p.function.as_str())
        .collect();
    assert_eq!(names, ["f", "g"], "{c:?}");
    assert_eq!(c.repeats_missed, 0, "{c:?}");
    assert!(c.repeat_places_left_out.is_empty(), "{c:?}");
}

#[test]
fn a_rule_edited_in_one_of_two_places_misses_the_other() {
    let parent = format!(
        "{}\n{}",
        rule_func("f", "a", RULE),
        rule_func("g", "b", RULE)
    );
    let result = format!(
        "{}\n{}",
        rule_func("f", "a", "self.price + self.quantity"),
        rule_func("g", "b", RULE)
    );
    let c = run(&[("a.py", &parent)], &[("a.py", &result)]);
    assert_eq!(c.repeats_added, 0, "{c:?}");
    assert_eq!(c.repeats_missed, 1, "{c:?}");
    assert_eq!(c.repeat_places_left_out.len(), 1, "{c:?}");
    assert_eq!(c.repeat_places_left_out[0].function, "g", "{c:?}");
    assert_eq!(c.repeat_places_left_out[0].pattern.len(), 16, "{c:?}");
}

#[test]
fn a_literal_edited_in_one_of_two_places_misses_the_other() {
    let rule = "round(self.price * self.quantity, 2)";
    let parent = format!(
        "{}\n{}",
        rule_func("f", "a", rule),
        rule_func("g", "b", rule)
    );
    let result = format!(
        "{}\n{}",
        rule_func("f", "a", "round(self.price * self.quantity, 3)"),
        rule_func("g", "b", rule)
    );
    let c = run(&[("a.py", &parent)], &[("a.py", &result)]);
    assert_eq!(c.repeats_added, 0, "{c:?}");
    assert_eq!(c.repeats_missed, 1, "{c:?}");
    assert_eq!(c.repeat_places_left_out.len(), 1, "{c:?}");
    assert_eq!(c.repeat_places_left_out[0].function, "g", "{c:?}");
}

#[test]
fn a_list_of_repeated_rule_places_holds_at_most_the_cap_and_the_count_is_the_whole() {
    let parent = rule_func("f", "a", RULE);
    let mut result = rule_func("f", "a", RULE);
    let n = change::LIST_MAX + 5;
    for i in 0..n {
        result.push_str(&format!(
            "\n{}",
            rule_func(&format!("g{i:02}"), &format!("t{i:02}"), RULE)
        ));
    }
    let c = run(&[("a.py", &parent)], &[("a.py", &result)]);
    assert_eq!(c.repeats_added, n, "{c:?}");
    assert_eq!(c.repeat_places_added.len(), change::LIST_MAX, "{c:?}");
    assert_eq!(c.studying_rules_added.len(), n, "{c:?}");
    let places = &c.studying_rules_added;
    assert!(
        places
            .iter()
            .all(|p| std::sync::Arc::ptr_eq(&p.others, &places[0].others)),
        "group places must be shared"
    );
    assert_eq!(c.repeats_missed, 0, "{c:?}");
}
