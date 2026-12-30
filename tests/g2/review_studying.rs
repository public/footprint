//! Reference-only change measures shown by review.
//! The copy fixture's function body is adapted from `tests/g4/change.rs`.
use std::path::Path;
use std::process::Command;

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn added_copy_is_reference_only_and_the_setting_turns_it_off() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-studying-copy");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    let body = "    total = 0\n    for item in items:\n        if item.kind == limit and item.size > limit:\n            total += item.size\n        else:\n            total -= helper(item, limit)\n    if total > limit:\n        raise ValueError(total)\n    for extra in items:\n        if extra.flag:\n            total = scale(total, extra)\n    return total\n";
    let old = format!("def older(items, limit):\n{body}");
    std::fs::write(dir.join("a.py"), &old).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "base"]);
    std::fs::write(
        dir.join("a.py"),
        format!("{old}\n\ndef added(items, limit):\n{body}"),
    )
    .unwrap();
    let review = || {
        let out = Command::new(env!("CARGO_BIN_EXE_fp"))
            .current_dir(&dir)
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .args(["review", "--no-agents", "--no-history"])
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    };
    let text = review();
    assert!(text.contains("for reference"), "{text}");
    assert!(
        text.contains("studying") && text.contains("added") && text.contains("older"),
        "{text}"
    );
    assert!(text.contains("not checked yet"), "{text}");
    let hint = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(&dir)
        .args(["review", "--hint", "--no-agents", "--no-history"])
        .output()
        .unwrap();
    assert!(hint.status.success());
    assert!(!String::from_utf8(hint.stdout).unwrap().contains("studying"));
    let hint_json = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(&dir)
        .args(["review", "--hint", "--json", "--no-agents", "--no-history"])
        .output()
        .unwrap();
    assert!(hint_json.status.success());
    let value: serde_json::Value = serde_json::from_slice(&hint_json.stdout).unwrap();
    assert!(
        value
            .get("change_measures")
            .is_none_or(serde_json::Value::is_null),
        "{value}"
    );
    std::fs::write(dir.join("footprint.toml"), "[studying]\nshow = false\n").unwrap();
    assert!(!review().contains("studying"));
}

#[test]
fn code_left_unused_is_shown_without_borrowing_plan_rate() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-studying-orphan");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    let main = "if __name__ == '__main__':\n    used(1)\n";
    let helper = "def helper(x):\n    return x * 2\n";
    let before = format!("{helper}\ndef used(x):\n    return helper(x) + 1\n\n{main}");
    let after = format!("{helper}\ndef used(x):\n    return x + 1\n\n{main}");
    std::fs::write(dir.join("main.py"), before).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "base"]);
    std::fs::write(dir.join("main.py"), after).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(&dir)
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args(["review", "--no-agents", "--no-history", "--all"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("helper") && text.contains("looks unused after the change; not checked yet"),
        "{text}"
    );
}

#[test]
fn deleting_a_caller_shows_a_new_orphan_without_changing_the_verdict() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-studying-delete");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("lib.py"), "def helper(x):\n    return x * 2\n").unwrap();
    std::fs::write(
        dir.join("main.py"),
        "from lib import helper\nprint(helper(1))\n",
    )
    .unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "base"]);
    std::fs::remove_file(dir.join("main.py")).unwrap();
    for extra in [&[][..], &["--all"][..]] {
        let out = Command::new(env!("CARGO_BIN_EXE_fp"))
            .current_dir(&dir)
            .args(["review", "--no-history", "--no-agents"])
            .args(extra)
            .output()
            .unwrap();
        assert!(out.status.success());
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(
            text.starts_with("fp review: no code files fp reads changed\n"),
            "{text}"
        );
        assert!(
            text.contains("for reference\n") || text.contains("for reference  ("),
            "{text}"
        );
        assert!(
            text.contains("helper at lib.py:1 looks unused after the change; not checked yet"),
            "{text}"
        );
    }
}

#[test]
fn staged_studying_does_not_use_unstaged_files() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-studying-staged");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("lib.py"), "def helper(x):\n    return x * 2\n").unwrap();
    for f in ["a.py", "b.py"] {
        std::fs::write(dir.join(f), "from lib import helper\nprint(helper(1))\n").unwrap();
    }
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "base"]);
    std::fs::write(dir.join("a.py"), "print(1)\n").unwrap();
    git(&dir, &["add", "a.py"]);
    std::fs::write(dir.join("b.py"), "print(2)\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(&dir)
        .args(["review", "--staged", "--all", "--no-history", "--no-agents"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!text.contains("looks unused after the change"), "{text}");

    // The index may be incomplete even when the worktree parses cleanly.
    std::fs::write(dir.join("b.py"), "def broken(:\n").unwrap();
    git(&dir, &["add", "b.py"]);
    std::fs::write(dir.join("b.py"), "print(2)\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(&dir)
        .args(["review", "--staged", "--all", "--no-history", "--no-agents"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!text.contains("looks unused after the change"), "{text}");
}

#[test]
fn a_left_out_copy_names_current_lines() {
    let body = "    total = 0\n    for item in items:\n        if item.kind == limit and item.size > limit:\n            total += item.size\n        else:\n            total -= helper(item, limit)\n    if total > limit:\n        raise ValueError(total)\n    for extra in items:\n        if extra.flag:\n            total = scale(total, extra)\n    return total\n";
    let a = format!("def older(items, limit):\n{body}");
    let b = format!("def added(items, limit):\n{body}");
    let changed_a = format!("{}{a}", "\n".repeat(20));
    let changed_b = format!(
        "{}{}",
        "\n".repeat(10),
        b.replace("if total > limit:", "if total > limit + 1:")
    );
    let text = reviewed(
        "shifted",
        &[("a.py", &a), ("b.py", &b)],
        &[("a.py", &changed_a), ("b.py", &changed_b)],
    );
    assert!(
        text.lines()
            .any(|l| l.contains("studying") && l.contains("a.py:21") && l.contains("b.py:11")),
        "{text}"
    );
}

/// What `fp review --all` says of `after`, committed over `before`.
fn reviewed(name: &str, before: &[(&str, &str)], after: &[(&str, &str)]) -> String {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("review-studying-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    for (path, text) in before {
        std::fs::write(dir.join(path), text).unwrap();
    }
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "base"]);
    for (path, text) in after {
        std::fs::write(dir.join(path), text).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(&dir)
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args(["review", "--no-agents", "--no-history", "--all"])
        .output()
        .unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn a_short_existing_function_is_not_described_as_a_new_copy() {
    let body = "    total = 0\n    for item in items:\n        if item.kind == limit and item.size > limit:\n            total += item.size\n        else:\n            total -= helper(item, limit)\n    if total > limit:\n        raise ValueError(total)\n    for extra in items:\n        if extra.flag:\n            total = scale(total, extra)\n    return total\n";
    let old = format!("def older(items, limit):\n{body}");
    let new = format!("def existing(items, limit):\n{body}");
    let text = reviewed(
        "short-existing",
        &[
            ("a.py", &old),
            ("b.py", "def existing(items, limit):\n    return 0\n"),
        ],
        &[("b.py", &new)],
    );
    assert!(
        !text.lines().any(|l| l.contains("studying")
            && l.contains("existing")
            && l.contains("repeats older")),
        "{text}"
    );
}

#[test]
fn a_copy_added_in_a_nested_function_is_shown() {
    let body = "    total = 0\n    for item in items:\n        if item.kind == limit and item.size > limit:\n            total += item.size\n        else:\n            total -= helper(item, limit)\n    if total > limit:\n        raise ValueError(total)\n    for extra in items:\n        if extra.flag:\n            total = scale(total, extra)\n    return total\n";
    let old = format!("def older(items, limit):\n{body}");
    let inner: String = body.lines().map(|l| format!("    {l}\n")).collect();
    let new = format!("def outer():\n    def inner(items, limit):\n{inner}    return inner\n");
    let text = reviewed(
        "nested",
        &[("a.py", &old)],
        &[("a.py", &old), ("b.py", &new)],
    );
    assert!(
        text.lines()
            .any(|l| l.contains("studying") && l.contains("inner") && l.contains("older")),
        "{text}"
    );
}

#[test]
fn a_repeated_rule_added_in_a_closure_is_shown() {
    let old = "pub fn choose(all: &[Order]) -> Vec<&Order> {\n    all.iter()\n        .filter(|o| o.total > APRICOT_LIMIT && o.state != APRICOT_CLOSED)\n        .collect()\n}\n";
    let new = old.replace("choose", "pick");
    let text = reviewed("closure", &[("a.rs", old)], &[("b.rs", &new)]);
    assert!(
        text.lines().any(|l| l.contains("studying")
            && l.contains("pick.<anonymous> at b.rs:3 adds a repeated rule, like one in choose.<anonymous>, a.rs:3;")),
        "{text}"
    );
}

#[test]
fn a_repeated_rule_left_unchanged_names_where_it_was_edited() {
    let rule = |name: &str| {
        format!(
            "pub fn {name}(all: &[Order]) -> Vec<&Order> {{\n    all.iter()\n        .filter(|o| o.total > APRICOT_LIMIT && o.state != APRICOT_CLOSED)\n        .collect()\n}}\n"
        )
    };
    let edited = rule("pick").replace("o.total > APRICOT_LIMIT", "o.total >= APRICOT_LIMIT");
    let text = reviewed(
        "left-rule",
        &[("a.rs", &rule("choose")), ("b.rs", &rule("pick"))],
        &[("b.rs", &edited)],
    );
    assert!(
        text.lines().any(|l| l.contains("studying")
            && l.contains(
                "choose.<anonymous> at a.rs:3 has a repeated rule left unchanged, edited in pick.<anonymous>, b.rs:3;"
            )),
        "{text}"
    );
}

#[test]
fn repeated_rules_are_not_compared_across_languages() {
    let old = "export function choose(o) { return o.apricot_total > APRICOT_LIMIT && o.apricot_state != APRICOT_CLOSED; }\n";
    let new = old.replace("choose", "pick");
    let text = reviewed("mixed-rule", &[("a.js", old)], &[("b.ts", &new)]);
    assert!(
        !text
            .lines()
            .any(|l| l.contains("studying") && l.contains("repeated rule")),
        "{text}"
    );
}

#[test]
fn allowed_dead_code_is_not_shown_as_unused() {
    let before = "#[allow(dead_code)]\nfn helper() -> i32 { 1 }\nfn main() { println!(\"{}\", helper()); }\n";
    let after = before.replace("println!(\"{}\", helper());", "println!(\"done\");");
    let text = reviewed("allowed-dead", &[("a.rs", before)], &[("a.rs", &after)]);
    assert!(
        !text
            .lines()
            .any(|l| l.contains("studying") && l.contains("helper") && l.contains("unused")),
        "{text}"
    );
}

#[test]
fn a_method_left_unused_is_shown() {
    let main =
        "\n\ndef main():\n    return Box().used()\n\n\nif __name__ == \"__main__\":\n    main()\n";
    let class = "class Box:\n    def _forgotten(self):\n        return 1\n\n    def used(self):\n        return ";
    let before = format!("{class}self._forgotten(){main}");
    let after = format!("{class}2{main}");
    let text = reviewed("method", &[("a.py", &before)], &[("a.py", &after)]);
    assert!(
        text.lines()
            .any(|l| l.contains("studying") && l.contains("_forgotten") && l.contains("unused")),
        "{text}"
    );
}
