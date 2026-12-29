//! The user's git settings that would move what fp reads from git, a test for each: a
//! repository that sets it reads, or is exported, as it is without. Without the setting's pin in
//! `diff_text.rs` (or, for blame, `mine/szz.rs`) its test fails.

use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use crate::diff_text::git_diff;
use crate::diff_text::scratch::Repo;
use crate::lang::Language;
use crate::mine::snapshot_tree::ReuseTree;
use crate::mine::{git, hook, szz};
use crate::review::Against;

/// Two commits that give every setting below something to move.
fn varied(name: &str) -> Repo {
    let repo = Repo::empty(name);
    let dir = repo.path();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    let script = |name: &str, body: &str| {
        let path = dir.join(".git").join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    // For the settings that name a program or a file.
    script("upper", "echo head\ntr a-z A-Z < \"$1\"\necho tail");
    script("external", "echo external");
    script("gpg", "echo 'gpg: a signature' >&2\nexit 1");
    write(".git/order", "slide.py\nrenamed.py\n");
    repo.git(&[
        "config",
        "gpg.program",
        &dir.join(".git/gpg").to_string_lossy(),
    ]);

    let lines = |v: &str| {
        (0..20)
            .map(|i| format!("{v}{i} = {i}\n"))
            .collect::<String>()
    };
    // Myers and histogram give other added and removed lines.
    write("alg.py", "b\n}\na\nc\na\n{\n{\n{\n{\nb\na\n{\n");
    // The indent heuristic slides the added lines elsewhere.
    write("slide.py", "    y\na:\n    x\n    y\na:\n    x\n    x\n\n");
    write("gap.py", "a = 1\nb = 2\nc = 3\nd = 4\n");
    write("blank.py", "x = 1\n\ny = 2\nz = 3\n");
    write("conv.dat", "one\ntwo\n");
    write("é.py", "k = 1\n");
    write("keep.py", "k = 1\n");
    write("moved.py", &lines("v"));
    write("far1.py", &lines("s"));
    write("far2.py", &lines("t"));
    write(".gitattributes", "*.dat diff=up\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-q", "-m", "one (ab-c1)"]);

    write("alg.py", "a\n{\n{\n}\na\n{\nc\nb\n}\na\nc\na\n");
    write(
        "slide.py",
        "    y\na:\n    x\n    y\na:\n    x\n    y\na:\na:\n    x\n    x\n\n",
    );
    write("gap.py", "a = 0\nb = 2\nc = 3\nd = 0\n");
    write("blank.py", "x = 1\n\ny = 5\nz = 3\n");
    write("conv.dat", "one\nthree\n");
    write("é.py", "k = 2\n");
    repo.git(&["mv", "moved.py", "renamed.py"]);
    write("renamed.py", &lines("v").replace("v3 = 3", "v3 = 33"));
    // Two renames with changes: only these need the rename limit.
    for (from, to, v) in [("far1.py", "near1.py", "s"), ("far2.py", "near2.py", "t")] {
        repo.git(&["mv", from, to]);
        write(to, &(lines(v) + "tail = 1\n"));
    }
    repo.git(&["add", "-A"]);
    // A submodule nobody checked out.
    let one = repo.git(&["rev-parse", "HEAD"]);
    std::fs::create_dir(dir.join("sub")).unwrap();
    repo.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("160000,{one},sub"),
    ]);
    // A signed commit: git calls `gpg.program` for any commit with this header.
    let tree = repo.git(&["write-tree"]);
    write(
        ".git/signed",
        &format!(
            "tree {tree}\nparent {one}\nauthor t <t@t> 1700000000 +0000\n\
             committer t <t@t> 1700000000 +0000\n\
             gpgsig -----BEGIN PGP SIGNATURE-----\n \n abc\n -----END PGP SIGNATURE-----\n\nfix: two (ab-c1)\n"
        ),
    );
    let two = repo.git(&["hash-object", "-t", "commit", "-w", ".git/signed"]);
    repo.git(&["update-ref", "HEAD", &two]);
    // A branch just made for an issue, on the signed commit: `fp plan --pickup` reads its
    // reflog.
    repo.git(&["checkout", "-q", "-b", "agent/ab-c1-x"]);
    write(".git/ignore-revs", &format!("{two}\n"));
    write("untracked.py", "k = 1\n");
    repo
}

/// What fp's own functions read from the repository, each named.
fn readings(repo: &Repo) -> Vec<(&'static str, String)> {
    let dir = repo.path();
    // Stat data other than the index's, anew each time: a file that only looks changed.
    static TOUCHED: AtomicU64 = AtomicU64::new(1);
    let at = UNIX_EPOCH + Duration::from_secs(TOUCHED.fetch_add(1, Ordering::Relaxed));
    std::fs::File::options()
        .write(true)
        .open(dir.join("keep.py"))
        .and_then(|f| f.set_modified(at))
        .unwrap();
    let names = format!("{:?}", hook::changed_since(dir, Some("HEAD")));
    let options = git::Options {
        max_files: 100,
        exclude: Vec::new(),
        log_args: Vec::new(),
    };
    let commits = git::mine(dir, &options);
    let changing = |path: &str| {
        format!(
            "{:?}",
            crate::splits::commits_changing(dir, path, &["HEAD".to_owned()])
        )
    };
    let blame = |path: &str, n: usize| {
        let lines: Vec<usize> = (1..=n).collect();
        format!("{:?}", szz::blame(dir, "HEAD", path, &lines))
    };
    let removed = |path: &str| {
        let fix = commits.as_ref().ok().and_then(|c| c.first());
        format!(
            "{:?}",
            fix.map(|fix| szz::removed_lines(dir, fix, path, path, Language::Python))
        )
    };
    let diff = |args: &[&str]| format!("{:?}", git_diff(dir, args));
    // Measured::load makes the shared fp-tokens-PID-N scratch folders its siblings inspect
    // under TEST_SCRATCH_LOCK; take it here too.
    let measured = {
        let _serial = crate::scratch::TEST_SCRATCH_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        format!(
            "{:?}",
            crate::calibrate::Measured::load(dir, 100, 100, &mut |_: &str, _: usize, _: usize| {})
        )
    };
    // It hints once for a branch.
    let _ = std::fs::remove_file(dir.join(".git/fp-pickup-hinted"));
    vec![
        ("changed since", names),
        ("pickup hint", format!("{:?}", crate::plan::pickup(dir))),
        ("diff -U0", diff(&["-U0", "-M", "HEAD~", "HEAD"])),
        ("diff -U3", diff(&["-U3", "-M", "HEAD~", "HEAD"])),
        ("working tree diff", diff(&["-U0", "-M", "HEAD~"])),
        ("mined commits", format!("{commits:?}")),
        (
            "changed lines",
            crate::review::changed_lines(
                dir,
                &Against::WorkingTree("HEAD~".into()),
                &Default::default(),
            )
            .to_string(),
        ),
        (
            "first-parent changes",
            format!("{:?}", crate::calibrate::first_parent_changes(dir)),
        ),
        ("measured changes", measured),
        ("splits of a renamed file", changing("renamed.py")),
        ("splits of a converted file", changing("conv.dat")),
        ("blame", blame("slide.py", 13)),
        ("blame of a converted file", blame("conv.dat", 2)),
        ("removed by a fix", removed("alg.py")),
        ("removed from a converted file", removed("conv.dat")),
    ]
}

/// The repository reads the same with `settings` as without.
fn reads_the_same(name: &str, settings: &[(&str, &str)]) {
    let repo = varied(name);
    let plain = readings(&repo);
    for (key, value) in settings {
        // A file of the repository's own `.git`, which the fixture wrote.
        let value = match value.strip_prefix(".git/") {
            Some(_) => repo.path().join(value).to_string_lossy().into_owned(),
            None => (*value).to_owned(),
        };
        repo.git(&["config", key, &value]);
    }
    for ((what, got), (_, want)) in readings(&repo).iter().zip(&plain) {
        assert_eq!(got, want, "{what}");
    }
}

#[test]
fn the_readings_read_something() {
    let repo = varied("sanity");
    for (what, got) in readings(&repo) {
        assert!(
            !got.contains("Err(") && !["[]", "{}", "0", "None", "Ok(None)"].contains(&got.as_str()),
            "{what}: {got}"
        );
    }
}

macro_rules! setting {
    ($test:ident, $($key:literal = $value:literal),+) => {
        #[test]
        fn $test() {
            reads_the_same(stringify!($test), &[$(($key, $value)),+]);
        }
    };
}

// Git's own default is to quote; fp reads names unquoted whatever is set.
setting!(quote_path, "core.quotePath" = "false");
setting!(color, "color.ui" = "always", "color.diff" = "always");
setting!(indent_heuristic, "diff.indentHeuristic" = "false");
setting!(inter_hunk_context, "diff.interHunkContext" = "9");
setting!(suppress_blank_empty, "diff.suppressBlankEmpty" = "true");
setting!(renames, "diff.renames" = "false");
setting!(rename_limit, "diff.renameLimit" = "1");
setting!(order_file, "diff.orderFile" = ".git/order");
setting!(submodule, "diff.submodule" = "log");
setting!(ignore_submodules, "diff.ignoreSubmodules" = "all");
setting!(auto_refresh_index, "diff.autoRefreshIndex" = "false");
setting!(show_signature, "log.showSignature" = "true");
setting!(show_root, "log.showRoot" = "false");
setting!(follow, "log.follow" = "true");
setting!(noprefix, "diff.noprefix" = "true");
setting!(mnemonic_prefix, "diff.mnemonicPrefix" = "true");
setting!(external_diff, "diff.external" = ".git/external");
setting!(driver_command, "diff.up.command" = ".git/external");
setting!(textconv, "diff.up.textconv" = ".git/upper");
setting!(algorithm, "diff.algorithm" = "histogram");
setting!(
    blame_ignore_revs,
    "blame.ignoreRevsFile" = ".git/ignore-revs"
);

/// Run from below the root, `diff.relative` would leave out every path outside the directory and
/// name the rest from there.
#[test]
fn relative() {
    let repo = Repo::empty("relative");
    let dir = repo.path();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    let below = dir.join("below");
    std::fs::create_dir(&below).unwrap();
    write("below/in.py", "a = 1\nb = 2\n");
    write("out.py", "c = 3\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-q", "-m", "one"]);
    write("below/in.py", "a = 1\nb = 20\n");
    write("out.py", "c = 30\n");
    repo.git(&["commit", "-q", "-a", "-m", "fix: two"]);
    let readings = || {
        let options = git::Options {
            max_files: 100,
            exclude: Vec::new(),
            log_args: Vec::new(),
        };
        let commits = git::mine(&below, &options).unwrap();
        let blamed = szz::mine(&below, &commits, |_, _| {}).unwrap().inducing;
        let against = Against::WorkingTree("HEAD~".into());
        [
            format!("{commits:?}"),
            format!("{blamed:?}"),
            format!("{:?}", git_diff(&below, &["-U0", "HEAD~", "HEAD"])),
            format!("{:?}", hook::changed_since(&below, Some("HEAD~"))),
            crate::review::changed_lines(&below, &against, &Default::default()).to_string(),
        ]
    };
    let plain = readings();
    let stream = crate::calibrate::stream_readings(&below).unwrap();
    let text = stream.join("\n");
    assert!(
        text.contains("below/in.py") && text.contains("out.py") && text.contains("diff --git"),
        "{text}"
    );
    for got in &plain[..4] {
        assert!(
            got.contains("below/in.py") && got.contains("out.py"),
            "{got}"
        );
    }
    assert_eq!(plain[4], "4");
    repo.git(&["config", "diff.relative", "true"]);
    assert_eq!(readings(), plain);
    assert_eq!(crate::calibrate::stream_readings(&below).unwrap(), stream);
}

/// A past commit is exported with the same bytes with `key` set as without, both whole and
/// brought up from the commit before: a file no attribute speaks of, one the repository's
/// `.gitattributes` calls text, and one it says ends its lines with CRLF.
fn exports_the_same(name: &str, key: &str, value: &str) {
    let repo = Repo::empty(name);
    let dir = repo.path();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    let files = ["plain.py", "text.txt", "own.bat"];
    write(".gitattributes", "*.txt text\n*.bat eol=crlf\n");
    let commits = ["one", "two"].map(|text| {
        for file in files {
            write(file, &format!("{text}\n"));
        }
        repo.git(&["add", "."]);
        repo.git(&["commit", "-q", "-m", text]);
        repo.git(&["rev-parse", "HEAD"])
    });
    let export = |into: &str| {
        let scratch = dir.join(".git").join(into);
        let mut reuse = ReuseTree::default();
        let trees = commits.each_ref().map(|commit| {
            let tree = reuse.prepare(&scratch, "repo", dir, commit).unwrap();
            let read = files.map(|f| std::fs::read_to_string(tree.join(f)).unwrap());
            (tree, read)
        });
        assert_eq!(trees[0].0, trees[1].0, "the second is brought up in place");
        trees.map(|(_, read)| read)
    };
    let plain = export("without");
    assert_eq!(
        plain,
        [["one\n", "one\n", "one\r\n"], ["two\n", "two\n", "two\r\n"]]
    );
    let stream = crate::calibrate::stream_readings(dir).unwrap();
    assert!(!stream.is_empty());
    repo.git(&["config", key, value]);
    assert_eq!(export("with"), plain);
    assert_eq!(crate::calibrate::stream_readings(dir).unwrap(), stream);
}

#[test]
fn autocrlf() {
    exports_the_same("autocrlf", "core.autocrlf", "true");
}

#[test]
fn eol() {
    exports_the_same("eol", "core.eol", "crlf");
}
