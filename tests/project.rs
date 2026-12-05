//! A project loaded with every source: code, git history and agent activity, and the commands
//! that use it.

use std::path::{Path, PathBuf};
use std::process::Command;

use footprint::overview::Source;
use footprint::project::{Options, Project};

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

/// A repository whose a.py changed six times, and a database where agents read 30 kB of it.
fn repo(name: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("fp-project-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = footprint::resolve::normalise(&std::fs::canonicalize(&dir).unwrap());
    git(&dir, &["init", "-q"]);
    for i in 0..6 {
        std::fs::write(dir.join("a.py"), format!("X = {i}\n")).unwrap();
        std::fs::write(dir.join("b.py"), "import a\n").unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", &i.to_string()]);
    }

    let data = dir.join(".fp-data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(dir.join(".gitignore"), ".fp-data/\n").unwrap();
    let repo = dir.display();
    let records = format!(
        r#"{{"kind":"session","version":1,"session":"s1","harness":"claude-code","repo":"{repo}","at":"2026-12-05T10:00:00Z"}}
{{"kind":"task","session":"s1","task":0,"at":"2026-12-05T10:00:01Z"}}
{{"kind":"read","session":"s1","task":0,"path":"a.py","bytes":30000,"via":"Read"}}
"#
    );
    let db = data.join("footprint.db");
    let mut conn = footprint::db::open(&db, std::time::Duration::from_secs(1)).unwrap();
    footprint::db::append(
        &mut conn,
        "test",
        &footprint::events::parse(&records).unwrap(),
    )
    .unwrap();
    (dir, data)
}

#[test]
fn loads_every_source_and_finds_by_file() {
    let (dir, data) = repo("load");
    let options = Options {
        agents_db: Some(data.join("footprint.db")),
        ..Options::default()
    };
    let project = Project::load(std::slice::from_ref(&dir), &options).unwrap();
    assert_eq!(project.repo.as_deref(), Some(dir.as_path()));
    assert_eq!(project.commits, Some(6));
    assert!(project.agents.is_some());

    let overview = project.overview();
    let a = project.find(&dir.join("a.py")).unwrap();
    let kinds: Vec<(&str, Source)> = project
        .findings_for(&overview, a)
        .iter()
        .map(|f| (f.kind, f.source))
        .collect();
    assert!(kinds.contains(&("read_heavy", Source::Agents)), "{kinds:?}");
    assert!(kinds.contains(&("churn", Source::History)), "{kinds:?}");

    // Without history or agents, only the code speaks.
    let code_only = Project::load(
        std::slice::from_ref(&dir),
        &Options {
            history: false,
            agents_db: None,
            ..Options::default()
        },
    )
    .unwrap();
    assert!(code_only.history.is_none() && code_only.agents.is_none());
    assert!(
        code_only
            .overview()
            .findings
            .iter()
            .all(|f| f.source == Source::Code)
    );
}

#[test]
fn every_finding_kind_is_listed() {
    let (dir, data) = repo("kinds");
    let options = Options {
        agents_db: Some(data.join("footprint.db")),
        ..Options::default()
    };
    let project = Project::load(&[dir], &options).unwrap();
    for f in &project.overview().findings {
        assert!(footprint::overview::KINDS.contains(&f.kind), "{}", f.kind);
    }
}

#[test]
fn show_and_check_use_the_findings() {
    let (dir, data) = repo("cli");
    let fp = env!("CARGO_BIN_EXE_fp");
    // The database lives at $XDG_DATA_HOME/footprint/footprint.db.
    let xdg = data.parent().unwrap().join(".xdg");
    std::fs::create_dir_all(xdg.join("footprint")).unwrap();
    std::fs::copy(
        data.join("footprint.db"),
        xdg.join("footprint/footprint.db"),
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(fp)
            .args(args)
            .env("XDG_DATA_HOME", &xdg)
            .current_dir(&dir)
            .output()
            .unwrap()
    };

    let shown = run(&["show", "a.py"]);
    let text = String::from_utf8_lossy(&shown.stdout);
    assert!(shown.status.success());
    assert!(
        text.contains("needs attention") && text.contains("Agents read"),
        "{text}"
    );
    assert!(text.contains("history     6 changes"), "{text}");

    let failed = run(&["check", "--findings", "churn,read_heavy"]);
    assert_eq!(failed.status.code(), Some(1));
    let text = String::from_utf8_lossy(&failed.stdout);
    assert!(
        text.contains("a.py") && text.contains("finding(s) of those kinds"),
        "{text}"
    );

    let json = run(&["check", "--findings", "churn", "--json", "--no-history"]);
    assert_eq!(json.status.code(), Some(0));
    let v: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(v["findings"].as_array().unwrap().len(), 0);

    let unknown = run(&["check", "--findings", "nonsense"]);
    assert_eq!(unknown.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("kinds are"));
}

#[test]
fn the_backlog_proposes_the_best_supported_files() {
    let (dir, data) = repo("backlog");
    let options = Options {
        agents_db: Some(data.join("footprint.db")),
        ..Options::default()
    };
    let project = Project::load(std::slice::from_ref(&dir), &options).unwrap();
    let overview = project.overview();
    let relative = footprint::overview::relative_to(&project.base);
    let rel = |p: &str| relative(p).unwrap_or_default();
    let proposals = footprint::backlog::proposals(&overview, 5, &rel);
    // a.py: agents read it (observed) and it changed most (observed).
    assert_eq!(proposals.len(), 1);
    let p = &proposals[0];
    assert_eq!((p.key.as_str(), p.path.as_str()), ("fp:a.py", "a.py"));
    assert!(p.kinds.contains(&"read_heavy") && p.kinds.contains(&"churn"));
    assert!(p.body.contains("Done when `fp show a.py`"));
    assert!(footprint::backlog::proposals(&overview, 0, &rel).is_empty());
}
