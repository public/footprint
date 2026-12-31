//! The exposure-only view of a real `fp calibrate --dump` (research note 51,
//! `scripts/copy-exposures/blind.py`): its allowed fields are the ones the dump has, and no
//! outcome comes through.

use std::path::Path;
use std::process::Command;

use serde_json::Value;

use super::copy_exposures::{EXTRA, Repo, other, total};

#[test]
fn the_view_of_a_real_dump_holds_no_outcome() {
    let repo = Repo::new();
    repo.write("a.py", &total("total_a", ""));
    repo.write("b.py", &total("total_b", ""));
    repo.write("d.py", &other("load", "table"));
    repo.commit("base");
    let unused = "def _never_used(x):\n    return x\n";
    repo.write("c.py", &format!("{}\n\n{unused}", total("total_c", "")));
    repo.commit("feat: another total, and something nothing calls");
    repo.write("a.py", &total("total_a", EXTRA));
    repo.commit("feat: clamp one total");
    repo.write("a.py", &total("total_a", "    total = min(total, limit)\n"));
    repo.commit("fix: clamp it the other way");

    // The dump refuses a history with no change older than its window: a later head.
    repo.write("d.py", &other("load", "len(table)"));
    repo.commit("feat: return the count");
    let later = Command::new("git")
        .arg("-C")
        .arg(&repo.root)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--amend",
            "--no-edit",
        ])
        .env("GIT_COMMITTER_DATE", "2026-06-01T00:00:00Z")
        .status()
        .expect("running git");
    assert!(later.success());

    let out = repo.root.join(".git/fp-freeze");
    std::fs::create_dir_all(&out).unwrap();
    let (dump, view) = (out.join("dump.jsonl"), out.join("view.jsonl"));
    let dumped = Command::new(env!("CARGO_BIN_EXE_fp"))
        .args(["calibrate", "--dry-run", "--window", "60", "--root"])
        .arg(&repo.root)
        .arg("--dump")
        .arg(&dump)
        .output()
        .expect("running fp");
    // Too few changes to calibrate from is an error, with the dump written all the same.
    assert!(dump.exists(), "{dumped:?}");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/copy-exposures/blind.py");
    let blinded = Command::new("python3")
        .args(["-I", "-B"])
        .arg(script)
        .args([&dump, &view])
        .output()
        .expect("running python3");
    assert!(blinded.status.success(), "{blinded:?}");

    let dump = std::fs::read_to_string(dump).unwrap();
    let view = std::fs::read_to_string(view).unwrap();
    assert_eq!(view.lines().count(), dump.lines().count());
    for outcome in ["fixed_later", "fixed_ever", "observed", "clone_history"] {
        assert!(dump.contains(outcome), "{outcome}: {dump}");
        assert!(!view.contains(outcome), "{outcome}: {view}");
    }
    // The nested lists that are checked field by field have something in them.
    let rows: Vec<Value> = view
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let any = |pointer: &str| {
        rows.iter().any(|r| {
            r.pointer(pointer)
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty())
        })
    };
    for list in [
        "/change_measures/pairs_added",
        "/change_measures/copies_left_out",
        "/change_measures/dead/added_defs",
    ] {
        assert!(any(list), "{list}: {view}");
    }
}
