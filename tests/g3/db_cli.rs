//! `fp db import`, `export` and `stats` through the binary.

use std::process::Command;

#[test]
fn import_export_round_trip() {
    let fp = env!("CARGO_BIN_EXE_fp");
    let sample = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/events/sample.jsonl"
    );
    let db = std::env::temp_dir().join(format!("fp-db-cli-{}.db", std::process::id()));
    let db = db.to_string_lossy().into_owned();
    let run = |args: &[&str]| {
        Command::new(fp)
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .args(args)
            .output()
            .unwrap()
    };

    // Twice with --replace: still one copy.
    for _ in 0..2 {
        let out = run(&[
            "db",
            "import",
            sample,
            "--source",
            "t",
            "--replace",
            "--db",
            &db,
        ]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let exported = run(&["db", "export", "--db", &db]);
    assert!(exported.status.success());
    let original = std::fs::read_to_string(sample).unwrap();
    let parse = |t: &str| footprint::events::parse(t).unwrap();
    assert_eq!(
        parse(&String::from_utf8_lossy(&exported.stdout)),
        parse(&original)
    );

    let stats = String::from_utf8_lossy(&run(&["db", "stats", "--db", &db]).stdout).into_owned();
    assert!(stats.contains("read"), "{stats}");
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{db}{ext}"));
    }
}
