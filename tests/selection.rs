//! Which tests a change selects, under each test selection fp models, on a small workspace:
//! `b` dev-depends on `a`, `c` depends on `b`, `d` depends on nothing. Each package has a lib
//! with inline tests and an integration test.

use std::path::{Path, PathBuf};

use footprint::project::{Options, Project};

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn workspace(name: &str, extra: &[(&str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("fp-selection-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/*\"]\n\n[workspace.dependencies]\nb = { path = \"crates/b\" }\n",
    );
    let deps = [
        ("a", ""),
        ("b", "[dev-dependencies]\na = { path = \"../a\" }\n"),
        ("c", "[dependencies]\nb.workspace = true\n"),
        ("d", ""),
    ];
    for (pkg, dep) in deps {
        let dir = root.join("crates").join(pkg);
        write(
            &dir.join("Cargo.toml"),
            &format!(
                "[package]\nname = \"{pkg}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n{dep}"
            ),
        );
        write(
            &dir.join("src/lib.rs"),
            "pub fn f() -> u8 {\n    1\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn f() {\n        assert_eq!(super::f(), 1);\n    }\n}\n",
        );
        write(
            &dir.join("tests/it.rs"),
            "#[test]\nfn it() {\n    assert_eq!(1, 1);\n}\n",
        );
    }
    for (path, text) in extra {
        write(&root.join(path), text);
    }
    root
}

/// (packages, test files, everything) selected by a change to each crate's lib.rs.
fn selected(root: &Path) -> (&'static str, Vec<(usize, usize, bool)>) {
    let options = Options {
        history: false,
        agents_db: None,
        ..Options::default()
    };
    let p = Project::load(&[root.to_path_buf()], &options).unwrap();
    let sel = p.selection.as_ref().unwrap();
    let of = |pkg: &str| {
        let id = p
            .find(&root.join(format!("crates/{pkg}/src/lib.rs")))
            .unwrap();
        let s = sel.files[id].clone().unwrap();
        (s.packages, s.tests, s.everything)
    };
    (sel.tool, ["a", "b", "c", "d"].map(of).to_vec())
}

#[test]
fn cargo_test_runs_every_member_of_a_virtual_workspace() {
    let root = workspace("cargo", &[]);
    let (tool, got) = selected(&root);
    assert_eq!(tool, "cargo-test");
    // Each package: lib.rs (inline tests) and tests/it.rs.
    assert_eq!(got, vec![(4, 8, false); 4]);
}

#[test]
fn nextest_rdeps_follows_dev_dependencies_and_chains_on() {
    let root = workspace(
        "nextest",
        &[("ci/test.sh", "cargo nextest run -E \"rdeps(=$CRATE)\"\n")],
    );
    let (tool, got) = selected(&root);
    assert_eq!(tool, "nextest-rdeps");
    // rdeps(=a) is a, b and c (checked with nextest 0.9.152 on this layout:
    // docs/research/03-test-selection-tools.md, section 2.2).
    assert_eq!(
        got,
        [(3, 6, false), (2, 4, false), (1, 2, false), (1, 2, false)]
    );
}

#[test]
fn the_determinator_stops_at_a_dev_dependency_and_follows_its_rules() {
    let rules = "[[path-rule]]\nglobs = [\"ci/**\"]\nmark-changed = \"all\"\n\n[[path-rule]]\nglobs = [\"crates/d/src/**\"]\nmark-changed = [\"a\"]\npost-rule = \"skip-rules\"\n";
    let root = workspace(
        "determinator",
        &[
            ("ci/determinator/rules.toml", rules),
            ("ci/affected.py", "print(1)\n"),
        ],
    );
    let (tool, got) = selected(&root);
    assert_eq!(tool, "determinator");
    // a: a and b (b's test build has a); c builds b without its dev-dependencies.
    // d: the rule marks a too (skip-rules: and d itself), so a, b and d.
    assert_eq!(
        got,
        [(2, 4, false), (2, 4, false), (1, 2, false), (3, 6, false)]
    );
    // A change to a: b's tests run (b dev-depends on a) but nothing in b uses a, so they
    // can't be affected: b is pulled in by the dependency alone.
    let options_ = Options {
        history: false,
        agents_db: None,
        ..Options::default()
    };
    let p = Project::load(std::slice::from_ref(&root), &options_).unwrap();
    let id = p.find(&root.join("crates/a/src/lib.rs")).unwrap();
    let s = p.selection.as_ref().unwrap().files[id].clone().unwrap();
    assert_eq!(s.unneeded_packages, ["b"]);
    assert_eq!((s.unneeded_tests, s.package.as_deref()), (2, Some("a")));
    // A path the rules mark everything for.
    let options = Options {
        history: false,
        agents_db: None,
        ..Options::default()
    };
    let p = Project::load(std::slice::from_ref(&root), &options).unwrap();
    let id = p.find(&root.join("ci/affected.py")).unwrap();
    let s = p.selection.as_ref().unwrap().files[id].clone().unwrap();
    assert!(s.everything);
    assert_eq!((s.packages, s.tests), (4, 8));
}
