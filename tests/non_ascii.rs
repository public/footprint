//! Non-ASCII and space file names survive git: mined, shown and reviewed, not lost to quoting.

use std::path::Path;
use std::process::Command;

use footprint::mine::git::{Options, mine};
use serde_json::Value;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn write(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).unwrap();
}

fn fp(xdg: &Path, dir: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", xdg)
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "fp {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn non_ascii_and_space_names_are_mined_shown_and_reviewed() {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let root = base.join(format!("non-ascii-{}", std::process::id()));
    let xdg = base.join(format!("non-ascii-xdg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&xdg);
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);

    let names = ["café.py", "naïve file.py", "with space.py"];
    write(&root, names[0], "def a():\n    return 1\n");
    write(&root, names[1], "def b():\n    return 2\n");
    write(&root, names[2], "def c():\n    return 3\n");
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "feat: files"]);
    write(
        &root,
        names[0],
        "def a():\n    return 1\n\n\ndef a2():\n    return 2\n",
    );
    write(
        &root,
        names[1],
        "def b():\n    return 2\n\n\ndef b2():\n    return 3\n",
    );
    write(
        &root,
        names[2],
        "def c():\n    return 3\n\n\ndef c2():\n    return 4\n",
    );
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "feat: edits"]);

    // Mined: the commit's files are the raw names, with their counts.
    let commits = mine(
        &root,
        &Options {
            max_files: 50,
            exclude: Vec::new(),
            log_args: Vec::new(),
        },
    )
    .unwrap();
    assert_eq!(commits.len(), 2);
    let mut paths: Vec<&str> = commits[0].files.iter().map(|f| f.path.as_str()).collect();
    paths.sort();
    let mut want = names.to_vec();
    want.sort();
    assert_eq!(paths, want);
    assert!(commits[0].files.iter().all(|f| f.added.is_some()));

    // Shown: the overview lists all three, and each has its git history.
    let overview = fp(&xdg, &root, &["--json", "--no-agents"]);
    let mut files: Vec<&str> = overview["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    files.sort();
    assert_eq!(files, want);
    let history = overview["history"].as_array().unwrap();
    assert_eq!(history.len(), 3);
    assert!(history.iter().all(|h| h["changes"] == 2), "{history:?}");
    for name in names {
        let shown = fp(&xdg, &root, &["show", name, "--json", "--no-agents"]);
        assert_eq!(shown["file"]["path"], name);
        assert_eq!(shown["history"]["changes"], 2, "{name}");
    }

    // Reviewed (measured): staged changes to the odd names are both measured.
    write(
        &root,
        names[0],
        "def a():\n    return 1\n\n\ndef a2():\n    try:\n        return 2\n    except Exception:\n        pass\n",
    );
    write(
        &root,
        names[2],
        "def c():\n    return 3\n\n\ndef c2():\n    return 5\n",
    );
    git(&root, &["add", "-A"]);
    let reviewed = fp(
        &xdg,
        &root,
        &["review", "--staged", "--json", "--no-agents"],
    );
    let mut reviewed_files: Vec<&str> = reviewed["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap())
        .collect();
    reviewed_files.sort();
    assert_eq!(reviewed_files, [names[0], names[2]]);
    assert_eq!(reviewed["code_files"], 2);
    assert!(
        reviewed["added"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| { a["file"] == names[0] && a["kind"] == "swallowed_errors" })
    );

    // The working tree also sees untracked names with both a space and non-ASCII.
    let added = "nuevo archivo.py";
    write(&root, added, "def nuevo():\n    return 1\n");
    let working = fp(&xdg, &root, &["review", "--json", "--no-agents"]);
    let working_files: Vec<&str> = working["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap())
        .collect();
    assert!(working_files.contains(&added), "{working_files:?}");
    assert!(working_files.contains(&names[0]), "{working_files:?}");

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&xdg);
}
