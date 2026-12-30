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
fn overview_and_plan_measure_code_without_branch_history() {
    let repo = Repo::new("overview-plan");
    for args in [&["--no-agents"][..], &["plan", "a.py", "--no-agents"][..]] {
        let out = repo.fp(args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("this branch has no commits yet"), "{text}");
        assert!(
            text.contains(if args[0] == "plan" { "a.py" } else { "Overall" }),
            "{text}"
        );
    }
    let out = repo.fp(&["--no-agents", "--json"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        value["measured"]["commits"],
        serde_json::Value::Null,
        "{value}"
    );
    assert_eq!(value["history"], serde_json::Value::Null, "{value}");
    assert_eq!(value["files"].as_array().unwrap().len(), 2, "{value}");
    let out = repo.fp(&["plan", "a.py", "--no-agents", "--json"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        value["files"][0]["partners"],
        serde_json::Value::Null,
        "{value}"
    );
    assert_eq!(value["with_partners"], serde_json::Value::Null, "{value}");
}

#[test]
fn orphan_branch_does_not_use_other_branches_history() {
    let repo = Repo::new("orphan-overview");
    for args in [
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.org",
            "commit",
            "-qm",
            "initial",
        ][..],
        &["checkout", "--orphan", "fresh"][..],
    ] {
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
    }
    let out = repo.fp(&["--no-agents", "--json"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        value["measured"]["commits"],
        serde_json::Value::Null,
        "{value}"
    );
    assert_eq!(value["history"], serde_json::Value::Null, "{value}");
    let out = repo.fp(&["plan", "a.py", "--no-agents"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("this branch has no commits yet"));
}

fn check_history_kind(kind: &str) {
    let repo = Repo::new(kind);
    for args in [
        &["check", "--findings", kind][..],
        &["check", "--findings", kind, "--json"][..],
    ] {
        let out = repo.fp(args);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert!(String::from_utf8_lossy(&out.stderr).contains("this branch has no commits yet"));
        assert!(!String::from_utf8_lossy(&out.stdout).contains("no findings of those kinds"));
    }
    let out = repo.fp(&["check", "--max-cognitive", "0"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn check_churn_needs_history() {
    check_history_kind("churn");
}

#[test]
fn check_all_needs_history() {
    check_history_kind("all");
}

#[test]
fn couple_does_not_report_a_score_without_current_branch_history() {
    let repo = Repo::new("couple-orphan");
    for args in [
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.org",
            "commit",
            "-qm",
            "initial",
        ][..],
        &["branch", "one"][..],
        &["branch", "two"][..],
        &["checkout", "--orphan", "fresh"][..],
    ] {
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
    }
    for args in [
        &["couple", "one", "two"][..],
        &["couple", "one", "two", "--json"][..],
    ] {
        let out = repo.fp(args);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert!(String::from_utf8_lossy(&out.stderr).contains("this branch has no commits yet"));
    }
}

#[test]
fn show_requires_history_unless_it_was_disabled() {
    let repo = Repo::new("show-unborn");
    let out = repo.fp(&["show", "a.py"]);
    assert_eq!(
        out.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("this branch has no commits yet"));
    let out = repo.fp(&["show", "a.py", "--no-history"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn no_calibration_advice_before_first_commit() {
    let repo = Repo::new("no-calibration");
    for args in [
        &["plan", "a.py"][..],
        &["plan", "a.py", "--no-history"][..],
        &["review", "--staged"][..],
    ] {
        let out = repo.fp(args);
        assert!(out.status.success());
        let text = String::from_utf8_lossy(&out.stdout);
        let label = if args[0] == "plan" {
            "unvouched"
        } else {
            "not vouched for"
        };
        assert!(text.contains(label), "{args:?}: {text}");
        assert!(!text.contains("run fp calibrate"), "{args:?}: {text}");
    }
}

fn calibration_on_unborn_branch_is_not_called_stale(command: &[&str], name: &str) {
    let repo = Repo::new(name);
    let calibration = serde_json::json!({
        "fp": "0.1.0", "head": "1111111111111111111111111111111111111111",
        "from": "2026-01-01", "to": "2026-01-02", "changes": 30,
        "later_fixed": 1, "findings": []
    });
    std::fs::write(
        repo.0.join("footprint.calibration.json"),
        calibration.to_string(),
    )
    .unwrap();
    let text = repo.fp(command);
    assert!(
        text.status.success(),
        "{}",
        String::from_utf8_lossy(&text.stderr)
    );
    let output = String::from_utf8_lossy(&text.stdout);
    assert!(!output.contains("run fp calibrate"), "{output}");
    let mut json_command = command.to_vec();
    json_command.push("--json");
    let json = repo.fp(&json_command);
    assert!(
        json.status.success(),
        "{}",
        String::from_utf8_lossy(&json.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(
        value.get("stale_calibration"),
        Some(&serde_json::Value::Null),
        "{value}"
    );
}

#[test]
fn plan_does_not_report_calibration_as_stale_before_first_commit() {
    calibration_on_unborn_branch_is_not_called_stale(&["plan", "a.py"], "plan-calibration");
    calibration_on_unborn_branch_is_not_called_stale(
        &["plan", "a.py", "--no-history"],
        "plan-calibration-no-history",
    );
}

#[test]
fn review_does_not_report_calibration_as_stale_before_first_commit() {
    calibration_on_unborn_branch_is_not_called_stale(&["review", "--staged"], "review-calibration");
    calibration_on_unborn_branch_is_not_called_stale(
        &["review", "--staged", "--no-history"],
        "review-calibration-no-history",
    );
}

#[test]
fn overview_names_history_left_out_by_request() {
    for committed in [false, true] {
        let repo = Repo::new(if committed {
            "no-history-committed"
        } else {
            "no-history-unborn"
        });
        if committed {
            let out = Command::new("git")
                .current_dir(&repo.0)
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.org",
                    "commit",
                    "-qm",
                    "initial",
                ])
                .output()
                .unwrap();
            assert!(out.status.success());
        }
        let out = repo.fp(&["--no-history", "--no-agents"]);
        assert!(out.status.success());
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("git history (left out on request)"), "{text}");
        assert!(!text.contains("not a git repository"), "{text}");
    }
}

#[test]
fn committed_overview_and_plan_do_not_add_a_git_start() {
    let repo = Repo::new("git-starts");
    let commit = Command::new("git")
        .current_dir(&repo.0)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.org",
            "commit",
            "-qm",
            "initial",
        ])
        .output()
        .unwrap();
    assert!(commit.status.success());
    let real_git = String::from_utf8(
        Command::new("sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let bin = repo.0.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    crate::runnable_helper::executable(
        &bin.join("git"),
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$FP_GIT_LOG\"\nexec \"{}\" \"$@\"\n",
            real_git.trim()
        ),
    );
    let log = repo.0.join("git.log");
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    for (args, limit) in [
        (&["--no-agents"][..], 2),
        (&["plan", "a.py", "--no-agents"][..], 3),
    ] {
        let _ = std::fs::remove_file(&log);
        let out = Command::new(env!("CARGO_BIN_EXE_fp"))
            .current_dir(&repo.0)
            .env("FP_CACHE_DIR", "off")
            .env("XDG_DATA_HOME", &repo.0)
            .env("FP_GIT_LOG", &log)
            .env("PATH", &path)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let starts = std::fs::read_to_string(&log).unwrap();
        assert!(starts.lines().count() <= limit, "{args:?}: {starts}");
    }
}

#[test]
fn unrelated_git_log_failure_is_not_hidden_by_an_unborn_branch() {
    let repo = Repo::new("git-failure");
    let real_git = String::from_utf8(
        Command::new("sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let bin = repo.0.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    crate::runnable_helper::executable(
        &bin.join("git"),
        format!(
            "#!/bin/sh\ncase \" $* \" in *' log '*) echo 'fatal: simulated log failure' >&2; exit 128;; esac\nexec \"{}\" \"$@\"\n",
            real_git.trim()
        ),
    );
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(&repo.0)
        .env("FP_CACHE_DIR", "off")
        .env("PATH", &path)
        .arg("--no-agents")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("simulated log failure"));
}

// A guard for the existing failure on a corrupt ref, not a red test for this change.
#[test]
fn overview_and_plan_do_not_hide_a_broken_head() {
    let repo = Repo::new("overview-broken");
    let head = std::fs::read_to_string(repo.0.join(".git/HEAD")).unwrap();
    let target = repo
        .0
        .join(".git")
        .join(head.trim().strip_prefix("ref: ").unwrap());
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(target, "not-a-valid-object-id\n").unwrap();
    for args in [&["--no-agents"][..], &["plan", "a.py", "--no-agents"][..]] {
        let out = repo.fp(args);
        assert!(
            !out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("git "), "{err}");
        assert!(!err.contains("no commits yet"), "{err}");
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
