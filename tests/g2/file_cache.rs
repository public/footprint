//! The measurements kept between runs (`src/filecache.rs`), end to end: `fp review --hint`
//! says the same with the cache cold, warm, damaged, unwritable and off, and the files it reuses
//! are the ones whose bytes it has seen (`FP_CACHE_STATS=1` prints the run's hits and misses).

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

fn code(n: usize, variant: usize) -> String {
    let mut s = String::new();
    for i in 0..6 {
        s += &format!(
            "def f{n}_{i}(a, b):\n    if a > {variant}:\n        return a + b + {i}\n    return b\n\n"
        );
    }
    s
}

/// A repository of `n` Python files with a change to the first, staged.
fn repo(name: &str, n: usize) -> PathBuf {
    let root = std::env::temp_dir().join(format!("fp-file-cache-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("repo");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    git(&dir, &["init", "-q"]);
    for i in 0..n {
        std::fs::write(dir.join(format!("sub/m{i}.py")), code(i, 0)).unwrap();
    }
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "base"]);
    std::fs::write(dir.join("sub/m0.py"), code(0, 1)).unwrap();
    git(&dir, &["add", "-A"]);
    dir
}

fn command(dir: &Path, cache: Option<&Path>) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_fp"));
    c.current_dir(dir)
        .args(["review", "--staged", "--hint"])
        .env("XDG_DATA_HOME", dir.join("../xdg"))
        .env("FP_CACHE_STATS", "1");
    match cache {
        Some(p) => c.env("FP_CACHE_DIR", p),
        None => c.env_remove("FP_CACHE_DIR"),
    };
    c
}

/// (stdout, stderr without the stats line, hits, misses) of a run.
fn run(dir: &Path, cache: Option<&Path>) -> (String, String, u64, u64) {
    split(command(dir, cache).output().unwrap())
}

fn split(out: Output) -> (String, String, u64, u64) {
    assert!(out.status.success(), "{out:?}");
    let (mut hits, mut misses, mut rest) = (0, 0, String::new());
    for line in String::from_utf8_lossy(&out.stderr).lines() {
        if let Some(stats) = line.strip_prefix("fp cache: ") {
            let n: Vec<u64> = stats.split(' ').filter_map(|w| w.parse().ok()).collect();
            (hits, misses) = (n[0], n[1]);
        } else {
            rest += line;
        }
    }
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        rest,
        hits,
        misses,
    )
}

fn segments(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "seg"))
        .collect();
    v.sort();
    v
}

#[test]
fn a_warm_run_says_the_same_and_measures_only_the_changed_file() {
    let dir = repo("warm", 12);
    let off = Path::new("off");
    let (plain, plain_err, ..) = run(&dir, Some(off));
    assert!(
        segments(&dir.join(".git/fp")).is_empty(),
        "FP_CACHE_DIR=off writes nothing"
    );
    let (cold, cold_err, hits, misses) = run(&dir, None);
    assert_eq!((hits, misses), (0, 12));
    let (warm, warm_err, hits, misses) = run(&dir, None);
    assert_eq!((hits, misses), (12, 0));
    assert_eq!((&cold, &warm), (&plain, &plain));
    assert_eq!((&cold_err, &warm_err), (&plain_err, &plain_err));
    // Another change to one file: that file alone is measured again.
    std::fs::write(dir.join("sub/m3.py"), code(3, 5)).unwrap();
    let (_, _, hits, misses) = run(&dir, None);
    assert_eq!((hits, misses), (11, 1));
    assert_eq!(segments(&dir.join(".git/fp")).len(), 2);
}

#[test]
fn a_cut_flipped_or_unwritable_cache_changes_nothing_in_what_fp_says() {
    let dir = repo("damaged", 8);
    let (plain, plain_err, ..) = run(&dir, Some(Path::new("off")));
    run(&dir, None);
    let seg = segments(&dir.join(".git/fp")).remove(0);
    let whole = std::fs::read(&seg).unwrap();
    for damaged in [
        whole[..whole.len() / 2].to_vec(),
        whole[..30].to_vec(),
        whole
            .iter()
            .enumerate()
            .map(|(i, b)| if i % 97 == 50 { !b } else { *b })
            .collect(),
        b"not a segment".to_vec(),
    ] {
        std::fs::write(&seg, damaged).unwrap();
        let (out, err, ..) = run(&dir, None);
        assert_eq!((&out, &err), (&plain, &plain_err));
    }
    // A directory that cannot be made: under a file.
    let file = dir.join("a-file");
    std::fs::write(&file, "x").unwrap();
    let (out, err, hits, _) = run(&dir, Some(&file.join("cache")));
    assert_eq!((&out, &err, hits), (&plain, &plain_err, 0));
}

#[test]
fn worktrees_and_subdirectories_share_the_entries_and_show_their_own_paths() {
    let dir = repo("trees", 8);
    git(&dir, &["commit", "-q", "-m", "change"]);
    let tree = dir.join("../tree");
    git(
        &dir,
        &[
            "worktree",
            "add",
            "-q",
            tree.to_str().unwrap(),
            "-b",
            "other",
        ],
    );
    std::fs::write(tree.join("sub/m0.py"), code(0, 2)).unwrap();
    git(&tree, &["add", "-A"]);
    std::fs::write(dir.join("sub/m1.py"), code(1, 3)).unwrap();
    git(&dir, &["add", "-A"]);
    // Made in one tree, read in the other, which shows its own paths.
    let (_, _, hits, misses) = run(&dir, None);
    assert_eq!((hits, misses), (0, 8));
    let (plain_tree, ..) = run(&tree, Some(Path::new("off")));
    let (from_tree, _, hits, misses) = run(&tree, None);
    assert_eq!(from_tree, plain_tree);
    assert_eq!(
        (hits, misses),
        (6, 2),
        "the other tree's entries are read, its own change is not"
    );
    // The same tree from a subdirectory.
    let (plain_sub, ..) = run(&dir.join("sub"), Some(Path::new("off")));
    let (from_sub, _, hits, misses) = run(&dir.join("sub"), None);
    assert_eq!((&from_sub, hits, misses), (&plain_sub, 8, 0));
}

fn spawn_one_thread(dir: &Path) -> Child {
    let mut c = command(dir, None);
    c.env("RAYON_NUM_THREADS", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

#[test]
fn a_run_killed_while_it_measures_leaves_entries_the_next_run_uses() {
    let dir = repo("killed", 400);
    let mut child = spawn_one_thread(&dir);
    let fp = dir.join(".git/fp");
    let began = std::time::Instant::now();
    let grown = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.len() > 4_000);
    while !segments(&fp).first().is_some_and(|p| grown(p)) {
        assert!(began.elapsed().as_secs() < 120, "nothing was written");
        if child.try_wait().unwrap().is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let (plain, ..) = run(&dir, Some(Path::new("off")));
    let (out, err, hits, _) = run(&dir, None);
    assert!(hits > 0, "what was measured before the kill is used");
    assert_eq!((out, err), (plain, String::new()));
}

/// `.ts` and `.tsx` are one language and two grammars: `<number>x` is an assertion to one and
/// an element to the other. The same bytes under the two names, named on the command line (so
/// the file's role has no extension), are two measurements, whichever fills the store first.
#[test]
fn the_same_bytes_as_ts_and_as_tsx_are_two_entries() {
    let root = std::env::temp_dir().join(format!("fp-file-cache-{}-grammar", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("repo");
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q"]);
    let src = "const a = <string>b;\nexport function f(x: number) { if (x) { return <number>x; } return 1; }\n";
    std::fs::write(dir.join("x.ts"), src).unwrap();
    std::fs::write(dir.join("y.tsx"), src).unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "base"]);
    let say = |name: &str, cache: &Path| {
        let out = Command::new(env!("CARGO_BIN_EXE_fp"))
            .current_dir(&dir)
            .args([
                "check",
                name,
                "--max-file-tokens",
                "1",
                "--no-history",
                "--no-agents",
                "--json",
            ])
            .env("XDG_DATA_HOME", root.join("xdg"))
            .env("FP_CACHE_DIR", cache)
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    };
    let off = Path::new("off");
    let (want_ts, want_tsx) = (say("x.ts", off), say("y.tsx", off));
    assert_ne!(
        want_ts.1, want_tsx.1,
        "the two grammars say different things"
    );
    for (order, names) in [
        ("ts-first", ["x.ts", "y.tsx"]),
        ("tsx-first", ["y.tsx", "x.ts"]),
    ] {
        let cache = root.join(order);
        for name in names {
            let want = if name == "x.ts" { &want_ts } else { &want_tsx };
            assert_eq!(
                &say(name, &cache),
                want,
                "{order}: {name} differs from the run without the store"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}
