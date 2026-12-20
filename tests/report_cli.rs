//! `fp report models` through the binary, from the outcomes table and from a rows file.

use std::process::Command;

use footprint::branches::ModelShare;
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
