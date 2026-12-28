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
    // With timings, the unneeded package's seconds.
    let junit = root.join("junit.xml");
    std::fs::write(
        &junit,
        r#"<testsuites><testsuite name="a"><testcase name="t" classname="a" time="1.5"/></testsuite><testsuite name="b::it"><testcase name="t" classname="b::it" time="4"/></testsuite></testsuites>"#,
    )
    .unwrap();
    let timed = Project::load(
        std::slice::from_ref(&root),
        &Options {
            test_timings: Some(junit),
            ..options_.clone()
        },
    )
    .unwrap();
    let s = timed.selection.as_ref().unwrap().files[id].clone().unwrap();
    assert_eq!((s.seconds, s.unneeded_seconds), (Some(5.5), Some(4.0)));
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

/// A file compiled only under `cfg(kani)` affects no test, its own package's included; a file
/// another package embeds with `include_str!` affects that package's tests.
#[test]
fn cfg_gated_files_affect_no_test_and_embedded_files_reach_their_embedder() {
    let root = workspace(
        "gates",
        &[
            (
                "crates/a/src/lib.rs",
                "pub fn f() -> u8 {\n    1\n}\n\nmod embedded;\n\n#[cfg(kani)]\nmod proofs;\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn f() {\n        assert_eq!(super::f(), 1);\n    }\n}\n",
            ),
            ("crates/a/src/proofs.rs", "pub fn p() {}\n"),
            ("crates/a/src/embedded.rs", "pub fn e() {}\n"),
            (
                "crates/d/src/lib.rs",
                "pub const SRC: &str = include_str!(\"../../a/src/embedded.rs\");\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn f() {\n        assert!(!super::SRC.is_empty());\n    }\n}\n",
            ),
        ],
    );
    let options = Options {
        history: false,
        agents_db: None,
        ..Options::default()
    };
    let p = Project::load(std::slice::from_ref(&root), &options).unwrap();
    let sel = p.selection.as_ref().unwrap();
    let of = |rel: &str| {
        let id = p.find(&root.join(rel)).unwrap();
        (sel.files[id].clone().unwrap(), &p.graph.files[id])
    };
    // cargo test runs all 4 packages: 8 test files.
    let (proofs, g) = of("crates/a/src/proofs.rs");
    assert_eq!(g.only_under.as_deref(), Some("kani"));
    assert_eq!(g.affected_tests, 0);
    assert_eq!(proofs.only_under.as_deref(), Some("kani"));
    assert_eq!((proofs.tests, proofs.unneeded_tests), (8, 8));
    // b and c don't reach embedded.rs; d embeds it.
    let (embedded, g) = of("crates/a/src/embedded.rs");
    assert_eq!(g.only_under, None);
    assert!(g.affected_tests >= 1);
    assert_eq!(embedded.unneeded_packages, ["b", "c"]);
    assert_eq!(embedded.unneeded_tests, 4);
}

/// What a change can reach without being imported: a `#[path]` module used through its
/// binding, `impl` blocks in a child module, a crate root others use through re-exports, a
/// build script; and `#[cfg(test)]` modules are test code.
#[test]
fn reach_through_path_modules_impls_roots_and_build_scripts() {
    let root = workspace(
        "reach",
        &[
            // a: lib.rs re-exports everything; impls.rs adds methods to a type of lib.rs.
            (
                "crates/a/src/lib.rs",
                "pub mod inner;\npub use inner::Thing;\n\npub struct S;\nmod impls;\n\n#[path = \"renamed.rs\"]\nmod gw;\npub fn g() -> u8 {\n    gw::q()\n}\n\n#[cfg(test)]\nmod parity;\n",
            ),
            ("crates/a/src/inner.rs", "pub struct Thing;\n"),
            (
                "crates/a/src/impls.rs",
                "impl super::S {\n    pub fn m(&self) {}\n}\n",
            ),
            ("crates/a/src/renamed.rs", "pub fn q() -> u8 {\n    1\n}\n"),
            ("crates/a/src/parity.rs", "#[test]\nfn p() {}\n"),
            ("crates/a/build.rs", "fn main() {}\n"),
            // d uses a's re-exported Thing and S's method; b, c don't use a's code.
            (
                "crates/d/Cargo.toml",
                "[package]\nname = \"d\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dependencies]\na = { path = \"../a\" }\n",
            ),
            (
                "crates/d/src/lib.rs",
                "use a::Thing;\n\npub fn h(_: Thing) {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn h() {\n        a::S.m();\n    }\n}\n",
            ),
        ],
    );
    let options = Options {
        history: false,
        agents_db: None,
        ..Options::default()
    };
    let p = Project::load(std::slice::from_ref(&root), &options).unwrap();
    let sel = p.selection.as_ref().unwrap();
    let id = |rel: &str| p.find(&root.join(rel)).unwrap();
    let unneeded = |rel: &str| sel.files[id(rel)].clone().unwrap().unneeded_packages;
    // The #[path] module is a dependency of lib.rs through its binding.
    assert!(
        p.graph.files[id("crates/a/src/lib.rs")]
            .dependencies
            .contains(&id("crates/a/src/renamed.rs"))
    );
    // d's tests are reachable from the root (re-exports), impls.rs (methods), renamed.rs (via
    // the root's g, which d doesn't call: only through the root) and build.rs.
    assert_eq!(unneeded("crates/a/src/lib.rs"), ["b", "c"]);
    assert_eq!(unneeded("crates/a/src/impls.rs"), ["b", "c"]);
    assert_eq!(unneeded("crates/a/build.rs"), ["b", "c"]);
    // parity.rs is test code.
    let parity = id("crates/a/src/parity.rs");
    assert!(p.graph.files[parity].test_only);
    assert!(sel.files[parity].clone().unwrap().test_code);
}

/// A path the selection's own rules mark for named packages affects them, whatever fp's graph
/// sees; an example is a target of its own.
#[test]
fn rule_marked_paths_and_examples() {
    let root = workspace(
        "rules",
        &[
            (
                "determinator/rules.toml",
                "[[path-rule]]\nglobs = [\"web/**\"]\nmark-changed = [\"d\"]\n",
            ),
            ("web/view.rs", "pub fn v() {}\n"),
            ("crates/a/examples/demo.rs", "fn main() {}\n"),
        ],
    );
    let options = Options {
        history: false,
        agents_db: None,
        ..Options::default()
    };
    let p = Project::load(std::slice::from_ref(&root), &options).unwrap();
    let sel = p.selection.as_ref().unwrap();
    let of = |rel: &str| sel.files[p.find(&root.join(rel)).unwrap()].clone().unwrap();
    assert_eq!(sel.tool, "determinator");
    let web = of("web/view.rs");
    assert!(web.unneeded_packages.is_empty(), "{web:?}");
    let demo = of("crates/a/examples/demo.rs");
    assert_eq!(demo.own_target, Some("example"));
    assert_eq!(demo.unneeded_tests, demo.tests);
}

/// A package listing another as a dependency but importing none of its code is named.
#[test]
fn unused_dependencies_are_named() {
    // c depends on b (workspace) but its lib uses nothing from b.
    let root = workspace("unused", &[("crates/b/src/extra.rs", "pub fn x() {}\n")]);
    std::fs::write(
        root.join("crates/b/src/lib.rs"),
        "pub mod extra;\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn f() {}\n}\n",
    )
    .unwrap();
    let options = Options {
        history: false,
        agents_db: None,
        ..Options::default()
    };
    let p = Project::load(std::slice::from_ref(&root), &options).unwrap();
    let sel = p.selection.as_ref().unwrap();
    let s = sel.files[p.find(&root.join("crates/b/src/extra.rs")).unwrap()]
        .clone()
        .unwrap();
    assert!(s.unneeded_packages.contains(&"c".to_owned()), "{s:?}");
    assert_eq!(s.unused_by, ["c"]);
}

/// The determinator's rules are found by what they hold, wherever they are; `footprint.toml`
/// names the tool and the rules, and marks more files as tests.
#[test]
fn rules_found_by_content_and_config_overrides() {
    let rules = "[[path-rule]]\nglobs = [\"web/**\"]\nmark-changed = [\"d\"]\n";
    let load = |root: &Path| {
        let options = Options {
            history: false,
            agents_db: None,
            ..Options::default()
        };
        Project::load(std::slice::from_ref(&root.to_path_buf()), &options).unwrap()
    };
    // Rules in an unusual place: found by their [[path-rule]] tables.
    let root = workspace("found", &[("build/select/rules.toml", rules)]);
    let p = load(&root);
    let sel = p.selection.as_ref().unwrap();
    assert_eq!(sel.tool, "determinator");
    assert_eq!(sel.evidence.as_deref(), Some("build/select/rules.toml"));
    // footprint.toml chooses the tool, and adds test files by glob.
    let root = workspace(
        "configured",
        &[
            ("build/select/rules.toml", rules),
            (
                "footprint.toml",
                "[selection]\ntool = \"cargo-test\"\n\n[tests]\nfiles = [\"crates/a/src/lib.rs\"]\n",
            ),
        ],
    );
    let p = load(&root);
    assert_eq!(p.selection.as_ref().unwrap().tool, "cargo-test");
    assert!(p.files[p.find(&root.join("crates/a/src/lib.rs")).unwrap()].is_test);
    assert!(!p.files[p.find(&root.join("crates/b/src/lib.rs")).unwrap()].is_test);
}
