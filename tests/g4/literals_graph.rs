//! Literals that tie files without an import.

use footprint::graph;
use footprint::walk::measure_all;

#[test]
fn a_key_spelled_in_two_unlinked_files_ties_them() {
    let dir = std::env::temp_dir().join(format!("fp-literals-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // a and b both spell "run_started" and neither imports the other; c imports both.
    std::fs::write(dir.join("a.py"), "EVENT = 'run_started'\nPORT = 8470\n").unwrap();
    std::fs::write(
        dir.join("b.py"),
        "def on(e):\n    return e == 'run_started'\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("c.py"),
        "import a\nimport b\n\ndef f():\n    return 'run_started', 8470\n",
    )
    .unwrap();
    let (files, _) = measure_all(
        std::slice::from_ref(&dir),
        &[],
        &footprint::testcode::TestRules::default(),
    )
    .unwrap();
    let g = graph::build(&files, 2, &footprint::config::Config::default().tests);
    let _ = std::fs::remove_dir_all(&dir);
    let of = |name: &str| {
        let id = files.iter().position(|f| f.path.ends_with(name)).unwrap();
        (g.files[id].shared_literals, g.files[id].shared_numbers)
    };
    assert_eq!(of("a.py"), (1, 1));
    assert_eq!(of("b.py"), (1, 0));
    // c imports both: its copy of the key ties it to nothing it can't find.
    assert_eq!(of("c.py"), (0, 1));
}
