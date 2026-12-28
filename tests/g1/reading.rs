//! "Read these first": fp's reading list for a change, ordered by what agents read.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::Command;

use footprint::project::{Options, Project};
use footprint::reading::{Candidate, read_first, rule};

fn fixture() -> (Project, Vec<String>, PathBuf) {
    let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rust"));
    let options = Options {
        history: false,
        agents_db: None,
        ..Options::default()
    };
    let p = Project::load(std::slice::from_ref(&root), &options).unwrap();
    let rel = {
        let relative = footprint::overview::relative_to(&p.base);
        p.files
            .iter()
            .map(|f| relative(&f.path).unwrap_or_default())
            .collect()
    };
    (p, rel, root)
}

#[test]
fn the_list_is_neighbours_of_the_change_best_first() {
    let (p, rel, root) = fixture();
    let store = p.find(&root.join("core/src/store.rs")).unwrap();
    let list = read_first(&p, &rel, &BTreeSet::from([store]), 2, 10);
    let paths: Vec<&str> = list
        .iter()
        .map(|r| r.path.rsplit("fixtures/rust/").next().unwrap())
        .collect();
    // store.rs uses lib.rs and kind.rs; app's main.rs and cmd.rs use it. The same package's
    // files come before the other crate's.
    assert_eq!(
        paths,
        [
            "core/src/kind.rs",
            "core/src/lib.rs",
            "app/src/cmd.rs",
            "app/src/main.rs"
        ]
    );
    assert!(list[0].why.contains("used by it"));
    assert!(list[2].why.contains("uses it"));
    // The limit holds.
    assert_eq!(
        read_first(&p, &rel, &BTreeSet::from([store]), 2, 1).len(),
        1
    );
}

#[test]
fn the_rule_puts_shared_neighbours_first_and_distant_files_last() {
    let base = Candidate {
        id: 0,
        task: 0,
        path: String::new(),
        hop: 1,
        dependent: false,
        links: 1,
        same_dir: false,
        same_package: false,
        tokens: 100,
        afferent: 0,
        is_test: false,
        module_root: false,
        read: false,
    };
    let both_ways = Candidate {
        dependent: true,
        ..base.clone()
    };
    let shared = Candidate {
        links: 2,
        ..base.clone()
    };
    let far = Candidate {
        hop: 2,
        ..base.clone()
    };
    assert!(rule(&both_ways) > rule(&base));
    assert!(rule(&shared) > rule(&base));
    assert!(rule(&far) < rule(&base));
}

#[test]
fn show_takes_several_files() {
    let (_, _, root) = fixture();
    let fp = env!("CARGO_BIN_EXE_fp");
    let run = |args: &[&str]| {
        Command::new(fp)
            .args(args)
            .args(["--no-history", "--no-agents", "--json", "--root"])
            .arg(&root)
            .current_dir(&root)
            .output()
            .unwrap()
    };
    let one = run(&["show", "core/src/store.rs"]);
    assert!(one.status.success());
    let v: serde_json::Value = serde_json::from_slice(&one.stdout).unwrap();
    assert!(v["read_first"].as_array().unwrap().len() >= 2);
    let two = run(&["show", "core/src/store.rs", "app/src/cmd.rs"]);
    assert!(two.status.success());
    let v: serde_json::Value = serde_json::from_slice(&two.stdout).unwrap();
    assert_eq!(v["files"].as_array().unwrap().len(), 2);
    // cmd.rs is being changed, so it isn't on the list.
    let listed: Vec<&str> = v["read_first"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["path"].as_str().unwrap())
        .collect();
    assert!(!listed.iter().any(|p| p.ends_with("app/src/cmd.rs")));
}
