//! `fp review --staged` reads every changed file's two sides through one `git cat-file`, and
//! measures the files in parallel: awkward paths, a file new on one side, a symlink and a large
//! file come out as they did with one `git show` per file, in the same order on 1 and 8 threads.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Removes a test's scratch folder at the end, also when an assertion fails.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A function of `n` branches.
fn func(name: &str, n: usize) -> String {
    let mut s = format!("def {name}(x):\n    t = 0\n");
    for i in 0..n {
        s += &format!("    if x == {i}:\n        t += {i}\n");
    }
    s + "    return t\n"
}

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

fn review(root: &Path, threads: &str, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .env("RAYON_NUM_THREADS", threads)
        .current_dir(root)
        .args(["review", "--staged", "--no-agents", "--no-history"])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn awkward_paths_read_as_one_git_show_each_did() {
    let root = std::env::temp_dir().join(format!("fp-review-paths-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let _scratch = Scratch(root.clone());
    git(&root, &["init", "-q"]);
    // Grown in the change: with a space, non-ASCII letters, a quote, a line break, a leading dash.
    let grown = [
        "with space.py",
        "ünï côde.py",
        "quote\"d.py",
        "line\nbreak.py",
        "-dash.py",
        "d i r/in side.py",
    ];
    for name in grown {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, func("f", 3)).unwrap();
    }
    // A large file (about 400 KB, past any pipe buffer) with a function that grows too.
    let filler: String = (0..8_000)
        .map(|i| format!("V{i} = {i}  # padding to make the object large\n"))
        .collect();
    std::fs::write(root.join("big.py"), format!("{filler}{}", func("f", 3))).unwrap();
    std::fs::write(root.join("gone.py"), func("f", 3)).unwrap();
    std::os::unix::fs::symlink("with space.py", root.join("link.py")).unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "before"]);
    for name in grown {
        std::fs::write(root.join(name), func("f", 40)).unwrap();
    }
    std::fs::write(root.join("big.py"), format!("{filler}{}", func("f", 40))).unwrap();
    std::fs::write(root.join("new one.py"), func("g", 40)).unwrap(); // not there before
    std::fs::remove_file(root.join("gone.py")).unwrap(); // not there after
    std::fs::remove_file(root.join("link.py")).unwrap(); // a link, then a file
    std::fs::write(root.join("link.py"), func("h", 40)).unwrap();
    git(&root, &["add", "-A"]);

    let one = review(&root, "1", &[]);
    let eight = review(&root, "8", &[]);
    assert_eq!(one, eight, "the same on 1 and 8 threads");
    assert_eq!(one, review(&root, "8", &[]), "and on a second run");
    // The text lists the first few; the JSON has every finding.
    let json = review(&root, "1", &["--json"]);
    for name in [
        "with space.py",
        "ünï côde.py",
        "quote\\\"d.py",
        "line\\nbreak.py",
        "big.py",
        "-dash.py",
        "in side.py",
    ] {
        assert!(json.contains(name), "{name} in {json}");
    }
    assert_eq!(json.matches("grew from 4 to 41").count(), 7, "{json}");
    // New on one side only: said as new, once each.
    assert_eq!(json.matches("new function g ").count(), 1, "{json}");
    assert_eq!(json.matches("new function h ").count(), 1, "{json}");
    // The order of the notes is the files' order (git's, byte order of the paths).
    let at = |s: &str| one.find(s).unwrap_or_else(|| panic!("{s} in {one}"));
    assert!(
        at("-dash.py") < at("big.py") && at("big.py") < at("with space.py"),
        "{one}"
    );
    // As JSON too.
    assert_eq!(
        review(&root, "1", &["--json"]),
        review(&root, "8", &["--json"])
    );
}
