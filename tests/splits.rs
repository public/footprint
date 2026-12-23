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
    let live = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect();
    let all = live(&["a", "b", "x", "y"]);
    let s = footprint::splits::split(&dir, "m.py", &[], 3, &all).expect("two groups");
    let mut groups: Vec<Vec<String>> = s.groups.iter().map(|g| g.functions.clone()).collect();
    for g in &mut groups {
        g.sort();
    }
    groups.sort();
    assert_eq!(groups, [vec!["a", "b"], vec!["x", "y"]]);
    assert!(s.groups.iter().all(|g| g.commits == 3));

    // A function deleted since is never named, though history changed it with x.
    let only = live(&["a", "b", "x"]);
    let s = footprint::splits::split(&dir, "m.py", &[], 3, &only).expect("two groups");
    let named: Vec<&String> = s.groups.iter().flat_map(|g| &g.functions).collect();
    assert!(!named.iter().any(|n| *n == "y"), "{named:?}");
    assert_eq!(named.len(), 3);

    // One commit changing b and x joins the groups: no split left.
    n[1] = 9;
    n[2] = 9;
    commit(n, "bx");
    assert!(footprint::splits::split(&dir, "m.py", &[], 3, &all).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn plan_and_review_skip_the_split_analysis_but_the_overview_runs_it() {
    use std::os::unix::fs::PermissionsExt;
    let base = std::env::temp_dir().join(format!("fp-splits-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let dir = base.join("repo");
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    // Enough tokens and changes that the split analysis looks at the file.
    let body = "def big():\n".to_owned()
        + &(0..1500)
            .map(|i| format!("    x{i} = {i}\n"))
            .collect::<String>();
    for n in 0..6 {
        let text = format!("{body}    changed = {n}\n");
        std::fs::write(dir.join("big.py"), text).unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", &format!("change {n}")]);
    }
    let real_git = String::from_utf8_lossy(
        &Command::new("sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap()
            .stdout,
    )
    .trim()
    .to_owned();
    let bin = base.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let wrapper = bin.join("git");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nseen=0\nfor a in \"$@\"; do\n  if [ \"$a\" = \"log\" ]; then seen=1; fi\n  if [ \"$a\" = \"-U0\" ] && [ \"$seen\" = \"1\" ]; then : > \"$FP_SPLIT_MARKER\"; fi\ndone\nexec {real_git} \"$@\"\n"
        ),
    )
    .unwrap();
    let mut perms = std::fs::metadata(&wrapper).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&wrapper, perms).unwrap();
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let marker = base.join("split-ran");
    let fp = env!("CARGO_BIN_EXE_fp");
    let run = |args: &[&str]| {
        let _ = std::fs::remove_file(&marker);
        let out = Command::new(fp)
            .current_dir(&dir)
            .env("PATH", &path)
            .env("FP_SPLIT_MARKER", &marker)
            .env("XDG_DATA_HOME", base.join("xdg"))
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "fp {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        marker.exists()
    };
    assert!(!run(&["plan", "big.py"]), "plan ran the split analysis");
    assert!(!run(&["review"]), "review ran the split analysis");
    assert!(run(&[]), "the overview did not run the split analysis");
    let _ = std::fs::remove_dir_all(&base);
}
