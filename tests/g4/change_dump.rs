//! `fp calibrate --dump` rows carry `change`: what each change did to duplication and dead
//! code, read from history; and the numbers are not computed without `--dump`.

use std::path::{Path, PathBuf};
use std::process::Command;

use footprint::calibrate::{Options as CalOptions, Window};

const BASE: i64 = 1_767_225_600;
const DAY: i64 = 86_400;

fn git(root: &Path, args: &[&str], time: i64) {
    let date = format!("@{time}");
    let out = Command::new("git")
        .current_dir(root)
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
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

fn commit(root: &Path, day: i64, message: &str, files: &[(&str, String)]) {
    for (name, text) in files {
        std::fs::write(root.join(name), text).unwrap();
    }
    git(root, &["add", "-A"], BASE + day * DAY);
    git(root, &["commit", "-q", "-m", message], BASE + day * DAY);
}

/// A history whose changes each do one thing:
/// 1. two copies, `f` and `p`, and an application that uses neither;
/// 2. `f` edited and `p` not;
/// 3. a third copy `q` pasted, and a function nobody calls;
/// 4. a comment (no code measure moves).
fn history() -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("change-dump-fixture");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"], BASE);
    let f = func("f");
    let p = func("p");
    commit(
        &root,
        1,
        "start",
        &[("main.py", format!("{MAIN}\n{f}\n{p}"))],
    );
    let f2 = f.replace("total > limit", "total >= limit");
    commit(
        &root,
        2,
        "edit f",
        &[("main.py", format!("{MAIN}\n{f2}\n{p}"))],
    );
    let q = func("q");
    let unused = "def never(x):\n    return x * 7 + 3\n";
    commit(
        &root,
        3,
        "paste q",
        &[("main.py", format!("{MAIN}\n{f2}\n{p}\n{q}\n{unused}"))],
    );
    commit(
        &root,
        4,
        "comment",
        &[(
            "main.py",
            format!("{MAIN}\n{f2}\n{p}\n{q}\n{unused}\n# note\n"),
        )],
    );
    root
}

fn rows(root: &Path, dump: bool) -> Vec<serde_json::Value> {
    let path = root.join("dump.jsonl");
    let _ = std::fs::remove_file(&path);
    let options = CalOptions {
        dump: dump.then(|| path.clone()),
        window: Window::None,
        ..CalOptions::default()
    };
    let _ = footprint::calibrate::calibrate(root, &options, |_, _, _| {});
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    std::fs::remove_file(&path).ok();
    text.lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn each_dump_row_says_what_its_change_did_to_copies_and_dead_code() {
    let root = history();
    let rows = rows(&root, true);
    let by = |message: &str| -> &serde_json::Value {
        let out = Command::new("git")
            .current_dir(&root)
            .args(["log", "--format=%H %s"])
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        let hash = text
            .lines()
            .find(|l| l.ends_with(message))
            .and_then(|l| l.split(' ').next())
            .unwrap()
            .to_owned();
        rows.iter()
            .find(|r| r["change"] == hash.as_str())
            .unwrap_or_else(|| panic!("{message}"))
    };
    let edit = &by("edit f")["change_measures"];
    assert_eq!(edit["edited_any_clone_group"], true, "{edit}");
    assert_eq!(edit["copies_missed"], 1, "{edit}");
    assert_eq!(edit["copies_left_out"][0]["function"], "p", "{edit}");
    assert_eq!(edit["copies_left_out"][0]["path"], "main.py", "{edit}");
    assert_eq!(edit["clones_added"], 0);
    assert_eq!(edit["repeats_added"], 0, "{edit}");
    assert_eq!(edit["repeats_missed"], 0, "{edit}");
    let paste = &by("paste q")["change_measures"];
    assert_eq!(paste["clones_added"], 1, "{paste}");
    assert_eq!(paste["repeats_added"], 1, "{paste}");
    assert_eq!(paste["repeat_places_added"][0]["function"], "q", "{paste}");
    assert_eq!(
        paste["repeat_places_added"][0]["path"], "main.py",
        "{paste}"
    );
    assert_eq!(paste["repeats_missed"], 0, "{paste}");
    assert_eq!(paste["clone_pairs_added"], 2, "{paste}");
    // `q` and `never` are both called by no one.
    assert_eq!(paste["dead"]["added"], 2, "{paste}");
    // The names are by their path in the project, like the places left out.
    assert_eq!(paste["pairs_added"][0]["new"]["name"], "q", "{paste}");
    assert_eq!(paste["pairs_added"][0]["new"]["path"], "main.py", "{paste}");
    assert_eq!(
        paste["pairs_added"][0]["like"]["path"], "main.py",
        "{paste}"
    );
    assert_eq!(paste["dead"]["added_defs"][0]["path"], "main.py", "{paste}");
    let note = &by("comment")["change_measures"];
    assert_eq!(note["clones_added"], 0, "{note}");
    assert_eq!(note["copies_missed"], 0);
    assert_eq!(note["repeats_added"], 0, "{note}");
    assert_eq!(note["repeats_missed"], 0, "{note}");
    assert_eq!(note["dead"]["added"], 0);
}

#[test]
fn deleting_a_vendored_file_measures_nothing_the_walk_would_not_have() {
    // `vendor/v.py` runs `vend()`, which calls `shared` of main.py: if the vendored file were
    // measured at the parent, `shared` would be live there and dead after its deletion.
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("change-dump-vendor");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("vendor")).unwrap();
    git(&root, &["init", "-q", "-b", "main"], BASE);
    let main = format!("{MAIN}\ndef shared(x):\n    return x * 3 + 1\n");
    let vendored = "from main import shared\n\ndef vend():\n    return shared(1)\n\nif __name__ == \"__main__\":\n    vend()\n";
    commit(
        &root,
        1,
        "start",
        &[
            ("main.py", main.clone()),
            ("vendor/v.py", vendored.to_owned()),
        ],
    );
    commit(&root, 2, "touch", &[("main.py", format!("{main}# note\n"))]);
    std::fs::remove_file(root.join("vendor/v.py")).unwrap();
    std::fs::write(root.join("main.py"), format!("{main}# note\n# more\n")).unwrap();
    git(&root, &["add", "-A"], BASE + 3 * DAY);
    git(
        &root,
        &["commit", "-q", "-m", "drop vendor"],
        BASE + 3 * DAY,
    );
    let rows = rows(&root, true);
    let head = Command::new("git")
        .current_dir(&root)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    let head = String::from_utf8(head.stdout).unwrap();
    let last = rows.iter().find(|r| r["change"] == head.trim()).unwrap();
    let m = &last["change_measures"];
    assert_eq!(m["dead"]["orphaned"], 0, "{m}");
    assert_eq!(m["dead"]["added"], 0, "{m}");
}

#[test]
fn a_snapshot_reads_its_own_configuration_not_that_of_a_repository_above_it() {
    let outer = Path::new(env!("CARGO_TARGET_TMPDIR")).join("change-config-outer");
    let _ = std::fs::remove_dir_all(&outer);
    let snap = outer.join("snap");
    std::fs::create_dir_all(&snap).unwrap();
    git(&outer, &["init", "-q", "-b", "main"], BASE);
    // The repository above excludes every .py file; the snapshot's own configuration doesn't.
    std::fs::write(
        outer.join("footprint.toml"),
        "[paths]\nexclude = [\"*.py\"]\n",
    )
    .unwrap();
    std::fs::write(snap.join("a.py"), func("f")).unwrap();
    let tf = footprint::project::measure_tree(&snap, None, &Default::default(), &snap).unwrap();
    assert_eq!(tf.files.len(), 1);
}
