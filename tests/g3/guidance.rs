//! Triggered guidance from a project's configuration, in fp plan, fp review, the pre-commit
//! hint and the task-pickup hint.

use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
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
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A temporary project directory outside the checkout (a directory under the default target
/// directory is inside the enclosing repository, so fp would read that repository's config
/// instead of the test's), removed when dropped.
struct Temp(PathBuf);

impl std::ops::Deref for Temp {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp(name: &str) -> Temp {
    let dir = std::env::temp_dir().join(format!("fp-guidance-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Temp(dir)
}

fn fp(dir: &Path, args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn write(dir: &Path, rel: &str, text: &str) {
    let path = dir.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn fp_plan_prints_fired_guidance_blocks_in_full() {
    let root = temp("guidance-plan");
    write(
        &root,
        "footprint.toml",
        r#"[guidance]
files = ["docs/guide.md"]

[[guidance.block]]
title = "Path rule"
text = """Path guidance line one.
Second line."""
paths = ["src/app.*"]

[[guidance.block]]
title = "Always rule"
text = "Always guidance."
always = true

[[guidance.block]]
title = "Diff only"
text = "Diff guidance."
diff = "MAGIC_TOKEN"
"#,
    );
    write(
        &root,
        "docs/guide.md",
        "## Markdown rule\n<!-- trigger: {\"paths\": [\"src/app.py\"]} -->\nMarkdown guidance text.\n",
    );
    write(&root, "src/app.py", "def f():\n    return 1\n");
    write(&root, "src/other.py", "def g():\n    return 2\n");

    let (ok, out, err) = fp(&root, &["plan", "src/app.py", "--root", "."]);
    assert!(ok, "{err}");
    assert!(out.contains("FINE TO CHANGE"), "{out}");
    assert!(
        out.contains("guidance\n  Path rule\n    Path guidance line one.\n    Second line.\n"),
        "{out}"
    );
    assert!(
        out.contains("  Always rule\n    Always guidance.\n"),
        "{out}"
    );
    assert!(
        out.contains("  Markdown rule\n    Markdown guidance text.\n"),
        "{out}"
    );
    assert!(!out.contains("Diff only"), "{out}");

    let (ok, json, err) = fp(&root, &["plan", "src/app.py", "--root", ".", "--json"]);
    assert!(ok, "{err}");
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let titles: Vec<&str> = v["guidance"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles,
        ["Path rule", "Always rule", "Markdown rule"],
        "{json}"
    );
    assert!(
        v["guidance"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Second line."),
        "{json}"
    );

    // A file the path triggers don't match fires only the always block.
    let (ok, other, err) = fp(&root, &["plan", "src/other.py", "--root", "."]);
    assert!(ok, "{err}");
    assert!(
        other.contains("  Always rule\n    Always guidance.\n"),
        "{other}"
    );
    assert!(!other.contains("Path rule"), "{other}");
    assert!(!other.contains("Markdown rule"), "{other}");
}

#[test]
fn fp_review_fires_blocks_on_paths_and_diff_lines_and_hint_names_only_triggered_titles() {
    let root = temp("guidance-review");
    git(&root, &["init", "-q", "-b", "main"]);
    write(
        &root,
        "footprint.toml",
        r#"[[guidance.block]]
title = "Path rule"
text = "Path guidance."
paths = ["src/a.*"]

[[guidance.block]]
title = "Diff rule"
text = "Diff guidance."
diff = "MAGIC_TOKEN"

[[guidance.block]]
title = "Always rule"
text = "Always guidance."
always = true
"#,
    );
    write(&root, "src/a.rs", "fn g() -> i32 {\n    1\n}\n");
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);

    // A staged change to src/a.rs adding a line that matches the diff trigger.
    write(
        &root,
        "src/a.rs",
        "fn g() -> i32 {\n    // MAGIC_TOKEN\n    2\n}\n",
    );
    git(&root, &["add", "src/a.rs"]);

    let (ok, full, err) = fp(&root, &["review", "--staged"]);
    assert!(ok, "{err}");
    assert!(
        full.contains("guidance\n  Path rule\n    Path guidance.\n"),
        "{full}"
    );
    assert!(full.contains("  Diff rule\n    Diff guidance.\n"), "{full}");
    assert!(
        full.contains("  Always rule\n    Always guidance.\n"),
        "{full}"
    );

    let (ok, hint, err) = fp(&root, &["review", "--staged", "--hint"]);
    assert!(ok, "{err}");
    // The clean Rust change is still spoken for because a change-triggered block fires.
    assert!(hint.contains("COMMIT AS IS"), "{hint}");
    assert!(
        hint.contains("guidance  Path rule, Diff rule  (fp review --staged prints them in full)"),
        "{hint}"
    );
    assert!(!hint.contains("Always rule"), "{hint}");
    assert!(!hint.contains("Path guidance."), "{hint}");
    assert!(!hint.contains("Diff guidance."), "{hint}");

    // A new untracked file's lines count as added lines in the working tree review.
    git(&root, &["commit", "-q", "-m", "comment"]);
    write(&root, "notes/new.txt", "MAGIC_TOKEN\n");
    let (ok, working, err) = fp(&root, &["review"]);
    assert!(ok, "{err}");
    assert!(
        working.contains("fp review: no code files fp reads changed\n"),
        "{working}"
    );
    assert!(
        working.contains("guidance\n  Diff rule\n    Diff guidance.\n"),
        "{working}"
    );
    assert!(
        working.contains("  Always rule\n    Always guidance.\n"),
        "{working}"
    );
    assert!(!working.contains("Path rule"), "{working}");

    // In the hint, an always block alone is not change-triggered, so it stays silent when the
    // change is otherwise clean.
    write(&root, "src/b.rs", "fn h() -> i32 {\n    1\n}\n");
    git(&root, &["add", "src/b.rs"]);
    let (ok, silent, err) = fp(&root, &["review", "--staged", "--hint"]);
    assert!(ok, "{err}");
    assert_eq!(silent, "", "{silent}");
}

#[test]
fn the_pickup_hint_prints_blocks_fired_by_the_familys_files() {
    let root = temp("guidance-pickup");
    git(&root, &["init", "-q", "-b", "main"]);
    write(
        &root,
        "footprint.toml",
        r#"[[guidance.block]]
title = "Family rule"
text = "Family guidance."
paths = ["src/family.py"]

[[guidance.block]]
title = "Other rule"
text = "Other guidance."
paths = ["src/other.py"]

[[guidance.block]]
title = "Always rule"
text = "Always guidance."
always = true
"#,
    );
    write(&root, "src/other.py", "def other():\n    return 2\n");
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "chore: other"]);
    write(&root, "src/family.py", "def family():\n    return 1\n");
    git(&root, &["add", "."]);
    git(
        &root,
        &["commit", "-q", "-m", "feat: family (Part of fp-zz9.1)"],
    );
    git(&root, &["checkout", "-q", "-b", "agent/fp-zz9.2-next"]);

    let (ok, out, err) = fp(&root, &["plan", "--pickup"]);
    assert!(ok, "{err}");
    assert!(out.contains("fp: starting fp-zz9.2"), "{out}");
    assert!(
        out.contains("guidance\n  Family rule\n    Family guidance.\n"),
        "{out}"
    );
    assert!(
        out.contains("  Always rule\n    Always guidance.\n"),
        "{out}"
    );
    assert!(!out.contains("Other rule"), "{out}");
}

#[test]
fn negated_guidance_globs_leaving_the_repository_warn_and_are_skipped() {
    let root = temp("guidance-negated-escape");
    write(
        &root,
        "footprint.toml",
        r#"[[guidance.block]]
title = "Path rule"
text = "Stay in the repository."
paths = ["src/**", "!../x", "!/../x", "!./../x"]
"#,
    );
    write(&root, "src/app.py", "def f():\n    return 1\n");

    let (ok, out, err) = fp(&root, &["plan", "src/app.py", "--root", "."]);
    assert!(ok, "{err}");
    assert!(out.contains("Path rule"), "{out}");
    for glob in ["!../x", "!/../x", "!./../x"] {
        let warning = format!("paths glob \"{glob}\" is outside the repository; skipped");
        assert!(err.contains(&warning), "{err}");
    }
}

#[test]
fn bad_guidance_is_an_error_naming_the_block() {
    let root = temp("guidance-errors");
    let err_of = |toml: &str| -> String {
        write(&root, "footprint.toml", toml);
        write(&root, "a.py", "def f():\n    return 1\n");
        let (ok, _out, err) = fp(&root, &["plan", "a.py", "--root", "."]);
        assert!(!ok, "expected an error");
        err
    };
    let err = err_of("[[guidance.block]]\ntitle = \"No trigger\"\ntext = \"x\"\n");
    assert!(
        err.contains("No trigger") && err.contains("no trigger"),
        "{err}"
    );
    let err =
        err_of("[[guidance.block]]\ntitle = \"Bad pattern\"\ntext = \"x\"\ndiff = \"(unclosed\"\n");
    assert!(
        err.contains("Bad pattern") && err.contains("bad diff regex"),
        "{err}"
    );
}
