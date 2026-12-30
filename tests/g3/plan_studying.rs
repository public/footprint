//! The lines `fp plan` shows for measures still being studied: for reference only, each with
//! how often its own kind was right when checked.
//!
//! The shape templates, order arrays and fixture scaffolding are adapted from
//! `tests/g3/plan_copies.rs` in this repository.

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
const ORDERS: [[usize; 6]; 4] = [
    [0, 1, 2, 3, 4, 5],
    [3, 5, 1, 0, 4, 2],
    [4, 2, 5, 1, 3, 0],
    [2, 0, 3, 5, 1, 4],
];

/// A function of shape `k`: copies of one shape are copies of each other, shapes are not.
fn shape(k: usize, name: &str) -> String {
    let mut s = format!("def {name}(items, a, b, n, path):\n    r = 0\n");
    for t in ORDERS[k] {
        s.push_str(TEMPLATES[t]);
    }
    s.push_str("    return r\n\n\n");
    s
}

fn project(name: &str, toml: Option<&str>, files: &[(&str, String)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("plan-studying")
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

fn run(root: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(root)
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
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

fn plan(root: &Path, args: &[&str]) -> String {
    let mut all = vec!["plan", "--no-history", "--no-agents", "--root", "."];
    all.extend(args);
    run(root, &all)
}

fn json(root: &Path, file: &str) -> serde_json::Value {
    serde_json::from_str(&plan(root, &[file, "--json"])).unwrap()
}

fn studying(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|l| l.starts_with("  studying"))
        .collect()
}

const COPY_RATE: &str = "right 1 of 1 times when we checked pairs in the projects the cut was made for, 2 of 20 pairs in other projects";
const ADVICE: &str = "[copies]\nadvice = true\n";
const OFF: &str = "[studying]\nshow = false\n";

fn pair() -> Vec<(&'static str, String)> {
    vec![("a.py", shape(0, "first")), ("b.py", shape(0, "second"))]
}

fn of_kind<'a>(text: &'a str, what: &str) -> Vec<&'a str> {
    studying(text)
        .into_iter()
        .filter(|l| l.contains(what))
        .collect()
}

#[test]
fn cached_studying_tracks_changed_renamed_and_deleted_files() {
    let root = project("cache-changes", None, &pair());
    assert!(
        Command::new("git")
            .current_dir(&root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    let first = plan(&root, &["a.py"]);
    assert!(first.contains("second, b.py:1"), "{first}");
    let cache = root.join(".git/fp");
    assert!(
        std::fs::read_dir(&cache).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("files-")),
        "file cache not written"
    );
    assert_eq!(first, plan(&root, &["a.py"]));
    std::fs::write(root.join("b.py"), shape(1, "second")).unwrap();
    let changed = plan(&root, &["a.py"]);
    assert!(!changed.contains("looks like second, b.py:1;"), "{changed}");
    std::fs::write(root.join("b.py"), shape(0, "second")).unwrap();
    std::fs::rename(root.join("b.py"), root.join("c.py")).unwrap();
    let renamed = plan(&root, &["a.py"]);
    assert!(
        renamed.contains("second, c.py:1") && !renamed.contains("second, b.py:1"),
        "{renamed}"
    );
    std::fs::remove_file(root.join("c.py")).unwrap();
    let deleted = plan(&root, &["a.py"]);
    assert!(!deleted.contains("second, c.py:1"), "{deleted}");
}

#[test]
fn a_near_copy_is_shown_by_default_with_its_own_rate() {
    let root = project("copy", None, &pair());
    let text = plan(&root, &["a.py"]);
    assert_eq!(
        of_kind(&text, "looks like"),
        [format!(
            "  studying  first (line 1) looks like second, b.py:1; {COPY_RATE}"
        )],
        "{text}"
    );
    assert!(!text.contains("act on"), "{text}");
    assert!(!text.contains("  copies"), "{text}");
    let v = json(&root, "a.py");
    let item = &v["files"][0]["studying"][0];
    assert_eq!(item["kind"], "near_copy");
    assert_eq!(item["level"], "being_studied");
    assert_eq!(item["rate"]["readings"][0]["right"], 1);
    assert_eq!(item["rate"]["readings"][0]["of"], 1);
    assert_eq!(item["rate"]["readings"][1]["right"], 2);
    assert_eq!(item["rate"]["readings"][1]["of"], 20);
    assert_eq!(item["rate"]["note"], "docs/research/37-advice-on-copies.md");
}

#[test]
fn studying_lines_work_before_the_first_commit() {
    let root = project("unborn-copy", None, &pair());
    assert!(
        Command::new("git")
            .current_dir(&root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    let text = plan(&root, &["a.py"]);
    assert_eq!(of_kind(&text, "looks like").len(), 1, "{text}");
    assert!(text.contains(COPY_RATE), "{text}");
    let text = run(&root, &["plan", "--no-agents", "--root", ".", "a.py"]);
    assert_eq!(of_kind(&text, "looks like").len(), 1, "{text}");
    assert!(text.contains(COPY_RATE), "{text}");
}

#[test]
fn a_cross_language_copy_does_not_borrow_a_rate() {
    let body = "let total = 0; for (const item of items) { if (item.price > limit) { total += item.price * item.quantity; } else { total -= discount(item); } } if (total > limit) { return calculate(total, items); } return total;";
    let a = format!("function first(items, limit) {{ {body} }}\n");
    let b = format!("function second(items, limit) {{ {body} }}\n");
    let root = project("cross-language-copy", None, &[("a.js", a), ("b.ts", b)]);
    let text = plan(&root, &["a.js"]);
    let copies = of_kind(&text, "looks like");
    assert_eq!(copies.len(), 1, "{text}");
    assert!(copies[0].ends_with("; not checked yet"), "{text}");
    assert!(json(&root, "a.js")["files"][0]["studying"][0]["rate"].is_null());
}

#[test]
fn with_the_advice_on_a_copy_is_named_once() {
    let root = project("advised", Some(ADVICE), &pair());
    let text = plan(&root, &["a.py"]);
    assert_eq!(text.matches("b.py:1").count(), 1, "{text}");
    assert!(text.contains("  copies    first"), "{text}");
}

#[test]
fn the_setting_turns_the_level_off() {
    let root = project("off", Some(OFF), &pair());
    assert!(studying(&plan(&root, &["a.py"])).is_empty());
    assert!(!plan(&root, &["a.py", "--json"]).contains("studying"));
    // With the advice on the searches still run, and the level stays off.
    let both = format!("{ADVICE}{OFF}");
    let mut files = pair();
    files.push(("c.py", "def _forgotten():\n    return 1\n".to_owned()));
    let root = project("off-advised", Some(&both), &files);
    let text = plan(&root, &["a.py", "c.py"]);
    assert!(text.contains("  copies    first"), "{text}");
    assert!(studying(&text).is_empty(), "{text}");
}

#[test]
fn skipped_paths_are_skipped_here_too() {
    let files = [
        ("src/a.py", shape(0, "first")),
        ("examples/b.py", shape(0, "second")),
    ];
    let root = project("skip", None, &files);
    assert!(of_kind(&plan(&root, &["src/a.py"]), "looks like").is_empty());
}

#[test]
fn three_lines_in_one_answer_and_the_rest_with_all() {
    let a: String = (0..2).map(|k| shape(k, &format!("f{k}"))).collect();
    let b: String = (2..4).map(|k| shape(k, &format!("f{k}"))).collect();
    let c: String = (0..4).map(|k| shape(k, &format!("g{k}"))).collect();
    let root = project("many", None, &[("a.py", a), ("b.py", b), ("c.py", c)]);
    let text = plan(&root, &["a.py", "b.py"]);
    let lines = studying(&text);
    assert_eq!(lines.len(), 3, "{text}");
    let total = studying(&plan(&root, &["a.py", "b.py", "--all"])).len();
    assert!(total > 3, "{total}");
    assert!(
        lines[2].ends_with(&format!("({} more; rerun with --all)", total - 3)),
        "{}",
        lines[2]
    );
}

#[test]
fn unused_python_has_its_rate_and_what_may_be_reached_by_name_is_not_shown() {
    let a = "def _forgotten():\n    return 1\n\n\ndef _by_name():\n    return 2\n\n\nNAME = \"_by_name\"\n\n\nif __name__ == \"__main__\":\n    print(NAME)\n";
    let root = project("unused", None, &[("a.py", a.to_owned())]);
    let text = plan(&root, &["a.py"]);
    assert_eq!(
        studying(&text),
        ["  studying  _forgotten (line 1) looks unused; right 23 of 38 times when we checked"],
        "{text}"
    );
    // Narrowed to another part, it is not named.
    let part = plan(&root, &["a.py#_by_name"]);
    assert!(studying(&part).is_empty(), "{part}");
}

#[test]
fn unused_code_is_not_judged_from_a_part_of_the_project() {
    let a = "def _forgotten():\n    return 1\n";
    let root = project("partial", None, &[("a.py", a.to_owned())]);
    let whole = plan(&root, &["a.py"]);
    assert_eq!(studying(&whole).len(), 1, "{whole}");
    let part = plan(&root, &["a.py", "--exclude", "nothing/"]);
    assert!(studying(&part).is_empty(), "{part}");
    // A directory below the repository's root is a part of it too.
    let below = project("below", None, &[("sub/a.py", a.to_owned())]);
    let sub = run(
        &below,
        &[
            "plan",
            "--no-history",
            "--no-agents",
            "--root",
            "sub",
            "sub/a.py",
        ],
    );
    assert!(studying(&sub).is_empty(), "{sub}");
}

#[test]
fn a_kind_never_checked_in_a_language_says_so() {
    let go = "package main\n\nfunc forgotten() int { return 1 }\n\nfunc main() {}\n";
    let root = project("go", None, &[("a.go", go.to_owned())]);
    let text = plan(&root, &["a.go"]);
    assert_eq!(
        studying(&text),
        ["  studying  forgotten (line 3) looks unused; not checked yet"],
        "{text}"
    );
    assert!(json(&root, "a.go")["files"][0]["studying"][0]["rate"].is_null());
}

#[test]
fn a_repeated_rule_says_where_else_and_that_it_was_not_checked() {
    let a = "def left(order):\n    return order.total > LIMIT and order.state != CLOSED\n";
    let b = "def right(o):\n    x = 1\n    return o.total > LIMIT and o.state != CLOSED\n";
    let main = "from a import left\nfrom b import right\n\nif __name__ == \"__main__\":\n    left(1)\n    right(2)\n";
    let root = project(
        "rule",
        None,
        &[
            ("a.py", a.to_owned()),
            ("b.py", b.to_owned()),
            ("main.py", main.to_owned()),
        ],
    );
    let text = plan(&root, &["a.py"]);
    assert_eq!(
        studying(&text),
        [
            "  studying  left (line 1) has an expression at line 2 like one in right, b.py:3; not checked yet"
        ],
        "{text}"
    );
}

#[test]
fn one_expression_is_one_line_though_a_part_of_it_repeats_elsewhere_too() {
    let both = "    return order.total > LIMIT and order.state != CLOSED\n";
    let a = format!("def left(order):\n{both}");
    let b = format!("def right(order):\n    x = 1\n{both}");
    let c = "def part(order):\n    y = 2\n    return order.state != CLOSED\n".to_owned();
    let main = "from a import left\nfrom b import right\nfrom c import part\n\nif __name__ == \"__main__\":\n    left(1)\n    right(2)\n    part(3)\n";
    let root = project(
        "part-rule",
        None,
        &[
            ("a.py", a),
            ("b.py", b),
            ("c.py", c),
            ("main.py", main.to_owned()),
        ],
    );
    let text = plan(&root, &["a.py", "--all"]);
    assert_eq!(
        studying(&text),
        [
            "  studying  left (line 1) has an expression at line 2 like one in right, b.py:3 and part, c.py:3; not checked yet"
        ],
        "{text}"
    );
}

#[test]
fn configured_exclusion_does_not_claim_code_is_unused() {
    let a = "def _used():\n    return 1\n";
    let main = "from a import _used\nif __name__ == '__main__':\n    _used()\n";
    let root = project(
        "excluded-caller",
        Some("[paths]\nexclude = [\"run.py\"]\n"),
        &[("a.py", a.into()), ("run.py", main.into())],
    );
    assert!(!plan(&root, &["a.py"]).contains("looks unused"));
    let root = project(
        "broken-caller",
        None,
        &[
            ("a.py", a.into()),
            ("run.py", "from a import _used\nif (\n".into()),
        ],
    );
    assert!(!plan(&root, &["a.py"]).contains("looks unused"));
}

#[test]
fn same_line_sibling_rules_are_not_one_expression() {
    let a = "def first(o):\n    x = o.price > MIN_PRICE; y = o.quantity < MAX_QUANTITY\n    return x and y\n";
    let b = "def price(o):\n    return o.price > MIN_PRICE\n";
    let c = "def quantity(o):\n    return o.quantity < MAX_QUANTITY\n";
    let root = project(
        "sibling-rules",
        None,
        &[("a.py", a.into()), ("b.py", b.into()), ("c.py", c.into())],
    );
    let text = plan(&root, &["a.py", "--all"]);
    let lines = of_kind(&text, "has an expression");
    assert_eq!(lines.len(), 2, "{text}");
    assert!(
        lines
            .iter()
            .any(|s| s.contains("price") && !s.contains("quantity")),
        "{text}"
    );
    assert!(
        lines
            .iter()
            .any(|s| s.contains("quantity") && !s.contains("price")),
        "{text}"
    );
}

#[test]
fn a_repeat_is_attached_to_the_requested_function() {
    let a = "def first(o):\n    return o.total\n\ndef second(o):\n    return o.total > LIMIT and o.state != CLOSED\n";
    let b = "def other(o):\n    return o.total > LIMIT and o.state != CLOSED\n";
    let root = project(
        "parts-rules",
        None,
        &[("a.py", a.into()), ("b.py", b.into())],
    );
    let text = plan(&root, &["a.py#first", "a.py#second", "--all", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let files = v["files"].as_array().unwrap();
    assert!(
        !files[0]["studying"].to_string().contains("repeated_rule"),
        "{text}"
    );
    assert!(
        files[1]["studying"].to_string().contains("repeated_rule"),
        "{text}"
    );
}

#[test]
fn javascript_and_typescript_rules_are_not_mixed() {
    let root = project(
        "js-ts-rule",
        None,
        &[
            (
                "a.js",
                "function a(o) { return o.total > LIMIT && o.state != CLOSED; }\n".into(),
            ),
            (
                "b.ts",
                "function b(o) { return o.total > LIMIT && o.state != CLOSED; }\n".into(),
            ),
        ],
    );
    assert!(of_kind(&plan(&root, &["a.js"]), "has an expression").is_empty());
}

#[test]
fn each_language_gets_its_own_repeat_from_a_shared_group() {
    let body = "return o.apricotMargin > MIN_TROPICAL_MARGIN;";
    let files = [
        ("a.js", format!("function a(o) {{ {body} }}\n")),
        ("b.js", format!("function b(o) {{ {body} }}\n")),
        ("c.ts", format!("function c(o) {{ {body} }}\n")),
        ("d.ts", format!("function d(o) {{ {body} }}\n")),
    ];
    let root = project("language-groups", None, &files);
    let text = plan(&root, &["a.js", "c.ts", "--all", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    for f in v["files"].as_array().unwrap() {
        assert!(
            f["studying"].to_string().contains("repeated_rule"),
            "{text}"
        );
    }
}

#[test]
fn distinct_functions_on_one_line_are_repeat_partners() {
    let code = "function first(o) { return o.apricotMargin > MIN_TROPICAL_MARGIN; } function second(o) { return o.apricotMargin > MIN_TROPICAL_MARGIN; }\n";
    let root = project("same-line-functions", None, &[("a.js", code.into())]);
    let text = plan(&root, &["a.js", "--all"]);
    assert!(!of_kind(&text, "has an expression").is_empty(), "{text}");
}

#[test]
fn separate_same_line_functions_keep_their_own_repeated_expression() {
    let a = "function first(o) { return o.apricotMargin > MIN_TROPICAL_MARGIN; } function second(o) { return o.tropicalSales < MAX_TROPICAL_SALES && o.apricotMargin > MIN_TROPICAL_MARGIN; }\n";
    let b = "function other(o) { return o.apricotMargin > MIN_TROPICAL_MARGIN; }\n";
    let c = "function more(o) { return o.tropicalSales < MAX_TROPICAL_SALES &&\n o.apricotMargin > MIN_TROPICAL_MARGIN; }\n";
    let root = project(
        "separate-same-line",
        None,
        &[("a.js", a.into()), ("b.js", b.into()), ("c.js", c.into())],
    );
    let text = plan(&root, &["a.js", "--all"]);
    assert!(
        of_kind(&text, "has an expression")
            .iter()
            .any(|s| s.contains("second") && s.contains("more")),
        "{text}"
    );
}

#[test]
fn siblings_sharing_a_boundary_line_are_repeat_partners() {
    let code = "function first(o) {\nreturn o.apricotMargin > MIN_TROPICAL_MARGIN; } function second(o) { return o.apricotMargin > MIN_TROPICAL_MARGIN; }\n";
    let root = project("shared-boundary", None, &[("a.js", code.into())]);
    let text = plan(&root, &["a.js", "--all"]);
    assert!(!of_kind(&text, "has an expression").is_empty(), "{text}");
}

#[test]
fn named_function_does_not_include_a_same_line_sibling() {
    let a = "function first(o) { return o.apricotMargin > MIN_TROPICAL_MARGIN; } function second(o) { return o.apricotMargin; }\n";
    let b = "function other(o) { return o.apricotMargin > MIN_TROPICAL_MARGIN; }\n";
    let root = project(
        "same-line-named",
        None,
        &[("a.js", a.into()), ("b.js", b.into())],
    );
    let text = plan(&root, &["a.js#second", "--all"]);
    assert!(of_kind(&text, "has an expression").is_empty(), "{text}");
    assert!(!of_kind(&plan(&root, &["a.js#first", "--all"]), "has an expression").is_empty());
}

#[test]
fn code_of_another_language_is_no_repeat() {
    let a = "def left(order):\n    return order.total > LIMIT and order.state != CLOSED\n";
    let b = "function right(o: Order) {\n  return o.total > LIMIT && o.state != CLOSED;\n}\n";
    let c = "pub fn third(o: &Order) -> bool {\n    o.total > LIMIT && o.state != CLOSED\n}\n";
    let main = "from a import left\n\nif __name__ == \"__main__\":\n    left(1)\n";
    let root = project(
        "languages",
        None,
        &[
            ("a.py", a.to_owned()),
            ("b.ts", b.to_owned()),
            ("c.rs", c.to_owned()),
            ("main.py", main.to_owned()),
        ],
    );
    let text = plan(&root, &["a.py"]);
    assert!(of_kind(&text, "like one in").is_empty(), "{text}");
}

/// The level changes nothing else: with it on, the answer is the answer without it, plus its
/// own lines.
#[test]
fn nothing_else_changes() {
    let gates = "import os\n\n\ndef configure(a):\n    if os.environ.get(\"A\"):\n        a += 1\n    if os.environ.get(\"B\"):\n        a += 2\n    if os.environ.get(\"C\"):\n        a += 3\n    try:\n        a += 1\n    except Exception:\n        pass\n    try:\n        a += 1\n    except Exception:\n        pass\n    try:\n        a += 1\n    except Exception:\n        pass\n    return a\n\n\n";
    let files = [
        ("a.py", format!("{gates}{}", shape(0, "first"))),
        ("b.py", shape(0, "second")),
    ];
    let on = project("same-on", None, &files);
    let off = project("same-off", Some(OFF), &files);
    for args in [
        vec!["a.py"],
        vec!["a.py", "--all"],
        vec!["a.py", "--why"],
        vec!["a.py#configure", "--where"],
        vec!["a.py", "b.py"],
    ] {
        let with: String = plan(&on, &args)
            .lines()
            .filter(|l| !l.starts_with("  studying"))
            .map(|l| format!("{l}\n"))
            .collect();
        assert_eq!(with, plan(&off, &args), "{args:?}");
    }
    let mut with = json(&on, "a.py");
    assert!(with["files"][0]["studying"].is_array(), "{with}");
    with["files"][0].as_object_mut().unwrap().remove("studying");
    assert_eq!(with, json(&off, "a.py"));
}

#[test]
fn a_named_function_keeps_the_repeats_in_its_closures() {
    let a = "pub fn pick(all: &[Order]) -> Vec<&Order> {\n    all.iter()\n        .filter(|o| o.total > APRICOT_LIMIT && o.state != APRICOT_CLOSED)\n        .collect()\n}\n";
    let b = a.replace("pick", "choose");
    let root = project("named-closure", None, &[("a.rs", a.into()), ("b.rs", b)]);
    let text = plan(&root, &["a.rs#pick", "--all"]);
    assert!(!of_kind(&text, "has an expression").is_empty(), "{text}");
}

#[test]
fn a_named_method_that_nothing_uses_is_said_to_be() {
    let a = "class Box:\n    def _forgotten(self):\n        return 1\n\n    def used(self):\n        return 2\n\n\ndef main():\n    return Box().used()\n\n\nif __name__ == \"__main__\":\n    main()\n";
    let root = project("named-method", None, &[("a.py", a.into())]);
    let text = plan(&root, &["a.py#Box._forgotten", "--all"]);
    let unused = of_kind(&text, "looks unused");
    assert_eq!(unused.len(), 1, "{text}");
    assert!(unused[0].contains("_forgotten"), "{text}");
}
