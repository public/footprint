//! `fp plan` names the near copies of what is about to change (fp-4it), only with
//! `[copies] advice = true`.

use crate::fence;

use std::path::{Path, PathBuf};
use std::process::Command;

const TEMPLATES: [&str; 6] = [
    "    if a > 0 and b > 0:\n        r = r + a * b\n    else:\n        log.warn(\"bad\", a)\n",
    "    for i in items:\n        r = r + i.price * i.qty\n",
    "    while n > 0:\n        n = n - 1\n        r = r * 2\n",
    "    try:\n        r = r / n\n    except ZeroDivisionError:\n        r = 0\n",
    "    audit.record(\"x\", r, len(items))\n    cache.put(r, items)\n",
    "    with open(path) as fh:\n        r = r + len(fh.read())\n",
];
const ORDERS: [[usize; 6]; 5] = [
    [0, 1, 2, 3, 4, 5],
    [3, 5, 1, 0, 4, 2],
    [4, 2, 5, 1, 3, 0],
    [2, 0, 3, 5, 1, 4],
    [5, 4, 0, 2, 1, 3],
];

/// A function of shape `k`: copies of one shape are copies of each other, shapes are not.
fn shape(k: usize, name: &str, tail: &str) -> String {
    let mut s = format!("def {name}(items, a, b, n, path):\n    r = 0\n");
    for t in ORDERS[k] {
        s.push_str(TEMPLATES[t]);
    }
    s.push_str(tail);
    s.push_str("    return r\n\n\n");
    s
}

fn project(name: &str, toml: Option<&str>, files: &[(&str, String)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("plan-copies")
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    fence::fence(&root);
    for (path, text) in files {
        let p = root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    if let Some(t) = toml {
        std::fs::write(root.join("footprint.toml"), t).unwrap();
    }
    root
}

fn plan(root: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(root)
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args(["plan", "--no-history", "--no-agents", "--root", "."])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn copies(text: &str) -> Vec<&str> {
    text.lines().filter(|l| l.starts_with("  copies")).collect()
}

const ON: &str = "[copies]\nadvice = true\n";

fn pair() -> Vec<(&'static str, String)> {
    vec![
        ("a.py", shape(0, "first", "")),
        ("b.py", shape(0, "second", "")),
    ]
}

#[test]
fn a_copy_is_named_with_where_and_what_to_check() {
    let root = project("one", Some(ON), &pair());
    let text = plan(&root, &["a.py"]);
    assert_eq!(
        copies(&text),
        [
            "  copies    first (line 1) has 1 near copy: b.py:1; check whether the change belongs there too"
        ],
        "{text}"
    );
}

#[test]
fn nothing_is_said_without_a_copy_or_with_the_advice_off() {
    let alone = project("none", Some(ON), &[("a.py", shape(0, "first", ""))]);
    assert!(copies(&plan(&alone, &["a.py"])).is_empty());
    for (name, toml) in [("unset", None), ("off", Some("[copies]\nadvice = false\n"))] {
        let root = project(name, toml, &pair());
        let text = plan(&root, &["a.py"]);
        assert!(!text.contains("copies"), "{name}: {text}");
        assert!(
            !plan(&root, &["a.py", "--json"]).contains("\"copies\""),
            "{name}"
        );
    }
}

#[test]
fn the_advice_turned_on_after_a_run_without_it_is_seen() {
    let root = project("cache", None, &pair());
    assert!(copies(&plan(&root, &["a.py"])).is_empty());
    std::fs::write(root.join("footprint.toml"), ON).unwrap();
    assert_eq!(copies(&plan(&root, &["a.py"])).len(), 1);
}

#[test]
fn a_part_names_only_its_own_functions() {
    let a = format!("{}{}", shape(0, "one", ""), shape(1, "two", ""));
    let b = format!("{}{}", shape(0, "one_b", ""), shape(1, "two_b", ""));
    let root = project("part", Some(ON), &[("a.py", a), ("b.py", b)]);
    let whole = plan(&root, &["a.py"]);
    assert_eq!(copies(&whole).len(), 2, "{whole}");
    let by_name = plan(&root, &["a.py#two"]);
    assert_eq!(copies(&by_name).len(), 1, "{by_name}");
    assert!(copies(&by_name)[0].contains("two (line"), "{by_name}");
    let lines = plan(&root, &["a.py:1-3"]);
    assert_eq!(copies(&lines).len(), 1, "{lines}");
    assert!(copies(&lines)[0].contains("one (line"), "{lines}");
}

#[test]
fn directories_left_out_by_the_setting_are_not_advised_on_either_side() {
    let files = vec![
        ("src/a.py", shape(0, "first", "")),
        ("examples/b.py", shape(0, "second", "")),
    ];
    let root = project("skip", Some(ON), &files);
    assert!(copies(&plan(&root, &["src/a.py"])).is_empty());
    assert!(copies(&plan(&root, &["examples/b.py"])).is_empty());
    let root = project(
        "skip-empty",
        Some("[copies]\nadvice = true\nskip = []\n"),
        &files,
    );
    assert_eq!(copies(&plan(&root, &["src/a.py"])).len(), 1);
    let root = project(
        "skip-own",
        Some("[copies]\nadvice = true\nskip = [\"src/\"]\n"),
        &files,
    );
    assert!(copies(&plan(&root, &["examples/b.py"])).is_empty());
    assert_eq!(copies(&plan(&root, &["examples/b.py", "--json"])).len(), 0);
}

#[test]
fn more_than_three_functions_and_more_than_three_places_say_how_many_more() {
    let a: String = (0..4).map(|k| shape(k, &format!("f{k}"), "")).collect();
    let mut files = vec![("a.py", a)];
    let names = ["b.py", "c.py", "d.py", "e.py", "f.py"];
    for n in names {
        let text: String = (0..4).map(|k| shape(k, &format!("g{k}"), "")).collect();
        files.push((n, text));
    }
    let root = project("many", Some(ON), &files);
    let text = plan(&root, &["a.py"]);
    let lines = copies(&text);
    assert_eq!(lines.len(), 4, "{text}");
    assert!(
        lines[0].contains("has 5 near copies: ")
            && lines[0].contains("b.py:1, c.py:1, d.py:1 and 2 more;"),
        "{}",
        lines[0]
    );
    assert_eq!(
        lines[3],
        "  copies    and 1 more function with near copies (fp plan a.py --all)"
    );
    let all = plan(&root, &["a.py", "--all"]);
    assert_eq!(copies(&all).len(), 4, "{all}");
    assert!(
        copies(&all)
            .iter()
            .all(|l| l.contains("f.py:") && !l.contains("more")),
        "{all}"
    );
    let json = plan(&root, &["a.py", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let listed = v["files"][0]["copies"].as_array().unwrap();
    assert_eq!(listed.len(), 4);
    assert!(
        listed
            .iter()
            .all(|c| c["copies"].as_array().unwrap().len() == 5)
    );
}

#[test]
fn the_best_share_comes_first_not_the_first_line() {
    // `early` has a copy that differs by a short tail; `late` has an exact one.
    let a = format!("{}{}", shape(1, "early", ""), shape(0, "late", ""));
    let b = format!(
        "{}{}",
        shape(1, "early_b", "    audit.flush()\n"),
        shape(0, "late_b", "")
    );
    let root = project("order", Some(ON), &[("a.py", a), ("b.py", b)]);
    let text = plan(&root, &["a.py"]);
    let lines = copies(&text);
    assert_eq!(lines.len(), 2, "{text}");
    assert!(lines[0].contains("late ("), "{text}");
    assert!(lines[1].contains("early ("), "{text}");
}

#[test]
fn copies_in_one_file_are_shown_once_for_a_whole_file_and_not_for_named_parts() {
    let a = format!("{}{}", shape(0, "first", ""), shape(0, "again", ""));
    let root = project("same", Some(ON), &[("a.py", a)]);
    let text = plan(&root, &["a.py"]);
    assert_eq!(copies(&text).len(), 1, "{text}");
    assert!(copies(&text)[0].contains("first (line 1)"), "{text}");
    // The named function has its twin elsewhere in the file: shown.
    assert_eq!(copies(&plan(&root, &["a.py#again"])).len(), 1);
    // Both named: the agent has them in hand.
    assert!(copies(&plan(&root, &["a.py#first", "a.py#again"])).is_empty());
}

#[test]
fn a_file_listed_whole_twice_over_two_files_names_the_pair_once() {
    let root = project("two-files", Some(ON), &pair());
    let text = plan(&root, &["a.py", "b.py"]);
    assert_eq!(copies(&text).len(), 1, "{text}");
    assert!(copies(&text)[0].contains("first ("), "{text}");
}

/// `shape(0)` with two more statements at its end: the shared run is 114 of the shorter
/// function's 116 tokens, and 114 of this one's 145 (under 80%).
fn longer(name: &str) -> String {
    let extra = [TEMPLATES[1], TEMPLATES[3]].concat();
    shape(0, name, &extra)
}

#[test]
fn the_share_is_of_the_shorter_function_whichever_side_is_planned() {
    let root = project(
        "unequal",
        Some(ON),
        &[("a.py", longer("big")), ("b.py", shape(0, "small", ""))],
    );
    let from_long = plan(&root, &["a.py"]);
    assert_eq!(copies(&from_long).len(), 1, "{from_long}");
    let from_short = plan(&root, &["b.py"]);
    assert_eq!(copies(&from_short).len(), 1, "{from_short}");
}

#[test]
fn a_bad_skip_glob_fails_before_measuring_naming_the_setting() {
    for toml in [
        "[copies]\nskip = [\"[abc\"]\n",
        "[copies]\nadvice = true\nskip = [\"[abc\"]\n",
    ] {
        let root = project("bad-glob", Some(toml), &pair());
        let out = Command::new(env!("CARGO_BIN_EXE_fp"))
            .current_dir(&root)
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .args(["plan", "--no-history", "--no-agents", "--root", ".", "a.py"])
            .output()
            .unwrap();
        assert!(!out.status.success());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains("[copies] skip") && err.contains("[abc"),
            "{err}"
        );
    }
}

/// `outer` holds a closure `inner` of shape `k` and little else.
fn wrapped(k: usize, outer: &str, inner: &str) -> String {
    let body: String = shape(k, inner, "")
        .trim_end()
        .lines()
        .map(|l| format!("    {l}\n"))
        .collect();
    format!("def {outer}(items, a, b, n, path):\n{body}    return {inner}\n\n\n")
}

#[test]
fn a_closure_in_a_function_on_both_sides_is_one_finding_named_by_the_functions() {
    let files = vec![
        ("a.py", wrapped(0, "outer_a", "inner_a")),
        ("b.py", wrapped(0, "outer_b", "inner_b")),
    ];
    let root = project("closure-both", Some(ON), &files);
    let text = plan(&root, &["a.py"]);
    assert_eq!(
        copies(&text),
        [
            "  copies    outer_a (line 1) has 1 near copy: b.py:1; check whether the change belongs there too"
        ],
        "{text}"
    );
    assert!(!text.contains("inner"), "{text}");
}

#[test]
fn only_the_closures_alike_are_named_when_their_functions_are_not() {
    let indent = |k: usize, name: &str| -> String {
        shape(k, name, "")
            .trim_end()
            .lines()
            .map(|l| format!("    {l}\n"))
            .collect()
    };
    let outer = |name: &str, other: usize, inner: &str| {
        format!(
            "def {name}(items, a, b, n, path):\n{}{}    return 1\n\n\n",
            indent(other, &format!("{name}_extra")),
            indent(0, inner)
        )
    };
    let files = vec![
        ("a.py", outer("outer_a", 1, "inner_a")),
        ("b.py", outer("outer_b", 2, "inner_b")),
    ];
    let root = project("closure-only", Some(ON), &files);
    let text = plan(&root, &["a.py"]);
    assert_eq!(copies(&text).len(), 1, "{text}");
    assert!(copies(&text)[0].contains("outer_a.inner_a"), "{text}");
}

#[test]
fn two_closures_in_one_function_that_are_copies_of_each_other_are_still_shown() {
    let body = |inner: &str| -> String {
        shape(0, inner, "")
            .trim_end()
            .lines()
            .map(|l| format!("    {l}\n"))
            .collect()
    };
    let text = format!(
        "def outer(items, a, b, n, path):\n{}{}    return 1\n",
        body("one"),
        body("two")
    );
    let root = project("closure-twins", Some(ON), &[("a.py", text)]);
    let out = plan(&root, &["a.py"]);
    assert_eq!(
        copies(&out),
        [
            "  copies    outer.one (line 2) has 1 near copy: a.py:22; check whether the change belongs there too"
        ],
        "{out}"
    );
}

#[test]
fn a_function_with_more_than_twenty_copies_counts_them_all_when_several_files_are_planned() {
    let files: Vec<(String, String)> = (0..26)
        .map(|i| (format!("f{i:02}.py"), shape(0, &format!("g{i:02}"), "")))
        .collect();
    let files: Vec<(&str, String)> = files.iter().map(|(p, t)| (p.as_str(), t.clone())).collect();
    let root = project("over-twenty", Some(ON), &files);
    let text = plan(&root, &["f00.py", "f01.py", "f02.py"]);
    let lines = copies(&text);
    assert_eq!(lines.len(), 3, "{text}");
    // Each pair among the planned files is shown once, from the first; the others are all there.
    assert!(
        lines[0].contains("g00 (line 1) has 25 near copies"),
        "{text}"
    );
    assert!(
        lines[1].contains("g01 (line 1) has 24 near copies"),
        "{text}"
    );
    assert!(
        lines[2].contains("g02 (line 1) has 23 near copies"),
        "{text}"
    );
}

/// Without the advice the plan's words and keys are the same: it adds lines, never moves a
/// verdict, a finding or a count. (With it the dead-code and repeated-rules passes also run.)
#[test]
fn the_advice_adds_lines_and_moves_nothing_else() {
    let mut tangled = String::from("def tangled(x, y, z):\n    r = 0\n");
    for i in 0..60 {
        tangled.push_str(&format!(
            "    if x > {i} and y < {i}:\n        for j in range(z):\n            if j % {} == 0:\n                r += j * {i}\n            elif j > {i}:\n                r -= 1\n",
            i + 2
        ));
    }
    tangled.push_str("    return r\n\n\ndef never_called_anywhere(q):\n    return q + 1\n\n\n");
    let files = vec![
        ("a.py", format!("{tangled}{}", shape(0, "first", ""))),
        ("b.py", shape(0, "second", "")),
    ];
    // The lines being studied are off in both: with the advice on, a copy moves from them to
    // the advice's line.
    let off = project("moves-off", Some("[studying]\nshow = false\n"), &files);
    let both = format!("{ON}[studying]\nshow = false\n");
    let on = project("moves-on", Some(&both), &files);
    let text_off = plan(&off, &["a.py:1-420", "b.py"]);
    let text_on = plan(&on, &["a.py:1-420", "b.py"]);
    assert!(
        text_off.contains("CONSIDER REFACTORING FIRST"),
        "{text_off}"
    );
    assert!(!copies(&text_on).is_empty(), "{text_on}");
    let without: Vec<&str> = text_on
        .lines()
        .filter(|l| !l.starts_with("  copies"))
        .collect();
    assert_eq!(without, text_off.lines().collect::<Vec<_>>());

    let strip = |v: &mut serde_json::Value| {
        fn go(v: &mut serde_json::Value) {
            match v {
                serde_json::Value::Object(m) => {
                    m.remove("copies");
                    m.values_mut().for_each(go);
                }
                serde_json::Value::Array(a) => a.iter_mut().for_each(go),
                _ => {}
            }
        }
        go(v)
    };
    let mut j_on: serde_json::Value =
        serde_json::from_str(&plan(&on, &["a.py:1-420", "b.py", "--json"])).unwrap();
    let j_off: serde_json::Value =
        serde_json::from_str(&plan(&off, &["a.py:1-420", "b.py", "--json"])).unwrap();
    assert!(j_on.to_string().contains("\"copies\""));
    strip(&mut j_on);
    assert_eq!(j_on, j_off);
}

#[test]
fn a_named_function_and_a_whole_file_each_show_the_pair_from_the_named_end() {
    // g in a.py, a copy f in b.py: whichever file comes first, one end names the other.
    let files = vec![
        ("a.py", shape(0, "g", "")),
        (
            "b.py",
            format!("{}{}", shape(1, "other", ""), shape(0, "f", "")),
        ),
    ];
    let root = project("mixed", Some(ON), &files);
    for args in [["a.py", "b.py#f"], ["b.py#f", "a.py"]] {
        let text = plan(&root, &args);
        assert_eq!(copies(&text).len(), 1, "{args:?}: {text}");
        assert!(copies(&text)[0].contains("f (line "), "{args:?}: {text}");
        assert!(copies(&text)[0].contains("a.py:1"), "{args:?}: {text}");
    }
    // Both in one file, the named one later.
    let both = format!("{}{}", shape(0, "g", ""), shape(0, "f2", ""));
    let root = project("mixed-one-file", Some(ON), &[("a.py", both)]);
    for args in [["a.py", "a.py#f2"], ["a.py#f2", "a.py"]] {
        let text = plan(&root, &args);
        assert_eq!(copies(&text).len(), 1, "{args:?}: {text}");
        assert!(copies(&text)[0].contains("f2 (line "), "{args:?}: {text}");
    }
}

#[test]
fn a_named_function_keeps_the_copies_of_what_is_nested_in_it() {
    let files = vec![
        ("a.py", wrapped(0, "outer", "inner")),
        ("b.py", shape(0, "standalone", "")),
    ];
    let root = project("named-outer", Some(ON), &files);
    let text = plan(&root, &["a.py#outer"]);
    assert!(
        copies(&text)
            .iter()
            .any(|l| l.contains("outer.inner (line 2) has 1 near copy: b.py:1")),
        "{text}"
    );
}
