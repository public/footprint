//! The `fp mine` commands given a subdirectory: history's and the records' paths are from the
//! repository's root, so they answer as they do there. (`szz` is in szz.rs.)

use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn fp(dir: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "fp {args:?}: {stderr}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Two branches merged, the second fixing what the first wrote in `sub/` and `other/`, with the
/// forge's audit log of the merges. Branches name their issue as the root's footprint.toml says.
fn fixture(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("mine-subdir-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    let repo = dir.join("repo");
    for d in ["sub", "other"] {
        std::fs::create_dir_all(repo.join(d)).unwrap();
    }
    git(&repo, &["init", "-q"]);
    std::fs::write(
        repo.join("footprint.toml"),
        "[beads]\nbranch = \"topic/{id}\"\n",
    )
    .unwrap();
    let mut commits = Vec::new();
    for (value, message) in [
        (1, "feat: f"),
        (2, "change both (proj-abc1)"),
        (3, "fix: both (proj-abc2)"),
    ] {
        for f in ["sub/a.py", "other/c.py"] {
            std::fs::write(repo.join(f), format!("def f():\n    return {value}\n")).unwrap();
        }
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", message]);
        commits.push(git(&repo, &["rev-parse", "HEAD"]));
    }
    let audit: String = [("proj-abc1", 0, 1), ("proj-abc2", 1, 2)]
        .map(|(id, from, to)| {
            format!(
                "{{\"event\":\"merge\",\"ref\":\"refs/heads/topic/{id}\",\"previous_main\":\"{}\",\
                 \"sha\":\"{}\",\"at\":\"2026-01-0{to}T00:00:00Z\"}}\n",
                commits[from], commits[to]
            )
        })
        .concat();
    let file = dir.join("audit.jsonl");
    std::fs::write(&file, audit).unwrap();
    git(
        &repo,
        &["update-index", "--add", "--cacheinfo"]
            .into_iter()
            .chain([&*format!(
                "100644,{},audit.jsonl",
                git(&repo, &["hash-object", "-w", file.to_str().unwrap()])
            )])
            .collect::<Vec<_>>(),
    );
    let tree = git(&repo, &["write-tree"]);
    let log = git(&repo, &["commit-tree", "-m", "audit", &tree]);
    git(&repo, &["update-ref", "refs/mf/audit", &log]);
    git(&repo, &["reset", "-q"]);
    std::fs::write(
        dir.join("issues.json"),
        r#"[{"id":"proj-abc1","issue_type":"task"},{"id":"proj-abc2","issue_type":"bug"}]"#,
    )
    .unwrap();
    repo
}

/// An activity database (beside `repo`) with one session in it, which started at HEAD, read
/// `sub/a.py`, failed to edit it and then edited it.
fn database(repo: &Path) -> PathBuf {
    let at = |path: &str| repo.join(path).to_string_lossy().into_owned();
    let root = repo.to_string_lossy().into_owned();
    let line = |role: &str, second: u32, content: serde_json::Value| {
        serde_json::json!({"type": role, "cwd": root, "sessionId": "inst",
            "timestamp": format!("2027-01-01T10:00:0{second}Z"),
            "message": {"id": format!("m{second}"), "model": "m",
                "usage": {"input_tokens": 1, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0, "output_tokens": 1}, "content": content}})
    };
    let mut ask = line("user", 0, "fix it".into());
    ask["origin"] = serde_json::json!({"kind": "human"});
    let lines = [
        ask,
        line(
            "assistant",
            1,
            serde_json::json!([{"type": "tool_use", "id": "r", "name": "Read",
            "input": {"file_path": at("sub/a.py")}}]),
        ),
        line(
            "user",
            2,
            serde_json::json!([{"type": "tool_result", "tool_use_id": "r",
            "content": "def f():\n"}]),
        ),
        line(
            "assistant",
            3,
            serde_json::json!([{"type": "tool_use", "id": "e", "name": "Edit",
            "input": {"file_path": at("sub/a.py"), "old_string": "nope", "new_string": "x"}}]),
        ),
        line(
            "user",
            4,
            serde_json::json!([{"type": "tool_result", "tool_use_id": "e",
            "is_error": true, "content": "String to replace not found in file.\nString: nope"}]),
        ),
        line(
            "assistant",
            5,
            serde_json::json!([{"type": "tool_use", "id": "w", "name": "Edit",
            "input": {"file_path": at("sub/a.py"), "old_string": "3", "new_string": "4"}}]),
        ),
        line(
            "user",
            6,
            serde_json::json!([{"type": "tool_result", "tool_use_id": "w",
            "content": "ok"}]),
        ),
    ];
    let dir = repo.parent().unwrap();
    let transcript = dir.join("inst.jsonl");
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(&transcript, text).unwrap();
    let db = dir.join("activity.db");
    fp(
        repo,
        &[
            "mine",
            "sessions",
            "--into-db",
            "--db",
            db.to_str().unwrap(),
            transcript.to_str().unwrap(),
        ],
    );
    // A transcript doesn't say which commit a task started at; hooks do.
    let head = git(repo, &["rev-parse", "HEAD"]);
    let conn = rusqlite::Connection::open(&db).unwrap();
    let set = conn
        .execute(
            "UPDATE events SET commit_sha = ?1 WHERE kind = 'task'",
            [&head],
        )
        .unwrap();
    assert_eq!(set, 1);
    db
}

/// The output of `fp <args> <repo>` at the root, and given the subdirectory by name and from
/// inside it.
fn three_ways(repo: &Path, args: &[&str]) -> [String; 3] {
    let run = |from: &Path, repo: &str| fp(from, &[args, &[repo]].concat());
    [
        run(repo, "."),
        run(repo, "sub"),
        run(&repo.join("sub"), "."),
    ]
}

#[test]
fn waste_counts_the_later_fixes_from_a_subdirectory() {
    let repo = fixture("waste");
    let bugs = repo.parent().unwrap().join("bugs.txt");
    std::fs::write(&bugs, "proj-abc2\n").unwrap();
    let args = [
        "mine",
        "waste",
        "--json",
        "--min-changes",
        "1",
        "--bugs",
        bugs.to_str().unwrap(),
    ];
    // The files listed are those under the directory given.
    for out in three_ways(&repo, &args) {
        let report: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(report["fixed_later"], 1, "{report}");
    }
}

#[test]
fn outcomes_from_a_subdirectory_is_as_from_the_root() {
    let repo = fixture("outcomes");
    let dir = repo.parent().unwrap();
    let (issues, db) = (dir.join("issues.json"), dir.join("activity.db"));
    let args = [
        "mine",
        "outcomes",
        "--issues",
        issues.to_str().unwrap(),
        "--db",
        db.to_str().unwrap(),
    ];
    let [root, by_name, within] = three_ways(&repo, &args);
    let first: serde_json::Value = serde_json::from_str(root.lines().next().unwrap()).unwrap();
    assert_eq!(first["issue"], "proj-abc1", "{first}");
    assert!(first["base_files"]["other/c.py"].is_object(), "{first}");
    assert_eq!(by_name, root);
    assert_eq!(within, root);
}

#[test]
fn context_from_a_subdirectory_finds_the_same_tasks() {
    let repo = fixture("context");
    let db = database(&repo);
    let gold = repo.parent().unwrap().join("gold.jsonl");
    let patch = "--- a/sub/a.py\n+++ b/sub/a.py\n@@ -2 +2 @@\n-    return 3\n+    return 4\n";
    let line = serde_json::json!({"instance_id": "inst", "patch": patch});
    std::fs::write(&gold, format!("{line}\n")).unwrap();
    let args = [
        "mine",
        "context",
        "--json",
        "--db",
        db.to_str().unwrap(),
        "--gold",
        gold.to_str().unwrap(),
    ];
    let [root, by_name, within] = three_ways(&repo, &args);
    assert!(root.contains("\"session\":\"inst\""), "{root}");
    assert_eq!(by_name, root);
    assert_eq!(within, root);
}

#[test]
fn report_reads_the_failed_edits_of_a_subdirectorys_repository() {
    let repo = fixture("report");
    let db = database(&repo);
    let rows = repo.parent().unwrap().join("repo.jsonl");
    std::fs::write(&rows, fp(&repo, &["mine", "join"])).unwrap();
    let args = [
        "mine",
        "report",
        "--json",
        "--db",
        db.to_str().unwrap(),
        rows.to_str().unwrap(),
        "--repo",
    ];
    let [root, by_name, within] = three_ways(&repo, &args);
    assert!(root.contains("\"failed_n\":4"), "{root}");
    assert_eq!(by_name, root);
    assert_eq!(within, root);
}

#[test]
fn outcomes_of_a_bare_repository_is_its_own_not_that_of_the_one_around_it() {
    let repo = fixture("bare");
    let dir = repo.parent().unwrap();
    let around = dir.join("around");
    std::fs::create_dir_all(&around).unwrap();
    git(&around, &["init", "-q"]);
    git(
        &around,
        &["commit", "-q", "--allow-empty", "-m", "feat: around"],
    );
    // A mirror carries refs/mf/audit too.
    git(dir, &["clone", "-q", "--mirror", "repo", "beside.git"]);
    git(
        &around,
        &["clone", "-q", "--mirror", "../repo", "inside.git"],
    );
    let db = dir.join("activity.db");
    let args = ["mine", "outcomes", "--db", db.to_str().unwrap()];
    let run = |from: &Path, repo: &str| fp(from, &[&args[..], &[repo]].concat());
    let alone = run(dir, "beside.git");
    assert_eq!(alone.lines().count(), 2, "{alone}");
    assert_eq!(run(&around, "../beside.git"), alone);
    assert_eq!(run(&around, "inside.git"), alone);
}

/// The activity database holds paths as they were used, so a repository reached through a link
/// is looked up by that spelling, from its root or a subdirectory.
#[test]
fn report_through_a_link_keeps_the_links_spelling() {
    let repo = fixture("report-link");
    let dir = repo.parent().unwrap();
    let link = dir.join("linked");
    std::os::unix::fs::symlink(&repo, &link).unwrap();
    let db = database(&link);
    let rows = dir.join("repo.jsonl");
    std::fs::write(&rows, fp(&repo, &["mine", "join"])).unwrap();
    let args = [
        "mine",
        "report",
        "--json",
        "--db",
        db.to_str().unwrap(),
        rows.to_str().unwrap(),
        "--repo",
    ];
    for given in ["linked", "linked/sub"] {
        let out = fp(dir, &[&args[..], &[given]].concat());
        assert!(out.contains("\"failed_n\":4"), "{given}: {out}");
    }
}

/// The history, the trees and the module names of a bare repository, or of one a link leads
/// into, are its own, though another repository lies around the path given.
#[test]
fn git_join_and_reads_take_nothing_from_the_repository_around_the_path_given() {
    let repo = fixture("around").canonicalize().unwrap();
    let dir = repo.parent().unwrap();
    std::fs::create_dir_all(repo.join("sub/inner")).unwrap();
    for (value, message) in [(1, "feat: inner"), (2, "fix: inner")] {
        let code = format!("def g():\n    return {value}\n");
        std::fs::write(repo.join("sub/inner/b.py"), code).unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", message]);
    }
    // Read by mistake, this manifest makes `sub/inner` a module of its own.
    let around = dir.join("around");
    std::fs::create_dir_all(around.join("sub/inner")).unwrap();
    std::fs::write(around.join("sub/inner/Cargo.toml"), "").unwrap();
    git(&around, &["init", "-q"]);
    git(&around, &["add", "-A"]);
    git(&around, &["commit", "-q", "-m", "feat: around"]);
    git(dir, &["clone", "-q", "--bare", "repo", "beside.git"]);
    git(&around, &["clone", "-q", "--bare", "../repo", "inside.git"]);
    std::os::unix::fs::symlink(repo.join("sub"), around.join("link")).unwrap();
    std::os::unix::fs::symlink(repo.join("sub"), dir.join("outlink")).unwrap();
    let cases = [
        (around.as_path(), "../beside.git"),
        (&around, "inside.git"),
        (&around, "link"),
        (dir, "outlink"),
    ];
    for command in ["git", "join"] {
        let own = fp(&repo, &["mine", command]);
        assert!(own.contains("sub/inner/b.py"), "{command}: {own}");
        for (from, given) in cases {
            assert_eq!(
                fp(from, &["mine", command, given]),
                own,
                "{command} {given}"
            );
        }
    }
    let db = database(&repo);
    let args = ["mine", "reads", "--json", "--db", db.to_str().unwrap()];
    let own = fp(&repo, &args);
    assert!(own.contains("\"repo\":\"repo\""), "{own}");
    // A bare repository has no sessions of its own to report on.
    for (from, given) in &cases[2..] {
        assert_eq!(fp(from, &[&args[..], &[given]].concat()), own, "{given}");
    }
}

/// `repo`, a bare mirror of it beside it and one inside another repository, `around`.
fn mirrored(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let repo = fixture(name).canonicalize().unwrap();
    let dir = repo.parent().unwrap().to_path_buf();
    let around = dir.join("around");
    std::fs::create_dir_all(&around).unwrap();
    git(&around, &["init", "-q"]);
    git(
        &around,
        &["commit", "-q", "--allow-empty", "-m", "feat: around"],
    );
    git(&dir, &["clone", "-q", "--mirror", "repo", "beside.git"]);
    git(
        &around,
        &["clone", "-q", "--mirror", "../repo", "inside.git"],
    );
    (repo, dir, around)
}

#[test]
fn reads_refuses_a_bare_repository() {
    let (repo, dir, around) = mirrored("reads-bare");
    let db = database(&repo);
    let args = ["mine", "reads", "--json", "--db", db.to_str().unwrap()];
    std::os::unix::fs::symlink("inside.git", around.join("link")).unwrap();
    std::os::unix::fs::symlink("inside.git/refs", around.join("deep")).unwrap();
    // With this git finds no bare repository by itself.
    let explicit = dir.join("explicit.gitconfig");
    std::fs::write(&explicit, "[safe]\n\tbareRepository = explicit\n").unwrap();
    for config in [Path::new("/dev/null"), &explicit] {
        for (from, given) in [
            (&around, "../beside.git"),
            (&around, "inside.git"),
            (&around, "inside.git/refs"),
            (&around, "link"),
            (&around, "deep"),
            (&dir, "beside.git"),
        ] {
            // Named after a repository that can be reported on, still nothing is printed.
            let out = Command::new(env!("CARGO_BIN_EXE_fp"))
                .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
                .env("GIT_CONFIG_GLOBAL", config)
                .current_dir(from)
                .args(args)
                .args([repo.to_str().unwrap(), given])
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(!out.status.success(), "{given}: {stderr}");
            assert!(out.stdout.is_empty(), "{given}");
            let said = format!("{given} is a bare repository: it has no work tree");
            assert!(stderr.contains(&said), "{given}: {stderr}");
        }
    }
    // The path given is asked about, not what `GIT_DIR` names.
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .env("GIT_DIR", dir.join("beside.git"))
        .args(args)
        .arg(&repo)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    // Nor what these name: with either, git would not call the path's repository bare.
    for (variable, names) in [
        ("GIT_WORK_TREE", repo.clone()),
        ("GIT_COMMON_DIR", repo.join(".git")),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_fp"))
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .env(variable, names)
            .current_dir(&around)
            .args(args)
            .arg("inside.git")
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{variable}: {stderr}");
        assert!(out.stdout.is_empty(), "{variable}");
        let said = "inside.git is a bare repository";
        assert!(stderr.contains(said), "{variable}: {stderr}");
    }
    // A directory with a `.git` git can't read is not taken for the bare repository around it.
    let broken = around.join("inside.git/refs/broken");
    std::fs::create_dir(&broken).unwrap();
    std::fs::write(broken.join(".git"), "not a gitfile\n").unwrap();
    for config in [Path::new("/dev/null"), &explicit] {
        let out = Command::new(env!("CARGO_BIN_EXE_fp"))
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .env("GIT_CONFIG_GLOBAL", config)
            .current_dir(&around)
            .args(args)
            .arg("inside.git/refs/broken")
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!stderr.contains("is a bare repository"), "{stderr}");
    }
    // A linked work tree has one, whichever kind of repository it is linked to.
    git(&repo, &["worktree", "add", "-q", "--detach", "../linked"]);
    git(
        &dir.join("beside.git"),
        &["worktree", "add", "-q", "--detach", "../of-bare", "HEAD"],
    );
    for given in ["linked", "of-bare"] {
        let out = fp(&dir, &[&args[..], &[given]].concat());
        assert!(out.contains(&format!("\"repo\":\"{given}\"")), "{out}");
    }
    // Set bare though it has a work tree: git calls it bare, and so does `reads`.
    git(&repo, &["config", "core.bare", "true"]);
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .current_dir(&dir)
        .args(args)
        .arg("repo")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("repo is a bare repository"), "{out:?}");
}

#[test]
fn waste_takes_nothing_from_the_repository_around_the_path_given() {
    let (repo, dir, around) = mirrored("waste-around");
    let bugs = dir.join("bugs.txt");
    std::fs::write(&bugs, "proj-abc2\n").unwrap();
    std::os::unix::fs::symlink(repo.join("sub"), around.join("link")).unwrap();
    std::os::unix::fs::symlink(repo.join("sub"), dir.join("outlink")).unwrap();
    let args = [
        "mine",
        "waste",
        "--json",
        "--min-changes",
        "1",
        "--bugs",
        bugs.to_str().unwrap(),
    ];
    let run = |from: &Path, given: &str| -> serde_json::Value {
        serde_json::from_str(&fp(from, &[&args[..], &[given]].concat())).unwrap()
    };
    let sub = run(&repo, "sub");
    assert_eq!(sub["repo"], "repo");
    assert!(sub.to_string().contains("sub/a.py"), "{sub}");
    assert_eq!(run(&around, "link"), sub, "link");
    assert_eq!(run(&dir, "outlink"), sub, "outlink");
    let alone = run(&dir, "beside.git");
    assert_eq!(alone["repo"], "beside.git");
    assert_eq!(run(&around, "../beside.git"), alone);
    assert_eq!(run(&around, "inside.git")["repo"], "inside.git");
    // `core.bare` on a repository that has a work tree takes nothing from `waste`.
    let whole = run(&dir, "repo");
    assert!(whole.to_string().contains("sub/a.py"), "{whole}");
    git(&repo, &["config", "core.bare", "true"]);
    assert_eq!(run(&dir, "repo"), whole, "core.bare");
}
