//! The `[copies]` table sets who is advised (src/clones/advice.rs); in this change no command
//! reads it: output is the same whatever it says, and `--json` lists every pair.

#[path = "common/fence.rs"]
mod fence;

use std::path::Path;
use std::process::Command;

const BODY: &str = r#"
def total(items, rate):
    result = 0
    for item in items:
        if item.price > 0 and item.qty > 0:
            line = item.price * item.qty
            result = result + line
        else:
            log.warn("bad item", item.name)
    if rate > 0:
        result = result + result * rate
    audit.record("total", result, len(items))
    return result
"#;

fn project(name: &str, toml: Option<&str>) -> std::path::PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(name)
        .join("proj");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    fence::fence(&root);
    for dir in ["examples", "src"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    std::fs::write(root.join("examples/a.py"), BODY).unwrap();
    std::fs::write(root.join("src/b.py"), BODY.replace("total", "grand")).unwrap();
    if let Some(t) = toml {
        std::fs::write(root.join("footprint.toml"), t).unwrap();
    }
    root
}

fn run(root: &Path, args: &[&str]) -> Vec<u8> {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args(args)
        .arg(root)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

#[test]
fn json_lists_a_pair_under_examples_whatever_the_table_says() {
    for (name, toml) in [
        ("copies-none", None),
        ("copies-off", Some("[copies]\nadvice = false\n")),
        ("copies-on", Some("[copies]\nadvice = true\n")),
        (
            "copies-empty-skip",
            Some("[copies]\nadvice = true\nskip = []\n"),
        ),
    ] {
        let root = project(name, toml);
        let out = run(&root, &["--json", "--no-history", "--no-agents"]);
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        let listed: usize = v["files"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|f| f["functions"].as_array().unwrap())
            .map(|f| f["copies"].as_array().map_or(0, Vec::len))
            .sum();
        assert_eq!(listed, 2, "{name}: both sides list the pair");
    }
}

#[test]
fn text_output_is_the_same_with_the_advice_off_on_or_unset() {
    let outputs = |args: &[&str]| -> Vec<Vec<u8>> {
        [
            ("copies-t-none", None),
            ("copies-t-off", Some("[copies]\nadvice = false\n")),
            ("copies-t-on", Some("[copies]\nadvice = true\n")),
        ]
        .map(|(name, toml)| {
            // The root is part of some output; compare with it replaced.
            let root = project(name, toml);
            let text =
                String::from_utf8_lossy(&run(&root, args)).replace(root.to_str().unwrap(), "ROOT");
            text.into_bytes()
        })
        .to_vec()
    };
    for args in [
        &["--no-history", "--no-agents"][..],
        &["overview", "--no-history", "--no-agents"][..],
    ] {
        let o = outputs(args);
        assert_eq!(o[0], o[1], "{args:?}: off differs from unset");
        assert_eq!(o[0], o[2], "{args:?}: on differs from unset");
    }
}
