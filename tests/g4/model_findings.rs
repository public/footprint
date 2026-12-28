//! `fp show` prints an area's model finding where `fp report models` calls a difference.

use std::path::Path;
use std::process::Command;

use footprint::branches::ModelShare;
use footprint::mine::outcomes::{Outcome, into_db};

fn row(issue: &str, area: &str, model: &str, first_pass: bool) -> Outcome {
    Outcome {
        issue: Some(issue.into()),
        branch: format!("agent/{issue}"),
        merged: issue.into(),
        merged_at: "2026-12-10T10:00:00Z".into(),
        areas: vec![area.into()],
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

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}");
}

#[test]
fn an_area_with_enough_beads_gets_its_finding_and_a_small_one_none() {
    let dir = std::env::temp_dir().join(format!("fp-model-findings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for c in ["a", "b"] {
        std::fs::create_dir_all(dir.join(format!("crates/{c}/src"))).unwrap();
        std::fs::write(
            dir.join(format!("crates/{c}/Cargo.toml")),
            "[package]\nname = \"x\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.join(format!("crates/{c}/src/lib.rs")),
            "pub fn f() -> u32 {\n    1\n}\n",
        )
        .unwrap();
    }
    // Code with findings of its own, so there is a ranking to leave alone.
    let busy: String = (0..6)
        .map(|i| {
            format!(
                "pub fn g{i}() {{\n    let _ = std::fs::read(\"x\");\n    let _ = std::fs::read(\"y\");\n    let _ = std::fs::read(\"z\");\n}}\n"
            )
        })
        .collect();
    std::fs::write(dir.join("crates/b/src/lib.rs"), busy).unwrap();
    git(&dir, &["init", "-q"]);
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "init"]);

    let data = dir.join("data");
    let db = data.join("footprint/footprint.db");
    let show = |file: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_fp"))
            .env("XDG_DATA_HOME", &data)
            .current_dir(&dir)
            .args(["show", file, "--no-history"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };

    let overview = || {
        let out = Command::new(env!("CARGO_BIN_EXE_fp"))
            .env("XDG_DATA_HOME", &data)
            .current_dir(&dir)
            .args(["--json", "--no-history"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let before = overview();
    assert!(before.get("area_findings").is_none());

    // No database: no finding, no error.
    assert!(!show("crates/a/src/lib.rs").contains("first time"));

    let mut conn = footprint::db::open(&db, std::time::Duration::from_secs(5)).unwrap();
    // No table rows for this repository yet: the same.
    assert!(!show("crates/a/src/lib.rs").contains("first time"));
    let mut rows = Vec::new();
    for i in 0..6 {
        rows.push(row(&format!("o{i}"), "crates/a", "opus", true));
        rows.push(row(&format!("s{i}"), "crates/a", "sonnet", false));
    }
    for i in 0..2 {
        rows.push(row(&format!("ob{i}"), "crates/b", "opus", true));
        rows.push(row(&format!("sb{i}"), "crates/b", "sonnet", false));
    }
    let canonical = std::fs::canonicalize(&dir).unwrap();
    into_db(&mut conn, &canonical.to_string_lossy(), &rows, None, None).unwrap();
    drop(conn);

    // The overview names the area once, and its files' findings and their order don't change.
    let after = overview();
    let areas = after["area_findings"].as_array().unwrap();
    assert_eq!(areas.len(), 1, "{areas:?}");
    assert_eq!(areas[0]["path"], "crates/a");
    assert_eq!(before["findings"], after["findings"]);
    assert!(
        !before["findings"].as_array().unwrap().is_empty(),
        "the fixture should have findings of its own"
    );

    let text = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", &data)
        .current_dir(&dir)
        .arg("--no-history")
        .output()
        .unwrap();
    let text = String::from_utf8(text.stdout).unwrap();
    assert_eq!(
        text.matches("first time more with opus").count(),
        1,
        "{text}"
    );

    let a = show("crates/a/src/lib.rs");
    let b = show("crates/b/src/lib.rs");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        a.contains("first time more with opus than with sonnet"),
        "{a}"
    );
    assert!(
        a.contains("6/6 first pass") && a.contains("0/6 first pass"),
        "{a}"
    );
    assert!(!b.contains("first time"), "{b}");
}
