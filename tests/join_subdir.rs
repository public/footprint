//! `fp mine join` started in a subdirectory covers the whole repository, as from its root.
//! (A test binary of its own: two joins in one process share a scratch directory.)

use std::path::Path;
use std::process::Command;

use footprint::mine::git::{Options, mine};
use footprint::mine::join;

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

fn commit(dir: &Path, files: &[(&str, &str)], message: &str) {
    for (path, text) in files {
        std::fs::write(dir.join(path), text).unwrap();
    }
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", message]);
}

#[test]
fn join_from_a_subdirectory_reads_the_whole_repository() {
    let dir = std::env::temp_dir().join(format!("fp-join-sub-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["crates/a", "crates/b"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
        std::fs::write(dir.join(d).join("pyproject.toml"), "").unwrap();
    }
    git(&dir, &["init", "-q"]);
    let files = |v: &'static str| [("crates/a/x.py", v), ("crates/b/y.py", v)];
    commit(&dir, &files("X = 1\n"), "1");
    commit(&dir, &files("X = 2\n"), "2");

    // Each row's file, with how many files and modules its commit changed.
    let rows = |from: &Path| -> Vec<(String, usize, usize)> {
        let options = Options {
            max_files: 50,
            exclude: Vec::new(),
            log_args: Vec::new(),
        };
        let commits = mine(from, &options).unwrap();
        let options = join::Options {
            sample: 10,
            exclude: Vec::new(),
            hops: 2,
            include_bots: false,
        };
        let mut rows: Vec<_> = join::join(from, &commits, &options, |_, _| {})
            .unwrap()
            .into_iter()
            .map(|r| (r.path, r.files_changed, r.modules_changed))
            .collect();
        rows.sort();
        rows
    };
    let expected = vec![
        ("crates/a/x.py".to_owned(), 2, 2),
        ("crates/b/y.py".to_owned(), 2, 2),
    ];
    let from_root = rows(&dir);
    let from_below = rows(&dir.join("crates/a"));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(from_root, expected);
    assert_eq!(from_below, expected);
}
