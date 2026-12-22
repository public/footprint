//! Control characters from repository text are escaped in fp's text output, and JSON output
//! passes through unchanged.

use std::io::Write;
use std::path::Path;
use std::process::Command;

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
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
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

fn fixture(name: &str) -> (std::path::PathBuf, &'static str) {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    let file = "bad\x1b[31m.py";
    std::fs::write(root.join(file), "def f():\n    return 1\n").unwrap();
    git(&root, &["add", "."]);
    git(
        &root,
        &["commit", "-q", "-m", "feat(bad\x1b[32m): add file"],
    );
    (root, file)
}

#[test]
fn text_output_escapes_control_characters_from_repository_names_and_messages() {
    let (root, file) = fixture("sanitize-text");
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .current_dir(&root)
        .args(["show", file])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("bad\\x1b[31m.py"), "{said}");
    assert!(!said.contains('\x1b'), "{said:?}");

    // The plan/text renderer shares the same writer.
    std::fs::write(
        root.join(file),
        "def f():\n    try:\n        return 1\n    except Exception:\n        pass\n",
    )
    .unwrap();
    let plan = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .current_dir(&root)
        .args(["plan", file])
        .output()
        .unwrap();
    assert!(plan.status.success());
    let said = String::from_utf8_lossy(&plan.stdout);
    assert!(said.contains("bad\\x1b[31m.py"), "{said}");
    assert!(!said.contains('\x1b'), "{said:?}");
}

/// No text renderer prints commit messages today (they appear only as parsed fields in
/// `fp mine git`'s JSON, checked below); the shared writer's unit test covers a commit subject
/// string directly. Errors on stderr go through the same escaping.
#[test]
fn stderr_escapes_control_characters_from_paths() {
    let (root, _) = fixture("sanitize-stderr");
    let missing = "missing\x1b[31m.py";
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .current_dir(&root)
        .args(["show", missing])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("missing\\x1b[31m.py"), "{err}");
    assert!(!err.contains('\x1b'), "{err:?}");
}

#[test]
fn json_output_is_byte_identical_through_the_escaping_writer() {
    let (root, file) = fixture("sanitize-json");
    // fp --json compared with the same report serialized directly, without the wrapper.
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args(["--json", "--no-history", "--no-agents"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(out.status.success());
    let project = footprint::project::Project::load(
        std::slice::from_ref(&root),
        &footprint::project::Options {
            history: false,
            agents_db: None,
            ..footprint::project::Options::default()
        },
    )
    .unwrap();
    let overview = project.overview();
    let report = footprint::report::Report {
        schema_version: footprint::report::SCHEMA_VERSION,
        overview: &overview,
        files: &project.files,
        graph: &project.graph,
        history: project.history.as_deref(),
        skipped: &project.skipped,
        strict_typing: &project.strictness,
        selection: project.selection.as_ref(),
    };
    let mut raw = serde_json::to_vec(&report).unwrap();
    raw.push(b'\n');
    assert_eq!(out.stdout, raw);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains(file.replace('\x1b', "\\u001b").as_str()),
        "{said}"
    );
    assert!(!said.contains('\x1b'), "{said:?}");

    // Commit subjects are in `fp mine git`'s JSON lines: escaped already, bytes unchanged.
    let mined = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args(["mine", "git"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(mined.status.success());
    let commits = footprint::mine::git::mine(
        &root,
        &footprint::mine::git::Options {
            max_files: 50,
            exclude: Vec::new(),
            log_args: Vec::new(),
        },
    )
    .unwrap();
    let mut raw = Vec::new();
    for c in &commits {
        serde_json::to_writer(&mut raw, c).unwrap();
        raw.push(b'\n');
    }
    assert_eq!(mined.stdout, raw);
    let said = String::from_utf8_lossy(&mined.stdout);
    assert!(said.contains("bad\\u001b[32m"), "{said}");
    assert!(!said.contains('\x1b'), "{said:?}");
}

#[test]
fn writer_escapes_controls_and_keeps_tabs() {
    let mut out = footprint::sanitize::Escaped::new(Vec::new());
    out.write_all(b"a\tb\x1b[31m\n").unwrap();
    out.flush().unwrap();
    let said = String::from_utf8(out.into_inner()).unwrap();
    assert_eq!(said, "a\tb\\x1b[31m\n");
}
