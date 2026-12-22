//! `fp mine sessions` reads a transcript line by line and streams its records, so its memory
//! does not grow with the size of a session file.

use std::io::{BufWriter, Write};
use std::process::Command;

use serde_json::json;

#[test]
fn a_large_session_is_mined_within_a_small_memory_limit() {
    let dir = std::env::temp_dir().join(format!("fp-session-stream-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let repo = dir.join("repo");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::write(repo.join("src/a.rs"), "fn a() {}\n").unwrap();
    let transcript = dir.join("session.jsonl");
    let cwd = repo.to_string_lossy().into_owned();
    // 600 reads with 64 KiB of output each: about 40 MiB, well over a whole-session read's
    // budget once lines are parsed into values.
    let text = "x".repeat(64 * 1024);
    let mut out = BufWriter::new(std::fs::File::create(&transcript).unwrap());
    let mut line = |v: serde_json::Value| {
        serde_json::to_writer(&mut out, &v).unwrap();
        out.write_all(b"\n").unwrap();
    };
    line(
        json!({"type":"session","version":3,"id":"s","timestamp":"2026-12-09T12:00:00.000Z","cwd":cwd}),
    );
    line(
        json!({"type":"message","id":"u","timestamp":"2026-12-09T12:00:01.000Z","message":{"role":"user","content":"go"}}),
    );
    for i in 0..600 {
        line(
            json!({"type":"message","id":format!("a{i}"),"timestamp":"2026-12-09T12:00:02.000Z",
            "message":{"role":"assistant","model":"m","usage":{"input":1},
            "content":[{"type":"toolCall","id":format!("t{i}"),"name":"read","arguments":{"path":"src/a.rs"}}]}}),
        );
        line(
            json!({"type":"message","id":format!("r{i}"),"timestamp":"2026-12-09T12:00:03.000Z",
            "message":{"role":"toolResult","toolCallId":format!("t{i}"),"toolName":"read","isError":false,
            "content":[{"type":"text","text":text}]}}),
        );
    }
    out.flush().unwrap();
    drop(out);

    let db = dir.join("fp.db");
    let output = Command::new("sh")
        .arg("-c")
        .arg("ulimit -v 80000; exec \"$@\"")
        .arg("sh")
        .arg(env!("CARGO_BIN_EXE_fp"))
        .arg("mine")
        .arg("sessions")
        .arg(&transcript)
        .args(["--harness", "pi", "--into-db", "--db"])
        .arg(&db)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("stored 1 session"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let conn = rusqlite::Connection::open(&db).unwrap();
    let reads: i64 = conn
        .query_row("SELECT COUNT(*) FROM events WHERE kind = 'read'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(reads, 600);
    let _ = std::fs::remove_dir_all(&dir);
}
