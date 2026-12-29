//! Reusing one scratch tree for a repository's successive snapshots.
//!
//! An update brings the tree from one commit to the next with one `git diff-tree` and one
//! `git archive`; when an update is not certain to match a fresh export it exports in full.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

/// At most this many changed paths are applied to a reused tree; more, or more path bytes than
/// the second limit, and the tree is exported afresh. The limits keep the `git archive` command
/// line far under Linux's ARG_MAX (2 MiB) and its per-argument limit.
const MAX_UPDATE_PATHS: usize = 256;
const MAX_UPDATE_PATH_BYTES: usize = 32 * 1024;

/// A reused scratch tree for one repository's successive snapshots, or none after an error.
#[derive(Default)]
pub(crate) struct ReuseTree {
    active: Option<ActiveTree>,
}

/// A tree prepared for one snapshot.
pub(crate) struct PreparedTree {
    pub(crate) path: PathBuf,
    /// When the tree was updated in place from the one last prepared, the paths `git diff-tree`
    /// listed as changed; empty for the same commit. `None` when the tree was exported afresh,
    /// in which case nothing from an earlier tree may be reused.
    pub(crate) changed: Option<Vec<PathBuf>>,
}

struct ActiveTree {
    repo: String,
    tree: PathBuf,
    commit: String,
    /// Some `.gitattributes` in the tree sets `export-subst`: an unchanged file's archive bytes
    /// depend on the commit, so every snapshot is exported afresh.
    export_subst: bool,
}

impl ReuseTree {
    /// Discard the reusable tree, if one is active.
    pub(crate) fn discard(&mut self) {
        if let Some(a) = self.active.take() {
            remove_tree(&a.tree);
        }
    }

    /// Make the tree hold `commit` of `repo` and return its path: update the last snapshot in
    /// place when it is safe, else export a fresh tree. A failed update discards the tree and
    /// exports this same snapshot in full; only an export that also fails is an error.
    pub(crate) fn prepare(
        &mut self,
        scratch: &Path,
        repo: &str,
        dir: &Path,
        commit: &str,
    ) -> Result<PathBuf> {
        self.prepare_tracked(scratch, repo, dir, commit)
            .map(|prepared| prepared.path)
    }

    /// `prepare`, and whether the tree was reused in place (`changed`: the paths `git diff-tree`
    /// listed between the last prepared commit and this one) or exported afresh (`None`).
    pub(crate) fn prepare_tracked(
        &mut self,
        scratch: &Path,
        repo: &str,
        dir: &Path,
        commit: &str,
    ) -> Result<PreparedTree> {
        if self.active.as_ref().is_none_or(|a| a.repo != repo) {
            self.discard();
        }
        if let Some(a) = &self.active {
            if a.commit == commit {
                return Ok(PreparedTree {
                    path: a.tree.clone(),
                    changed: Some(Vec::new()),
                });
            }
            if !a.export_subst {
                let old = a.commit.clone();
                match update_tree(dir, &old, commit, &a.tree) {
                    Ok(UpdateOutcome::Updated(changed)) => {
                        let a = self.active.as_mut().expect("active tree checked above");
                        commit.clone_into(&mut a.commit);
                        return Ok(PreparedTree {
                            path: a.tree.clone(),
                            changed: Some(changed),
                        });
                    }
                    Ok(UpdateOutcome::Fallback) => self.discard(),
                    Err(e) => {
                        self.discard();
                        crate::sanitize::eprintln(format_args!(
                            "fp: updating {repo} {old}..{commit} failed ({e:#}); exporting in full"
                        ));
                    }
                }
            } else {
                self.discard();
            }
        }
        let tree = super::join::scratch_tree(scratch);
        if let Err(e) = super::join::export(dir, commit, &tree) {
            remove_tree(&tree);
            return Err(e);
        }
        let export_subst = tree_has_export_subst(dir, commit).unwrap_or(true);
        self.active = Some(ActiveTree {
            repo: repo.to_owned(),
            tree: tree.clone(),
            commit: commit.to_owned(),
            export_subst,
        });
        Ok(PreparedTree {
            path: tree,
            changed: None,
        })
    }
}

enum UpdateOutcome {
    /// The tree was updated in place; these are all paths `git diff-tree` listed as changed.
    Updated(Vec<PathBuf>),
    Fallback,
}

/// One path `git diff-tree --no-renames` reports, with which sides of the diff hold it.
struct ChangedPath {
    old: bool,
    new: bool,
    path: Vec<u8>,
}

fn check_revision(revision: &str) -> Result<()> {
    if revision.is_empty() || revision.starts_with('-') || revision.contains('\0') {
        bail!("refusing revision {revision:?}");
    }
    Ok(())
}

/// Parse `git diff-tree --raw -r -z --no-renames` output, returning the changes and whether
/// the diff needs a full export (a submodule entry changed, or the output was not as expected).
fn parse_diff_tree(out: &[u8]) -> Option<(Vec<ChangedPath>, bool)> {
    let mut changes = Vec::new();
    let mut needs_full = false;
    let mut seen = BTreeSet::new();
    let mut parts = out.split(|&b| b == 0);
    while let Some(meta) = parts.next() {
        if meta.is_empty() {
            if parts.next().is_none() {
                break;
            }
            return None;
        }
        let meta = meta.strip_prefix(b":")?;
        let path = match parts.next() {
            Some(p) if !p.is_empty() => p,
            _ => return None,
        };
        let fields: Vec<&[u8]> = meta.split(|&b| b == b' ').collect();
        if fields.len() != 5 {
            return None;
        }
        let (oldmode, newmode, status) = (fields[0], fields[1], fields[4]);
        if oldmode.len() != 6
            || newmode.len() != 6
            || !oldmode.iter().all(u8::is_ascii_hexdigit)
            || !newmode.iter().all(u8::is_ascii_hexdigit)
        {
            return None;
        }
        let (old, new) = match status {
            b"A" if oldmode == b"000000" && newmode != b"000000" => (false, true),
            b"D" if oldmode != b"000000" && newmode == b"000000" => (true, false),
            b"M" | b"T" if oldmode != b"000000" && newmode != b"000000" => (true, true),
            _ => return None,
        };
        if oldmode == b"160000" || newmode == b"160000" {
            needs_full = true;
        }
        if !seen.insert(path.to_vec()) {
            return None;
        }
        changes.push(ChangedPath {
            old,
            new,
            path: path.to_vec(),
        });
    }
    Some((changes, needs_full))
}

fn is_gitattributes(path: &[u8]) -> bool {
    path.rsplit(|&b| b == b'/').next() == Some(b".gitattributes")
}

/// Refuse absolute paths and `.` / `..` / empty components: an update must stay inside its
/// scratch tree, and must never remove or write through a path that climbs out of it.
fn check_relative_path(path: &[u8]) -> Result<()> {
    let bad = |why: &str| -> anyhow::Error {
        anyhow::anyhow!(
            "refusing unsafe path {:?}: {why}",
            String::from_utf8_lossy(path).escape_debug().to_string()
        )
    };
    if path.is_empty() || path.starts_with(b"/") {
        return Err(bad("absolute or empty"));
    }
    for part in path.split(|&b| b == b'/') {
        if part.is_empty() || part == b"." || part == b".." {
            return Err(bad("empty, . or .. component"));
        }
    }
    Ok(())
}

fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    PathBuf::from(OsString::from_vec(bytes.to_vec()))
}

/// Whether every parent directory of `rel` exists as a real directory (not a symlink). Returns
/// false when one is missing: then nothing below it can exist.
fn parents_exist_as_dirs(root: &Path, rel: &Path) -> Result<bool> {
    let mut cur = root.to_path_buf();
    let mut comps = rel.components().peekable();
    while let Some(comp) = comps.next() {
        if comps.peek().is_none() {
            break;
        }
        let Component::Normal(name) = comp else {
            bail!("unsafe path {}", rel.display());
        };
        cur.push(name);
        match std::fs::symlink_metadata(&cur) {
            Ok(md) => {
                if md.file_type().is_symlink() {
                    bail!("refusing to traverse symlink {}", cur.display());
                }
                if !md.is_dir() {
                    bail!("parent {} is not a directory", cur.display());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e).with_context(|| format!("reading {}", cur.display())),
        }
    }
    Ok(true)
}

/// Remove an empty directory and its empty parents, up to (not including) the tree root.
fn prune_empty_parents(root: &Path, rel: &Path) -> Result<()> {
    let mut parents = Vec::new();
    let mut p = rel.parent();
    while let Some(d) = p {
        if d.as_os_str().is_empty() {
            break;
        }
        parents.push(d.to_path_buf());
        p = d.parent();
    }
    for d in parents {
        let abs = root.join(&d);
        let md = match std::fs::symlink_metadata(&abs) {
            Ok(md) => md,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| format!("reading {}", abs.display())),
        };
        if md.file_type().is_symlink() {
            bail!("refusing to prune through symlink {}", abs.display());
        }
        if !md.is_dir() {
            break;
        }
        let mut entries =
            std::fs::read_dir(&abs).with_context(|| format!("reading {}", abs.display()))?;
        match entries.next() {
            None => {
                std::fs::remove_dir(&abs).with_context(|| format!("removing {}", abs.display()))?;
            }
            Some(Ok(_)) => break,
            Some(Err(e)) => return Err(e).with_context(|| format!("reading {}", abs.display())),
        }
    }
    Ok(())
}

/// Remove the old side of a changed path without ever following a link: links are removed as
/// links, and a symlink or other non-directory in a parent refuses the update.
fn remove_old_entry(root: &Path, rel: &Path) -> Result<()> {
    if !parents_exist_as_dirs(root, rel)? {
        return Ok(());
    }
    let target = root.join(rel);
    match std::fs::symlink_metadata(&target) {
        Ok(md) => {
            if md.is_dir() {
                bail!("refusing to replace directory {}", target.display());
            }
            std::fs::remove_file(&target)
                .with_context(|| format!("removing {}", target.display()))?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", target.display())),
    }
    prune_empty_parents(root, rel)
}

/// Check that writing `rel` cannot follow a link: every existing parent must be a real
/// directory and an existing target must have been removed already.
fn check_write_target(root: &Path, rel: &Path) -> Result<()> {
    if !parents_exist_as_dirs(root, rel)? {
        return Ok(());
    }
    let target = root.join(rel);
    match std::fs::symlink_metadata(&target) {
        Ok(_) => bail!("refusing to replace existing {}", target.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("reading {}", target.display())),
    }
    Ok(())
}

/// Bring `tree` from `old` to `new` with one `git diff-tree` and at most one `git archive`
/// call. Returns `Fallback` before touching the tree when an update isn't certain to match a
/// fresh export of `new`; an error may leave the tree partly changed, so the caller discards it.
fn update_tree(repo: &Path, old: &str, new: &str, tree: &Path) -> Result<UpdateOutcome> {
    check_revision(old)?;
    check_revision(new)?;
    if old == new {
        return Ok(UpdateOutcome::Updated(Vec::new()));
    }
    let diff = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "diff-tree",
            "--no-commit-id",
            "--raw",
            "-r",
            "-z",
            "--no-renames",
            old,
            new,
        ])
        .output()
        .context("running git diff-tree")?;
    if !diff.status.success() {
        bail!(
            "git diff-tree {old} {new}: {}",
            String::from_utf8_lossy(&diff.stderr).trim()
        );
    }
    let Some((changes, needs_full)) = parse_diff_tree(&diff.stdout) else {
        return Ok(UpdateOutcome::Fallback);
    };
    let mut path_bytes = 0usize;
    for c in &changes {
        check_relative_path(&c.path)?;
        path_bytes = path_bytes.saturating_add(c.path.len());
    }
    if needs_full
        || changes.len() > MAX_UPDATE_PATHS
        || path_bytes > MAX_UPDATE_PATH_BYTES
        || changes.iter().any(|c| is_gitattributes(&c.path))
    {
        return Ok(UpdateOutcome::Fallback);
    }
    let changed: Vec<PathBuf> = changes.iter().map(|c| path_from_bytes(&c.path)).collect();
    for c in &changes {
        if c.old {
            remove_old_entry(tree, &path_from_bytes(&c.path))?;
        }
    }
    for c in &changes {
        if c.new {
            check_write_target(tree, &path_from_bytes(&c.path))?;
        }
    }
    let paths: Vec<&[u8]> = changes
        .iter()
        .filter(|c| c.new)
        .map(|c| c.path.as_slice())
        .collect();
    if paths.is_empty() {
        return Ok(UpdateOutcome::Updated(changed));
    }
    let mut command = crate::diff_text::archive_command(repo);
    command
        .arg("--literal-pathspecs")
        .args(["archive", "--format=tar", new, "--"]);
    for path in &paths {
        command.arg(OsStr::from_bytes(path));
    }
    let mut archive = command
        .stdout(Stdio::piped())
        .spawn()
        .context("running git archive")?;
    let stdout = archive.stdout.take().context("git archive output")?;
    let untar = Command::new("tar")
        .arg("-x")
        .arg("-C")
        .arg(tree)
        .stdin(stdout)
        .status()
        .context("running tar")?;
    let archived = archive.wait().context("waiting for git archive")?;
    if !archived.success() || !untar.success() {
        bail!("updating {old}..{new} failed");
    }
    Ok(UpdateOutcome::Updated(changed))
}

/// Whether any `.gitattributes` in `revision`'s tree mentions `export-subst` (even off, or in
/// a comment: a false positive only means exporting afresh). `export-subst` set outside the
/// tree, in `$GIT_DIR/info/attributes` or `core.attributesFile`, is not seen by this check.
fn tree_has_export_subst(repo: &Path, revision: &str) -> Result<bool> {
    check_revision(revision)?;
    let status = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "grep",
            "-a",
            "-l",
            "-F",
            "-e",
            "export-subst",
            revision,
            "--",
            "*.gitattributes",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("running git grep")?;
    match status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => bail!("git grep failed checking .gitattributes of {revision}"),
    }
}

/// Remove a scratch tree; one that is already gone is no failure.
pub(crate) fn remove_tree(tree: &Path) {
    match std::fs::remove_dir_all(tree) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => crate::sanitize::eprintln(format_args!("fp: removing {}: {e}", tree.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_TEST_DIR: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "fp-tokens-tree-{name}-{}-{}",
            std::process::id(),
            NEXT_TEST_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn git(root: &Path, args: &[&str], date: Option<i64>) -> std::process::Output {
        let mut c = std::process::Command::new("git");
        c.arg("-C").arg(root).args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
        ]);
        c.args(args);
        if let Some(t) = date {
            let d = format!("@{t}");
            c.env("GIT_AUTHOR_DATE", &d).env("GIT_COMMITTER_DATE", &d);
        }
        let out = c.output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }

    fn init_repo(root: &Path) {
        fs::create_dir_all(root).unwrap();
        git(root, &["init", "-q", "-b", "main"], None);
    }

    fn commit_all(root: &Path, message: &str, date: i64) -> String {
        git(root, &["add", "-A"], Some(date));
        git(
            root,
            &["commit", "-q", "--allow-empty", "-m", message],
            Some(date),
        );
        String::from_utf8_lossy(&git(root, &["rev-parse", "HEAD"], None).stdout)
            .trim()
            .to_owned()
    }

    fn remove_any(path: &Path) {
        match fs::symlink_metadata(path) {
            Ok(md) if md.file_type().is_symlink() || !md.is_dir() => {
                fs::remove_file(path).unwrap();
            }
            Ok(_) => {
                fs::remove_dir_all(path).unwrap();
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound || e.raw_os_error() == Some(20) => {}
            Err(e) => panic!("reading {}: {e}", path.display()),
        }
    }

    fn ensure_parents(root: &Path, rel: &Path) {
        let mut cur = root.to_path_buf();
        let mut comps = rel.components().peekable();
        while let Some(c) = comps.next() {
            if comps.peek().is_none() {
                break;
            }
            let Component::Normal(n) = c else {
                panic!("bad test path {}", rel.display());
            };
            cur.push(n);
            match fs::symlink_metadata(&cur) {
                Ok(md) if md.file_type().is_symlink() || !md.is_dir() => {
                    remove_any(&cur);
                    fs::create_dir(&cur).unwrap();
                }
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    fs::create_dir(&cur).unwrap();
                }
                Err(e) => panic!("reading {}: {e}", cur.display()),
            }
        }
    }

    #[derive(Debug, PartialEq, Eq)]
    enum EntryKind {
        Dir,
        File(Vec<u8>),
        Symlink(Vec<u8>),
    }

    /// Every path under `root` with its type, mode and bytes or link target, not following
    /// symlinks.
    fn tree_entries(root: &Path) -> BTreeMap<PathBuf, (u32, EntryKind)> {
        let mut out = BTreeMap::new();
        let mut stack = vec![PathBuf::new()];
        while let Some(rel) = stack.pop() {
            let dir = if rel.as_os_str().is_empty() {
                root.to_path_buf()
            } else {
                root.join(&rel)
            };
            for entry in fs::read_dir(&dir).unwrap() {
                let entry = entry.unwrap();
                let child_rel = rel.join(entry.file_name());
                let path = root.join(&child_rel);
                let md = fs::symlink_metadata(&path).unwrap();
                let mode = md.permissions().mode() & 0o7777;
                let ft = md.file_type();
                let kind = if ft.is_symlink() {
                    EntryKind::Symlink(
                        fs::read_link(&path)
                            .unwrap()
                            .to_string_lossy()
                            .into_owned()
                            .into_bytes(),
                    )
                } else if ft.is_dir() {
                    stack.push(child_rel.clone());
                    EntryKind::Dir
                } else if ft.is_file() {
                    EntryKind::File(fs::read(&path).unwrap())
                } else {
                    panic!("unexpected file type at {}", path.display());
                };
                out.insert(child_rel, (mode, kind));
            }
        }
        out
    }

    /// Compare the reused tree with a fresh `git archive` export of the same commit.
    fn assert_same_as_fresh(repo: &Path, commit: &str, reused: &Path, scratch: &Path) {
        let fresh = scratch.join(format!(
            "fresh-{}",
            NEXT_TEST_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&fresh);
        crate::mine::join::export(repo, commit, &fresh).unwrap();
        let want = tree_entries(&fresh);
        let got = tree_entries(reused);
        let _ = fs::remove_dir_all(&fresh);
        if want != got {
            let missing: Vec<_> = want.keys().filter(|k| !got.contains_key(*k)).collect();
            let extra: Vec<_> = got.keys().filter(|k| !want.contains_key(*k)).collect();
            let changed: Vec<_> = want
                .iter()
                .filter(|(k, v)| got.get(*k).is_some_and(|g| g != *v))
                .map(|(k, _)| k)
                .collect();
            panic!(
                "reused tree differs from fresh export of {commit}: missing {missing:?}, extra {extra:?}, changed {changed:?}"
            );
        }
    }

    /// Assert `after` is the same scratch directory as `before`: updated in place.
    fn updated_in_place(before: &Path, after: &Path) {
        assert_eq!(
            before, after,
            "expected an update in place, but got a fresh export"
        );
    }

    /// Assert `after` is a new scratch directory and the old tree is gone.
    fn exported_afresh(before: &Path, after: &Path) {
        assert_ne!(
            before, after,
            "expected a fresh export, but the tree was updated in place"
        );
        assert!(
            !before.exists(),
            "old tree {} was not discarded",
            before.display()
        );
    }

    #[test]
    fn tracked_prepare_reports_changed_paths_and_fresh_exports() {
        let base = temp_dir("tracked");
        let repo = base.join("repo");
        let scratch = base.join("scratch");
        fs::create_dir_all(&scratch).unwrap();
        init_repo(&repo);
        fs::write(repo.join("a.py"), "x = 1\n").unwrap();
        fs::write(repo.join("b.py"), "y = 2\n").unwrap();
        let c0 = commit_all(&repo, "c0", 1_700_000_000);
        let mut state = ReuseTree::default();
        let first = state.prepare_tracked(&scratch, "r", &repo, &c0).unwrap();
        assert!(first.changed.is_none(), "a fresh export reuses no tree");
        assert_same_as_fresh(&repo, &c0, &first.path, &scratch);
        let same = state.prepare_tracked(&scratch, "r", &repo, &c0).unwrap();
        updated_in_place(&first.path, &same.path);
        assert!(same.changed.as_ref().is_some_and(Vec::is_empty));
        fs::write(repo.join("a.py"), "x = 1\ny = 2\n").unwrap();
        fs::remove_file(repo.join("b.py")).unwrap();
        fs::create_dir_all(repo.join("sub")).unwrap();
        fs::write(repo.join("sub/c.py"), "z = 3\n").unwrap();
        let c1 = commit_all(&repo, "c1", 1_700_000_060);
        let second = state.prepare_tracked(&scratch, "r", &repo, &c1).unwrap();
        updated_in_place(&first.path, &second.path);
        let changed: BTreeSet<PathBuf> = second
            .changed
            .expect("an in-place update lists its changed paths")
            .into_iter()
            .collect();
        assert_eq!(
            changed,
            BTreeSet::from([
                PathBuf::from("a.py"),
                PathBuf::from("b.py"),
                PathBuf::from("sub/c.py"),
            ])
        );
        assert_same_as_fresh(&repo, &c1, &second.path, &scratch);
        // A changed .gitattributes forces a fresh export, which reports no reused tree.
        fs::write(repo.join(".gitattributes"), "*.txt export-ignore\n").unwrap();
        let c2 = commit_all(&repo, "c2", 1_700_000_120);
        let third = state.prepare_tracked(&scratch, "r", &repo, &c2).unwrap();
        assert!(third.changed.is_none());
        exported_afresh(&second.path, &third.path);
        assert_same_as_fresh(&repo, &c2, &third.path, &scratch);
        state.discard();
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn reuse_handles_deletions_renames_type_changes_modes_and_empty_dirs() {
        let base = temp_dir("types");
        let repo = base.join("repo");
        let scratch = base.join("scratch");
        fs::create_dir_all(&scratch).unwrap();
        init_repo(&repo);
        fs::write(repo.join("deleted.py"), "x = 1\n").unwrap();
        fs::write(repo.join("oldname.py"), "x = 2\n").unwrap();
        fs::write(repo.join("f2d"), "x = 3\n").unwrap();
        fs::write(repo.join("to_link.py"), "x = 4\n").unwrap();
        fs::write(repo.join("target.py"), "x = 5\n").unwrap();
        fs::write(repo.join("mode.sh"), "#!/bin/sh\necho hi\n").unwrap();
        symlink("target.py", repo.join("link_to_file")).unwrap();
        fs::create_dir_all(repo.join("d2f")).unwrap();
        fs::write(repo.join("d2f/inner.py"), "def f():\n    return 1\n").unwrap();
        fs::create_dir_all(repo.join("empty")).unwrap();
        fs::write(repo.join("empty/only.py"), "def only():\n    return 1\n").unwrap();
        let c0 = commit_all(&repo, "c0", 1_700_000_000);
        let mut state = ReuseTree::default();
        let tree = state.prepare(&scratch, "r", &repo, &c0).unwrap();
        assert_same_as_fresh(&repo, &c0, &tree, &scratch);

        // c1: delete, rename, mode change, file->dir, dir->file, file->symlink,
        // symlink->file, and a directory left empty.
        remove_any(&repo.join("deleted.py"));
        fs::rename(repo.join("oldname.py"), repo.join("newname.py")).unwrap();
        let mut perms = fs::metadata(repo.join("mode.sh")).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(repo.join("mode.sh"), perms).unwrap();
        remove_any(&repo.join("f2d"));
        fs::create_dir_all(repo.join("f2d")).unwrap();
        fs::write(repo.join("f2d/now.py"), "x = 6\n").unwrap();
        remove_any(&repo.join("d2f"));
        fs::write(repo.join("d2f"), "def d2f():\n    return 2\n").unwrap();
        remove_any(&repo.join("to_link.py"));
        symlink("target.py", repo.join("to_link.py")).unwrap();
        remove_any(&repo.join("link_to_file"));
        fs::write(repo.join("link_to_file"), "x = 7\n").unwrap();
        remove_any(&repo.join("empty/only.py"));
        let c1 = commit_all(&repo, "c1", 1_700_000_060);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c1).unwrap();
        updated_in_place(&before, &tree);
        assert_same_as_fresh(&repo, &c1, &tree, &scratch);
        assert!(!tree.join("empty").exists());
        assert!(!tree.join("deleted.py").exists());
        assert!(!tree.join("oldname.py").exists());
        assert!(tree.join("newname.py").exists());
        assert!(tree.join("f2d").is_dir());
        assert!(tree.join("d2f").is_file());
        // git archive gives an executable 0775 and tar applies the umask, so the exact bits
        // follow it (assert_same_as_fresh above compares them with a fresh export): what the
        // mode change did is that the owner may execute the file.
        assert_ne!(
            fs::metadata(tree.join("mode.sh"))
                .unwrap()
                .permissions()
                .mode()
                & 0o100,
            0
        );
        assert!(
            fs::symlink_metadata(tree.join("to_link.py"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::read_link(tree.join("to_link.py")).unwrap(),
            Path::new("target.py")
        );
        assert!(
            fs::symlink_metadata(tree.join("link_to_file"))
                .unwrap()
                .file_type()
                .is_file()
        );

        // c2: symlink back to a file, and the mode back.
        remove_any(&repo.join("to_link.py"));
        fs::write(repo.join("to_link.py"), "x = 8\n").unwrap();
        let mut perms = fs::metadata(repo.join("mode.sh")).unwrap().permissions();
        perms.set_mode(0o644);
        fs::set_permissions(repo.join("mode.sh"), perms).unwrap();
        let c2 = commit_all(&repo, "c2", 1_700_000_120);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c2).unwrap();
        updated_in_place(&before, &tree);
        assert_same_as_fresh(&repo, &c2, &tree, &scratch);
        assert!(
            fs::symlink_metadata(tree.join("to_link.py"))
                .unwrap()
                .file_type()
                .is_file()
        );
        assert_eq!(
            fs::metadata(tree.join("mode.sh"))
                .unwrap()
                .permissions()
                .mode()
                & 0o111,
            0
        );

        state.discard();
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn symlink_to_outside_is_never_followed_for_writing_or_deleting() {
        let base = temp_dir("symlink");
        let repo = base.join("repo");
        let scratch = base.join("scratch");
        let outside = base.join("outside");
        fs::create_dir_all(&scratch).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("victim.txt"), "safe\n").unwrap();
        init_repo(&repo);
        symlink(&outside, repo.join("a")).unwrap();
        let c0 = commit_all(&repo, "c0", 1_700_000_000);
        let mut state = ReuseTree::default();
        let tree = state.prepare(&scratch, "r", &repo, &c0).unwrap();
        assert_same_as_fresh(&repo, &c0, &tree, &scratch);

        // Writing a file under the link's path must not write into `outside`.
        remove_any(&repo.join("a"));
        fs::create_dir_all(repo.join("a")).unwrap();
        fs::write(repo.join("a/b.py"), "x = 1\n").unwrap();
        let c1 = commit_all(&repo, "c1", 1_700_000_060);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c1).unwrap();
        updated_in_place(&before, &tree);
        assert_same_as_fresh(&repo, &c1, &tree, &scratch);
        assert_eq!(fs::read(outside.join("victim.txt")).unwrap(), b"safe\n");
        assert!(!outside.join("b.py").exists());

        // The link again, then deleting it must remove the link itself, not its target.
        remove_any(&repo.join("a"));
        symlink(&outside, repo.join("a")).unwrap();
        let c2 = commit_all(&repo, "c2", 1_700_000_120);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c2).unwrap();
        updated_in_place(&before, &tree);
        assert_same_as_fresh(&repo, &c2, &tree, &scratch);
        // Even a direct attempt to delete a path under the link refuses and leaves the target.
        assert!(remove_old_entry(&tree, Path::new("a/victim.txt")).is_err());
        assert_eq!(fs::read(outside.join("victim.txt")).unwrap(), b"safe\n");

        remove_any(&repo.join("a"));
        let c3 = commit_all(&repo, "c3", 1_700_000_180);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c3).unwrap();
        updated_in_place(&before, &tree);
        assert_same_as_fresh(&repo, &c3, &tree, &scratch);
        assert!(!tree.join("a").exists());
        assert_eq!(fs::read(outside.join("victim.txt")).unwrap(), b"safe\n");

        // A symlink in the reused tree where the next snapshot has a changed file below it
        // makes the update refuse; the snapshot is still exported in full and the outside
        // directory is untouched.
        fs::create_dir_all(repo.join("p")).unwrap();
        fs::write(repo.join("p/f.py"), "x = 0\n").unwrap();
        let c4 = commit_all(&repo, "c4", 1_700_000_240);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c4).unwrap();
        updated_in_place(&before, &tree);
        assert_same_as_fresh(&repo, &c4, &tree, &scratch);
        let before = tree;
        remove_any(&before.join("p"));
        symlink(&outside, before.join("p")).unwrap();
        fs::write(repo.join("p/f.py"), "x = 1\n").unwrap();
        let c5 = commit_all(&repo, "c5", 1_700_000_300);
        let tree = state.prepare(&scratch, "r", &repo, &c5).unwrap();
        exported_afresh(&before, &tree);
        assert_same_as_fresh(&repo, &c5, &tree, &scratch);
        assert_eq!(fs::read(outside.join("victim.txt")).unwrap(), b"safe\n");
        assert!(!outside.join("f.py").exists());
        assert_eq!(fs::read_to_string(tree.join("p/f.py")).unwrap(), "x = 1\n");

        // A new file below a symlink already in the reused tree must also be refused by the
        // write-target check, not followed; the snapshot is exported in full.
        let before = tree;
        symlink(&outside, before.join("q")).unwrap();
        fs::create_dir_all(repo.join("q")).unwrap();
        fs::write(repo.join("q/new.py"), "x = 2\n").unwrap();
        let c6 = commit_all(&repo, "c6", 1_700_000_360);
        let tree = state.prepare(&scratch, "r", &repo, &c6).unwrap();
        exported_afresh(&before, &tree);
        assert_same_as_fresh(&repo, &c6, &tree, &scratch);
        assert_eq!(fs::read(outside.join("victim.txt")).unwrap(), b"safe\n");
        assert!(!outside.join("new.py").exists());
        assert_eq!(
            fs::read_to_string(tree.join("q/new.py")).unwrap(),
            "x = 2\n"
        );

        state.discard();
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn gitattributes_changes_and_export_subst_force_a_fresh_export() {
        let base = temp_dir("attrs");
        let repo = base.join("repo");
        let scratch = base.join("scratch");
        fs::create_dir_all(&scratch).unwrap();
        init_repo(&repo);
        fs::write(repo.join("keep.py"), "x = 0\n").unwrap();
        fs::write(repo.join("skip.py"), "x = 1\n").unwrap();
        fs::write(repo.join("subst.txt"), "$Format:%H$\n").unwrap();
        let c0 = commit_all(&repo, "c0", 1_700_000_000);
        let mut state = ReuseTree::default();
        let tree = state.prepare(&scratch, "r", &repo, &c0).unwrap();
        assert_same_as_fresh(&repo, &c0, &tree, &scratch);

        // Adding export-ignore must remove skip.py even though skip.py itself is unchanged.
        fs::write(repo.join(".gitattributes"), "skip.py export-ignore\n").unwrap();
        let c1 = commit_all(&repo, "c1", 1_700_000_060);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c1).unwrap();
        exported_afresh(&before, &tree);
        assert_same_as_fresh(&repo, &c1, &tree, &scratch);
        assert!(!tree.join("skip.py").exists());
        assert!(tree.join("keep.py").exists());

        // Removing export-ignore must bring skip.py back.
        fs::write(repo.join(".gitattributes"), "# no attributes\n").unwrap();
        let c2 = commit_all(&repo, "c2", 1_700_000_120);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c2).unwrap();
        exported_afresh(&before, &tree);
        assert_same_as_fresh(&repo, &c2, &tree, &scratch);
        assert!(tree.join("skip.py").exists());

        // export-subst substitutes the commit hash; an unchanged file must still follow the
        // commit on the next snapshot.
        fs::write(repo.join(".gitattributes"), "subst.txt export-subst\n").unwrap();
        let c3 = commit_all(&repo, "c3", 1_700_000_180);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c3).unwrap();
        exported_afresh(&before, &tree);
        assert_same_as_fresh(&repo, &c3, &tree, &scratch);
        assert_eq!(
            fs::read_to_string(tree.join("subst.txt")).unwrap().trim(),
            c3
        );

        fs::write(repo.join("keep.py"), "x = 2\n").unwrap();
        let c4 = commit_all(&repo, "c4", 1_700_000_240);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c4).unwrap();
        exported_afresh(&before, &tree);
        assert_same_as_fresh(&repo, &c4, &tree, &scratch);
        assert_eq!(
            fs::read_to_string(tree.join("subst.txt")).unwrap().trim(),
            c4
        );

        state.discard();
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn export_ignored_changes_do_not_write_or_fail() {
        let base = temp_dir("export-ignore");
        let repo = base.join("repo");
        let scratch = base.join("scratch");
        fs::create_dir_all(&scratch).unwrap();
        init_repo(&repo);
        fs::write(
            repo.join(".gitattributes"),
            "ignored_dir export-ignore\nsecret.py export-ignore\n",
        )
        .unwrap();
        fs::create_dir_all(repo.join("ignored_dir")).unwrap();
        fs::write(repo.join("ignored_dir/under.py"), "x = 0\n").unwrap();
        fs::write(repo.join("secret.py"), "x = 0\n").unwrap();
        fs::write(repo.join("visible.py"), "x = 0\n").unwrap();
        let c0 = commit_all(&repo, "c0", 1_700_000_000);
        let mut state = ReuseTree::default();
        let tree = state.prepare(&scratch, "r", &repo, &c0).unwrap();
        assert_same_as_fresh(&repo, &c0, &tree, &scratch);
        assert!(!tree.join("ignored_dir").exists());
        assert!(!tree.join("secret.py").exists());

        // A changed file below a directory marked export-ignore: the update must neither
        // write it nor fail.
        fs::write(repo.join("ignored_dir/under.py"), "x = 1\n").unwrap();
        let c1 = commit_all(&repo, "c1", 1_700_000_060);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c1).unwrap();
        updated_in_place(&before, &tree);
        assert_same_as_fresh(&repo, &c1, &tree, &scratch);
        assert!(!tree.join("ignored_dir").exists());

        // A changed file that is itself export-ignore: the update must neither write it nor
        // fail.
        fs::write(repo.join("secret.py"), "x = 1\n").unwrap();
        let c2 = commit_all(&repo, "c2", 1_700_000_120);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c2).unwrap();
        updated_in_place(&before, &tree);
        assert_same_as_fresh(&repo, &c2, &tree, &scratch);
        assert!(!tree.join("secret.py").exists());

        // Ignored changes alongside a normal change.
        fs::write(repo.join("visible.py"), "x = 1\n").unwrap();
        fs::write(repo.join("ignored_dir/under.py"), "x = 2\n").unwrap();
        fs::write(repo.join("secret.py"), "x = 2\n").unwrap();
        let c3 = commit_all(&repo, "c3", 1_700_000_180);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c3).unwrap();
        updated_in_place(&before, &tree);
        assert_same_as_fresh(&repo, &c3, &tree, &scratch);
        assert_eq!(
            fs::read_to_string(tree.join("visible.py")).unwrap(),
            "x = 1\n"
        );
        assert!(!tree.join("ignored_dir").exists());
        assert!(!tree.join("secret.py").exists());

        state.discard();
        fs::remove_dir_all(&base).unwrap();
    }

    fn loaded_file_names(tree: &Path) -> Vec<String> {
        let p = crate::project::Project::load(
            std::slice::from_ref(&tree.to_path_buf()),
            &crate::project::Options {
                history: false,
                agents_db: None,
                clones: false,
                splits: false,
                ..crate::project::Options::default()
            },
        )
        .unwrap();
        let mut names: Vec<String> = p
            .files
            .iter()
            .filter_map(|f| Path::new(&f.path).strip_prefix(tree).ok())
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn config_and_ignore_files_are_updated_and_measurement_follows() {
        let base = temp_dir("config");
        let repo = base.join("repo");
        let scratch = base.join("scratch");
        fs::create_dir_all(&scratch).unwrap();
        init_repo(&repo);
        fs::create_dir_all(repo.join("src")).unwrap();
        for name in ["a.py", "b.py", "c.py"] {
            fs::write(repo.join("src").join(name), "x = 1\n").unwrap();
        }
        fs::write(repo.join("footprint.toml"), "[paths]\nexclude = []\n").unwrap();
        fs::write(repo.join(".gitignore"), "old-ignore.txt\n").unwrap();
        fs::write(repo.join(".footprintignore"), "old-footprint.py\n").unwrap();
        let c0 = commit_all(&repo, "c0", 1_700_000_000);
        let mut state = ReuseTree::default();
        let tree = state.prepare(&scratch, "r", &repo, &c0).unwrap();
        assert_same_as_fresh(&repo, &c0, &tree, &scratch);
        assert_eq!(
            loaded_file_names(&tree),
            ["src/a.py", "src/b.py", "src/c.py"]
        );

        fs::write(
            repo.join("footprint.toml"),
            "[paths]\nexclude = [\"src/b.py\"]\n",
        )
        .unwrap();
        fs::write(repo.join(".gitignore"), "src/c.py\n").unwrap();
        fs::write(repo.join(".footprintignore"), "src/a.py\n").unwrap();
        let c1 = commit_all(&repo, "c1", 1_700_000_060);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c1).unwrap();
        updated_in_place(&before, &tree);
        assert_same_as_fresh(&repo, &c1, &tree, &scratch);
        assert_eq!(
            fs::read_to_string(tree.join(".gitignore")).unwrap(),
            "src/c.py\n"
        );
        assert_eq!(
            fs::read_to_string(tree.join(".footprintignore")).unwrap(),
            "src/a.py\n"
        );
        let reused = loaded_file_names(&tree);
        let fresh = scratch.join("fresh-load-check");
        crate::mine::join::export(&repo, &c1, &fresh).unwrap();
        assert_eq!(reused, loaded_file_names(&fresh));
        let _ = fs::remove_dir_all(&fresh);
        assert!(!reused.contains(&"src/b.py".to_owned()), "{reused:?}");
        assert!(reused.contains(&"src/a.py".to_owned()), "{reused:?}");

        fs::write(
            repo.join("footprint.toml"),
            "[paths]\nexclude = [\"src/a.py\"]\n",
        )
        .unwrap();
        let c2 = commit_all(&repo, "c2", 1_700_000_120);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c2).unwrap();
        updated_in_place(&before, &tree);
        assert_same_as_fresh(&repo, &c2, &tree, &scratch);
        let reused = loaded_file_names(&tree);
        assert!(!reused.contains(&"src/a.py".to_owned()), "{reused:?}");
        assert!(reused.contains(&"src/b.py".to_owned()), "{reused:?}");

        state.discard();
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn failed_updates_missing_commits_and_repository_switches_recover_fresh() {
        let base = temp_dir("recover");
        let scratch = base.join("scratch");
        fs::create_dir_all(&scratch).unwrap();
        let repo_a = base.join("repo-a");
        init_repo(&repo_a);
        fs::write(repo_a.join("a.py"), "x = 0\n").unwrap();
        fs::write(repo_a.join("gone.py"), "x = 0\n").unwrap();
        let a1 = commit_all(&repo_a, "a1", 1_700_000_000);
        let mut state = ReuseTree::default();
        let tree = state.prepare(&scratch, "r-a", &repo_a, &a1).unwrap();
        assert_same_as_fresh(&repo_a, &a1, &tree, &scratch);

        fs::write(repo_a.join("a.py"), "x = 1\n").unwrap();
        let a2 = commit_all(&repo_a, "a2", 1_700_000_060);
        let before = tree;
        let tree = state.prepare(&scratch, "r-a", &repo_a, &a2).unwrap();
        updated_in_place(&before, &tree);
        assert_same_as_fresh(&repo_a, &a2, &tree, &scratch);

        // A failed update discards the tree and exports this same snapshot in full: put a
        // directory where a3's new file must go.
        fs::remove_file(repo_a.join("gone.py")).unwrap();
        fs::write(repo_a.join("blocked.py"), "x = 2\n").unwrap();
        let a3 = commit_all(&repo_a, "a3", 1_700_000_120);
        fs::create_dir_all(tree.join("blocked.py")).unwrap();
        let before = tree;
        let tree = state.prepare(&scratch, "r-a", &repo_a, &a3).unwrap();
        exported_afresh(&before, &tree);
        assert_same_as_fresh(&repo_a, &a3, &tree, &scratch);
        assert!(tree.join("blocked.py").is_file());
        assert!(!tree.join("gone.py").exists());

        fs::write(repo_a.join("a.py"), "x = 3\n").unwrap();
        let a4 = commit_all(&repo_a, "a4", 1_700_000_180);
        let before = tree;
        let tree = state.prepare(&scratch, "r-a", &repo_a, &a4).unwrap();
        updated_in_place(&before, &tree);
        assert_same_as_fresh(&repo_a, &a4, &tree, &scratch);
        assert!(tree.join("blocked.py").is_file());

        // A missing commit between two good ones still fails, with the export's error, and
        // the next good snapshot is right.
        let missing = "f".repeat(40);
        let before = tree;
        let err = state
            .prepare(&scratch, "r-a", &repo_a, &missing)
            .unwrap_err();
        assert!(
            format!("{err:#}").contains(&format!("exporting {missing} failed")),
            "{err:#}"
        );
        assert!(
            !before.exists(),
            "old tree {} was not discarded",
            before.display()
        );
        fs::write(repo_a.join("a.py"), "x = 4\n").unwrap();
        let a5 = commit_all(&repo_a, "a5", 1_700_000_240);
        let tree = state.prepare(&scratch, "r-a", &repo_a, &a5).unwrap();
        exported_afresh(&before, &tree);
        assert_same_as_fresh(&repo_a, &a5, &tree, &scratch);

        // Two repositories one after the other each get their own fresh tree.
        let repo_b = base.join("repo-b");
        init_repo(&repo_b);
        fs::write(repo_b.join("b.py"), "y = 0\n").unwrap();
        let b1 = commit_all(&repo_b, "b1", 1_700_000_000);
        let before = tree;
        let tree = state.prepare(&scratch, "r-b", &repo_b, &b1).unwrap();
        exported_afresh(&before, &tree);
        assert_same_as_fresh(&repo_b, &b1, &tree, &scratch);
        assert!(!tree.join("a.py").exists());
        fs::write(repo_b.join("b.py"), "y = 1\n").unwrap();
        let b2 = commit_all(&repo_b, "b2", 1_700_000_060);
        let before = tree;
        let tree = state.prepare(&scratch, "r-b", &repo_b, &b2).unwrap();
        updated_in_place(&before, &tree);
        assert_same_as_fresh(&repo_b, &b2, &tree, &scratch);

        // Switching back to the first repository exports fresh again.
        let before = tree;
        let tree = state.prepare(&scratch, "r-a", &repo_a, &a5).unwrap();
        exported_afresh(&before, &tree);
        assert_same_as_fresh(&repo_a, &a5, &tree, &scratch);
        assert!(!tree.join("b.py").exists());

        // A revision that looks like an option is refused before git runs.
        let before = tree;
        assert!(state.prepare(&scratch, "r-a", &repo_a, "-nope").is_err());
        assert!(
            !before.exists(),
            "old tree {} was not discarded",
            before.display()
        );

        state.discard();
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn submodule_changes_force_a_fresh_export() {
        let base = temp_dir("submodule");
        let repo = base.join("repo");
        let scratch = base.join("scratch");
        fs::create_dir_all(&scratch).unwrap();
        init_repo(&repo);
        fs::write(repo.join("a.py"), "x = 0\n").unwrap();
        let c0 = commit_all(&repo, "c0", 1_700_000_000);
        let mut state = ReuseTree::default();
        let tree = state.prepare(&scratch, "r", &repo, &c0).unwrap();
        assert_same_as_fresh(&repo, &c0, &tree, &scratch);

        let entry = format!("160000,{c0},sub");
        git(
            &repo,
            &["update-index", "--add", "--cacheinfo", &entry],
            Some(1_700_000_060),
        );
        git(
            &repo,
            &["commit", "-q", "-m", "add submodule"],
            Some(1_700_000_060),
        );
        let c1 = String::from_utf8_lossy(&git(&repo, &["rev-parse", "HEAD"], None).stdout)
            .trim()
            .to_owned();
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c1).unwrap();
        exported_afresh(&before, &tree);
        assert_same_as_fresh(&repo, &c1, &tree, &scratch);
        assert!(tree.join("sub").is_dir());

        // An ordinary change while the submodule stays put still matches a fresh export.
        fs::write(repo.join("a.py"), "x = 1\n").unwrap();
        git(&repo, &["add", "a.py"], Some(1_700_000_120));
        git(&repo, &["commit", "-q", "-m", "c2"], Some(1_700_000_120));
        let c2 = String::from_utf8_lossy(&git(&repo, &["rev-parse", "HEAD"], None).stdout)
            .trim()
            .to_owned();
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c2).unwrap();
        updated_in_place(&before, &tree);
        assert_same_as_fresh(&repo, &c2, &tree, &scratch);
        assert!(tree.join("sub").is_dir());

        let entry = format!("160000,{c2},sub");
        git(
            &repo,
            &["update-index", "--add", "--cacheinfo", &entry],
            Some(1_700_000_180),
        );
        git(
            &repo,
            &["commit", "-q", "-m", "move submodule"],
            Some(1_700_000_180),
        );
        let c3 = String::from_utf8_lossy(&git(&repo, &["rev-parse", "HEAD"], None).stdout)
            .trim()
            .to_owned();
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c3).unwrap();
        exported_afresh(&before, &tree);
        assert_same_as_fresh(&repo, &c3, &tree, &scratch);

        state.discard();
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn too_many_changed_paths_fall_back_without_touching_the_tree() {
        let base = temp_dir("many");
        let repo = base.join("repo");
        let scratch = base.join("scratch");
        fs::create_dir_all(&scratch).unwrap();
        init_repo(&repo);
        for i in 0..300 {
            fs::write(repo.join(format!("f{i:03}.py")), "x = 0\n").unwrap();
        }
        let c0 = commit_all(&repo, "c0", 1_700_000_000);
        let mut state = ReuseTree::default();
        let tree = state.prepare(&scratch, "r", &repo, &c0).unwrap();
        assert_same_as_fresh(&repo, &c0, &tree, &scratch);

        for i in 0..257 {
            fs::write(repo.join(format!("f{i:03}.py")), "x = 1\n").unwrap();
        }
        let c1 = commit_all(&repo, "c1", 1_700_000_060);
        assert!(matches!(
            update_tree(&repo, &c0, &c1, &tree).unwrap(),
            UpdateOutcome::Fallback
        ));
        assert_same_as_fresh(&repo, &c0, &tree, &scratch);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c1).unwrap();
        exported_afresh(&before, &tree);
        assert_same_as_fresh(&repo, &c1, &tree, &scratch);

        state.discard();
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn path_byte_limit_falls_back_without_touching_the_tree() {
        let base = temp_dir("bytes");
        let repo = base.join("repo");
        let scratch = base.join("scratch");
        fs::create_dir_all(&scratch).unwrap();
        init_repo(&repo);
        let long = "p".repeat(180);
        for i in 0..200 {
            fs::write(repo.join(format!("f{i:03}_{long}.py")), "x = 0\n").unwrap();
        }
        let c0 = commit_all(&repo, "c0", 1_700_000_000);
        let mut state = ReuseTree::default();
        let tree = state.prepare(&scratch, "r", &repo, &c0).unwrap();
        assert_same_as_fresh(&repo, &c0, &tree, &scratch);

        // 200 changed paths is under the path-count limit, but their paths total >32 KiB.
        for i in 0..200 {
            fs::write(repo.join(format!("f{i:03}_{long}.py")), "x = 1\n").unwrap();
        }
        let c1 = commit_all(&repo, "c1", 1_700_000_060);
        assert!(matches!(
            update_tree(&repo, &c0, &c1, &tree).unwrap(),
            UpdateOutcome::Fallback
        ));
        assert_same_as_fresh(&repo, &c0, &tree, &scratch);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c1).unwrap();
        exported_afresh(&before, &tree);
        assert_same_as_fresh(&repo, &c1, &tree, &scratch);

        state.discard();
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn odd_path_names_survive_update_and_paths_cannot_escape() {
        for bad in [
            &b"/abs.py"[..],
            &b"../up.py"[..],
            &b"a/../b.py"[..],
            &b"a//b.py"[..],
            &b"./a.py"[..],
        ] {
            assert!(check_relative_path(bad).is_err(), "{bad:?}");
        }
        assert!(check_relative_path("a/b.py".as_bytes()).is_ok());
        assert!(check_relative_path("with space/caf\u{e9}.py".as_bytes()).is_ok());

        let base = temp_dir("names");
        let repo = base.join("repo");
        let scratch = base.join("scratch");
        fs::create_dir_all(&scratch).unwrap();
        init_repo(&repo);
        let names = [
            "with space.py",
            "new\nline.py",
            "-dash.py",
            ":colon.py",
            "caf\u{e9}.py",
        ];
        for (i, name) in names.iter().enumerate() {
            fs::write(repo.join(name), format!("x = {i}\n")).unwrap();
        }
        ensure_parents(&repo, Path::new("dir space/-inner.py"));
        fs::write(repo.join("dir space/-inner.py"), "x = 8\n").unwrap();
        let c0 = commit_all(&repo, "c0", 1_700_000_000);
        let mut state = ReuseTree::default();
        let tree = state.prepare(&scratch, "r", &repo, &c0).unwrap();
        assert_same_as_fresh(&repo, &c0, &tree, &scratch);

        for (i, name) in names.iter().enumerate() {
            fs::write(repo.join(name), format!("x = {i} + 10\n")).unwrap();
        }
        fs::write(repo.join("dir space/-inner.py"), "x = 18\n").unwrap();
        let c1 = commit_all(&repo, "c1", 1_700_000_060);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c1).unwrap();
        updated_in_place(&before, &tree);
        assert_same_as_fresh(&repo, &c1, &tree, &scratch);
        assert_eq!(
            fs::read_to_string(tree.join("new\nline.py")).unwrap(),
            "x = 1 + 10\n"
        );

        remove_any(&repo.join(":colon.py"));
        let c2 = commit_all(&repo, "c2", 1_700_000_120);
        let before = tree;
        let tree = state.prepare(&scratch, "r", &repo, &c2).unwrap();
        updated_in_place(&before, &tree);
        assert_same_as_fresh(&repo, &c2, &tree, &scratch);
        assert!(!tree.join(":colon.py").exists());
        assert!(tree.join("dir space/-inner.py").exists());

        state.discard();
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn random_thirty_commit_history_matches_a_fresh_export_every_step() {
        struct Rng(u64);
        impl Rng {
            fn next(&mut self) -> u64 {
                let mut x = self.0;
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                self.0 = x;
                x
            }
            fn pick(&mut self, n: usize) -> usize {
                (self.next() % n as u64) as usize
            }
        }
        let base = temp_dir("random");
        let repo = base.join("repo");
        let scratch = base.join("scratch");
        fs::create_dir_all(&scratch).unwrap();
        init_repo(&repo);
        let pool = [
            "a.py",
            "a.py/inner.py",
            "dir",
            "dir/x.py",
            "dir/x.py/deep.py",
            "b.py",
            "sp ace.py",
            "-dash.py",
            ":colon.py",
            "caf\u{e9}.py",
            "new\nline.py",
        ];
        fs::write(repo.join("a.py"), "x = 0\n").unwrap();
        fs::write(repo.join("b.py"), "x = 1\n").unwrap();
        fs::create_dir_all(repo.join("dir")).unwrap();
        fs::write(repo.join("dir/x.py"), "x = 2\n").unwrap();
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let mut state = ReuseTree::default();
        let mut commit = commit_all(&repo, "c0", 1_700_000_000);
        let tree = state.prepare(&scratch, "r", &repo, &commit).unwrap();
        assert_same_as_fresh(&repo, &commit, &tree, &scratch);

        let rename_dests = ["b.py", "renamed.py", "sp ace.py"];
        for step in 1..=30 {
            let mut changed = false;
            while !changed {
                let op = rng.pick(6);
                let name = pool[rng.pick(pool.len())];
                let path = repo.join(name);
                match op {
                    0 | 1 => {
                        remove_any(&path);
                        ensure_parents(&repo, Path::new(name));
                        fs::write(&path, format!("x = {step}_{}\n", rng.next() % 1000)).unwrap();
                        changed = true;
                    }
                    2 => {
                        if fs::symlink_metadata(&path).is_ok() {
                            remove_any(&path);
                            changed = true;
                        }
                    }
                    3 => {
                        remove_any(&path);
                        ensure_parents(&repo, Path::new(name));
                        symlink("target.txt", &path).unwrap();
                        changed = true;
                    }
                    4 => {
                        if let Ok(md) = fs::symlink_metadata(&path)
                            && md.file_type().is_file()
                        {
                            let old = md.permissions().mode() & 0o777;
                            let new = if old & 0o111 != 0 { 0o644 } else { 0o755 };
                            fs::set_permissions(&path, fs::Permissions::from_mode(new)).unwrap();
                            changed = true;
                        } else {
                            remove_any(&path);
                            ensure_parents(&repo, Path::new(name));
                            fs::write(&path, format!("x = {step}_mode\n")).unwrap();
                            changed = true;
                        }
                    }
                    _ => {
                        let dest = rename_dests[rng.pick(rename_dests.len())];
                        if name != dest && fs::symlink_metadata(&path).is_ok() {
                            let target = repo.join(dest);
                            remove_any(&target);
                            ensure_parents(&repo, Path::new(dest));
                            if fs::rename(&path, &target).is_ok() {
                                changed = true;
                            }
                        }
                    }
                }
            }
            commit = commit_all(
                &repo,
                &format!("step {step}"),
                1_700_000_000 + step as i64 * 60,
            );
            let before = tree.clone();
            let tree = state.prepare(&scratch, "r", &repo, &commit).unwrap();
            updated_in_place(&before, &tree);
            assert_same_as_fresh(&repo, &commit, &tree, &scratch);
        }
        state.discard();
        fs::remove_dir_all(&base).unwrap();
    }
}
