//! Co-change and ripple from a small history built in a temporary git repository.

use std::path::Path;
use std::process::Command;

use footprint::graph;
use footprint::history;
use footprint::mine::git::{Options, mine};
use footprint::mine::join;
use footprint::walk::measure_all;

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .env("GIT_AUTHOR_NAME", "T")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "T")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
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
fn co_change_ripple_and_renames() {
    let dir = std::env::temp_dir().join(format!("fp-history-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q"]);

    // b.py depends on a.py.
    commit(
        &dir,
        &[
            ("a.py", "X = 1\n"),
            ("b.py", "import a\n"),
            ("c.py", "Y = 1\n"),
        ],
        "1",
    );
    commit(
        &dir,
        &[("a.py", "X = 2\n"), ("b.py", "import a\nZ = 1\n")],
        "2",
    );
    commit(
        &dir,
        &[("a.py", "X = 3\n"), ("b.py", "import a\nZ = 2\n")],
        "3",
    );
    commit(&dir, &[("a.py", "X = 4\n"), ("c.py", "Y = 2\n")], "4");
    git(&dir, &["mv", "c.py", "d.py"]);
    git(&dir, &["commit", "-q", "-m", "5"]);
    commit(&dir, &[("a.py", "X = 5\n"), ("d.py", "Y = 3\n")], "6");

    let (files, _) = measure_all(
        std::slice::from_ref(&dir),
        &[],
        &footprint::testcode::TestRules::default(),
    )
    .unwrap();
    let graph = graph::build(&files, 2, &footprint::config::Config::default().tests);
    let options = Options {
        max_files: 50,
        exclude: Vec::new(),
        log_args: Vec::new(),
    };
    let commits = mine(&dir, &options).unwrap();
    let hist = history::analyse(&files, &graph, &dir, &commits);
    let _ = std::fs::remove_dir_all(&dir);

    let of = |name: &str| {
        let id = files.iter().position(|f| f.path.ends_with(name)).unwrap();
        hist[id].clone()
    };
    let a = of("a.py");
    // Commits 1, 2, 3, 4 and 6.
    assert_eq!(a.changes, 5);
    // b.py (commits 1-3) and d.py, which was c.py in commits 1 and 4: renames are followed.
    assert_eq!(a.co_changed, 2);
    assert_eq!(a.co_changed_across_modules, 0);
    // Its partners, most first: b.py (commits 1-3) and d.py (1, 4 as c.py, and 6).
    let names: Vec<(&str, u32)> = a
        .partners
        .iter()
        .map(|&(p, n, _)| (files[p].path.rsplit('/').next().unwrap(), n))
        .collect();
    assert_eq!(names, [("b.py", 3), ("d.py", 3)]);
    // Its dependent b.py changed with it in 3 of its 5 changes.
    assert_eq!(a.ripple, Some(0.6));
    // Nothing depends on b.py.
    assert_eq!(of("b.py").ripple, None);
    // As c.py in commits 1 and 4, the rename itself (5), and 6.
    assert_eq!(of("d.py").changes, 4);
    // Its co-changes split evenly over two partners: one bit; b.py's all go to a.py: none.
    assert_eq!(a.co_change_entropy, Some(1.0));
    assert_eq!(of("b.py").co_change_entropy, Some(0.0));
    // d.py changes with a.py and neither imports the other: hidden; b.py imports a.py.
    assert_eq!(a.hidden_co_changed, 1);
    let d = files.iter().position(|f| f.path.ends_with("d.py")).unwrap();
    assert_eq!(a.hidden_partner, Some((d, 3)));
    assert_eq!(of("b.py").hidden_co_changed, 0);
    // One author; every commit made within seconds of the newest.
    assert_eq!(a.authors, 1);
    assert!(a.age_days.is_some_and(|d| d < 1.0) && a.idle_days == Some(0.0));
}

#[test]
fn join_measures_each_change_at_its_parent() {
    let dir = std::env::temp_dir().join(format!("fp-join-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q"]);
    commit(&dir, &[("a.py", "X = 1\n"), ("b.py", "import a\n")], "1");
    // Grows a.py, so its size at this change's parent is the first version's.
    commit(
        &dir,
        &[("a.py", "X = 2\nW = 1\n"), ("b.py", "import a\nZ = 1\n")],
        "2",
    );
    commit(&dir, &[("c.py", "Y = 1\n")], "3");

    let options = Options {
        max_files: 50,
        exclude: Vec::new(),
        log_args: Vec::new(),
    };
    let commits = mine(&dir, &options).unwrap();
    let joined = join::join(
        &dir,
        &commits,
        &join::Options {
            sample: 10,
            exclude: Vec::new(),
            hops: 2,
            include_bots: false,
        },
        |_, _| {},
    )
    .unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    // Commit 1 has no parent and commit 3 only adds a file: only commit 2's files are rows.
    let mut paths: Vec<&str> = joined.iter().map(|r| r.path.as_str()).collect();
    paths.sort();
    assert_eq!(paths, ["a.py", "b.py"]);
    let a = joined.iter().find(|r| r.path == "a.py").unwrap();
    assert_eq!(
        (a.files_changed, a.code_files_changed, a.modules_changed),
        (2, 2, 1)
    );
    assert_eq!(a.metrics.sloc, 1);
    assert_eq!(a.metrics.afferent, 1);
    assert_eq!(a.file_lines_changed, 3);
}

#[test]
fn modules_that_change_together() {
    use footprint::mine::git::{CommitRecord, FileChange, Message};
    let file = |module: &str| FileChange {
        path: format!("{module}/src/x.rs"),
        renamed_from: None,
        added: Some(1),
        deleted: Some(1),
        module: module.into(),
        language: Some(footprint::lang::Language::Rust),
    };
    let commit = |mods: &[&str]| CommitRecord {
        kind: "commit",
        commit: "c".into(),
        parent: "p".into(),
        time: 0,
        author: String::new(),
        co_authors: Vec::new(),
        skipped: None,
        bot: false,
        message: Message::default(),
        files: mods.iter().map(|m| file(m)).collect(),
    };
    // a and b change together 5 times; c changes alone 9 times and with a once.
    let mut commits: Vec<CommitRecord> = (0..5).map(|_| commit(&["a", "b"])).collect();
    commits.extend((0..9).map(|_| commit(&["c"])));
    commits.push(commit(&["a", "c"]));
    let pairs = history::module_pairs(&commits, 5, 5);
    assert_eq!(pairs.len(), 1);
    let p = &pairs[0];
    assert_eq!((p.a.as_str(), p.b.as_str(), p.together), ("a", "b", 5));
    assert_eq!((p.a_changes, p.b_changes), (6, 5));
}

/// Co-authors named in the trailer block at the end of a commit message count as authors of
/// the files the commit changed, alongside the commit author.
#[test]
fn co_authors_in_the_trailer_block_count_as_authors() {
    let dir = std::env::temp_dir().join(format!("fp-history-coauthors-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q"]);
    commit(&dir, &[("a.py", "X = 1\n")], "1");
    commit(
        &dir,
        &[("a.py", "X = 2\n")],
        "2\n\nCo-authored-by: One <one@example.com>\nCo-authored-by: Two <two@example.com>\n",
    );
    // A different case of an existing address is the same author; a bot and the commit author
    // are not extra authors. A trailer outside the final trailer block is not a trailer.
    commit(
        &dir,
        &[("a.py", "X = 3\n")],
        "3\n\nCo-authored-by: ONE <ONE@EXAMPLE.COM>\nCo-authored-by: Bot <dependabot[bot]@users.noreply.github.com>\nCo-authored-by: Three <three@example.com>\nCo-authored-by: T <T@EXAMPLE.COM>\n",
    );
    commit(
        &dir,
        &[("a.py", "X = 4\n")],
        "4\n\nCo-authored-by: Outside <outside@example.com>\n\nNot a trailer block.\n",
    );
    // A bracketed value without an @ names nobody: it is not an author.
    commit(
        &dir,
        &[("a.py", "X = 5\n")],
        "5\n\nCo-authored-by: Junk <not-an-email>\n",
    );
    // A commit whose author looks like a bot stays a bot's commit, even with a human co-author.
    std::fs::write(dir.join("a.py"), "X = 6\n").unwrap();
    git(&dir, &["add", "-A"]);
    let bot = Command::new("git")
        .arg("-C")
        .arg(&dir)
        .env("GIT_AUTHOR_NAME", "Bot")
        .env(
            "GIT_AUTHOR_EMAIL",
            "dependabot[bot]@users.noreply.github.com",
        )
        .env("GIT_COMMITTER_NAME", "Bot")
        .env(
            "GIT_COMMITTER_EMAIL",
            "dependabot[bot]@users.noreply.github.com",
        )
        .args([
            "commit",
            "-q",
            "-m",
            "5\n\nCo-authored-by: Human <human@example.com>\n",
        ])
        .status()
        .unwrap();
    assert!(bot.success());

    let (files, _) = measure_all(
        std::slice::from_ref(&dir),
        &[],
        &footprint::testcode::TestRules::default(),
    )
    .unwrap();
    let graph = graph::build(&files, 2, &footprint::config::Config::default().tests);
    let options = Options {
        max_files: 50,
        exclude: Vec::new(),
        log_args: Vec::new(),
    };
    let commits = mine(&dir, &options).unwrap();
    let hist = history::analyse(&files, &graph, &dir, &commits);
    let _ = std::fs::remove_dir_all(&dir);

    let a = files.iter().position(|f| f.path.ends_with("a.py")).unwrap();
    assert_eq!(hist[a].authors, 4);
}
