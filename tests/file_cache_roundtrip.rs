//! What the measurement cache stores is what was measured: every file of every language fp
//! reads, measured, stored and read back, is the same `FileMetrics` with the same facts, field
//! by field (compared through `Debug`, which prints every field, also those the JSON output
//! leaves out). Red when a measured field is skipped or a float comes back changed.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use footprint::filecache::Store;
use footprint::lang::Language;
use footprint::testcode::TestRules;

/// Removes the directory when the test ends, also when it fails.
struct Remove(PathBuf);

impl Drop for Remove {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            files(&p, out);
        } else if Language::of(&p).is_some() {
            out.push(p);
        }
    }
}

/// `sequential_methods` is what `measure_file` passes between two of its own steps (it is read
/// nowhere after) and is not serialized; everything else must come back.
fn forget_scratch(mut m: footprint::measure::FileMetrics) -> footprint::measure::FileMetrics {
    for t in &mut m.types {
        t.sequential_methods.clear();
    }
    m
}

#[test]
fn every_measured_field_of_every_language_comes_back_as_it_was() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut paths = Vec::new();
    files(&root.join("tests/fixtures"), &mut paths);
    files(&root.join("src"), &mut paths);
    let dir = std::env::temp_dir().join(format!("fp-roundtrip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let rules = TestRules::default().with_clone_tokens(false);
    let writer = Store::open(dir.clone(), "roundtrip");
    let (mut stored, mut languages) = (Vec::new(), BTreeSet::new());
    for path in &paths {
        let code = std::fs::read(path).unwrap();
        let role = path.strip_prefix(root).unwrap();
        let (language, grammar) = Language::of(path).unwrap();
        let inputs = rules.inputs(language, grammar, role, path, true);
        let Ok(measured) = footprint::measure::measure_file(path, role, &code, &inputs) else {
            continue;
        };
        let key = Store::key(role, &code, &inputs);
        let measured = Ok(forget_scratch(measured));
        writer.put(&key, &measured);
        languages.insert(format!("{language:?}"));
        stored.push((key, format!("{measured:?}"), path.clone()));
    }
    writer.flush();
    assert!(languages.len() >= 4, "{languages:?}");
    assert!(stored.len() > 100, "{}", stored.len());
    let reader = Store::open(dir.clone(), "roundtrip");
    let _gone = Remove(dir);
    let mut wrong = Vec::new();
    for (key, was, path) in &stored {
        let back = reader.get(key).map(|m| {
            let mut m = m;
            if let Ok(f) = &mut m {
                f.path = path.to_string_lossy().into_owned();
                *f = forget_scratch(f.clone());
            }
            format!("{m:?}")
        });
        if back.as_deref() != Some(was) {
            let at = back.as_deref().map_or(0, |b| {
                b.bytes()
                    .zip(was.bytes())
                    .take_while(|(x, y)| x == y)
                    .count()
            });
            let around = |t: &str| {
                t.get(at.saturating_sub(60)..(at + 60).min(t.len()))
                    .unwrap_or("")
                    .to_owned()
            };
            wrong.push(format!(
                "{}: {:?} <> {:?}",
                path.display(),
                around(was),
                back.as_deref().map(around)
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {} differ, e.g. {:?}",
        wrong.len(),
        stored.len(),
        &wrong[..wrong.len().min(3)]
    );
}
