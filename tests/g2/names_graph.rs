//! Names a file uses that several files declare.

use footprint::graph;
use footprint::walk::measure_all;

#[test]
fn a_name_two_files_declare_is_ambiguous() {
    let dir = std::env::temp_dir().join(format!("fp-names-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.py"), "def handle(x):\n    return x\n").unwrap();
    std::fs::write(
        dir.join("b.py"),
        "def handle(y):\n    return y\n\ndef only_b():\n    pass\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("c.py"),
        "from a import handle\n\ndef f():\n    return handle(1)\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("d.py"),
        "from b import only_b\n\ndef g():\n    return only_b()\n",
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
        (g.files[id].ambiguous_names, g.files[id].name_ambiguity)
    };
    // handle: declared by a and b.
    assert_eq!(of("c.py"), (1, Some(2.0)));
    // only_b: declared once.
    assert_eq!(of("d.py"), (0, Some(1.0)));
}
