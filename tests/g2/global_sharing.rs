//! Mutable globals used from other files, and the files sharing one.

use footprint::graph;
use footprint::walk::measure_all;

#[test]
fn a_package_var_used_from_another_file_couples_them() {
    let dir = std::env::temp_dir().join(format!("fp-globals-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("go.mod"), "module example.com/m\n\ngo 1.22\n").unwrap();
    std::fs::write(dir.join("state.go"), "package m\n\nvar count int\n").unwrap();
    std::fs::write(dir.join("use.go"), "package m\n\nfunc Bump() { count++ }\n").unwrap();
    std::fs::write(
        dir.join("other.go"),
        "package m\n\nfunc Other() int { return 1 }\n",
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
        (g.files[id].foreign_globals, g.files[id].common_coupled)
    };
    assert_eq!(of("use.go"), (1, 1));
    assert_eq!(of("state.go"), (0, 1));
    assert_eq!(of("other.go"), (0, 0));
}
