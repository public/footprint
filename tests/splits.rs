//! Split points: groups of a file's functions that never change in the same commit.

use std::path::Path;
use std::process::Command;

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

/// A file of four functions, each body holding one number.
fn source(n: [u32; 4]) -> String {
    format!(
        "def a():\n    return {}\n\n\ndef b():\n    return {}\n\n\ndef x():\n    return {}\n\n\ndef y():\n    return {}\n",
        n[0], n[1], n[2], n[3]
    )
}

#[test]
fn groups_that_never_change_together() {
    let dir = std::env::temp_dir().join(format!("fp-splits-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q"]);
    let mut n = [0u32; 4];
    let commit = |n: [u32; 4], msg: &str| {
        std::fs::write(dir.join("m.py"), source(n)).unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", msg]);
    };
    commit(n, "start");
    // a and b change together three times; x and y three times; never across.
    for i in 1..=3 {
        n[0] = i;
        n[1] = i;
        commit(n, "ab");
        n[2] = i;
        n[3] = i;
        commit(n, "xy");
    }
    let s = footprint::splits::split(&dir, "m.py", &[], 3).expect("two groups");
    let mut groups: Vec<Vec<String>> = s.groups.iter().map(|g| g.functions.clone()).collect();
    for g in &mut groups {
        g.sort();
    }
    groups.sort();
    assert_eq!(groups, [vec!["a", "b"], vec!["x", "y"]]);
    assert!(s.groups.iter().all(|g| g.commits == 3));

    // One commit changing b and x joins the groups: no split left.
    n[1] = 9;
    n[2] = 9;
    commit(n, "bx");
    assert!(footprint::splits::split(&dir, "m.py", &[], 3).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
