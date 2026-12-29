//! `fp review --json` says what the change did to copies and dead code; the text output
//! is as before.

use std::path::Path;
use std::process::Command;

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

fn func(name: &str) -> String {
    format!("def {name}(items, limit):\n{}\n", body("a"))
}

const MAIN: &str = "def used(x):\n    return x + 1\n\nif __name__ == \"__main__\":\n    used(1)\n";

fn git(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn fp(root: &Path, args: &[&str]) -> (String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .current_dir(root)
        .arg("review")
        .args(args)
        .arg("--no-agents")
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn review_json_has_the_change_measures_and_the_text_does_not() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-change");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    let (f, p) = (func("f"), func("p"));
    std::fs::write(root.join("main.py"), format!("{MAIN}\n{f}\n{p}")).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);
    // The working tree edits `f` and pastes a third copy and a function nobody calls.
    let f2 = f.replace("total > limit", "total >= limit");
    let q = func("q");
    let never = "def never(x):\n    return x * 7 + 3\n";
    std::fs::write(
        root.join("main.py"),
        format!("{MAIN}\n{f2}\n{p}\n{q}\n{never}"),
    )
    .unwrap();
    let (json, _) = fp(&root, &["--json"]);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let m = &v["change_measures"];
    assert_eq!(m["copies_missed"], 1, "{m}");
    assert_eq!(m["copies_left_out"][0]["function"], "p", "{m}");
    assert_eq!(m["copies_left_out"][0]["path"], "main.py", "{m}");
    assert_eq!(m["clones_added"], 1, "{m}");
    assert_eq!(m["clone_pairs_added"], 2, "{m}");
    assert_eq!(m["repeats_added"], 1, "{m}");
    assert_eq!(m["repeat_places_added"][0]["function"], "q", "{m}");
    assert_eq!(m["repeat_places_added"][0]["path"], "main.py", "{m}");
    assert_eq!(m["repeats_missed"], 0, "{m}");
    assert!(m["repeat_places_left_out"].is_array(), "{m}");
    assert_eq!(m["dead"]["added"], 2, "{m}");
    // Names: the pairs with their new end, the dead definitions with their place.
    assert_eq!(m["pairs_added"].as_array().unwrap().len(), 2, "{m}");
    let new: Vec<&str> = m["pairs_added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["new"]["name"].as_str().unwrap())
        .collect();
    // The pasted copy with an exact twin first, then the edited function with the pasted one.
    assert_eq!(new, ["q", "f"], "{m}");
    let first = &m["pairs_added"][0];
    assert!(first["run"].is_u64() && first["tokens"].is_u64() && first["similarity"].is_f64());
    let dead: Vec<&str> = m["dead"]["added_defs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["name"].as_str().unwrap())
        .collect();
    assert_eq!(dead, ["q", "never"], "{m}");
    // The same change staged (the index holds what the working tree has).
    git(&root, &["add", "."]);
    let (staged, _) = fp(&root, &["--staged", "--json"]);
    let s: serde_json::Value = serde_json::from_str(&staged).unwrap();
    assert_eq!(s["change_measures"], *m);
    // Staged, with the working tree changed again: the index's bytes are the result.
    std::fs::write(root.join("main.py"), format!("{MAIN}\n{f2}\n{p}")).unwrap();
    let (staged, _) = fp(&root, &["--staged", "--json"]);
    let s: serde_json::Value = serde_json::from_str(&staged).unwrap();
    assert_eq!(s["change_measures"], *m);
    // The text says nothing of it.
    let (text, _) = fp(&root, &[]);
    assert!(
        !text.contains("change_measures") && !text.contains("clones_added"),
        "{text}"
    );
}

#[test]
fn files_the_walk_would_not_measure_and_the_commands_options_apply_to_the_change_measures() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-change-walk");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("extra")).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join("main.py"), format!("{MAIN}\n{}", func("f"))).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);
    let measures = |args: &[&str]| -> serde_json::Value {
        let (json, _) = fp(&root, args);
        serde_json::from_str::<serde_json::Value>(&json).unwrap()["change_measures"].clone()
    };
    // A machine-written file that copies `f`: not measured by the walk, so no copy added.
    let generated = format!("# Code generated by a tool. DO NOT EDIT.\n{}", func("g"));
    std::fs::write(root.join("generated.py"), &generated).unwrap();
    let m = measures(&["--json"]);
    assert_eq!(m["clone_pairs_added"], 0, "{m}");
    assert!(
        m["dead"].is_null(),
        "no file measured, no dead measure: {m}"
    );
    std::fs::remove_file(root.join("generated.py")).unwrap();
    // A copy in a directory the command excludes isn't counted; without the option it is.
    std::fs::write(root.join("extra/c.py"), func("c")).unwrap();
    let m = measures(&["--json"]);
    assert_eq!(m["clone_pairs_added"], 1, "{m}");
    let m = measures(&["--json", "--exclude", "extra/"]);
    assert_eq!(m["clone_pairs_added"], 0, "{m}");
    // Vendored code is left out unless asked for.
    std::fs::rename(root.join("extra"), root.join("vendor")).unwrap();
    let m = measures(&["--json"]);
    assert_eq!(m["clone_pairs_added"], 0, "{m}");
    let m = measures(&["--json", "--include-vendored"]);
    assert_eq!(m["clone_pairs_added"], 1, "{m}");
}

#[test]
fn a_blob_git_cannot_read_makes_the_change_measures_null_with_a_line_on_stderr() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-change-lost");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join("main.py"), format!("{MAIN}\n{}", func("f"))).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);
    let sha = Command::new("git")
        .current_dir(&root)
        .args(["rev-parse", "HEAD:main.py"])
        .output()
        .unwrap();
    let sha = String::from_utf8(sha.stdout).unwrap();
    let sha = sha.trim();
    std::fs::remove_file(root.join(".git/objects").join(&sha[..2]).join(&sha[2..])).unwrap();
    std::fs::write(
        root.join("main.py"),
        format!("{MAIN}\n{}\n# note\n", func("f")),
    )
    .unwrap();
    // Git itself can't diff it: the measures are an error, never a file that "was not there".
    let project = footprint::project::Project::load(
        std::slice::from_ref(&root),
        &footprint::project::Options {
            history: false,
            agents_db: None,
            clones: false,
            clone_tokens: true,
            splits: false,
            ..Default::default()
        },
    )
    .unwrap();
    let r = footprint::review::change_measures(
        &root,
        &footprint::review::Against::WorkingTree("HEAD".into()),
        &project,
    );
    assert!(r.is_err(), "{r:?}");
    // And the command says so on stderr and goes on (null in the JSON means absent).
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .current_dir(&root)
        .args(["review", "--json", "--no-history", "--no-agents"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(!String::from_utf8_lossy(&out.stderr).is_empty());
}

#[test]
fn a_symlink_is_no_file_so_its_target_is_not_counted_as_a_copy() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-change-link");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join("main.py"), format!("{MAIN}\n{}", func("f"))).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);
    std::os::unix::fs::symlink("main.py", root.join("b.py")).unwrap();
    let m = |args: &[&str]| -> serde_json::Value {
        let (json, _) = fp(&root, args);
        serde_json::from_str::<serde_json::Value>(&json).unwrap()["change_measures"].clone()
    };
    let w = m(&["--json"]);
    assert_eq!(w["clone_pairs_added"], 0, "{w}");
    git(&root, &["add", "."]);
    let s = m(&["--staged", "--json"]);
    assert_eq!(s["clone_pairs_added"], 0, "{s}");
}

#[test]
fn a_project_measured_without_clone_tokens_is_an_error_not_zero_changes() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-change-notokens");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join("main.py"), format!("{MAIN}\n{}", func("f"))).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);
    std::fs::write(
        root.join("main.py"),
        format!("{MAIN}\n{}\n{}", func("f"), func("p")),
    )
    .unwrap();
    let load = |clone_tokens: bool| {
        footprint::project::Project::load(
            std::slice::from_ref(&root),
            &footprint::project::Options {
                history: false,
                agents_db: None,
                clones: false,
                clone_tokens,
                splits: false,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let against = footprint::review::Against::WorkingTree("HEAD".into());
    let r = footprint::review::change_measures(&root, &against, &load(false));
    assert!(format!("{r:?}").contains("clone tokens"), "{r:?}");
    let ok = footprint::review::change_measures(&root, &against, &load(true)).unwrap();
    assert_eq!(ok.clone_pairs_added, 1);
}

#[test]
fn the_project_s_own_measure_of_a_changed_file_gives_what_measuring_it_apart_gives() {
    // Working tree: the project's measure of each changed file is used. Staged with the working
    // tree changed again: each is measured from the index's bytes. Both say the same, whatever
    // the file is (a test file, a vendored one, a symlink, an excluded one, a new one).
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-change-reuse");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("tests")).unwrap();
    std::fs::create_dir_all(root.join("vendor")).unwrap();
    std::fs::create_dir_all(root.join("skip")).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    let (f, p) = (func("f"), func("p"));
    std::fs::write(root.join("main.py"), format!("{MAIN}\n{f}\n{p}")).unwrap();
    std::fs::write(
        root.join("tests/test_main.py"),
        format!("{}\n", func("test_f")),
    )
    .unwrap();
    std::fs::write(root.join("vendor/v.py"), func("v")).unwrap();
    std::fs::write(root.join("skip/s.py"), func("s")).unwrap();
    std::os::unix::fs::symlink("main.py", root.join("link.py")).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);
    let f2 = f.replace("total > limit", "total >= limit");
    std::fs::write(
        root.join("main.py"),
        format!("{MAIN}\n{f2}\n{p}\n{}", func("q")),
    )
    .unwrap();
    std::fs::write(
        root.join("tests/test_main.py"),
        format!("{}\n{}\n", func("test_f"), func("test_g")),
    )
    .unwrap();
    std::fs::write(root.join("vendor/v.py"), func("v2")).unwrap();
    std::fs::write(root.join("skip/s.py"), func("s2")).unwrap();
    std::fs::write(root.join("new.py"), func("n")).unwrap();
    std::fs::remove_file(root.join("link.py")).unwrap();
    std::fs::write(root.join("link.py"), func("l")).unwrap();
    let measures = |args: &[&str]| -> serde_json::Value {
        let (json, _) = fp(&root, args);
        serde_json::from_str::<serde_json::Value>(&json).unwrap()["change_measures"].clone()
    };
    let working = measures(&["--json", "--exclude", "skip/"]);
    assert!(working.is_object(), "{working}");
    assert!(
        working["clone_pairs_added"].as_u64().unwrap() >= 3,
        "{working}"
    );
    git(&root, &["add", "."]);
    // The working tree changes again, so no staged file's measure can be the project's.
    for name in ["main.py", "tests/test_main.py", "new.py"] {
        let mut text = std::fs::read_to_string(root.join(name)).unwrap();
        text.push_str("\ndef late(x):\n    return x - 9\n");
        std::fs::write(root.join(name), text).unwrap();
    }
    let staged = measures(&["--staged", "--json", "--exclude", "skip/"]);
    assert_eq!(staged, working);
}

#[test]
fn the_build_key_of_a_manifest_holds_on_the_parent_side_of_a_change_without_an_extension() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-build-key");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src/migrations")).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
    write(
        "Cargo.toml",
        "[package]\nname = \"x\"\nversion = \"0.1.0\"\nedition = \"2021\"\nbuild = \"other.rs\"\n",
    );
    write("src/main.rs", "fn main() {}\n");
    write(
        "src/migrations/0001_a.rs",
        "const STEP: u32 = 1;\nconst OTHER: u32 = 2;\n",
    );
    // `build.rs` is no script of this crate; `other.rs` is: `OTHER` is used, `STEP` is dead,
    // before the change and after it.
    write("build.rs", "fn main() { let _ = \"m{s}::STEP\"; }\n");
    write("other.rs", "fn main() { let _ = \"m{s}::OTHER\"; }\n");
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);
    // The change adds a script without an extension (the parent's packaging is made apart) and
    // a used function.
    write("src/main.rs", "fn main() { helper(); }\nfn helper() {}\n");
    write("tool", "#!/usr/bin/env python3\nprint(1)\n");
    git(&root, &["add", "."]);
    let (json, _) = fp(&root, &["--staged", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let d = &v["change_measures"]["dead"];
    assert_eq!(d["added"], 0, "{d}");
    assert_eq!(d["orphaned"], 0, "{d}");
}

#[test]
fn review_json_has_a_repeated_rule_edited_in_only_some_places() {
    let rule_func = |name: &str, tag: &str, rule: &str| {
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
    };
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-change-repeats");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    let rule = "self.price * self.quantity";
    std::fs::write(
        root.join("main.py"),
        format!(
            "{}\n{}",
            rule_func("f", "a", rule),
            rule_func("g", "b", rule)
        ),
    )
    .unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);
    std::fs::write(
        root.join("main.py"),
        format!(
            "{}\n{}",
            rule_func("f", "a", "self.price + self.quantity"),
            rule_func("g", "b", rule)
        ),
    )
    .unwrap();
    let (json, _) = fp(&root, &["--json"]);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let m = &v["change_measures"];
    assert_eq!(m["repeats_added"], 0, "{m}");
    assert_eq!(m["repeats_missed"], 1, "{m}");
    assert_eq!(
        m["repeat_places_left_out"].as_array().unwrap().len(),
        1,
        "{m}"
    );
    assert_eq!(m["repeat_places_left_out"][0]["function"], "g", "{m}");
    assert_eq!(m["repeat_places_left_out"][0]["path"], "main.py", "{m}");
}

#[test]
fn a_change_to_package_json_keeps_the_parents_typescript_entry_files() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-package-json-ts");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join("package.json"), "{\"main\":\"src/index.ts\"}\n").unwrap();
    std::fs::write(
        root.join("src/index.ts"),
        "export function api() { return 1; }\nexport function other() { return 2; }\n",
    )
    .unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);
    // The change makes `other` unexported and also edits package.json.
    std::fs::write(
        root.join("src/index.ts"),
        "export function api() { return 1; }\nfunction other() { return 2; }\n",
    )
    .unwrap();
    std::fs::write(
        root.join("package.json"),
        "{\"main\":\"src/index.ts\",\"version\":\"1.0.0\"}\n",
    )
    .unwrap();
    let (json, _) = fp(&root, &["--json"]);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let d = &v["change_measures"]["dead"];
    assert_eq!(d["orphaned"], 1, "{d}");
    assert_eq!(d["orphaned_defs"][0]["name"], "other", "{d}");
    let _ = std::fs::remove_dir_all(&root);
}
