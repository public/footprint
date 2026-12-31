//! The change measures of a repository's first-parent changes (`crate::change`), read from git:
//! each change's result tree is exported (reusing one scratch tree from change to change, as
//! `fp mine tokens` does), measured the way a project is, and set against its parent's bytes.
//!
//! Only `fp calibrate --dump` asks for these; nothing else pays for them. It also follows the
//! pairs the changes left out across changes (`crate::clones::history`).

use std::collections::HashSet;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use anyhow::{Context, Result};

use crate::blob_batch::BlobReader;
use crate::change::{self, Change, Edit, Setup, exposures::Exposure};
use crate::clones::history::{self, Event, Tracker};
use crate::dead::sweep::Packaging;
use crate::mine::snapshot_tree::ReuseTree;
use crate::scratch::LazyScratch;

/// How many snapshots a measurement may go unused in the cache before it is dropped (the same
/// as `fp mine tokens`).
const KEEP_SNAPSHOTS: u64 = 3;

/// What one change did to duplication and dead code, and the clone-history events of the
/// change for the pairs watched from earlier changes and pairs it left out.
#[derive(Debug)]
pub struct ChangeRow {
    pub change: Change,
    pub clone_history: Vec<Event>,
}

/// One path that differs between two commits: the object it has on each side (`None`: not
/// there).
pub(crate) struct Differing {
    pub(crate) path: String,
    pub(crate) old: Option<String>,
    pub(crate) new: Option<String>,
    /// The new side is a symbolic link: its blob names a file and holds no code.
    pub(crate) link: bool,
}

/// The paths that differ between `parent` and `commit`, with the blob each side holds (git
/// says which side has the file, so a blob that can't be read is an error, not "not there").
pub(crate) fn differing(repo: &Path, parent: &str, commit: &str) -> Result<Vec<Differing>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "diff-tree",
            "-r",
            "--no-renames",
            "--raw",
            "-z",
            parent,
            commit,
        ])
        .output()
        .context("running git diff-tree")?;
    anyhow::ensure!(
        out.status.success(),
        "git diff-tree {parent} {commit} failed"
    );
    let mut fields = out.stdout.split(|&b| b == 0).filter(|f| !f.is_empty());
    let mut found = Vec::new();
    while let Some(meta) = fields.next() {
        let meta = String::from_utf8_lossy(meta);
        let path = fields.next().context("git diff-tree: a path is missing")?;
        let parts: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
        let [old_mode, new_mode, old, new, ..] = parts.as_slice() else {
            anyhow::bail!("git diff-tree: unexpected line {meta:?}");
        };
        // A submodule is no file of ours.
        if *old_mode == "160000" || *new_mode == "160000" {
            continue;
        }
        let side = |mode: &str, sha: &str| (mode != "000000").then(|| sha.to_owned());
        found.push(Differing {
            path: String::from_utf8_lossy(path).into_owned(),
            old: side(old_mode, old),
            new: side(new_mode, new),
            link: *new_mode == "120000",
        });
    }
    Ok(found)
}

/// The bytes of the blob `sha`.
fn blob(blobs: &mut BlobReader, sha: Option<&String>) -> Result<Option<Vec<u8>>> {
    let Some(sha) = sha else { return Ok(None) };
    let Some(bytes) = blobs.bytes(sha) else {
        anyhow::bail!("git cat-file blob {sha} failed");
    };
    Ok(Some(bytes))
}

/// What a change did, for each `(commit, parent)` of `changes`, in order (oldest first is
/// cheapest: the scratch tree is brought from one result to the next). An error is for that
/// change alone.
pub fn measure_changes(
    repo: &Path,
    changes: &[(String, String)],
    progress: impl FnMut(usize, usize),
) -> Vec<Result<ChangeRow>> {
    let state = ChangeState::new(repo);
    measure_changes_with(repo, changes, progress, state)
}

fn measure_changes_with(
    repo: &Path,
    changes: &[(String, String)],
    mut progress: impl FnMut(usize, usize),
    mut state: ChangeState,
) -> Vec<Result<ChangeRow>> {
    let label = repo.to_string_lossy().into_owned();
    let mut out = Vec::with_capacity(changes.len());
    let mut previous: Option<String> = None;
    for (i, (commit, parent)) in changes.iter().enumerate() {
        // Clone history follows consecutive changes only: a skipped or failed change between
        // two rows starts from an empty watch list.
        if previous.as_deref() != Some(parent.as_str()) {
            state.history.forget();
        }
        let row = one(repo, &label, &mut state, commit, parent);
        previous = row.as_ref().ok().map(|_| commit.clone());
        out.push(row);
        progress(i + 1, changes.len());
    }
    state.tree.discard();
    drop(state);
    out
}

struct ChangeState {
    cache: Arc<crate::walk::Cache>,
    tree: ReuseTree,
    blobs: BlobReader,
    scratch: LazyScratch,
    history: Tracker,
}

impl ChangeState {
    fn new(repo: &Path) -> ChangeState {
        ChangeState {
            cache: Arc::new(crate::walk::Cache::default()),
            tree: ReuseTree::default(),
            blobs: BlobReader::new(repo),
            scratch: LazyScratch::new("fp-change"),
            history: Tracker::new(),
        }
    }
}

/// The code files of `parent` that `commit` turns into a submodule or a link, or puts under
/// one, each with the blob it held: [`differing`] leaves them out or calls them deleted, though
/// what they held is only no longer read. `ignore` can hide a submodule from git's diff: not here.
pub(crate) fn made_no_file(
    repo: &Path,
    parent: &str,
    commit: &str,
) -> Result<Vec<(String, String)>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "diff-tree",
            "-r",
            "--no-renames",
            "--ignore-submodules=none",
        ])
        .args(["--raw", "-z", parent, commit])
        .output()
        .context("running git diff-tree")?;
    anyhow::ensure!(
        out.status.success(),
        "git diff-tree {parent} {commit} failed"
    );
    let mut fields = out.stdout.split(|&b| b == 0).filter(|f| !f.is_empty());
    let mut no_files = HashSet::new();
    let mut were = Vec::new();
    while let Some(meta) = fields.next() {
        let meta = String::from_utf8_lossy(meta);
        let path = fields.next().context("git diff-tree: a path is missing")?;
        let path = String::from_utf8_lossy(path).into_owned();
        let parts: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
        let [old_mode, new_mode, old, ..] = parts.as_slice() else {
            anyhow::bail!("git diff-tree: unexpected line {meta:?}");
        };
        let no_file = matches!(*new_mode, "160000" | "120000");
        if no_file {
            no_files.insert(path.clone());
        }
        if old_mode.starts_with("100")
            && (no_file || *new_mode == "000000")
            && crate::lang::Language::of(Path::new(&path)).is_some()
        {
            were.push((path, old.to_string()));
        }
    }
    // A file that is one of them, or lies in a directory that is now one.
    were.retain(|(path, _)| {
        no_files.contains(path)
            || path
                .match_indices('/')
                .any(|(at, _)| no_files.contains(&path[..at]))
    });
    Ok(were)
}

/// A change's result tree, measured, and the changed files' bytes before and after.
struct Prepared {
    root: std::path::PathBuf,
    tf: crate::project::TreeFiles,
    edits: Vec<Edit>,
    /// Code files the result holds at a path that the walk would not measure, or that became
    /// [no file](made_no_file): in `edits`, as if deleted.
    unmeasured: HashSet<String>,
    /// Code files the change added or modified that the walk would not measure, as they were and
    /// are: a function gone from elsewhere may have gone there.
    skipped: Vec<Edit>,
    /// Deleted code files, by their role, whose very bytes the change put at a path that is not
    /// read.
    moved_unread: HashSet<String>,
    result_pack: Packaging,
    parent_pack: Packaging,
}

impl Prepared {
    fn setup<'a>(&'a self, read: &'a change::Reader<'a>) -> Setup<'a> {
        Setup {
            tests: &self.tf.rules,
            dead: &self.tf.config.dead,
            result_pack: &self.result_pack,
            parent_pack: &self.parent_pack,
            params: crate::clones::Params::default(),
            study: false,
            read: Some(read),
        }
    }
}

/// The outer error is git's or the disk's; the inner one is that the tree can't be measured.
fn prepare(
    repo: &Path,
    label: &str,
    state: &mut ChangeState,
    commit: &str,
    parent: &str,
    no_longer_files: &[(String, String)],
) -> Result<Result<Prepared>> {
    let root = (|| -> Result<std::path::PathBuf> {
        crate::mine::join::check_revision(commit)?;
        let ChangeState { tree, scratch, .. } = state;
        tree.prepare(scratch.get()?.path(), label, repo, commit)
    })()
    .with_context(|| format!("exporting {commit}"))?;
    state.cache.begin_snapshot();
    let loaded = crate::project::measure_tree(
        &root,
        Some(state.cache.as_ref()),
        &Default::default(),
        &root,
    );
    state.cache.evict_unused(KEEP_SNAPSHOTS);
    let tf = match loaded.with_context(|| format!("measuring {commit}")) {
        Ok(tf) => tf,
        Err(e) => return Ok(Err(e)),
    };
    let visible = crate::walk::Visible::new(&root, &tf.exclude, tf.left_out.clone())?;
    let mut edits = Vec::new();
    let mut unmeasured = HashSet::new();
    let mut skipped = Vec::new();
    // The blobs put at paths that are not read, and those deleted code files held.
    let mut put_unread = HashSet::new();
    let mut deleted = Vec::new();
    // What the walk of the result measured: it leaves out more than `visible` tells (a file
    // `export-ignore` keeps out of the tree, one that fails to measure).
    let listed: HashSet<&str> = tf.files.iter().map(|f| f.path.as_str()).collect();
    // Metadata and scripts that changed, with their bytes at the parent.
    let mut packaging = Vec::new();
    let mut differ = differing(repo, parent, commit)?;
    differ.retain(|d| no_longer_files.iter().all(|(path, _)| *path != d.path));
    differ.extend(no_longer_files.iter().map(|(path, blob)| Differing {
        path: path.clone(),
        old: Some(blob.clone()),
        new: None,
        link: false,
    }));
    for d in differ {
        let rel = Path::new(&d.path);
        let is_code = crate::lang::Language::of(rel).is_some();
        let metadata = matches!(
            d.path.as_str(),
            "pyproject.toml" | "setup.py" | "setup.cfg" | "package.json"
        );
        let bare = rel.extension().is_none();
        if !is_code
            && !d.link
            && let Some(new) = &d.new
        {
            put_unread.insert(new.clone());
        }
        // Only what is read: code, the packaging files, files that may be scripts.
        if !is_code && !metadata && !bare {
            continue;
        }
        let before = blob(&mut state.blobs, d.old.as_ref())?;
        if is_code {
            // The walk's own answer: a file it would not have measured is not there.
            let before = visible.keep(rel, before.clone());
            let new = blob(&mut state.blobs, d.new.as_ref())?;
            let held = new.is_some() || no_longer_files.iter().any(|(p, _)| *p == d.path);
            let path = crate::walk::tidy(&root.join(&d.path))
                .to_string_lossy()
                .into_owned();
            let after = visible.keep(rel, new.clone());
            if held && after.is_none() {
                unmeasured.insert(d.path.clone());
            }
            if !d.link
                && (after.is_none() || !listed.contains(path.as_str()))
                && let (Some(sha), Some(new)) = (&d.new, new)
            {
                put_unread.insert(sha.clone());
                skipped.push(Edit {
                    path: path.clone(),
                    role: d.path.clone(),
                    before: blob(&mut state.blobs, d.old.as_ref())?,
                    after: Some(new),
                });
            }
            if !held && let (Some(sha), Some(_)) = (&d.old, &before) {
                deleted.push((d.path.clone(), sha.clone()));
            }
            if before.is_some() || after.is_some() {
                edits.push(Edit {
                    path,
                    role: d.path.clone(),
                    before,
                    after,
                });
            }
        }
        if metadata {
            packaging.push((d.path.clone(), before));
        } else if bare {
            packaging.push((d.path.clone(), visible.keep(rel, before)));
        }
    }
    let moved_unread = deleted
        .into_iter()
        .filter(|(_, sha)| put_unread.contains(sha))
        .map(|(path, _)| path)
        .collect();
    let mut result_pack = Packaging::read(&root);
    result_pack.scripts = crate::dead::scripts::read(&tf.bare);
    let parent_pack = change::parent_packaging(
        &root,
        &tf.bare,
        &result_pack,
        &packaging,
        state.scratch.get()?.path(),
    )?;
    Ok(Ok(Prepared {
        root,
        tf,
        edits,
        unmeasured,
        skipped,
        moved_unread,
        result_pack,
        parent_pack,
    }))
}

/// The exposures (`change::exposures`, research only) of one change: `Ok(Err(_))` when its
/// code can't be measured, `Err` when git or the disk fail.
pub(crate) struct Exposures {
    repo: std::path::PathBuf,
    state: ChangeState,
}

impl Exposures {
    pub(crate) fn new(repo: &Path) -> Exposures {
        Exposures {
            repo: repo.to_owned(),
            state: ChangeState::new(repo),
        }
    }

    pub(crate) fn one(&mut self, commit: &str, parent: &str) -> Result<Result<(Change, Exposure)>> {
        let label = self.repo.to_string_lossy().into_owned();
        let lost = made_no_file(&self.repo, parent, commit)?;
        let prepared = match prepare(&self.repo, &label, &mut self.state, commit, parent, &lost)? {
            Ok(p) => p,
            Err(e) => return Ok(Err(e)),
        };
        let read = |path: &str| std::fs::read(path).ok();
        let unread = prepared
            .edits
            .iter()
            .filter(|e| {
                prepared.unmeasured.contains(&e.role) || prepared.moved_unread.contains(&e.role)
            })
            .map(|e| e.path.clone())
            .collect();
        Ok(change::measure_exposures(
            &prepared.tf.files,
            &prepared.edits,
            &prepared.setup(&read),
            &crate::walk::tidy(&prepared.root),
            &unread,
            &prepared.skipped,
        ))
    }
}

impl Exposures {
    /// Where `targets`, functions of files `commit` changed, are after it (`change::follow`).
    pub(crate) fn follow(
        &mut self,
        commit: &str,
        parent: &str,
        targets: &[change::follow::Target],
    ) -> Result<Result<Vec<change::follow::Found>>> {
        let label = self.repo.to_string_lossy().into_owned();
        let prepared = match prepare(&self.repo, &label, &mut self.state, commit, parent, &[])? {
            Ok(p) => p,
            Err(e) => return Ok(Err(e)),
        };
        let read = |path: &str| std::fs::read(path).ok();
        let mut found = change::measure_followed(
            &prepared.tf.files,
            &prepared.edits,
            &prepared.setup(&read),
            &crate::walk::tidy(&prepared.root),
            targets,
        );
        // A file that is there and not read says nothing about what became of its functions.
        if let Ok(found) = &mut found {
            for (target, found) in targets.iter().zip(found) {
                if prepared.unmeasured.contains(&target.path) {
                    *found = change::follow::Found::Incomplete("unread");
                }
            }
        }
        Ok(found)
    }
}

impl Drop for Exposures {
    fn drop(&mut self) {
        self.state.tree.discard();
    }
}

fn one(
    repo: &Path,
    label: &str,
    state: &mut ChangeState,
    commit: &str,
    parent: &str,
) -> Result<ChangeRow> {
    let prepared = prepare(repo, label, state, commit, parent, &[])??;
    let read = |path: &str| std::fs::read(path).ok();
    let (mut change, links) =
        change::measure_with_links(&prepared.tf.files, &prepared.edits, &prepared.setup(&read))?;
    let (root, tf) = (&prepared.root, &prepared.tf);
    // Places by their path in the project, not in the scratch tree.
    let prefix = crate::walk::tidy(root);
    let relative = |path: &mut String| {
        if let Ok(rel) = Path::new(path.as_str()).strip_prefix(&prefix) {
            *path = rel.to_string_lossy().into_owned();
        }
    };
    for place in &mut change.copies_left_out {
        relative(&mut place.path);
    }
    for pair in &mut change.pairs_added {
        relative(&mut pair.new.path);
        relative(&mut pair.like.path);
    }
    for place in change
        .repeat_places_added
        .iter_mut()
        .chain(&mut change.repeat_places_left_out)
    {
        relative(&mut place.path);
    }
    if let Some(dead) = &mut change.dead {
        for d in dead
            .added_defs
            .iter_mut()
            .chain(&mut dead.orphaned_defs)
            .chain(&mut dead.became_test_only_defs)
        {
            relative(&mut d.path);
        }
    }
    let place = |key: &history::Key| -> Option<history::Place> {
        let file = tf.files.iter().find(|f| f.path == key.path)?;
        let function = file.functions.get(key.function)?;
        Some(history::Place {
            path: key.path.clone(),
            function: function.name.clone(),
            line: function.start_line,
        })
    };
    let mut clone_history = state.history.step(&links.links, &links.seeds, place);
    for event in &mut clone_history {
        if let Some(place) = &mut event.copy {
            relative(&mut place.path);
        }
        if let Some(place) = &mut event.edited {
            relative(&mut place.path);
        }
    }
    Ok(ChangeRow {
        change,
        clone_history,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Scratch;

    fn change_scratch_dirs(base: &Path) -> Vec<std::path::PathBuf> {
        let prefix = format!("fp-change-{}-", std::process::id());
        let mut dirs: Vec<_> = std::fs::read_dir(base)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(&prefix))
            })
            .collect();
        dirs.sort();
        dirs
    }

    #[test]
    fn measure_changes_makes_its_scratch_folder_only_at_the_first_export() {
        let base = std::env::temp_dir().join(format!("fp-change-lazy-base-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let _base_guard = Scratch::new(base.clone());
        std::fs::create_dir_all(&base).unwrap();
        let before = change_scratch_dirs(&base);
        let bad = "-bad".to_owned();
        let mut seen = Vec::new();
        let state = ChangeState {
            cache: Arc::new(crate::walk::Cache::default()),
            tree: ReuseTree::default(),
            blobs: BlobReader::new(Path::new(".")),
            scratch: LazyScratch::in_dir("fp-change", base.clone()),
            history: Tracker::new(),
        };
        let out = measure_changes_with(
            Path::new("."),
            &[(bad.clone(), bad)],
            |i, _| {
                assert_eq!(i, 1);
                seen = change_scratch_dirs(&base);
            },
            state,
        );
        assert_eq!(out.len(), 1);
        let err = format!("{:#}", out[0].as_ref().unwrap_err());
        assert!(err.contains("refusing revision"), "{err}");
        assert_eq!(
            seen, before,
            "a scratch folder appeared before the revision was refused"
        );
        assert_eq!(change_scratch_dirs(&base), before);

        let root = std::env::temp_dir().join(format!("fp-change-lazy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let _root_guard = Scratch::new(root.clone());
        std::fs::create_dir_all(&root).unwrap();
        let git = |args: &[&str]| -> String {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {:?}", out.stderr);
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        git(&["init", "-q"]);
        std::fs::write(root.join("a.py"), "def f():\n    return 1\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "base"]);
        let base_commit = git(&["rev-parse", "HEAD"]).trim().to_owned();
        std::fs::write(root.join("a.py"), "def f():\n    return 2\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "head"]);
        let head = git(&["rev-parse", "HEAD"]).trim().to_owned();
        let existing = base.join(format!("fp-change-{}-0", std::process::id()));
        std::fs::create_dir_all(&existing).unwrap();
        let marker = existing.join("keep.txt");
        std::fs::write(&marker, "x").unwrap();
        let with_marker = change_scratch_dirs(&base);
        let state = ChangeState {
            cache: Arc::new(crate::walk::Cache::default()),
            tree: ReuseTree::default(),
            blobs: BlobReader::new(&root),
            scratch: LazyScratch::in_dir("fp-change", base.clone()),
            history: Tracker::new(),
        };
        let out = measure_changes_with(&root, &[(head, base_commit)], |_, _| {}, state);
        assert_eq!(out.len(), 1);
        assert!(out[0].is_ok(), "{:?}", out[0].as_ref().err());
        assert_eq!(
            change_scratch_dirs(&base),
            with_marker,
            "a scratch folder was left behind or the existing one removed"
        );
        assert!(marker.exists(), "the existing scratch folder was removed");
    }

    #[test]
    fn a_blob_git_cannot_give_is_an_error_and_a_side_without_the_file_is_none() {
        let repo = std::env::current_dir().unwrap();
        let mut blobs = BlobReader::new(&repo);
        assert!(blob(&mut blobs, None).unwrap().is_none());
        let missing = "0123456789abcdef0123456789abcdef01234567".to_owned();
        assert_eq!(
            blob(&mut blobs, Some(&missing)).unwrap_err().to_string(),
            format!("git cat-file blob {missing} failed")
        );
    }
}
