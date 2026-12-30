//! The overview's findings from each source, on the Rust fixture with made-up history and
//! agent activity.

use crate::common;

use common::Fixture;
use footprint::db::{FileActivity, RepoActivity};
use footprint::history::FileHistory;
use footprint::overview::{Source, build, text};

#[test]
fn findings_come_from_every_source_strongest_first() {
    let fx = Fixture::load("rust");
    let store = fx.id("core/src/store.rs");
    let mut history = vec![FileHistory::default(); fx.files.len()];
    history[store] = FileHistory {
        changes: 20,
        co_changed: 12,
        co_changed_across_modules: 4,
        ripple: Some(0.9),
        ..FileHistory::default()
    };
    let mut agents = RepoActivity {
        sessions: 3,
        tasks: 9,
        ..RepoActivity::default()
    };
    agents.files.insert(
        "core/src/store.rs".into(),
        FileActivity {
            reads: 12,
            read_bytes: 50_000,
            edited_in: 1,
            tasks: 6,
        },
    );
    let root =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rust"));
    let relative = footprint::overview::relative_to(&root);
    let o = build(
        "fixture",
        &fx.files,
        &fx.graph,
        Some(&history),
        Some(20),
        Some(&agents),
        &relative,
    );

    let store_path = &fx.files[store].path;
    let kinds: Vec<(&str, Source)> = o
        .findings
        .iter()
        .filter(|f| &f.path == store_path)
        .map(|f| (f.kind, f.source))
        .collect();
    assert_eq!(
        kinds,
        [
            ("read_heavy", Source::Agents),
            ("co_change", Source::History),
            ("ripple", Source::History),
        ]
    );
    // The file with agent evidence comes first.
    assert_eq!(&o.findings[0].path, store_path);
    // Read in 6 tasks, edited in 1: mostly read to understand other code.
    assert!(o.findings[0].action.starts_with("mostly read"));
    // The cycle in the fixture is a finding too, and the totals add up.
    assert!(o.findings.iter().any(|f| f.kind == "cycle"));
    assert_eq!(o.overall.cycles, 1);
    let t = text(&o, 10);
    assert!(t.contains("Needs attention") && !t.contains("Not measured"));
}

#[test]
fn large_finding_names_lexical_tokens() {
    let mut fx = Fixture::load("rust");
    let store = fx.id("core/src/store.rs");
    fx.files[store].code_tokens = 4796;
    let relative = |_: &str| None;
    let o = build("fixture", &fx.files, &fx.graph, None, None, None, &relative);
    let large = o.findings.iter().find(|f| f.kind == "large").unwrap();
    assert_eq!(
        large.message,
        "Large: 4796 lexical tokens of code (parser, not LLM tokens)"
    );
}

#[test]
fn without_history_or_agents_it_says_so() {
    let fx = Fixture::load("rust");
    let relative = |_: &str| None;
    let o = build("fixture", &fx.files, &fx.graph, None, None, None, &relative);
    assert!(o.findings.iter().all(|f| f.source == Source::Code));
    let t = text(&o, 10);
    assert!(t.contains("git history (not a git repository)"));
    assert!(t.contains("agent activity (no sessions recorded"));
}

#[test]
fn reads_outside_the_changed_code_are_a_finding() {
    use footprint::db::TaskFocus;
    let fx = Fixture::load("rust");
    let store = fx.id("core/src/store.rs");
    let mut agents = RepoActivity::default();
    let task = |read: (usize, usize)| TaskFocus {
        changed: vec![(2, 2)],
        read: vec![read],
    };
    // Three tasks changed line 2 and read 150 lines: most of it far from the change.
    agents.focus.insert(
        "core/src/store.rs".into(),
        vec![task((1, 150)), task((1, 150)), task((1, 150))],
    );
    let root =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rust"));
    let relative = footprint::overview::relative_to(&root);
    let o = build(
        "fixture",
        &fx.files,
        &fx.graph,
        None,
        None,
        Some(&agents),
        &relative,
    );
    let f = o
        .findings
        .iter()
        .find(|f| f.kind == "unfocused_reads")
        .expect("flagged");
    assert_eq!(&f.path, &fx.files[store].path);
    assert!(f.message.contains("(3 tasks)"));
    // Two tasks aren't enough.
    agents.focus.insert(
        "core/src/store.rs".into(),
        vec![task((1, 150)), task((1, 150))],
    );
    let o = build(
        "fixture",
        &fx.files,
        &fx.graph,
        None,
        None,
        Some(&agents),
        &relative,
    );
    assert!(o.findings.iter().all(|f| f.kind != "unfocused_reads"));
}

#[test]
fn two_way_dependencies_name_the_other_file() {
    // ledger.rs and reader.rs, sibling modules, use each other.
    let fx = Fixture::load("rust_two_way");
    let relative = |_: &str| None;
    let o = build("fixture", &fx.files, &fx.graph, None, None, None, &relative);
    let two_way = |rel: &str| {
        let path = &fx.files[fx.id(rel)].path;
        o.findings
            .iter()
            .find(|f| f.kind == "two_way" && &f.path == path)
    };
    let f = two_way("src/ledger.rs").expect("flagged");
    assert_eq!(
        f.evidence["with"],
        serde_json::json!([fx.files[fx.id("src/reader.rs")].path])
    );
    assert!(f.action.starts_with("cut one direction"));
    // lib.rs re-exports its modules' items and they use its Result: that is a module and its
    // children, not a cycle to cut.
    assert!(two_way("src/lib.rs").is_none());
}

#[test]
fn a_module_and_its_declared_children_are_not_two_way() {
    // app/src/main.rs declares cmd and uses it; cmd.rs uses main.rs's VERSION.
    let fx = Fixture::load("rust");
    let relative = |_: &str| None;
    let o = build("fixture", &fx.files, &fx.graph, None, None, None, &relative);
    assert!(o.findings.iter().all(|f| f.kind != "two_way"));
}

#[test]
fn a_test_only_import_makes_no_two_way_neighbour() {
    // b.rs imports a.rs; a.rs imports b.rs only in its `#[cfg(test)]` module.
    let fx = Fixture::load("rust_test_imports");
    let relative = |_: &str| None;
    let o = build("fixture", &fx.files, &fx.graph, None, None, None, &relative);
    assert!(o.findings.iter().all(|f| f.kind != "two_way"));
}

#[test]
fn other_size_findings_name_lexical_tokens() {
    let mut fx = Fixture::load("rust");
    let store = fx.id("core/src/store.rs");
    let orphan = fx.id("core/src/orphan.rs");
    let function = fx.files[orphan].functions[0].clone();
    fx.files[store].functions.push(function);
    fx.files[store].code_tokens = 4796;
    fx.files[store].test_tokens = 5000;
    let graph = &mut fx.graph.files[store];
    graph.reach_code_tokens = 20_000;
    graph.inline_tests = false;
    graph.tested_by.clear();
    graph.only_under = None;
    graph.test_only = false;
    let o = build("fixture", &fx.files, &fx.graph, None, None, None, &|_| None);
    for kind in ["wide_reach", "inline_tests", "untested"] {
        let finding = o
            .findings
            .iter()
            .find(|f| f.kind == kind && f.path == fx.files[store].path)
            .unwrap_or_else(|| panic!("missing {kind}"));
        assert!(
            finding.message.contains("lexical tokens of code"),
            "{}",
            finding.message
        );
    }
}
