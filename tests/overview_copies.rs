//! The overview names the groups of advised copies whose files change most (fp-gnk), only with
//! `[copies] advice = true` and a git history; it never takes a place from a finding.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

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

fn shape(k: usize, name: &str) -> String {
    let mut s = format!("def {name}(items, a, b, n, path):\n    r = 0\n");
    for t in ORDERS[k] {
        s.push_str(TEMPLATES[t]);
    }
    s.push_str("    return r\n\n\n");
    s
}

/// One commit time for every commit of this test process: two repositories made one after the
/// other have the same ages, whichever side of a second the clock is on. Taken from the clock
/// now (not a fixed old date), so no history window cuts the commits off.
fn commit_date() -> &'static str {
    static DATE: OnceLock<String> = OnceLock::new();
    DATE.get_or_init(|| {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        format!("@{now} +0000")
    })
}

fn git(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(root)
        .env("GIT_AUTHOR_DATE", commit_date())
        .env("GIT_COMMITTER_DATE", commit_date())
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t.invalid")
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A repository with `files`, then one more commit for each entry of `touches` (a file name).
fn project(name: &str, toml: Option<&str>, files: &[(&str, String)], touches: &[&str]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("overview-copies")
        .join(name)
        .join("proj");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    for (path, text) in files {
        let p = root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    if let Some(t) = toml {
        std::fs::write(root.join("footprint.toml"), t).unwrap();
    }
    git(&root, &["init", "-q"]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "start"]);
    for (i, f) in touches.iter().enumerate() {
        let p = root.join(f);
        let mut text = std::fs::read_to_string(&p).unwrap();
        text.push_str(&format!("# change {i}\n"));
        std::fs::write(&p, text).unwrap();
        git(&root, &["commit", "-q", "-am", &format!("change {f} {i}")]);
    }
    root
}

fn overview(root: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(root.parent().unwrap())
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args(["--no-agents"])
        .args(args)
        .arg(root)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).replace(root.to_str().unwrap(), "ROOT")
}

const ON: &str = "[copies]\nadvice = true\n";

/// Column padding follows the length of the project's path: collapse it.
fn norm(text: &str) -> String {
    text.lines()
        .map(|l| {
            let lead = l.len() - l.trim_start().len();
            format!(
                "{}{}",
                &l[..lead],
                l.split_whitespace().collect::<Vec<_>>().join(" ")
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn section(text: &str) -> Vec<&str> {
    let mut it = text
        .lines()
        .skip_while(|l| !(l.starts_with("Copies ") && l.contains("[fact")));
    let mut out = Vec::new();
    if let Some(h) = it.next() {
        out.push(h);
    }
    out.extend(it.take_while(|l| l.starts_with("  ")));
    out
}

fn pairs(n: usize) -> Vec<(String, String)> {
    (0..n)
        .map(|k| (format!("a{k}.py"), format!("b{k}.py")))
        .collect()
}

fn files_for(n: usize) -> Vec<(&'static str, String)> {
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let mut v = Vec::new();
    for (k, (a, b)) in pairs(n).into_iter().enumerate() {
        v.push((leak(a), shape(k, &format!("first{k}"))));
        v.push((leak(b), shape(k, &format!("second{k}"))));
    }
    v
}

#[test]
fn no_copy_no_section() {
    let root = project("none", Some(ON), &[("a.py", shape(0, "only"))], &[]);
    assert!(!overview(&root, &[]).contains("Copies"));
}

#[test]
fn some_groups_in_order_of_changes_with_the_files_counted_once() {
    // a0 changed 1+3 = 4 times, b0 once: 5 together; a1/b1 once each: 2.
    let root = project(
        "some",
        Some(ON),
        &files_for(2),
        &["a0.py", "a0.py", "a0.py"],
    );
    let text = overview(&root, &[]);
    let s = section(&text);
    assert_eq!(s.len(), 3, "{text}");
    assert_eq!(
        s[1],
        "  2 functions in 2 files are near copies; 5 changes to their files: a0.py:1 first0, b0.py:1 second0; check whether a change to one belongs in the other"
    );
    assert!(
        s[2].contains("a1.py:1 first1") && s[2].contains("2 changes to their files"),
        "{text}"
    );
}

#[test]
fn a_group_in_one_file_counts_the_file_once_and_says_one_file() {
    let both = format!("{}{}", shape(0, "first"), shape(0, "second"));
    let root = project("onefile", Some(ON), &[("a.py", both)], &["a.py", "a.py"]);
    let text = overview(&root, &[]);
    let s = section(&text);
    assert_eq!(s.len(), 2, "{text}");
    assert!(
        s[1].starts_with(
            "  2 functions in 1 file are near copies; 3 changes to their files: a.py:1 first, a.py:"
        ),
        "{text}"
    );
}

#[test]
fn more_than_three_groups_name_three_and_count_the_rest() {
    let root = project(
        "many",
        Some(ON),
        &files_for(4),
        &["a0.py", "a1.py", "a1.py", "a2.py", "a2.py", "a2.py"],
    );
    let text = overview(&root, &[]);
    let s = section(&text);
    assert_eq!(s.len(), 5, "{text}");
    assert!(
        s[1].contains("a2.py:1") && s[2].contains("a1.py:1") && s[3].contains("a0.py:1"),
        "{text}"
    );
    assert_eq!(
        s[4],
        "  … 1 more group (fp plan FILE names the copies of what you change)"
    );
}

#[test]
fn off_and_unset_print_what_the_overview_printed_before() {
    let files = files_for(2);
    let unset = overview(&project("t-unset", None, &files, &["a0.py"]), &[]);
    let off = overview(
        &project(
            "t-off",
            Some("[copies]\nadvice = false\n"),
            &files,
            &["a0.py"],
        ),
        &[],
    );
    let on = overview(&project("t-on", Some(ON), &files, &["a0.py"]), &[]);
    assert_eq!(norm(&unset), norm(&off));
    assert!(!unset.contains("Copies"));
    // With it on, the same text plus the section, and nothing else moved.
    let on_n = norm(&on);
    let sec = section(&on_n);
    let rest: Vec<&str> = on_n
        .lines()
        .filter(|l| !sec.contains(l) && !l.is_empty())
        .collect();
    let unset_n = norm(&unset);
    let base: Vec<&str> = unset_n.lines().filter(|l| !l.is_empty()).collect();
    assert_eq!(base, rest);
    let json_unset = overview(&project("j-unset", None, &files, &["a0.py"]), &["--json"]);
    let json_on = overview(&project("j-on", Some(ON), &files, &["a0.py"]), &["--json"]);
    assert_eq!(
        json_unset.replace("j-unset", "J"),
        json_on.replace("j-on", "J")
    );
}

#[test]
fn without_history_there_is_no_section() {
    let root = project("nohist", Some(ON), &files_for(1), &["a0.py"]);
    assert!(!overview(&root, &["--no-history"]).contains("Copies"));
    assert!(overview(&root, &[]).contains("Copies  [fact"));
}

#[test]
fn a_skipped_directory_leaves_the_group_out_and_top_does_not_move_it() {
    let files = vec![
        ("src/a.py", shape(0, "first")),
        ("examples/b.py", shape(0, "second")),
        ("c.py", shape(1, "third")),
        ("d.py", shape(1, "fourth")),
    ];
    let root = project("skip", Some(ON), &files, &["c.py"]);
    let text = overview(&root, &["--top", "1"]);
    let s = section(&text);
    assert_eq!(s.len(), 2, "{text}");
    assert!(
        s[1].contains("c.py:1 third") && !s.join("\n").contains("examples/b.py"),
        "{text}"
    );
}

#[test]
fn a_group_of_four_names_three_places_and_counts_the_rest() {
    let files: Vec<(&str, String)> = vec![
        ("a.py", shape(0, "one")),
        ("b.py", shape(0, "two")),
        ("c.py", shape(0, "three")),
        ("d.py", shape(0, "four")),
    ];
    let root = project("four", Some(ON), &files, &[]);
    let text = overview(&root, &[]);
    let s = section(&text);
    assert_eq!(s.len(), 2, "{text}");
    assert!(
        s[1].starts_with("  4 functions in 4 files are near copies (each of at least one other); 4 changes to their files: a.py:1 one, b.py:1 two, c.py:1 three and 1 more; check whether a change to one belongs in the others"),
        "{text}"
    );
}

#[test]
fn the_most_changed_group_comes_first_not_the_largest() {
    // Three functions with 3 changes in all, and a pair with 3 + 1 + 1 = 5.
    let files: Vec<(&str, String)> = vec![
        ("big1.py", shape(0, "one")),
        ("big2.py", shape(0, "two")),
        ("big3.py", shape(0, "three")),
        ("hot1.py", shape(1, "hot_a")),
        ("hot2.py", shape(1, "hot_b")),
    ];
    let root = project("order", Some(ON), &files, &["hot1.py", "hot1.py"]);
    let text = overview(&root, &[]);
    let s = section(&text);
    assert_eq!(s.len(), 3, "{text}");
    assert!(
        s[1].contains("hot1.py:1 hot_a") && s[1].contains("4 changes"),
        "{text}"
    );
    assert!(s[2].contains("big1.py:1 one"), "{text}");
}

#[test]
fn a_group_whose_files_never_changed_is_not_named() {
    let root = project("untracked", Some(ON), &files_for(1), &[]);
    // A second pair that was never committed: no history to order it by.
    std::fs::write(root.join("x.py"), shape(2, "x_one")).unwrap();
    std::fs::write(root.join("y.py"), shape(2, "x_two")).unwrap();
    let text = overview(&root, &[]);
    let s = section(&text);
    assert_eq!(s.len(), 2, "{text}");
    assert!(!s.join("\n").contains("x.py"), "{text}");
}

/// `outer` holds a closure `inner` of shape `k` and little else.
fn wrapped(k: usize, outer: &str, inner: &str) -> String {
    let body: String = shape(k, inner)
        .trim_end()
        .lines()
        .map(|l| format!("    {l}\n"))
        .collect();
    format!("def {outer}(items, a, b, n, path):\n{body}    return {inner}\n\n\n")
}

#[test]
fn a_closure_and_its_function_are_one_place_in_a_group() {
    let files: Vec<(&str, String)> = vec![
        ("a.py", wrapped(0, "outer_a", "inner_a")),
        ("b.py", wrapped(0, "outer_b", "inner_b")),
    ];
    let root = project("closure", Some(ON), &files, &[]);
    let text = overview(&root, &[]);
    let s = section(&text);
    assert_eq!(s.len(), 2, "{text}");
    assert!(
        s[1].starts_with("  2 functions in 2 files are near copies"),
        "{text}"
    );
    assert!(
        s[1].contains("outer_a") && s[1].contains("outer_b"),
        "{text}"
    );
    assert!(!s[1].contains("inner"), "{text}");
}

#[test]
fn a_function_and_its_closure_in_two_groups_make_one_group_naming_the_outer() {
    // outer_a ~ outer_b, and the closures inner_a, inner_b ~ y: one group of three places.
    let files: Vec<(&str, String)> = vec![
        ("a.py", wrapped(0, "outer_a", "inner_a")),
        ("b.py", wrapped(0, "outer_b", "inner_b")),
        ("c.py", shape(0, "y")),
    ];
    let root = project("nested-groups", Some(ON), &files, &[]);
    let text = overview(&root, &[]);
    let s = section(&text);
    assert_eq!(s.len(), 2, "{text}");
    assert!(
        s[1].starts_with("  3 functions in 3 files are near copies"),
        "{text}"
    );
    assert!(!s[1].contains("inner"), "{text}");
    assert!(
        s[1].contains("outer_a") && s[1].contains("c.py:1 y"),
        "{text}"
    );
}

#[test]
fn a_bad_skip_glob_fails_the_overview_only_with_the_advice_on() {
    let on = project(
        "bad-glob-on",
        Some("[copies]\nadvice = true\nskip = [\"[abc\"]\n"),
        &files_for(1),
        &[],
    );
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(on.parent().unwrap())
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args(["--no-agents"])
        .arg(&on)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("[copies] skip") && err.contains("[abc"),
        "{err}"
    );
    // Off: nothing reads the globs, the overview runs as before.
    let off = project(
        "bad-glob-off",
        Some("[copies]\nskip = [\"[abc\"]\n"),
        &files_for(1),
        &[],
    );
    let text = overview(&off, &[]);
    assert!(!text.contains("Copies"), "{text}");
}
