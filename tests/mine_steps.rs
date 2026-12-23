//! `fp mine steps`: agent steps in fp's step format, labelled by rule.

use std::io::Write;
use std::process::{Command, Stdio};

fn run(input: &str) -> Vec<serde_json::Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_fp"))
        .args(["mine", "steps"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("3 steps, 1 for the LLM"));
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn labels_steps_from_standard_input_and_marks_what_needs_the_llm() {
    let rows = run(concat!(
        r#"{"run":"r","n":0,"kind":"thought","text":"Let me look at the parser."}"#,
        "\n",
        r#"{"run":"r","n":1,"kind":"call","tool":"read","args":{"path":"src/a.py"},"out":"x","out_len":1}"#,
        "\n",
        r#"{"run":"r","n":2,"kind":"call","tool":"edit","args":{"path":"src/a.py"},"out":"old_string not unique","out_len":21,"ok":false}"#,
        "\n",
    ));
    assert_eq!(rows[0]["llm"], "thought");
    assert_eq!(rows[0]["key"], "Let me look at the parser.");
    assert_eq!(
        (rows[1]["role"].as_str(), rows[1]["target"].as_str()),
        (Some("read"), Some("new"))
    );
    assert_eq!(
        (
            rows[2]["role"].as_str(),
            rows[2]["target"].as_str(),
            rows[2]["result"].as_str()
        ),
        (Some("edit"), Some("same"), Some("not_applied"))
    );
    assert!(rows[2].get("llm").is_none());
}
