//! What a header says is generated: the same answer from a cache filled either way, and for an
//! earlier version of a file as for the file in the tree.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use footprint::project::{Options, Project};
use footprint::walk::{Cache, LeftOut, Visible};

#[path = "common/fence.rs"]
mod fence;

const GENERATED: &str = "# This file is generated.\ndef f():\n    return 1\n";

#[test]
fn one_cache_serves_runs_with_the_flag_and_without() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("fp-generated-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    fence::fence(&root);
    std::fs::write(root.join("made.py"), GENERATED).unwrap();
    std::fs::write(root.join("own.py"), "def g():\n    return 2\n").unwrap();
    for order in [[false, true, false], [true, false, true]] {
        let cache = Arc::new(Cache::default());
        for vendored in order {
            let options = Options {
                vendored,
                cache: Some(cache.clone()),
                history: false,
                agents_db: None,
                ..Options::default()
            };
            let project = Project::load(std::slice::from_ref(&root), &options).unwrap();
            let expected = if vendored { 2 } else { 1 };
            assert_eq!(project.files.len(), expected, "{order:?}: {vendored}");
        }
    }
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn an_earlier_version_is_left_out_by_the_same_headers() {
    let visible = Visible::new(Path::new("/r"), &[], Arc::new(LeftOut::default())).unwrap();
    let keep = |code: &str| visible.keep(Path::new("a.py"), Some(code.as_bytes().to_vec()));
    assert_eq!(keep(GENERATED), None);
    assert!(keep("def g():\n    return 2\n").is_some());
}
