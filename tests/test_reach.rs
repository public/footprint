//! How far a file's tests are, how small its smallest test is, and whether they snapshot.

use footprint::graph;
use footprint::walk::measure_all;

#[test]
fn distance_size_and_golden_tests() {
    let dir = std::env::temp_dir().join(format!("fp-test-reach-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src/app")).unwrap();
    std::fs::create_dir_all(dir.join("tests")).unwrap();
    std::fs::write(
        dir.join("src/app/render.py"),
        "def render(x):\n    return str(x)\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("tests/test_render.py"),
        "from app.render import render\n\ndef test_render(snapshot):\n    snapshot.assert_match(render(1))\n",
    )
    .unwrap();
    std::fs::write(dir.join("src/app/lone.py"), "def lone():\n    return 1\n").unwrap();
    let (files, _) = measure_all(
        std::slice::from_ref(&dir),
        &[],
        &footprint::testcode::TestRules::default(),
    )
    .unwrap();
    let g = graph::build(&files, 2, &footprint::config::Config::default().tests);
    let _ = std::fs::remove_dir_all(&dir);
    let id = |name: &str| files.iter().position(|f| f.path.ends_with(name)).unwrap();
    let render = &g.files[id("src/app/render.py")];
    // tests/ beside src/app, as a mirrored tree: one step.
    assert_eq!(render.test_distance, Some(1));
    assert_eq!(
        render.narrowest_test_tokens,
        Some(files[id("tests/test_render.py")].test_tokens)
    );
    assert_eq!(render.golden_tests, 1);
    let lone = &g.files[id("src/app/lone.py")];
    assert_eq!((lone.test_distance, lone.golden_tests), (None, 0));
}
