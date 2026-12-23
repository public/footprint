//! The research scripts keep a result only when its run ended cleanly (fp-sql): a killed or
//! failed run leaves no file a reader would take as complete.

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// A stand-in `fp` that writes part of a report to the `--json` path and then fails or is
/// killed, or finishes.
fn fake_fp(dir: &Path, ending: &str) -> PathBuf {
    let fp = dir.join("fp");
    std::fs::write(
        &fp,
        format!(
            "#!/bin/sh\nwhile [ $# -gt 0 ]; do [ \"$1\" = --json ] && out=$2; shift; done\n\
             echo '{{\"changes\":[' > \"$out\"\necho table\n{ending}\n"
        ),
    )
    .unwrap();
    Command::new("chmod").arg("+x").arg(&fp).status().unwrap();
    fp
}

fn validate(ending: &str, name: &str) -> (PathBuf, bool) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("research-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    let clone = dir.join("repo");
    std::fs::create_dir_all(&clone).unwrap();
    let fp = fake_fp(&dir, ending);
    let out = dir.join("out");
    let ok = Command::new("sh")
        .arg(root().join("scripts/validate/run"))
        .arg(&out)
        .arg(&clone)
        .env("FP", fp)
        .env("FP_ARGS", "")
        .status()
        .unwrap()
        .success();
    (out, ok)
}

#[test]
fn a_killed_validate_run_leaves_no_complete_looking_report() {
    let (out, _) = validate("kill -9 $$", "killed");
    assert!(!out.join("repo.json").exists());
    assert!(!out.join("repo.txt").exists());
}

#[test]
fn a_failed_validate_run_leaves_no_complete_looking_report() {
    let (out, _) = validate("exit 3", "failed");
    assert!(!out.join("repo.json").exists());
    assert!(!out.join("repo.txt").exists());
}

#[test]
fn a_clean_validate_run_keeps_its_report() {
    let (out, ok) = validate("exit 0", "clean");
    assert!(ok);
    assert!(out.join("repo.json").exists());
    assert!(out.join("repo.txt").exists());
    assert!(!out.join("repo.json.part").exists());
}
