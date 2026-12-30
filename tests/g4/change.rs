//! What a change does to duplication and dead code (`footprint::change`): copies added, copies
//! missed, dead definitions added and orphaned, on small projects.

use std::collections::BTreeSet;
use std::path::Path;

use footprint::change::{self, Change, LIST_MAX, Place, Site};

/// A function body of about 70 tokens that no other body here resembles: `tag` sets the names
/// it calls and reads (those are what the clone tokens keep).
fn body(tag: &str) -> String {
    format!(
        "    total = 0
    for item in items:
        if item.{tag}_kind == limit and item.{tag}_size > limit:
            total += item.{tag}_size
        else:
            total -= {tag}_helper(item, limit)
    if total > limit:
        raise ValueError(total)
    for extra in items:
        if extra.{tag}_flag:
            total = {tag}_scale(total, extra)
    return total
"
    )
}

fn func(name: &str, tag: &str) -> String {
    format!("def {name}(items, limit):\n{}\n", body(tag))
}

/// The same function with one more check at its start.
fn func_with_check(name: &str, tag: &str) -> String {
    format!(
        "def {name}(items, limit):\n    if not items:\n        return None\n{}\n",
        body(tag)
    )
}

fn run(parent: &[(&str, &str)], result: &[(&str, &str)]) -> Change {
    let (c, probe) = change::between_probed(parent, result, Some("library")).unwrap();
    // The short way (search from the changed functions, the index taken from the result's) finds
    // what the whole search finds, with an end in a changed file, on each side.
    let changed: BTreeSet<&str> = parent
        .iter()
        .chain(result)
        .filter(|(p, t)| {
            let was = parent.iter().find(|(q, _)| q == p).map(|x| x.1);
            let now = result.iter().find(|(q, _)| q == p).map(|x| x.1);
            was != now || was != Some(*t)
        })
        .map(|(p, _)| *p)
        .collect();
    assert_eq!(probe.result, whole(result, &changed), "result side");
    assert_eq!(probe.parent, whole(parent, &changed), "parent side");
    c
}

/// The pairs `clones::detect` finds over all of `files`, with an end in a changed file.
fn whole(files: &[(&str, &str)], changed: &BTreeSet<&str>) -> BTreeSet<(Place, Place)> {
    let rules = footprint::testcode::TestRules::default();
    let measured: Vec<_> = files
        .iter()
        .filter_map(|(path, text)| {
            let (language, grammar) = footprint::lang::Language::of(Path::new(path))?;
            Some(
                footprint::measure::measure_file(
                    Path::new(path),
                    Path::new(path),
                    text.as_bytes(),
                    &rules.inputs(language, grammar, Path::new(path), Path::new(path), true),
                )
                .unwrap(),
            )
        })
        .collect();
    let found = footprint::clones::detect(&measured, &footprint::clones::Params::default());
    let place = |r: footprint::clones::FnRef| {
        let f = &measured[r.file as usize];
        Place {
            path: f.path.clone(),
            function: f.functions[r.function as usize].name.clone(),
            line: f.functions[r.function as usize].start_line,
        }
    };
    found
        .pairs
        .iter()
        .map(|p| (place(p.a), place(p.b)))
        .filter(|(a, b)| changed.contains(a.path.as_str()) || changed.contains(b.path.as_str()))
        .map(|(a, b)| if a <= b { (a, b) } else { (b, a) })
        .collect()
}

/// `text` with the first `old` replaced by `new` (the test says what it edits).
fn edit(text: &str, old: &str, new: &str) -> String {
    assert!(text.contains(old), "{old:?} not in {text}");
    text.replacen(old, new, 1)
}

fn file(funcs: &[String]) -> String {
    funcs.join("\n")
}

#[test]
fn a_function_pasted_is_a_copy_added() {
    let a = func("alpha", "a");
    let both = file(&[a.clone(), func("beta", "a")]);
    let c = run(&[("m.py", &a)], &[("m.py", &both)]);
    assert_eq!(c.clones_added, 1, "{c:?}");
    assert_eq!(c.clone_pairs_added, 1);
    assert!(!c.edited_any_clone_group);
}

#[test]
fn pasting_into_ten_copies_is_ten_pairs_and_one_function() {
    let mut parent = Vec::new();
    for i in 0..10 {
        parent.push(func(&format!("f{i}"), "a"));
    }
    let before = file(&parent);
    parent.push(func("extra", "a"));
    let after = file(&parent);
    let c = run(&[("m.py", &before)], &[("m.py", &after)]);
    assert_eq!(c.clones_added, 1, "{c:?}");
    assert_eq!(c.clone_pairs_added, 10);
}

#[test]
fn a_function_moved_to_another_file_adds_no_copy() {
    let a = func("alpha", "a");
    let b = func("beta", "a");
    let c = run(&[("a.py", &a), ("b.py", &b)], &[("a.py", &a), ("c.py", &b)]);
    assert_eq!(c.clones_added, 0, "{c:?}");
    assert_eq!(c.clone_pairs_added, 0);
    assert!(!c.edited_any_clone_group);
}

#[test]
fn a_function_renamed_adds_no_copy() {
    let both = file(&[func("alpha", "a"), func("beta", "a")]);
    let renamed = file(&[func("alpha", "a"), func("gamma", "a")]);
    let c = run(&[("m.py", &both)], &[("m.py", &renamed)]);
    assert_eq!(c.clones_added, 0, "{c:?}");
}

#[test]
fn a_body_moved_into_a_new_function_behind_a_wrapper_adds_no_copy() {
    // `run` becomes `run_with`, and a new `run` calls it: the body is the old function's.
    let parent = file(&[func("alpha", "a"), func("run", "a")]);
    let wrapper = "def run(items, limit):\n    return run_with(items, limit)\n".to_owned();
    let result = file(&[func("alpha", "a"), func("run_with", "a"), wrapper]);
    let c = run(&[("m.py", &parent)], &[("m.py", &result)]);
    assert_eq!(c.clones_added, 0, "{c:?}");
    assert_eq!(c.clone_pairs_added, 0);
}

#[test]
fn a_function_moved_with_a_small_edit_is_matched_and_edited() {
    let a = func("alpha", "a");
    let b = func("beta", "a");
    let b2 = edit(&b, "total > limit", "total >= limit");
    let c = run(
        &[("a.py", &a), ("b.py", &b)],
        &[("a.py", &a), ("c.py", &b2)],
    );
    assert_eq!(c.clones_added, 0, "{c:?}");
    assert_eq!(c.clone_groups_edited, 1);
    assert_eq!(c.copies_left_out.len(), 1);
    assert_eq!(c.copies_left_out[0].function, "alpha");
}

#[test]
fn review_keeps_the_shared_run_of_a_left_out_copy() {
    let a = func("alpha", "a");
    let b = func("beta", "a");
    let b2 = edit(&b, "total > limit", "total >= limit");
    let c = run(
        &[("a.py", &a), ("b.py", &b)],
        &[("a.py", &a), ("b.py", &b2)],
    );
    assert_eq!(c.studying_missed.len(), 1, "{c:?}");
    let p = &c.studying_missed[0];
    assert_eq!(
        (&p.edited.function, &p.copy.function),
        (&"beta".to_owned(), &"alpha".to_owned())
    );
    assert!(u64::from(p.run) * 10 >= u64::from(p.tokens) * 8, "{p:?}");
}

#[test]
fn a_function_is_not_matched_to_a_deleted_one_by_its_name_across_files() {
    // `run` in b.py is a copy of alpha and goes; a different `run` appears in a.py. Matching by
    // name alone would call that an edit of the copy, which left alpha out.
    let a = func("alpha", "a");
    let copy = func("run", "a");
    let added = file(&[a.clone(), func("run", "z")]);
    let c = run(&[("a.py", &a), ("b.py", &copy)], &[("a.py", &added)]);
    assert!(!c.edited_any_clone_group, "{c:?}");
    assert!(c.copies_left_out.is_empty());
}

#[test]
fn two_functions_edited_to_look_alike_are_a_copy_added() {
    let f = func("f", "a");
    let parent = file(&[f.clone(), func("g", "b")]);
    let result = file(&[f, func("g", "a")]);
    let c = run(&[("m.py", &parent)], &[("m.py", &result)]);
    assert_eq!(c.clones_added, 1, "{c:?}");
    assert_eq!(c.clone_pairs_added, 1);
}

#[test]
fn deleting_a_copy_adds_nothing_and_misses_nothing() {
    let three = file(&[func("f", "a"), func("g", "a"), func("h", "a")]);
    let two = file(&[func("f", "a"), func("g", "a")]);
    let mut c = run(&[("m.py", &three)], &[("m.py", &two)]);
    c.dead = None;
    assert_eq!(c, Change::default(), "{c:?}");
}

#[test]
fn editing_two_of_three_copies_misses_the_third() {
    let parent = file(&[func("f", "a"), func("g", "a"), func("h", "a")]);
    let ed = |n: &str| edit(&func(n, "a"), "total > limit", "total >= limit");
    let result = file(&[ed("f"), ed("g"), func("h", "a")]);
    let c = run(&[("m.py", &parent)], &[("m.py", &result)]);
    assert!(c.edited_any_clone_group);
    assert_eq!(c.clone_groups_edited, 1, "{c:?}");
    assert_eq!(c.clone_groups_with_member_left_out, 1);
    assert_eq!(c.copies_left_out.len(), 1);
    assert_eq!(c.copies_left_out[0].function, "h");
    assert_eq!(c.clones_added, 0);
}

#[test]
fn editing_all_the_copies_misses_none() {
    let parent = file(&[func("f", "a"), func("g", "a"), func("h", "a")]);
    let ed = |n: &str| edit(&func(n, "a"), "total > limit", "total >= limit");
    let result = file(&[ed("f"), ed("g"), ed("h")]);
    let c = run(&[("m.py", &parent)], &[("m.py", &result)]);
    assert_eq!(c.clone_groups_edited, 1, "{c:?}");
    assert_eq!(c.clone_groups_with_member_left_out, 0);
    assert!(c.copies_left_out.is_empty());
}

#[test]
fn an_added_check_is_an_edit_in_the_shared_part() {
    let parent = file(&[func("f", "a"), func("g", "a")]);
    let result = file(&[func_with_check("f", "a"), func("g", "a")]);
    let c = run(&[("m.py", &parent)], &[("m.py", &result)]);
    assert_eq!(c.clone_groups_edited, 1, "{c:?}");
    assert_eq!(c.copies_left_out.len(), 1);
    assert_eq!(c.copies_left_out[0].function, "g");
}

#[test]
fn a_changed_number_is_an_edit_though_literals_are_blanked() {
    let parent = file(&[func("f", "a"), func("g", "a"), func("h", "a")]);
    let ed = |n: &str| edit(&func(n, "a"), "total = 0", "total = 100");
    let result = file(&[ed("f"), ed("g"), func("h", "a")]);
    let c = run(&[("m.py", &parent)], &[("m.py", &result)]);
    assert_eq!(c.clone_groups_edited, 1, "{c:?}");
    assert_eq!(c.copies_left_out.len(), 1);
}

#[test]
fn renaming_a_local_variable_or_a_comment_is_no_edit() {
    let parent = file(&[func("f", "a"), func("g", "a")]);
    let renamed = edit(&func("f", "a"), "total", "running");
    let renamed = renamed.replace("total", "running");
    let commented = edit(&renamed, "    for extra", "    # a note\n    for extra");
    let result = file(&[commented, func("g", "a")]);
    let c = run(&[("m.py", &parent)], &[("m.py", &result)]);
    assert!(!c.edited_any_clone_group, "{c:?}");
    assert_eq!(c.clone_groups_edited, 0);
}

/// `func` with a block of its own after the shared body.
fn with_tail(name: &str, tag: &str, tail: &str) -> String {
    format!(
        "def {name}(items, limit):\n{}    for last in items:\n        if last.{tail}_end:\n            return {tail}_done(last, limit, items)\n    return None\n",
        body(tag).replace("    return total\n", "")
    )
}

#[test]
fn an_edit_outside_the_cloned_part_is_no_missed_copy() {
    let parent = file(&[with_tail("f", "a", "x"), func("g", "a")]);
    let result = file(&[
        edit(
            &with_tail("f", "a", "x"),
            "x_done(last, limit, items)",
            "x_done(last, items)",
        ),
        func("g", "a"),
    ]);
    let c = run(&[("m.py", &parent)], &[("m.py", &result)]);
    assert!(c.edited_any_clone_group, "{c:?}");
    assert_eq!(c.clone_groups_edited, 0);
    assert!(c.copies_left_out.is_empty());
}

#[test]
fn an_edit_in_the_gap_of_a_gapped_copy_is_no_missed_copy() {
    // `f` has a block in the middle that `g` doesn't: the copy is gapped.
    let gap = "    for more in items:\n        if more.q_flag:\n            total = q_adjust(total, more, limit)\n";
    let f = edit(
        &func("f", "a"),
        "    if total > limit:",
        &format!("{gap}    if total > limit:"),
    );
    let g = func("g", "a");
    let f2 = edit(&f, "q_adjust(total, more, limit)", "q_adjust(more, total)");
    let c = run(
        &[("m.py", &file(&[f, g.clone()]))],
        &[("m.py", &file(&[f2, g]))],
    );
    assert!(c.edited_any_clone_group, "{c:?}");
    assert_eq!(c.clone_groups_edited, 0);
    assert!(c.copies_left_out.is_empty());
}

#[test]
fn replacing_a_copy_by_a_call_is_no_missed_copy() {
    let parent = file(&[func("f", "a"), func("g", "a"), func("h", "a")]);
    let call = "def g(items, limit):\n    return f(items, limit)\n".to_owned();
    let result = file(&[func("f", "a"), call, func("h", "a")]);
    let c = run(&[("m.py", &parent)], &[("m.py", &result)]);
    assert_eq!(c.clone_groups_edited, 0, "{c:?}");
    assert!(c.copies_left_out.is_empty());
    assert_eq!(c.clones_added, 0);
}

const BLOCK: &str = "    for more in items:\n        if more.q_flag:\n            total = q_adjust(total, more, limit)\n";

/// `p` has a block `f` lacks.
fn with_block() -> (String, String) {
    let p = edit(
        &func("p", "a"),
        "    return total",
        &format!("{BLOCK}    return total"),
    );
    (func("f", "a"), p)
}

#[test]
fn bringing_a_copy_into_line_with_the_other_is_no_missed_copy() {
    // The edit gives `f` the block `p` has, and nothing else.
    let (f, p) = with_block();
    let f2 = edit(&f, "    return total", &format!("{BLOCK}    return total"));
    let c = run(
        &[("m.py", &file(&[f, p.clone()]))],
        &[("m.py", &file(&[f2, p]))],
    );
    assert!(c.copies_left_out.is_empty(), "{c:?}");
}

#[test]
fn an_edit_the_copy_lacks_counts_though_another_brought_the_function_into_line() {
    // The same edit also drops an argument of a call `p` still has: that one `p` didn't get.
    let (f, p) = with_block();
    let f2 = edit(
        &edit(&f, "    return total", &format!("{BLOCK}    return total")),
        "a_helper(item, limit)",
        "a_helper(item)",
    );
    let c = run(
        &[("m.py", &file(&[f, p.clone()]))],
        &[("m.py", &file(&[f2, p]))],
    );
    assert!(c.edited_any_clone_group, "{c:?}");
    assert_eq!(c.copies_left_out.len(), 1, "{c:?}");
    assert_eq!(c.copies_left_out[0].function, "p");
}

#[test]
fn an_edit_in_a_nested_function_is_counted_once_for_the_inner_one() {
    let inner = body("a").replace('\n', "\n    ");
    let outer = format!(
        "def outer(items, limit):\n    def inner(items, limit):\n    {inner}\n    return inner(items, limit)\n"
    );
    let other = func("other", "a");
    let outer2 = edit(&outer, "total > limit", "total >= limit");
    let c = run(
        &[("m.py", &file(&[outer, other.clone()]))],
        &[("m.py", &file(&[outer2, other]))],
    );
    assert_eq!(c.clone_groups_edited, 1, "{c:?}");
    assert_eq!(c.copies_left_out.len(), 1);
}

#[test]
fn editing_one_copy_and_deleting_another_leaves_out_only_the_third() {
    let parent = file(&[func("f", "a"), func("g", "a"), func("h", "a")]);
    let result = file(&[
        edit(&func("f", "a"), "total > limit", "total >= limit"),
        func("g", "a"),
    ]);
    let c = run(&[("m.py", &parent)], &[("m.py", &result)]);
    assert_eq!(c.clone_groups_with_member_left_out, 1, "{c:?}");
    let names: Vec<&str> = c
        .copies_left_out
        .iter()
        .map(|p| p.function.as_str())
        .collect();
    assert_eq!(names, ["g"]);
}

/// `func`, two tokens away from the original: pairs with it, but shares under nine tenths of
/// its n-grams, so the search lists the pair only while those n-grams are rare.
fn near(name: &str, tag: &str) -> String {
    edit(
        &edit(&func(name, tag), "total += ", "total -= "),
        "ValueError",
        "TypeError",
    )
}

/// Ten functions hold the n-grams of the near pair (`a` and `b`) at the parent; the change
/// deletes `gone` copies, which leaves the pair listed by the search at the result.
fn crowded(gone: usize, edit_a: bool) -> Change {
    let mut parent = vec![func("a", "a"), near("b", "a")];
    for i in 0..8 {
        parent.push(func(&format!("c{i}"), "a"));
    }
    let mut result = parent.clone();
    result.drain(2..2 + gone);
    if edit_a {
        result[0] = edit(&result[0], "total += ", "total -= ");
    }
    run(&[("m.py", &file(&parent))], &[("m.py", &file(&result))])
}

#[test]
fn a_pair_that_only_the_rare_count_makes_is_no_copy_added_when_neither_end_changed() {
    let c = crowded(3, false);
    assert_eq!(c.clones_added, 0, "{c:?}");
    assert_eq!(c.clone_pairs_added, 0);
}

#[test]
fn a_pair_the_search_lists_only_now_is_not_new_when_the_parent_versions_were_alike() {
    let c = crowded(3, true);
    assert_eq!(c.clones_added, 0, "{c:?}");
    assert_eq!(c.clone_pairs_added, 0);
}

// Dead code. A project that is an application, so its public functions are no roots.

const MAIN: &str = "if __name__ == \"__main__\":\n    used(1)\n";

fn app(defs: &str) -> String {
    format!("{defs}\n{MAIN}")
}

fn dead(parent: &[(&str, &str)], result: &[(&str, &str)]) -> footprint::change::DeadChange {
    let c = change::between(parent, result, Some("application")).unwrap();
    match c.dead.clone() {
        Some(d) => d,
        None => panic!("not measured: {c:?}"),
    }
}

const USED: &str = "def used(x):\n    return x + 1\n";

#[test]
fn a_dead_typescript_function_added_is_counted() {
    let parent = "function main() {\n    return 1;\n}\nmain();\n";
    let result =
        "function extra() {\n    return 2;\n}\nfunction main() {\n    return 1;\n}\nmain();\n";
    let d = dead(&[("app.ts", parent)], &[("app.ts", result)]);
    assert_eq!((d.added, d.orphaned), (1, 0), "{d:?}");
    assert_eq!(d.added_defs[0].name, "extra");
}

#[test]
fn a_dead_go_function_added_is_counted() {
    let parent = "package main\n\nfunc main() {}\n";
    let result = "package main\n\nfunc extra() {}\n\nfunc main() {}\n";
    let d = dead(&[("main.go", parent)], &[("main.go", result)]);
    assert_eq!((d.added, d.orphaned), (1, 0), "{d:?}");
    assert_eq!(d.added_defs[0].name, "extra");
}

#[test]
fn a_dead_definition_added_is_counted() {
    let parent = app(USED);
    let result = app(&format!("{USED}\ndef unused(x):\n    return x * 2\n"));
    let d = dead(&[("main.py", &parent)], &[("main.py", &result)]);
    assert_eq!((d.added, d.orphaned), (1, 0), "{d:?}");
}

#[test]
fn a_definition_added_and_called_is_not_dead() {
    let parent = app(USED);
    let result = format!(
        "{USED}\ndef more(x):\n    return x * 2\n\nif __name__ == \"__main__\":\n    used(more(1))\n"
    );
    let d = dead(&[("main.py", &parent)], &[("main.py", &result)]);
    assert_eq!(d, Default::default());
}

const HELPER: &str = "def helper(x):\n    return x * 2\n";

#[test]
fn removing_the_last_call_orphans_the_definition() {
    let parent = app(&format!(
        "{HELPER}\ndef used(x):\n    return helper(x) + 1\n"
    ));
    let result = app(&format!("{HELPER}\n{USED}"));
    let d = dead(&[("main.py", &parent)], &[("main.py", &result)]);
    assert_eq!((d.added, d.orphaned), (0, 1), "{d:?}");
}

#[test]
fn a_definition_only_tests_reach_is_test_only_not_orphaned() {
    let tests = "from main import helper\n\ndef test_helper():\n    assert helper(2) == 4\n";
    let parent = app(&format!(
        "{HELPER}\ndef used(x):\n    return helper(x) + 1\n"
    ));
    let result = app(&format!("{HELPER}\n{USED}"));
    let d = dead(
        &[("main.py", &parent), ("tests/test_main.py", tests)],
        &[("main.py", &result), ("tests/test_main.py", tests)],
    );
    assert_eq!((d.orphaned, d.became_test_only), (0, 1), "{d:?}");
}

#[test]
fn removing_the_last_test_of_a_test_only_definition_orphans_it() {
    // At the parent `helper` is reached by a test only; the change deletes the test.
    let tests = "from main import helper\n\ndef test_helper():\n    assert helper(2) == 4\n";
    let defs = app(&format!("{HELPER}\n{USED}"));
    let d = dead(
        &[("main.py", &defs), ("tests/test_main.py", tests)],
        &[("main.py", &defs)],
    );
    assert_eq!((d.orphaned, d.became_test_only), (1, 0), "{d:?}");
}

#[test]
fn a_name_spelled_by_a_string_is_low_and_counted_apart() {
    let names = "NAMES = [\"helper\"]\n";
    let parent = app(&format!(
        "{names}{HELPER}\ndef used(x):\n    return helper(x) + 1\n"
    ));
    let result = app(&format!("{names}{HELPER}\n{USED}"));
    let d = dead(&[("main.py", &parent)], &[("main.py", &result)]);
    assert_eq!((d.orphaned, d.orphaned_low), (0, 1), "{d:?}");
}

#[test]
fn a_dead_definition_moved_or_renamed_is_not_added() {
    let dead_fn = "def unused_one(x):\n    return x * 3 + x\n";
    let parent_a = app(&format!("{USED}\n{dead_fn}"));
    let moved_a = app(USED);
    let d = dead(
        &[("main.py", &parent_a), ("b.py", "X = 1\n")],
        &[
            ("main.py", &moved_a),
            ("b.py", &format!("X = 1\n{dead_fn}")),
        ],
    );
    assert_eq!((d.added, d.orphaned), (0, 0), "moved {d:?}");
    let renamed = app(&format!(
        "{USED}\n{}",
        dead_fn.replace("unused_one", "unused_two")
    ));
    let d = dead(&[("main.py", &parent_a)], &[("main.py", &renamed)]);
    assert_eq!((d.added, d.orphaned), (0, 0), "renamed {d:?}");
}

#[test]
fn a_change_without_code_has_no_dead_measure() {
    let c = change::between(&[("README.md", "one\n")], &[("README.md", "two\n")], None).unwrap();
    assert_eq!(c.dead, None);
}

#[test]
fn a_package_turning_into_an_application_moves_the_roots_and_measures_nothing() {
    let init = "from .m import used\n\n__all__ = [\"used\"]\n";
    let m = "def used(x):\n    return x + 1\n";
    let main = "from .m import used\n\nused(1)\n";
    let parent = [("pkg/__init__.py", init), ("pkg/m.py", m)];
    let result = [
        ("pkg/__init__.py", init),
        ("pkg/m.py", m),
        ("pkg/__main__.py", main),
    ];
    let c = change::between(&parent, &result, None).unwrap();
    assert_eq!(c.dead, None, "{c:?}");
    let touched = [
        ("pkg/__init__.py", init),
        ("pkg/m.py", "def used(x):\n    return x + 2\n"),
    ];
    let same = change::between(&parent, &touched, None).unwrap();
    assert!(same.dead.is_some());
}

#[test]
fn a_definition_that_goes_from_low_to_high_was_listed_and_is_not_orphaned() {
    let names = "NAMES = [\"helper\"]\n";
    let parent = app(&format!("{names}{HELPER}\n{USED}"));
    let result = app(&format!("{HELPER}\n{USED}"));
    let d = dead(&[("main.py", &parent)], &[("main.py", &result)]);
    assert_eq!(d, Default::default(), "{d:?}");
}

/// By hand, on a real history: `FP_CHANGE_REPO=/path/to/repo FP_CHANGE_N=100 cargo test --test
/// change -- --ignored real_history`. Over the repository's last N first-parent changes, the
/// pairs the short way finds with an end in a changed file equal the whole search's, on both
/// sides.
#[test]
#[ignore = "by hand: needs FP_CHANGE_REPO"]
fn real_history_short_way_equals_the_whole_search() {
    use std::collections::HashMap;
    use std::process::Command;

    use footprint::change::{Edit, Probe, Setup};
    let repo = std::env::var("FP_CHANGE_REPO").expect("FP_CHANGE_REPO");
    let n: usize = std::env::var("FP_CHANGE_N")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(100);
    let git = |args: &[&str]| -> Vec<u8> {
        let out = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
        out.stdout
    };
    let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
    let commits = text(git(&[
        "rev-list",
        "--first-parent",
        "--no-merges",
        &format!("-{n}"),
        "HEAD",
    ]));
    let rules = footprint::testcode::TestRules::default();
    let config = footprint::dead::sweep::Config::default();
    let pack = footprint::dead::sweep::Packaging::default();
    let mut cache: HashMap<(String, String), footprint::measure::FileMetrics> = HashMap::new();
    let mut tree = |commit: &str| -> Vec<footprint::measure::FileMetrics> {
        let listing = text(git(&["ls-tree", "-r", commit]));
        let mut out = Vec::new();
        for line in listing.lines() {
            let Some((meta, path)) = line.split_once('\t') else {
                continue;
            };
            let oid = meta.split(' ').nth(2).unwrap().to_owned();
            let Some((language, grammar)) = footprint::lang::Language::of(Path::new(path)) else {
                continue;
            };
            let key = (oid.clone(), path.to_owned());
            if !cache.contains_key(&key) {
                let code = git(&["cat-file", "blob", &oid]);
                let Ok(m) = footprint::measure::measure_file(
                    Path::new(path),
                    Path::new(path),
                    &code,
                    &rules.inputs(language, grammar, Path::new(path), Path::new(path), true),
                ) else {
                    continue;
                };
                cache.insert(key.clone(), m);
            }
            out.push(cache[&key].clone());
        }
        out
    };
    let place = |files: &[footprint::measure::FileMetrics], r: footprint::clones::FnRef| {
        let f = &files[r.file as usize];
        Place {
            path: f.path.clone(),
            function: f.functions[r.function as usize].name.clone(),
            line: f.functions[r.function as usize].start_line,
        }
    };
    let whole = |files: &[footprint::measure::FileMetrics], changed: &BTreeSet<String>| {
        let found = footprint::clones::detect(files, &footprint::clones::Params::default());
        found
            .pairs
            .iter()
            .map(|p| (place(files, p.a), place(files, p.b)))
            .filter(|(a, b)| changed.contains(&a.path) || changed.contains(&b.path))
            .map(|(a, b)| if a <= b { (a, b) } else { (b, a) })
            .collect::<BTreeSet<_>>()
    };
    let (mut done, mut pairs) = (0, 0);
    for commit in commits.lines() {
        let parent = format!("{commit}^");
        let names = text(git(&[
            "diff",
            "--name-only",
            "--no-renames",
            "-z",
            &parent,
            commit,
        ]));
        let mut edits = Vec::new();
        for path in names.split('\0').filter(|p| !p.is_empty()) {
            if footprint::lang::Language::of(Path::new(path)).is_none() {
                continue;
            }
            let show = |c: &str| {
                Command::new("git")
                    .arg("-C")
                    .arg(&repo)
                    .args(["show", &format!("{c}:{path}")])
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| o.stdout)
            };
            edits.push(Edit {
                path: path.to_owned(),
                role: path.to_owned(),
                before: show(&parent),
                after: show(commit),
            });
        }
        if edits.is_empty() {
            continue;
        }
        let (now, was) = (tree(commit), tree(&parent));
        let changed: BTreeSet<String> = edits.iter().map(|e| e.path.clone()).collect();
        let mut probe = Probe::default();
        footprint::change::measure_probed(
            &now,
            &edits,
            &Setup {
                tests: &rules,
                dead: &config,
                result_pack: &pack,
                parent_pack: &pack,
                params: footprint::clones::Params::default(),
                study: true,
                read: None,
            },
            Some(&mut probe),
        )
        .unwrap();
        assert_eq!(probe.result, whole(&now, &changed), "{commit} result side");
        assert_eq!(probe.parent, whole(&was, &changed), "{commit} parent side");
        done += 1;
        pairs += probe.result.len() + probe.parent.len();
    }
    eprintln!("{done} changes, {pairs} pairs with a changed end, all equal");
}

#[test]
fn a_new_function_with_the_old_name_and_a_quarter_of_its_code_is_not_the_old_one() {
    // `run` is renamed `run_with` (with one edit), and a new, short `run` is made of the first
    // lines of the old body: step 1 must not take it for the old `run` because it is as like
    // the old one as its own length goes.
    let more = "    for other in items:\n        if other.x_kind == limit and other.x_size > limit:\n            total += other.x_size * 3\n        else:\n            total -= x_helper(other, limit) + 1\n";
    let long = |name: &str, tail: &str| {
        let f = func(name, "a");
        f.replace(
            "    return total",
            &format!("{}{tail}    return total", more.repeat(3)),
        )
    };
    let parent = file(&[func("alpha", "a"), long("run", "")]);
    let run_with = edit(&long("run_with", ""), "total > limit", "total >= limit");
    let short = func("run", "a");
    let result = file(&[func("alpha", "a"), run_with, short]);
    let c = run(&[("m.py", &parent)], &[("m.py", &result)]);
    assert!(c.edited_any_clone_group, "{c:?}");
    // The edit of the body is `run_with`'s: alpha, its copy, is left out.
    assert_eq!(c.copies_left_out.len(), 1, "{c:?}");
    assert_eq!(c.copies_left_out[0].function, "alpha");
}

#[test]
fn an_insertion_just_before_a_nested_function_belongs_to_the_outer_one() {
    // `outer` and `outer_copy` are copies, each with a nested `inner`; the copy's `inner` is
    // changed in ten places, so `inner` is a copy of `other` only. A check is put in just
    // before `inner` in `outer`, and `inner` is edited too: the check is `outer`'s edit.
    let inner = body("a").replace('\n', "\n    ");
    let lead = "    prefix = [b_helper(i) for i in items if i.b_flag]\n    limit = b_scale(prefix, limit)\n    spare = [b_other(i) for i in items if i.b_spare]\n    first = [c_helper(i) for i in items if i.c_flag and i.c_size]\n    second = [d_helper(i) for i in items if i.d_flag or i.d_size]\n    third = [e_helper(i, limit) for i in items if i.e_flag]\n    fourth = sorted(first + second + third, key=lambda v: v.size)\n    fifth = [f_helper(v) for v in fourth if v.f_flag and v.f_size]\n";
    let make = |name: &str, inner: &str| {
        format!(
            "def {name}(items, limit):\n{lead}    def inner(items, limit):\n    {inner}\n    return inner(items, limit)\n"
        )
    };
    let changed = inner
        .replacen("==", "!=", 1)
        .replacen("and", "or", 1)
        .replacen("+=", "-=", 1)
        .replacen("else:", "elif total:", 1)
        .replacen("raise ValueError(total)", "return None", 1)
        .replacen("total = 0", "total = None", 1)
        .replacen("for extra in items", "for extra in reversed(items)", 1)
        .replacen("scale(total, extra)", "scale(extra, total)", 1)
        .replacen(
            "total -= a_helper(item, limit)",
            "total = a_helper(limit, item) * 2",
            1,
        );
    let outer = make("outer", &inner);
    let outer2 = edit(
        &edit(
            &outer,
            "    def inner",
            "    audit(prefix, limit)\n    def inner",
        ),
        "total > limit",
        "total >= limit",
    );
    let copy = make("outer_copy", &changed);
    let other = func("other", "a");
    let c = run(
        &[("m.py", &file(&[outer, copy.clone(), other.clone()]))],
        &[("m.py", &file(&[outer2, copy, other]))],
    );
    assert!(
        c.copies_left_out.iter().any(|p| p.function == "outer_copy"),
        "{c:?}"
    );
}

fn numbered(name: &str, n: u32) -> String {
    edit(&func(name, "a"), "total = 0", &format!("total = {n}"))
}

/// `f` changes in m.py; its copy `p` stays in o.py (read from the result's files).
fn literal_run(was: u32, now: u32, theirs: u32, read: bool) -> Change {
    let (f0, f1, p) = (
        numbered("f", was),
        numbered("f", now),
        numbered("p", theirs),
    );
    change::between_reading(
        &[("m.py", &f0), ("o.py", &p)],
        &[("m.py", &f1), ("o.py", &p)],
        Some("library"),
        read,
    )
    .unwrap()
    .0
}

#[test]
fn a_literal_the_copy_has_differently_is_not_in_the_shared_part() {
    // `f` has its own number (30), `p` has 60: changing f's is f's own business.
    let c = literal_run(30, 45, 60, true);
    assert!(c.edited_any_clone_group, "{c:?}");
    assert!(c.copies_left_out.is_empty(), "{c:?}");
    // The same in one file, where the copy's literals come from its version at the parent.
    let parent = file(&[numbered("f", 30), numbered("p", 60)]);
    let result = file(&[numbered("f", 45), numbered("p", 60)]);
    let c = run(&[("m.py", &parent)], &[("m.py", &result)]);
    assert!(c.copies_left_out.is_empty(), "{c:?}");
}

#[test]
fn setting_a_literal_to_the_copys_own_is_not_missed_by_the_copy() {
    let c = literal_run(30, 60, 60, true);
    assert!(c.copies_left_out.is_empty(), "{c:?}");
}

#[test]
fn a_literal_both_have_the_same_is_missed_by_the_copy() {
    let c = literal_run(60, 90, 60, true);
    assert_eq!(c.copies_left_out.len(), 1, "{c:?}");
    assert_eq!(c.literal_cases_unread, 0);
}

#[test]
fn a_copys_literal_that_cannot_be_read_is_counted_apart_not_guessed() {
    let c = literal_run(60, 90, 60, false);
    assert!(c.copies_left_out.is_empty(), "{c:?}");
    assert_eq!(c.literal_cases_unread, 1);
}

#[test]
fn a_method_of_a_dead_class_that_stays_dead_when_the_class_comes_into_use_is_not_orphaned() {
    // At the parent the sweep lists the class only, not its methods; nothing reached `stop`.
    let class = "class Thing:\n    def run(self, x):\n        return x * 2\n\n    def stop(self, x):\n        return x * 3\n";
    let parent = app(&format!("{USED}\n{class}"));
    let result =
        format!("{USED}\n{class}\nif __name__ == \"__main__\":\n    used(Thing().run(1))\n");
    let d = dead(&[("main.py", &parent)], &[("main.py", &result)]);
    assert_eq!((d.added, d.orphaned), (0, 0), "{d:?}");
}

#[test]
fn a_method_of_a_dead_rust_type_that_stays_dead_when_the_type_comes_into_use_is_not_orphaned() {
    let types = "struct Thing;\n\nimpl Thing {\n    fn run(&self) -> u32 {\n        2\n    }\n\n    fn stop(&self) -> u32 {\n        3\n    }\n}\n";
    let parent = format!("fn main() {{\n    println!(\"hi\");\n}}\n\n{types}");
    let result = format!("fn main() {{\n    println!(\"{{}}\", Thing.run());\n}}\n\n{types}");
    let d = dead(&[("src/main.rs", &parent)], &[("src/main.rs", &result)]);
    assert_eq!((d.added, d.orphaned), (0, 0), "{d:?}");
}

#[test]
fn a_method_only_tests_reach_of_a_type_that_comes_into_use_was_not_reached_by_roots_before() {
    // At the parent only tests reach `Thing`, so the sweep lists it as test-only and not its
    // methods; at the result `Thing` is used, `run` still only by tests, and is listed. No
    // root ever reached `run`: it did not become test-only.
    let class = "class Thing:\n    def run(self, x):\n        return x * 2\n";
    let tests = "from main import Thing\n\ndef test_thing():\n    assert Thing().run(1) == 2\n";
    let parent = app(&format!("{USED}\n{class}"));
    let result =
        format!("{USED}\n{class}\nif __name__ == \"__main__\":\n    used(len(str(Thing())))\n");
    let d = dead(
        &[("main.py", &parent), ("tests/test_main.py", tests)],
        &[("main.py", &result), ("tests/test_main.py", tests)],
    );
    assert_eq!(d.became_test_only, 0, "{d:?}");
}

const PART_A: &str = "    total = 0\n    for item in items:\n        if item.a_kind == limit and item.a_size > limit:\n            total += item.a_size\n        else:\n            total -= a_helper(item, limit)\n    if total > limit:\n        raise ValueError(total)\n";

fn part_b() -> String {
    "    for other in items:\n        if other.x_kind == limit and other.x_size > limit:\n            total += other.x_size * 3\n        else:\n            total -= x_helper(other, limit) + 1\n"
        .repeat(3)
}

fn halves(name: &str) -> String {
    format!(
        "def {name}(items, limit):\n{PART_A}{}    return total\n",
        part_b()
    )
}

#[test]
fn a_piece_cut_out_of_a_copy_is_no_copy_added() {
    // `f` and `h` are copies; `f` is split in `f` and `g`: `g` is a copy of part of `h` only
    // because `f` was a copy of it.
    let parent = file(&[halves("f"), halves("h")]);
    let f2 = format!(
        "def f(items, limit):\n{PART_A}    total = g(items, limit, total)\n    return total\n"
    );
    let g = format!(
        "def g(items, limit, total):\n{}    return total\n",
        part_b()
    );
    let result = file(&[f2, g, halves("h")]);
    let c = run(&[("m.py", &parent)], &[("m.py", &result)]);
    assert_eq!(c.clones_added, 0, "{c:?}");
    assert_eq!(c.clone_pairs_added, 0);
}

#[test]
fn a_piece_pasted_while_the_original_keeps_its_code_is_a_copy_added() {
    let parent = file(&[halves("f"), halves("h")]);
    let g = format!(
        "def g(items, limit, total):\n{}    return total\n",
        part_b()
    );
    let result = file(&[halves("f"), g, halves("h")]);
    let c = run(&[("m.py", &parent)], &[("m.py", &result)]);
    assert_eq!(c.clones_added, 1, "{c:?}");
    assert_eq!(c.clone_pairs_added, 2);
}

#[test]
fn files_measured_without_clone_tokens_or_dead_facts_are_an_error_not_zeros() {
    use footprint::testcode::TestRules;
    let text = format!("{}\n{}", halves("f"), halves("g"));
    let measure = |rules: &TestRules| {
        let (language, grammar) = footprint::lang::Language::of(Path::new("m.py")).unwrap();
        vec![
            footprint::measure::measure_file(
                Path::new("m.py"),
                Path::new("m.py"),
                text.as_bytes(),
                &rules.inputs(
                    language,
                    grammar,
                    Path::new("m.py"),
                    Path::new("m.py"),
                    true,
                ),
            )
            .unwrap(),
        ]
    };
    let edits = [footprint::change::Edit {
        path: "m.py".into(),
        role: "m.py".into(),
        before: Some(text.as_bytes().to_vec()),
        after: Some(text.as_bytes().to_vec()),
    }];
    let config = footprint::dead::sweep::Config::default();
    let pack = footprint::dead::sweep::Packaging::default();
    let setup = |rules: &'static TestRules| footprint::change::Setup {
        tests: rules,
        dead: &config,
        result_pack: &pack,
        parent_pack: &pack,
        params: footprint::clones::Params::default(),
        study: true,
        read: None,
    };
    let off: &'static TestRules =
        Box::leak(Box::new(TestRules::default().with_clone_tokens(false)));
    let on: &'static TestRules = Box::leak(Box::new(TestRules::default()));
    let e = change::measure(&measure(off), &edits, &setup(off)).unwrap_err();
    assert!(format!("{e:#}").contains("clone tokens"), "{e:#}");
    // With them, and with the facts the sweep took away: also an error.
    let mut files = measure(on);
    files[0].dead_facts = None;
    let e = change::measure(&files, &edits, &setup(on)).unwrap_err();
    assert!(format!("{e:#}").contains("dead-code facts"), "{e:#}");
    let ok = change::measure(&measure(on), &edits, &setup(on));
    assert!(ok.is_ok(), "{ok:?}");
    // A project with no function long enough to have tokens is not "measured without them".
    let tiny = "def f():\n    return 1\n".to_owned();
    let (language, grammar) = footprint::lang::Language::of(Path::new("m.py")).unwrap();
    let files = vec![
        footprint::measure::measure_file(
            Path::new("m.py"),
            Path::new("m.py"),
            tiny.as_bytes(),
            &on.inputs(
                language,
                grammar,
                Path::new("m.py"),
                Path::new("m.py"),
                true,
            ),
        )
        .unwrap(),
    ];
    let edits = [footprint::change::Edit {
        path: "m.py".into(),
        role: "m.py".into(),
        before: None,
        after: Some(tiny.into_bytes()),
    }];
    assert!(change::measure(&files, &edits, &setup(on)).is_ok());
}

#[test]
fn a_version_at_the_parent_that_is_not_python_still_measures_so_no_error_is_reachable_by_bytes() {
    // Bytes that don't parse still measure (the parser recovers), so a `before` that fails to
    // measure can't be made from content; `measure` returns an error for it, not new functions.
    let text = halves("f");
    let (language, grammar) = footprint::lang::Language::of(Path::new("m.py")).unwrap();
    let rules = footprint::testcode::TestRules::default();
    let files = vec![
        footprint::measure::measure_file(
            Path::new("m.py"),
            Path::new("m.py"),
            text.as_bytes(),
            &rules.inputs(
                language,
                grammar,
                Path::new("m.py"),
                Path::new("m.py"),
                true,
            ),
        )
        .unwrap(),
    ];
    let config = footprint::dead::sweep::Config::default();
    let pack = footprint::dead::sweep::Packaging::default();
    let setup = footprint::change::Setup {
        tests: &rules,
        dead: &config,
        result_pack: &pack,
        parent_pack: &pack,
        params: footprint::clones::Params::default(),
        study: true,
        read: None,
    };
    let edits = [footprint::change::Edit {
        path: "m.py".into(),
        role: "m.py".into(),
        before: Some(vec![0xff, 0xfe, 0x00, b'\n', 0xc3]),
        after: Some(text.as_bytes().to_vec()),
    }];
    assert!(change::measure(&files, &edits, &setup).is_ok());
}

#[test]
fn the_packaging_at_the_parent_is_read_from_the_files_as_they_were() {
    use footprint::dead::sweep::Packaging;
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("change-packaging");
    let scratch = root.join("scratch");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&scratch).unwrap();
    std::fs::write(root.join("pyproject.toml"), "[project]\nname = \"x\"\n").unwrap();
    std::fs::write(
        root.join("tool"),
        "#!/usr/bin/env python3\nimport x\nx.main()\n",
    )
    .unwrap();
    let bare = vec![root.join("tool")];
    let mut result = Packaging::read(&root);
    result.scripts = footprint::dead::scripts::read(&bare);
    assert!(!result.python_scripts);
    assert_eq!(result.scripts.count, 1);
    // Nothing of the kind changed: the result's, as it is.
    let same = change::parent_packaging(
        &root,
        &bare,
        &result,
        &[("src/a.rs".into(), None)],
        &scratch,
    )
    .unwrap();
    assert_eq!(same.scripts.count, 1);
    assert!(!same.python_scripts);
    // The change added the `[project.scripts]` table and the script.
    let was = "[project]\nname = \"x\"\n\n[project.scripts]\ntool = \"x:main\"\n";
    let changed = [
        ("pyproject.toml".to_owned(), Some(was.as_bytes().to_vec())),
        ("tool".to_owned(), None),
    ];
    let parent = change::parent_packaging(&root, &bare, &result, &changed, &scratch).unwrap();
    assert!(parent.python_scripts);
    assert!(
        parent.python_entries.contains("main"),
        "{:?}",
        parent.python_entries
    );
    assert_eq!(parent.scripts.count, 0);
    // The root the Cargo.toml files are read from is the result's, not the scratch tree.
    assert!(result.root.is_some());
    assert_eq!(parent.root, result.root);
    // A script changed: its parent's bytes are read.
    let changed = [(
        "tool".to_owned(),
        Some(b"#!/usr/bin/env python3\nimport y\n".to_vec()),
    )];
    let parent = change::parent_packaging(&root, &bare, &result, &changed, &scratch).unwrap();
    assert_eq!(parent.scripts.count, 1);
    assert!(!parent.python_scripts);
    assert_eq!(parent.root, result.root);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn the_parent_package_json_is_read_from_the_file_as_it_was() {
    use footprint::dead::sweep::Packaging;
    // Outside any repository, so the project root itself is the packaging's base.
    let root = std::env::temp_dir().join(format!("fp-change-package-json-{}", std::process::id()));
    let scratch = root.join("scratch");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&scratch).unwrap();
    std::fs::write(
        root.join("package.json"),
        "{\"main\": \"dist/index.js\", \"bin\": {\"x\": \"dist/cli.js\"}}",
    )
    .unwrap();
    let result = Packaging::read(&root);
    assert!(result.ts_package);
    assert_eq!(result.ts_entries.len(), 2);
    assert!(
        result.ts_entries.contains("dist/index.js"),
        "{:?}",
        result.ts_entries
    );
    assert!(
        result.ts_entries.contains("dist/cli.js"),
        "{:?}",
        result.ts_entries
    );
    let same =
        change::parent_packaging(&root, &[], &result, &[("a.ts".into(), None)], &scratch).unwrap();
    assert_eq!(same.ts_package, result.ts_package);
    assert_eq!(same.ts_entries, result.ts_entries);
    let parent = change::parent_packaging(
        &root,
        &[],
        &result,
        &[(
            "package.json".to_owned(),
            Some(b"{\"name\": \"x\"}".to_vec()),
        )],
        &scratch,
    )
    .unwrap();
    assert!(!parent.ts_package);
    assert!(parent.ts_entries.is_empty());
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn an_edited_function_counts_as_a_clone_added_only_through_a_function_that_was_there() {
    // `f` is edited and a copy `q` is pasted: one function was added, though two pairs are.
    let parent = file(&[func("f", "a"), func("p", "a")]);
    let f2 = edit(&func("f", "a"), "total > limit", "total >= limit");
    let result = file(&[f2, func("p", "a"), func("q", "a")]);
    let c = run(&[("m.py", &parent)], &[("m.py", &result)]);
    assert_eq!(c.clones_added, 1, "{c:?}");
    assert_eq!(c.clone_pairs_added, 2, "{c:?}");
}

#[test]
fn a_piece_cut_out_of_a_copy_while_the_other_copy_is_edited_is_no_copy_added() {
    // `f` is split in `f` and `g` and its copy `h` is edited: seen from `h`, `h`-`g` is no new
    // pair either.
    let parent = file(&[halves("f"), halves("h")]);
    let f2 = format!(
        "def f(items, limit):\n{PART_A}    total = g(items, limit, total)\n    return total\n"
    );
    let g = format!(
        "def g(items, limit, total):\n{}    return total\n",
        part_b()
    );
    let h2 = edit(&halves("h"), "total > limit", "total >= limit");
    let c = run(&[("m.py", &parent)], &[("m.py", &file(&[f2, g, h2]))]);
    assert_eq!(c.clones_added, 0, "{c:?}");
    assert_eq!(c.clone_pairs_added, 0, "{c:?}");
}

#[test]
fn two_copies_split_the_same_way_add_no_copy() {
    let parent = file(&[halves("f"), halves("h")]);
    let split = |name: &str, other: &str| {
        (
            format!(
                "def {name}(items, limit):\n{PART_A}    total = {other}(items, limit, total)\n    return total\n"
            ),
            format!(
                "def {other}(items, limit, total):\n{}    return total\n",
                part_b()
            ),
        )
    };
    let (f2, g) = split("f", "g");
    let (h2, g2) = split("h", "g2");
    let c = run(&[("m.py", &parent)], &[("m.py", &file(&[f2, g, h2, g2]))]);
    assert_eq!(c.clones_added, 0, "{c:?}");
    assert_eq!(c.clone_pairs_added, 0, "{c:?}");
}

#[test]
fn a_literal_changed_in_a_nested_function_is_not_the_outer_ones_edit() {
    // `outer` has an edit of its own in a part its copy lacks, and a number changes inside its
    // nested `inner`, which is a copy of `other` only: the number is `inner`'s edit.
    let inner = body("a").replace('\n', "\n    ");
    let lead = "    prefix = [b_helper(i) for i in items if i.b_flag]\n    limit = b_scale(prefix, limit)\n    first = [c_helper(i) for i in items if i.c_flag and i.c_size]\n    second = [d_helper(i) for i in items if i.d_flag or i.d_size]\n    third = [e_helper(i, limit) for i in items if i.e_flag]\n    fourth = sorted(first + second + third, key=lambda v: v.size)\n    fifth = [f_helper(v) for v in fourth if v.f_flag and v.f_size]\n";
    let spare = "    spare = items.b_spare\n";
    let lead = lead.repeat(2);
    let make = |name: &str, spare: &str, inner: &str| {
        format!(
            "def {name}(items, limit):\n{lead}{spare}    def inner(items, limit):\n    {inner}\n    return inner(items, limit)\n"
        )
    };
    let changed = inner
        .replacen("==", "!=", 1)
        .replacen("and", "or", 1)
        .replacen("+=", "-=", 1)
        .replacen("else:", "elif total:", 1)
        .replacen("raise ValueError(total)", "return None", 1)
        .replacen("for extra in items", "for extra in reversed(items)", 1)
        .replacen("scale(total, extra)", "scale(extra, total)", 1)
        .replacen(
            "total -= a_helper(item, limit)",
            "total = a_helper(limit, item) * 2",
            1,
        )
        .replacen("item.a_size > limit", "item.a_size < limit", 1)
        .replacen("if total > limit", "if total > 2 * limit", 1);
    let outer = make("outer", spare, &inner);
    // The gap edit: a `not` in the line `outer_copy` doesn't have; the literal: `total = 0`.
    let outer2 = edit(
        &edit(&outer, "spare = items.b_spare", "spare = not items.b_spare"),
        "total = 0",
        "total = 5",
    );
    let copy = make("outer_copy", "", &changed);
    let other = func("other", "a");
    let (parent, result) = (
        file(&[outer, copy.clone(), other.clone()]),
        file(&[outer2, copy, other]),
    );
    let c = run(&[("m.py", &parent)], &[("m.py", &result)]);
    // The two are copies, or the test shows nothing.
    let (_, probe) =
        change::between_probed(&[("m.py", &parent)], &[("m.py", &result)], Some("library"))
            .unwrap();
    assert!(
        probe
            .parent
            .iter()
            .any(|(a, b)| [a.function.as_str(), b.function.as_str()] == ["outer", "outer_copy"]),
        "{:?}",
        probe.parent
    );
    let names: Vec<&str> = c
        .copies_left_out
        .iter()
        .map(|p| p.function.as_str())
        .collect();
    assert!(!names.contains(&"outer_copy"), "{c:?}");
    assert!(names.contains(&"other"), "{c:?}");
}

#[test]
fn a_parent_packaging_that_cannot_be_made_is_an_error_not_the_results() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("change-packaging-err");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    // A scratch that is a file: nothing can be made under it.
    let scratch = root.join("scratch");
    std::fs::write(&scratch, "not a directory").unwrap();
    let result = footprint::dead::sweep::Packaging::default();
    let changed = [(
        "pyproject.toml".to_owned(),
        Some(b"[project]\nname = \"x\"\n".to_vec()),
    )];
    assert!(change::parent_packaging(&root, &[], &result, &changed, &scratch).is_err());
    std::fs::remove_dir_all(&root).ok();
}

// Names, for the advice: each added pair and each definition the change made dead.

fn site(path: &str, name: &str, line: usize) -> Site {
    Site {
        path: path.to_owned(),
        name: name.to_owned(),
        line,
    }
}

#[test]
fn an_added_pair_names_the_new_function_and_the_one_it_resembles_with_the_numbers_of_a_copy() {
    let orig = func("orig", "a");
    let c = run(
        &[("a.py", &orig)],
        &[("a.py", &orig), ("b.py", &func("copy", "a"))],
    );
    assert_eq!(c.clone_pairs_added, 1);
    let [p] = &c.pairs_added[..] else {
        panic!("{:?}", c.pairs_added)
    };
    assert_eq!(p.new, site("b.py", "copy", 1));
    assert_eq!(p.like, site("a.py", "orig", 1));
    assert_eq!(p.similarity, 1.0);
    assert!(p.tokens > 30 && p.run == p.tokens, "{p:?}");
}

#[test]
fn an_edited_function_that_becomes_a_copy_is_the_new_end_whichever_file_comes_first() {
    // `a.py` sorts before `z.py`, and the edited function is the later one.
    let c = run(
        &[("a.py", &func("orig", "a")), ("z.py", &func("other", "b"))],
        &[("a.py", &func("orig", "a")), ("z.py", &func("other", "a"))],
    );
    assert_eq!(c.pairs_added.len(), 1, "{:?}", c.pairs_added);
    assert_eq!(c.pairs_added[0].new, site("z.py", "other", 1));
    assert_eq!(c.pairs_added[0].like, site("a.py", "orig", 1));
}

#[test]
fn added_pairs_are_listed_the_most_alike_first_then_by_place() {
    let orig = func("orig", "a");
    let other = func("orig2", "b");
    // `a.py`'s copy has a statement put in the middle (a shorter run); `z.py`'s is exact: it comes first
    // though its path sorts later.
    let c = run(
        &[("o1.py", &orig), ("o2.py", &other)],
        &[
            ("o1.py", &orig),
            ("o2.py", &other),
            (
                "a.py",
                &func("slightly", "a").replace(
                    "    if total > limit:\n",
                    "    audit(total)\n    if total > limit:\n",
                ),
            ),
            ("z.py", &func("exact", "b")),
        ],
    );
    let names: Vec<&str> = c.pairs_added.iter().map(|p| p.new.name.as_str()).collect();
    assert_eq!(names, ["exact", "slightly"], "{:?}", c.pairs_added);
    let ratio = |i: usize| f64::from(c.pairs_added[i].run) / f64::from(c.pairs_added[i].tokens);
    assert!(ratio(0) > ratio(1));
}

#[test]
fn equally_alike_pairs_come_in_the_order_of_their_places() {
    let orig = func("orig", "a");
    let c = run(
        &[("o.py", &orig)],
        &[
            ("o.py", &orig),
            ("m.py", &func("m", "a")),
            ("b.py", &func("b", "a")),
        ],
    );
    let pairs: Vec<(&str, &str)> = c
        .pairs_added
        .iter()
        .map(|p| (p.new.path.as_str(), p.like.path.as_str()))
        .collect();
    let mut sorted = pairs.clone();
    sorted.sort();
    assert_eq!(pairs, sorted, "{:?}", c.pairs_added);
    assert_eq!(c.pairs_added.len(), 3);
}

#[test]
fn a_list_of_pairs_holds_at_most_the_cap_and_the_count_is_the_whole() {
    let orig = func("orig", "a");
    let mut result = vec![("o.py".to_owned(), orig.clone())];
    for i in 0..LIST_MAX + 5 {
        result.push((format!("c{i:02}.py"), func(&format!("c{i}"), "a")));
    }
    let result: Vec<(&str, &str)> = result
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let c = run(&[("o.py", &orig)], &result);
    let n = LIST_MAX + 6;
    assert_eq!(
        c.clone_pairs_added,
        n * (n - 1) / 2,
        "{}",
        c.clone_pairs_added
    );
    assert_eq!(c.pairs_added.len(), LIST_MAX);
}

#[test]
fn dead_definitions_are_named_with_their_place_and_a_list_is_capped() {
    let parent = app(&format!(
        "{HELPER}
def used(x):
    return helper(x) + 1
"
    ));
    let result = app(&format!(
        "{HELPER}
{USED}"
    ));
    let d = dead(&[("main.py", &parent)], &[("main.py", &result)]);
    assert_eq!(d.orphaned_defs.len(), 1, "{d:?}");
    let o = &d.orphaned_defs[0];
    assert_eq!(
        (o.path.as_str(), o.name.as_str(), o.line),
        ("main.py", "helper", 1)
    );
    assert_eq!(o.kind, footprint::dead::Kind::Function);
    assert!(o.confidence.is_some());
    assert!(d.added_defs.is_empty() && d.became_test_only_defs.is_empty());

    let mut many = String::from(USED);
    for i in 0..LIST_MAX + 5 {
        many.push_str(&format!("\ndef unused{i:02}(x):\n    return x * {i}\n"));
    }
    let d = dead(&[("main.py", &app(USED))], &[("main.py", &app(&many))]);
    assert_eq!(d.added, LIST_MAX + 5, "{d:?}");
    assert_eq!(d.added_defs.len(), LIST_MAX);
    let lines: Vec<usize> = d.added_defs.iter().map(|x| x.line).collect();
    let mut sorted = lines.clone();
    sorted.sort();
    assert_eq!(lines, sorted);
}

#[test]
fn a_definition_that_only_tests_reach_now_is_named_without_a_confidence() {
    let tests = "from main import helper\n\ndef test_helper():\n    assert helper(2) == 4\n";
    let parent = app(&format!(
        "{HELPER}\ndef used(x):\n    return helper(x) + 1\n"
    ));
    let result = app(&format!("{HELPER}\n{USED}"));
    let d = dead(
        &[("main.py", &parent), ("tests/test_main.py", tests)],
        &[("main.py", &result), ("tests/test_main.py", tests)],
    );
    assert_eq!(d.became_test_only_defs.len(), 1, "{d:?}");
    let t = &d.became_test_only_defs[0];
    assert_eq!((t.name.as_str(), t.line, t.confidence), ("helper", 1, None));
}
