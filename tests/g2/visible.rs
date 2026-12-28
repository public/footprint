//! `walk::Visible`, which answers for a file without walking to it (a deleted one, or an
//! earlier version), gives the walk's answer on every file, as does `measure_tree`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use footprint::project::{self, Project};
use footprint::walk::Visible;

/// Each file of the tree, and whether it is measured when `--exclude` is `out/` and
/// `!out/back.py`.
const FILES: [(&str, bool); 16] = [
    ("a.py", true),
    ("out/a.py", false),
    ("out/back.py", true),
    ("sub/out/a.py", false),
    ("vendor/a.py", false),
    ("sub/vendor/a.py", false),
    // `[paths] exclude`: from the root, with a file taken back.
    ("sub/gen/a.py", false),
    ("sub/gen/kept.py", true),
    ("other/sub/gen/a.py", true),
    ("sub/build/a.py", false),
    // `.gitattributes`, the root's and a nested one.
    ("sub/made.py", false),
    ("sub/deep/made.py", true),
    ("sub/deep/own.py", false),
    // As in git, a pattern naming a directory marks nothing under it.
    ("sub/marked/a.py", true),
    (".hidden/a.py", false),
    ("sub/said.py", false),
];

fn write(dir: &Path, path: &str, text: &str) {
    let p = dir.join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn repository() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fp-visible-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = std::fs::canonicalize(dir).unwrap();
    for (path, _) in FILES {
        write(&dir, path, "def f():\n    return 1\n");
    }
    write(
        &dir,
        "sub/said.py",
        "# @generated\ndef f():\n    return 1\n",
    );
    write(
        &dir,
        "footprint.toml",
        "[paths]\nexclude = [\"sub/gen/*\", \"!sub/gen/kept.py\", \"sub/build/\"]\n",
    );
    write(
        &dir,
        ".gitattributes",
        "made.py linguist-generated\nmarked/ linguist-generated\n",
    );
    write(
        &dir,
        "sub/deep/.gitattributes",
        "made.py -linguist-generated\nown.py linguist-vendored\n",
    );
    let ok = Command::new("git")
        .arg("-C")
        .arg(&dir)
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success();
    assert!(ok);
    dir
}

fn options() -> project::Options {
    project::Options {
        exclude: vec!["out/".to_owned(), "!out/back.py".to_owned()],
        history: false,
        agents_db: None,
        ..project::Options::default()
    }
}

/// The paths of `files` from `root`.
fn names(files: &[footprint::measure::FileMetrics], root: &Path) -> BTreeSet<String> {
    files
        .iter()
        .map(|f| {
            let abs = std::path::absolute(&f.path).unwrap();
            abs.strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

#[test]
fn visible_and_the_walk_agree_on_every_file() {
    let dir = repository();
    // `--exclude` and the vendored directories count from the directory measured.
    for from in ["", "sub"] {
        let root = dir.join(from);
        let project = Project::load(std::slice::from_ref(&root), &options()).unwrap();
        let walked = names(&project.files, &root);
        let visible = Visible::new(&root, &project.exclude, project.left_out.clone()).unwrap();
        let mut measured = BTreeSet::new();
        for (path, expected) in FILES {
            let Ok(rel) = Path::new(path).strip_prefix(from) else {
                continue;
            };
            let bytes = std::fs::read(root.join(rel)).unwrap();
            let kept = visible.keep(rel, Some(bytes)).is_some();
            let rel = rel.to_string_lossy();
            assert_eq!(walked.contains(rel.as_ref()), expected, "walk: {path}");
            assert_eq!(kept, expected, "visible, from {from:?}: {path}");
            if expected {
                measured.insert(rel.into_owned());
            }
        }
        assert_eq!(walked, measured);
    }
    let tree = project::measure_tree(&dir, None, &options(), &dir).unwrap();
    let expected = FILES.iter().filter(|f| f.1).map(|f| f.0.to_owned());
    assert_eq!(names(&tree.files, &dir), expected.collect());
    let _ = std::fs::remove_dir_all(&dir);
}
