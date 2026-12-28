//! `fp report models` through the binary, from the outcomes table and from a rows file.

use std::process::Command;

use footprint::branches::ModelShare;
use footprint::events::Event;
use footprint::mine::join::{Metrics, Row};
use footprint::mine::outcomes::{Outcome, into_db};

fn row(issue: &str, model: &str, first_pass: bool, lane: &str) -> Outcome {
    Outcome {
        issue: Some(issue.into()),
        branch: format!("agent/{issue}"),
        merged: issue.into(),
        merged_at: "2026-12-10T10:00:00Z".into(),
        labels: vec![format!("lane:{lane}")],
        areas: vec!["crates/a".into()],
        first_pass,
        models: vec![ModelShare {
            model: model.into(),
            subagent: false,
            tokens: 10,
            calls: 1,
        }],
        ..Outcome::default()
    }
}

#[test]
fn models_are_compared_per_area_from_the_table() {
    let dir = std::env::temp_dir().join(format!("fp-report-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("x.db");
    let mut conn = footprint::db::open(&db, std::time::Duration::from_secs(5)).unwrap();
    let mut rows = Vec::new();
    for i in 0..6 {
        rows.push(row(&format!("o{i}"), "opus", true, "x"));
        rows.push(row(&format!("s{i}"), "sonnet", false, "x"));
    }
    rows.push(row("other", "opus", true, "y"));
    into_db(&mut conn, "/r", &rows, None, None).unwrap();
    drop(conn);
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .args(["report", "models", "--json", "--lane", "x", "--db"])
        .arg(&db)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["beads"], 12);
    let area = &v["areas"][0];
    assert_eq!(
        (area["area"].as_str(), area["status"].as_str()),
        (Some("crates/a"), Some("ok"))
    );
    assert_eq!(area["models"].as_array().unwrap().len(), 2);
    assert!(
        area["comparisons"][0]
            .as_str()
            .unwrap()
            .contains("opus higher than sonnet")
    );
}

#[test]
fn report_reads_failed_edits_from_the_activity_db() {
    let dir = std::env::temp_dir().join(format!("fp-report-failed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let repo_dir = dir.join("r");
    std::fs::create_dir_all(&repo_dir).unwrap();
    let repo = footprint::resolve::normalise(&std::path::absolute(&repo_dir).unwrap())
        .to_string_lossy()
        .into_owned();
    let db = dir.join("activity.db");
    let mut conn = footprint::db::open(&db, std::time::Duration::from_secs(5)).unwrap();
    let mut events = vec![Event::Session {
        version: footprint::events::EVENTS_VERSION,
        session: "s".into(),
        harness: "claude-code".into(),
        repo: Some(repo.clone()),
        commit: None,
        dirty: None,
        model: None,
        at: None,
    }];
    let mut rows = Vec::new();
    for i in 0..10usize {
        let path = format!("f{i}.rs");
        for _ in 0..=i {
            events.push(Event::Edit {
                at: None,
                agent: None,
                session: "s".into(),
                task: 0,
                repo: Some(repo.clone()),
                path: path.clone(),
                via: "Edit".into(),
                start_line: None,
                end_line: None,
                failed: true,
                error: Some("not unique".into()),
            });
        }
        rows.push(Row {
            kind: "change_file".into(),
            commit: format!("c{i}"),
            path,
            language: footprint::lang::Language::Rust,
            files_changed: 1,
            code_files_changed: 1,
            modules_changed: 1,
            lines_changed: 10,
            file_lines_changed: 5,
            reworked: None,
            metrics: Metrics {
                sloc: 100 + (i % 2) as u64,
                lexical_tokens: 500,
                afferent: i,
                ..Metrics::default()
            },
        });
    }
    footprint::db::append(&mut conn, "hook", &events).unwrap();
    drop(conn);
    let rows_file = dir.join("r.jsonl");
    let jsonl: String = rows
        .iter()
        .map(|r| serde_json::to_string(r).unwrap() + "\n")
        .collect();
    std::fs::write(&rows_file, jsonl).unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(&repo_dir)
        .args(["mine", "report", "--json", "--db"])
        .arg(&db)
        .args(["--repo", "."])
        .arg(&rows_file)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let afferent = v[0]["metrics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["metric"] == "afferent")
        .unwrap();
    assert_eq!(afferent["failed_n"], 10);
    assert!((afferent["with_failed"].as_f64().unwrap() - 1.0).abs() < 1e-9);
    assert!(afferent["with_failed_beyond_size"].as_f64().unwrap() > 0.9);
    // Another repository with a same-named file doesn't leak into /r's counts, and a
    // repository with no failed edits gets an empty column.
    let mut other_conn = footprint::db::open(&db, std::time::Duration::from_secs(5)).unwrap();
    let other = vec![
        Event::Session {
            version: footprint::events::EVENTS_VERSION,
            session: "t".into(),
            harness: "claude-code".into(),
            repo: Some("/other".into()),
            commit: None,
            dirty: None,
            model: None,
            at: None,
        },
        Event::Edit {
            at: None,
            agent: None,
            session: "t".into(),
            task: 0,
            repo: Some("/other".into()),
            path: "f0.rs".into(),
            via: "Edit".into(),
            start_line: None,
            end_line: None,
            failed: true,
            error: Some("not unique".into()),
        },
    ];
    let quiet = Event::Session {
        version: footprint::events::EVENTS_VERSION,
        session: "q".into(),
        harness: "claude-code".into(),
        repo: Some("/quiet".into()),
        commit: None,
        dirty: None,
        model: None,
        at: None,
    };
    footprint::db::append(&mut other_conn, "hook", &other).unwrap();
    // Its one failed edit was in a repository no session started in.
    let visit = Event::Edit {
        at: None,
        agent: None,
        session: "q".into(),
        task: 0,
        repo: Some("/visited".into()),
        path: "f0.rs".into(),
        via: "Edit".into(),
        start_line: None,
        end_line: None,
        failed: true,
        error: Some("not unique".into()),
    };
    footprint::db::append(&mut other_conn, "hook", &[quiet, visit]).unwrap();
    drop(other_conn);
    let no_counts = Command::new(env!("CARGO_BIN_EXE_fp"))
        .args(["mine", "report", "--json", "--db"])
        .arg(&db)
        .args(["--repo", "/quiet"])
        .arg(&rows_file)
        .output()
        .unwrap();
    assert!(no_counts.status.success());
    let v: serde_json::Value = serde_json::from_slice(&no_counts.stdout).unwrap();
    let afferent = v[0]["metrics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["metric"] == "afferent")
        .unwrap();
    assert_eq!(afferent["failed_n"], 0);
    assert!(afferent["with_failed"].is_null());

    // A repository that is gone keeps its records: `/other` is nowhere on this machine.
    let report = |repos: &[&str], files: usize| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_fp"));
        command.args(["mine", "report", "--json", "--db"]).arg(&db);
        for repo in repos {
            command.args(["--repo", repo]);
        }
        command.args(vec![&rows_file; files]).output().unwrap()
    };
    for repo in ["/other/", "/visited"] {
        let gone = report(&[repo], 1);
        assert!(gone.status.success(), "{repo}");
        let v: serde_json::Value = serde_json::from_slice(&gone.stdout).unwrap();
        let failed = v[0]["metrics"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["metric"] == "afferent")
            .unwrap();
        // Its records were found: the column is filled, where `/quiet`'s is empty.
        assert_eq!(failed["failed_n"], 10, "{repo}");
        assert!(failed["with_failed"].is_number(), "{repo}");
    }
    // One that is nowhere and in no record is refused, also beside a good one.
    for (repos, files) in [(&["/none"][..], 1), (&["/other", "/none"][..], 2)] {
        let out = report(repos, files);
        assert_eq!(out.status.code(), Some(2), "{repos:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            "fp: no file or directory /none\n"
        );
        assert!(out.stdout.is_empty(), "{repos:?}");
    }

    // Without --repo, the file stem `r` matches the database repository `/r`.
    let text = Command::new(env!("CARGO_BIN_EXE_fp"))
        .args(["mine", "report", "--db"])
        .arg(&db)
        .arg(&rows_file)
        .output()
        .unwrap();
    assert!(text.status.success());
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(text.contains("failed"), "{text}");
    let afferent = text
        .lines()
        .find(|l| l.trim_start().starts_with("afferent "))
        .unwrap();
    assert!(!afferent.trim_end().ends_with('-'), "{afferent}");
    let _ = std::fs::remove_dir_all(&dir);
}
