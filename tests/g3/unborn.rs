//! Reviews before the repository's first commit.
use std::path::PathBuf;
use std::process::{Command, Output};

struct Repo(PathBuf);
impl Repo {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("fp-unborn-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(
            Command::new("git")
                .args(["init", "-q"])
                .current_dir(&dir)
                .status()
                .unwrap()
                .success()
        );
        std::fs::write(dir.join("a.py"), "def a():\n    return 1\n").unwrap();
        std::fs::write(dir.join("b.py"), "def b():\n    return 2\n").unwrap();
        assert!(
            Command::new("git")
                .args(["add", "a.py", "b.py"])
                .current_dir(&dir)
                .status()
                .unwrap()
                .success()
        );
        Self(dir)
    }
    fn fp(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_fp"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap()
    }
}
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn staged_review_includes_all_initial_files_and_json() {
    let repo = Repo::new("staged");
    let text = repo.fp(&["review", "--staged"]);
    assert!(text.status.success());
    assert!(
        text.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&text.stderr)
    );
    let out = String::from_utf8_lossy(&text.stdout);
    assert!(out.contains("2 code files"), "{out}");
    assert!(
        out.contains("history unavailable: this branch has no commits yet"),
        "{out}"
    );
    let json = repo.fp(&["review", "--staged", "--json"]);
    assert!(json.status.success());
    assert!(
        json.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&json.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    let names = value["files"].as_array().unwrap();
    assert_eq!(names.len(), 2, "{value}");
    assert_eq!(value["code_files"], 2);
    assert!(value["missing_partners"].is_null(), "{value}");
    let hint = repo.fp(&["review", "--staged", "--hint"]);
    assert!(hint.status.success());
    assert!(hint.stderr.is_empty());
}

#[test]
fn broken_head_is_not_treated_as_an_unborn_branch() {
    let repo = Repo::new("broken");
    let head = std::fs::read_to_string(repo.0.join(".git/HEAD")).unwrap();
    let name = head.trim().strip_prefix("ref: ").unwrap();
    let target = repo.0.join(".git").join(name);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(target, "not-a-valid-object-id\n").unwrap();
    let out = repo.fp(&["review", "--staged"]);
    assert!(out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("git "), "{err}");
    assert!(err.contains("invalid or unreadable"), "{err}");
    assert!(!err.contains("no commits yet"), "{err}");
}

#[test]
fn unmerged_index_without_a_commit_has_a_plain_error() {
    use std::io::Write;
    use std::process::Stdio;
    let repo = Repo::new("conflict");
    let out = Command::new("git")
        .current_dir(&repo.0)
        .args(["hash-object", "-w", "a.py"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let hash = String::from_utf8(out.stdout).unwrap();
    let mut update = Command::new("git")
        .current_dir(&repo.0)
        .args(["update-index", "--index-info"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    write!(
        update.stdin.take().unwrap(),
        "0 {}\ta.py\n100644 {} 1\ta.py\n100644 {} 2\ta.py\n100644 {} 3\ta.py\n",
        "0".repeat(hash.trim().len()),
        hash.trim(),
        hash.trim(),
        hash.trim()
    )
    .unwrap();
    assert!(update.wait().unwrap().success());
    let out = repo.fp(&["review", "--staged"]);
    assert!(out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("unresolved conflicts"), "{err}");
    assert!(!err.contains("fatal:"), "{err}");
}

#[test]
fn missing_head_object_is_a_git_error_even_without_history() {
    for detached in [false, true] {
        let repo = Repo::new(if detached {
            "missing-detached"
        } else {
            "missing-ref"
        });
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .current_dir(&repo.0)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.org",
            "commit",
            "-qm",
            "initial",
        ]);
        std::fs::write(repo.0.join("new.py"), "x = 1\n").unwrap();
        git(&["add", "new.py"]);
        let head = std::fs::read_to_string(repo.0.join(".git/HEAD")).unwrap();
        let target = if detached {
            repo.0.join(".git/HEAD")
        } else {
            repo.0
                .join(".git")
                .join(head.trim().strip_prefix("ref: ").unwrap())
        };
        std::fs::write(target, "1111111111111111111111111111111111111111\n").unwrap();
        for args in [
            &["review", "--staged", "--no-history"][..],
            &["review", "--staged", "--no-history", "--json"][..],
        ] {
            let out = repo.fp(args);
            assert!(out.status.success());
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.contains("git ") && err.contains("HEAD"), "{err}");
            assert!(
                out.stdout.is_empty(),
                "{}",
                String::from_utf8_lossy(&out.stdout)
            );
        }
    }
}

#[test]
fn working_review_explains_no_commit_and_hint_is_quiet() {
    let repo = Repo::new("working");
    for args in [&["review"][..], &["review", "--json"][..]] {
        let out = repo.fp(args);
        assert!(out.status.success());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("no commits yet"), "{err}");
        assert!(!err.contains("fatal:"), "{err}");
    }
    let hint = repo.fp(&["review", "--hint"]);
    assert!(hint.status.success());
    assert!(hint.stderr.is_empty());
}
