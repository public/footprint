//! Find the files to measure and measure them in parallel.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ignore::WalkBuilder;
use ignore::gitignore::Gitignore;
use rayon::prelude::*;
use serde::Serialize;

use crate::attributes::Attributes;
use crate::globs::{self, Base};
use crate::lang::Language;
use crate::measure::{FileMetrics, measure_file};

/// A file footprint tried to measure and couldn't.
#[derive(Clone, Debug, Serialize, serde::Deserialize)]
pub struct Skipped {
    pub path: String,
    pub reason: String,
}

/// A file to measure.
pub struct SourceFile {
    /// As reported (see `tidy`).
    pub path: PathBuf,
    /// Within the root it was found under: what decides whether it is a test file.
    pub role: PathBuf,
    /// Given as a root itself: measured though its header says it is generated.
    pub named: bool,
    pub language: Language,
    pub grammar: big_code_analysis::LANG,
}

/// Every source file under `roots` that footprint reads, honouring .gitignore and hidden
/// files, and leaving out paths matching an `exclude` glob (gitignore syntax, relative to
/// each root: `third_party/`, `**/generated/*.rs`; `!` takes back). A root that is itself a
/// file is read whatever the globs say.
pub fn source_files(roots: &[PathBuf], exclude: &[String]) -> anyhow::Result<Vec<SourceFile>> {
    Ok(walk_files(roots, exclude)?.0)
}

/// What a walk found.
struct Walked {
    files: Vec<SourceFile>,
    /// The files without an extension.
    bare: Vec<PathBuf>,
    /// What it met and may not read (see [`cannot_read`]): directories it couldn't list, and
    /// manifests it couldn't open. A source file is only found out when it is read.
    unreadable: Vec<PathBuf>,
}

/// `source_files`, and with it the files without an extension (a script may be one: the dead-code
/// sweep reads those whose first line is a shebang), from the same walk of the tree.
pub fn walk_files(
    roots: &[PathBuf],
    exclude: &[String],
) -> anyhow::Result<(Vec<SourceFile>, Vec<PathBuf>)> {
    let walked = walk_without(roots, exclude, &LeftOut::default())?;
    Ok((walked.files, walked.bare))
}

/// What a project itself says to leave out, whose paths count from `base`, the project's root,
/// so that a file's answer doesn't depend on the directory measured.
#[derive(Default)]
pub struct LeftOut {
    pub base: Base,
    /// Lists of gitignore lines (`[paths] exclude`), each with what to call it.
    pub lists: Vec<(&'static str, Gitignore)>,
    /// What `.gitattributes` files mark vendored or generated, when that is left out.
    pub attributes: Option<Attributes>,
    /// Measure a file whose header says it is generated, too (`--include-vendored`).
    pub keep_generated: bool,
}

impl LeftOut {
    /// What leaves `path` out, if anything does.
    fn by(&self, path: &Path) -> Option<&'static str> {
        let (base, path) = self.base.split(path)?;
        let listed = self.lists.iter().find(|(_, l)| globs::matches(l, &path));
        listed.map(|(what, _)| *what).or_else(|| {
            let marked = self.attributes.as_ref()?.marks(base, &path);
            marked.then_some(".gitattributes")
        })
    }

    /// Whether `.gitattributes` marks whatever the directory `dir`, which can't be listed,
    /// could hold (see [`Attributes::marks_all`]).
    fn marks_all_in(&self, dir: &Path) -> bool {
        self.attributes.as_ref().is_some_and(|attributes| {
            self.base
                .split(dir)
                .is_some_and(|(base, dir)| attributes.marks_all(base, &dir))
        })
    }
}

fn walk_without(
    roots: &[PathBuf],
    exclude: &[String],
    left_out: &LeftOut,
) -> anyhow::Result<Walked> {
    // Not the walker's own overrides: they can't take back with `!`, as history's reading of
    // the same globs can.
    let excluded = globs::compile(exclude, "--exclude")?;
    let mut files = Vec::new();
    let mut bare = Vec::new();
    let mut unreadable = Vec::new();
    for root in roots {
        // For a root the project leaves wholly out: what did.
        let mut kept = false;
        let mut left_out_by = BTreeSet::new();
        // The directories the project's lists kept the walk out of.
        let skipped = Arc::new(Mutex::new(Vec::new()));
        let mut walker = WalkBuilder::new(root);
        walker.filter_entry({
            let (root, excluded, skipped) = (root.clone(), excluded.clone(), skipped.clone());
            let (base, lists) = (left_out.base.clone(), left_out.lists.clone());
            move |entry| {
                if !entry.file_type().is_some_and(|t| t.is_dir()) {
                    return true;
                }
                let role = entry.path().strip_prefix(&root).unwrap_or(entry.path());
                if skips(&excluded, &role.to_string_lossy()) {
                    return false;
                }
                let Some(path) = base.relative(entry.path()) else {
                    return true;
                };
                if !lists.iter().any(|(_, list)| skips(list, &path)) {
                    return true;
                }
                skipped
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(entry.path().to_path_buf());
                false
            }
        });
        for entry in walker.build() {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    if let Some(dir) = unlisted(&e)
                        && !left_out_dir(&excluded, left_out, root, dir)
                    {
                        unreadable.push(tidy(dir));
                    }
                    continue;
                }
            };
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            // Its path within the project being measured decides its role.
            let role = entry
                .path()
                .strip_prefix(root)
                .map_or_else(|_| entry.path().to_path_buf(), Path::to_path_buf);
            // A file named as a root is read whatever is left out.
            if entry.depth() > 0
                && let Some(by) = exclusion(&excluded, left_out, &role, entry.path())
            {
                if Language::of(entry.path()).is_some() {
                    left_out_by.extend(by);
                }
                continue;
            }
            let path = tidy(entry.path());
            if read_by_name(entry.path())
                && std::fs::File::open(entry.path()).is_err_and(|e| cannot_read(&e))
            {
                unreadable.push(path.clone());
            }
            if entry.path().extension().is_none() {
                bare.push(entry.path().to_path_buf());
            }
            if let Some((language, grammar)) = Language::of(&path) {
                kept = true;
                files.push(SourceFile {
                    path,
                    role,
                    named: entry.depth() == 0,
                    language,
                    grammar,
                });
            }
        }
        // Never silently: it looks like a directory with no code in it. Only then are the
        // directories skipped looked into, each as far as its first file of code.
        if !kept {
            let skipped = skipped
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for dir in skipped.iter() {
                left_out_by.extend(
                    WalkBuilder::new(dir)
                        .build()
                        .flatten()
                        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
                        .filter(|e| Language::of(e.path()).is_some())
                        .find_map(|e| {
                            let role = e.path().strip_prefix(root).unwrap_or(e.path());
                            exclusion(&excluded, left_out, role, e.path()).flatten()
                        }),
                );
            }
        }
        if !kept && !left_out_by.is_empty() {
            crate::sanitize::eprintln(format_args!(
                "fp: {}: nothing to measure: code here is left out by {}",
                root.display(),
                left_out_by.into_iter().collect::<Vec<_>>().join(" and ")
            ));
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    // Named as well as found under a directory is named.
    files.dedup_by(|later, kept| {
        let same = later.path == kept.path;
        kept.named |= same && later.named;
        same
    });
    bare.sort();
    bare.dedup();
    Ok(Walked {
        files,
        bare,
        unreadable,
    })
}

/// Whether an error on reading what the walk found means that it is there and fp can't have it:
/// anything but that it is gone, as a file removed between listing and reading is.
pub fn cannot_read(e: &std::io::Error) -> bool {
    e.kind() != std::io::ErrorKind::NotFound
}

/// The directory an error of the walk says it couldn't list, if that is what it says.
fn unlisted(e: &ignore::Error) -> Option<&Path> {
    match e {
        ignore::Error::WithPath { path, err } => {
            err.io_error().filter(|e| cannot_read(e)).map(|_| &**path)
        }
        ignore::Error::WithDepth { err, .. } => unlisted(err),
        _ => None,
    }
}

/// Whether the directory `dir`, which can't be listed, is left out itself: a file in it would
/// be, whatever it were called, as with `gen/`, `gen/*` and `gen/**`. (Of what `.gitignore`
/// leaves out the walk only tells by not entering a directory it names.)
fn left_out_dir(excluded: &Gitignore, left_out: &LeftOut, root: &Path, dir: &Path) -> bool {
    let file = dir.join(globs::ANY_NAME);
    let role = file.strip_prefix(root).unwrap_or(&file);
    globs::matches(excluded, &role.to_string_lossy())
        || left_out.base.relative(&file).is_some_and(|file| {
            let mut lists = left_out.lists.iter();
            lists.any(|(_, list)| globs::matches(list, &file))
        })
        || left_out.marks_all_in(dir)
}

/// Whether fp reads the file for what it says of the code around it: without it, imports don't
/// resolve.
fn read_by_name(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| {
            matches!(
                name,
                "Cargo.toml"
                    | "go.mod"
                    | "package.json"
                    | "jsconfig.json"
                    | "pyproject.toml"
                    | "setup.cfg"
            ) || (name.starts_with("tsconfig") && name.ends_with(".json"))
        })
}

/// What to say of paths that can't be read: how many, the first of them, and the way out.
/// `None` when there are none.
pub fn unreadable_text(unreadable: &[String]) -> Option<String> {
    let first = unreadable.first()?;
    Some(match unreadable.len() {
        1 => format!("1 path can't be read: {first} (--exclude leaves it out)"),
        n => format!("{n} paths can't be read, the first {first} (--exclude leaves them out)"),
    })
}

/// Whether the file at `full`, `role` from the path measured, is left out: the walk's answer,
/// and [`Visible`]'s. `excluded` is `--exclude` and the vendored directories, which count from
/// the path measured; `left_out` what the project says, which counts from its root and is named
/// when it is what leaves the file out (`Some(Some(..))`).
fn exclusion(
    excluded: &Gitignore,
    left_out: &LeftOut,
    role: &Path,
    full: &Path,
) -> Option<Option<&'static str>> {
    if globs::matches(excluded, &role.to_string_lossy()) {
        return Some(None);
    }
    left_out.by(full).map(Some)
}

/// Whether `list` leaves out the whole directory `dir`, so that the walk needn't enter it: it
/// names the directory and has no `!` line that could bring a file in it back.
fn skips(list: &Gitignore, dir: &str) -> bool {
    list.num_whitelists() == 0 && !dir.is_empty() && list.matched(dir, true).is_ignore()
}

/// Which files of a tree the walk measures: the answer for a path and its bytes without
/// walking, for a file that is no longer in the tree (a deleted one) or only in an earlier
/// version of it. Not under a hidden directory, not left out as the walk of `root` leaves out,
/// and not machine-written. An earlier version of a file is judged by the `.gitattributes` of
/// the tree as it is now, as it is by the configuration as it is now: under one set of rules, a
/// change to them doesn't read as files added or deleted. (The walk also reads `.gitignore`;
/// an ignored file that was tracked is not told apart here.)
pub struct Visible {
    root: PathBuf,
    excluded: Gitignore,
    left_out: Arc<LeftOut>,
}

impl Visible {
    /// `exclude` and `left_out` as the walk of `root` took them.
    pub fn new(root: &Path, exclude: &[String], left_out: Arc<LeftOut>) -> anyhow::Result<Visible> {
        Ok(Visible {
            root: root.to_path_buf(),
            excluded: globs::compile(exclude, "--exclude")?,
            left_out,
        })
    }

    /// `bytes` (the file at `rel`, a path within the tree) if the walk would measure them, else
    /// `None`: as if the file were not there.
    pub fn keep(&self, rel: &Path, bytes: Option<Vec<u8>>) -> Option<Vec<u8>> {
        let bytes = bytes?;
        self.keeps(rel, &bytes).then_some(bytes)
    }

    /// Whether the walk would measure `bytes` as the file at `rel` (see [`Visible::keep`]).
    pub fn keeps(&self, rel: &Path, bytes: &[u8]) -> bool {
        let hidden = rel
            .components()
            .any(|c| c.as_os_str().to_string_lossy().starts_with('.'));
        let left_out = exclusion(&self.excluded, &self.left_out, rel, &self.root.join(rel));
        let language = Language::of(rel).map(|(language, _)| language);
        let generated =
            !self.left_out.keep_generated && crate::generated::header_says_so(bytes, language);
        !hidden && left_out.is_none() && !generated && too_long(bytes).is_none()
    }
}

/// Directories of vendored code, at any depth: left out, with what `.gitattributes` marks
/// (`crate::attributes`), unless asked not to. Code the project didn't write isn't what its
/// agents should be guided to change. Gitignore syntax, as `--exclude` takes.
pub const VENDORED: [&str; 4] = ["vendor/", "third_party/", "third-party/", "_vendor/"];

/// The form paths are reported in: relative to the working directory when under it, else
/// absolute; without `.` components (`crates/x.rs`, as git prints it, not `./crates/x.rs`).
pub fn tidy(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path)
        .map(|p| crate::resolve::normalise(&p))
        .unwrap_or_else(|_| path.to_path_buf());
    match std::env::current_dir() {
        Ok(cwd) => match abs.strip_prefix(&cwd) {
            Ok(rel) if !rel.as_os_str().is_empty() => rel.to_path_buf(),
            _ => abs,
        },
        Err(_) => abs,
    }
}

/// Measurements kept across loads of versions of one project (`fp mine tokens` measures a
/// snapshot per task, and consecutive snapshots differ in a few files): a file whose path
/// within its root and whose contents are unchanged is not measured again. A file's
/// measurements depend only on those, on whether `[tests] files` names it (which counts from
/// the repository's root), on whether its header may leave it out (not with `--include-vendored`
/// or when the file itself is named) and on the project's test configuration. All but the last
/// are in the key; the cache empties itself when that one changes (`scope`).
///
/// A caller loading a reused snapshot tree (`mine::snapshot_tree`) also tells the cache when
/// the tree was exported afresh (`start_fresh_paths`) or updated in place with the paths
/// `git diff-tree` says changed (`reuse_paths`). Only then is a file that was not listed as
/// changed served by its path without reading and hashing it; every full export reads every
/// file afresh.
#[derive(Default)]
pub struct Cache {
    /// The measurements kept on disk between runs, when this cache is one for them: it then
    /// holds nothing in memory.
    disk: Option<std::sync::Arc<crate::filecache::Store>>,
    scope: std::sync::Mutex<String>,
    files: std::sync::Mutex<std::collections::HashMap<CacheKey, Entry>>,
    /// Where each path of the last reused tree's file is in `files`, by role, test flag and
    /// header flag; filled only when a caller tracks paths for a reused tree.
    paths: std::sync::Mutex<std::collections::HashMap<PathKey, PathEntry>>,
    /// Whether a caller has started tracking paths for reused trees.
    path_tracking: std::sync::atomic::AtomicBool,
    /// Whether the current load may serve paths not listed as changed from `paths`.
    path_reuse: std::sync::atomic::AtomicBool,
    /// The number of the snapshot being loaded (`begin_snapshot` counts them).
    snapshot: std::sync::atomic::AtomicU64,
}

/// A cached measurement and the snapshot that last used it.
struct Entry {
    measured: Result<FileMetrics, Skipped>,
    used: u64,
}

/// A file's path within a reused tree and the snapshot that last used it, pointing at its
/// content-keyed measurement in `files` without holding a second copy of it.
struct PathEntry {
    len: usize,
    hash: u64,
    used: u64,
}

/// A file's path within its root, the length and hash of its contents, whether it is a test, and
/// whether its header may leave it out.
type CacheKey = (PathBuf, usize, u64, bool, bool);

/// A file's path within its root, whether it is a test, and whether its header may leave it out.
type PathKey = (PathBuf, bool, bool);

impl std::fmt::Debug for Cache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.files.lock().map_or(0, |m| m.len());
        write!(f, "Cache({n} files)")
    }
}

impl Cache {
    /// Empties the cache unless `scope` (the test configuration, printed) is the one its
    /// entries were measured under.
    pub fn scope(&self, scope: &str) {
        let mut current = self
            .scope
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *current != scope {
            scope.clone_into(&mut current);
            self.files
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clear();
            self.paths
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clear();
            self.path_reuse
                .store(false, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Starts the next snapshot: entries used from now on are marked as used by it.
    pub fn begin_snapshot(&self) {
        self.snapshot
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Drops the entries that none of the last `keep` snapshots used, so the cache holds what
    /// recent snapshots need and not every version of every file ever seen. Call it after a
    /// snapshot's load; with snapshots visited in time order, a file that `keep` snapshots in a
    /// row didn't contain is unlikely to come back.
    pub fn evict_unused(&self, keep: u64) {
        let now = self.snapshot.load(std::sync::atomic::Ordering::Relaxed);
        self.files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|_, e| e.used.saturating_add(keep) > now);
        self.paths
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|_, e| e.used.saturating_add(keep) > now);
    }

    /// How many measurements the cache holds.
    pub fn len(&self) -> usize {
        self.files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn key(role: &Path, code: &[u8], is_test: bool, header_counts: bool) -> CacheKey {
        use std::hash::{Hash, Hasher};
        // SipHash with fixed keys: the same contents hash the same in every run.
        let mut h = std::hash::DefaultHasher::new();
        code.hash(&mut h);
        let (role, len) = (role.to_path_buf(), code.len());
        (role, len, h.finish(), is_test, header_counts)
    }

    /// A cache of the measurements on disk (`filecache`) and nothing else.
    pub fn on_disk(store: std::sync::Arc<crate::filecache::Store>) -> Cache {
        Cache {
            disk: Some(store),
            ..Cache::default()
        }
    }

    /// Appends the measurements of this run that are still buffered to the file on disk.
    pub fn flush_disk(&self) {
        if let Some(d) = &self.disk {
            d.flush();
        }
    }

    fn get(&self, key: &CacheKey, path: &Path) -> Option<Result<FileMetrics, Skipped>> {
        let now = self.snapshot.load(std::sync::atomic::Ordering::Relaxed);
        let found = {
            let mut files = self
                .files
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let entry = files.get_mut(key)?;
            entry.used = now;
            entry.measured.clone()
        };
        Some(relabel(found, path))
    }

    fn put(&self, key: CacheKey, measured: &Result<FileMetrics, Skipped>) {
        let used = self.snapshot.load(std::sync::atomic::Ordering::Relaxed);
        self.files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                key,
                Entry {
                    measured: measured.clone(),
                    used,
                },
            );
    }

    /// Starts paths afresh for a tree exported in full: forgets every path measurement from
    /// earlier trees and reads every file of this load, while keeping its paths for a later
    /// in-place update.
    pub(crate) fn start_fresh_paths(&self) {
        self.paths
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        self.path_tracking
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.path_reuse
            .store(false, std::sync::atomic::Ordering::Relaxed);
    }

    /// Tells the cache that the reused tree is the next version of the one last loaded, and
    /// that only `changed` (the paths `git diff-tree` listed) differ: every other path may be
    /// served from the last load without reading and hashing it.
    pub(crate) fn reuse_paths(&self, changed: &[PathBuf]) {
        let changed: std::collections::HashSet<&Path> =
            changed.iter().map(PathBuf::as_path).collect();
        let mut paths = self
            .paths
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !changed.is_empty() {
            paths.retain(|(role, _, _), _| !changed.contains(role.as_path()));
        }
        drop(paths);
        self.path_tracking
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.path_reuse
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    fn tracks_paths(&self) -> bool {
        self.disk.is_none()
            && self
                .path_tracking
                .load(std::sync::atomic::Ordering::Relaxed)
    }

    fn get_path(&self, key: &PathKey, path: &Path) -> Option<Result<FileMetrics, Skipped>> {
        if !self.path_reuse.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        let now = self.snapshot.load(std::sync::atomic::Ordering::Relaxed);
        let (len, hash) = {
            let mut paths = self
                .paths
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let entry = paths.get_mut(key)?;
            entry.used = now;
            (entry.len, entry.hash)
        };
        let content = (key.0.clone(), len, hash, key.1, key.2);
        let found = {
            let mut files = self
                .files
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let entry = files.get_mut(&content)?;
            entry.used = now;
            entry.measured.clone()
        };
        Some(relabel(found, path))
    }

    fn put_path(&self, key: PathKey, content: &CacheKey) {
        if !self.tracks_paths() {
            return;
        }
        let used = self.snapshot.load(std::sync::atomic::Ordering::Relaxed);
        self.paths
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                key,
                PathEntry {
                    len: content.1,
                    hash: content.2,
                    used,
                },
            );
    }
}

/// A stored measurement as the file at `path` now: the same file may have been measured under
/// another snapshot's directory, another worktree, or from another directory.
fn relabel(found: Result<FileMetrics, Skipped>, path: &Path) -> Result<FileMetrics, Skipped> {
    let shown = path.to_string_lossy().into_owned();
    match found {
        Ok(mut f) => {
            f.path = shown;
            Ok(f)
        }
        Err(mut s) => {
            s.path = shown;
            Err(s)
        }
    }
}

/// Measure every file, in parallel. Results come back in path order.
pub fn measure_all(
    roots: &[PathBuf],
    exclude: &[String],
    tests: &crate::testcode::TestRules,
) -> anyhow::Result<(Vec<FileMetrics>, Vec<Skipped>)> {
    measure_all_cached(roots, exclude, tests, None)
}

/// `measure_all`, reusing and filling `cache`.
pub fn measure_all_cached(
    roots: &[PathBuf],
    exclude: &[String],
    tests: &crate::testcode::TestRules,
    cache: Option<&Cache>,
) -> anyhow::Result<(Vec<FileMetrics>, Vec<Skipped>)> {
    let (files, skipped, _) = measure_all_and_bare(roots, exclude, tests, cache)?;
    Ok((files, skipped))
}

/// A tree measured.
pub struct Measured {
    pub files: Vec<FileMetrics>,
    pub skipped: Vec<Skipped>,
    /// The files without an extension the walk met.
    pub bare: Vec<PathBuf>,
    /// What is there and couldn't be read, as reported, in order: nothing of it is measured.
    pub unreadable: Vec<String>,
}

/// `measure_all_cached`, and the paths of the files without an extension the walk met.
pub fn measure_all_and_bare(
    roots: &[PathBuf],
    exclude: &[String],
    tests: &crate::testcode::TestRules,
    cache: Option<&Cache>,
) -> anyhow::Result<(Vec<FileMetrics>, Vec<Skipped>, Vec<PathBuf>)> {
    let measured = measure_all_and_bare_without(roots, exclude, &LeftOut::default(), tests, cache)?;
    Ok((measured.files, measured.skipped, measured.bare))
}

/// `measure_all_and_bare`, leaving out also what the project says to (see [`LeftOut`]).
pub fn measure_all_and_bare_without(
    roots: &[PathBuf],
    exclude: &[String],
    left_out: &LeftOut,
    tests: &crate::testcode::TestRules,
    cache: Option<&Cache>,
) -> anyhow::Result<Measured> {
    let walked = walk_without(roots, exclude, left_out)?;
    // Each file's measurement, and whether it couldn't be read.
    let results: Vec<(Result<FileMetrics, Skipped>, bool)> = walked
        .files
        .into_par_iter()
        .map(|f| {
            let header_counts = !(left_out.keep_generated || f.named);
            let path_key = match cache {
                Some(c) if c.tracks_paths() => {
                    let is_test = tests
                        .inputs(f.language, f.grammar, &f.role, &f.path, header_counts)
                        .is_test;
                    Some((f.role.clone(), is_test, header_counts))
                }
                _ => None,
            };
            if let (Some(cache), Some(key)) = (cache, path_key.as_ref())
                && let Some(found) = cache.get_path(key, &f.path)
            {
                return (found, false);
            }
            match std::fs::read(&f.path) {
                Ok(code) => {
                    let (measured, content) = measure_path(&f, &code, header_counts, tests, cache);
                    if let (Some(cache), Some(key), Some(content)) =
                        (cache, path_key.as_ref(), content.as_ref())
                    {
                        cache.put_path(key.clone(), content);
                    }
                    (measured, false)
                }
                Err(e) => {
                    let skipped = Skipped {
                        path: f.path.to_string_lossy().into_owned(),
                        reason: e.to_string(),
                    };
                    (Err(skipped), cannot_read(&e))
                }
            }
        })
        .collect();
    let mut files = Vec::with_capacity(results.len());
    let mut skipped = Vec::new();
    let mut unreadable: Vec<String> = walked
        .unreadable
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    for (measured, unread) in results {
        match measured {
            Ok(f) => files.push(f),
            Err(s) => {
                if unread {
                    unreadable.push(s.path.clone());
                }
                skipped.push(s);
            }
        }
    }
    unreadable.sort();
    unreadable.dedup();
    Ok(Measured {
        files,
        skipped,
        bare: walked.bare,
        unreadable,
    })
}

pub(crate) const SAYS_GENERATED: &str = "generated: its header says so";
pub(crate) const TOO_LONG: &str =
    "minified or generated: its lines are too long for a person to have written";

/// Whether a skip's reason is one of the texts that hold no path and no time: what a measurement
/// cache may keep for a file whatever directory it is read from.
pub(crate) fn names_no_path(reason: &str) -> bool {
    reason == SAYS_GENERATED || reason == TOO_LONG
}

/// Why `code` reads as machine-written by its shape, if it does: lines too long for a person to
/// have written (averaging over 300 bytes, or lines over 2,000 bytes making up most of it: a
/// minified bundle, a data table). Nobody reads or edits these as code. What a file says of itself
/// is [`crate::generated`]'s.
fn too_long(code: &[u8]) -> Option<&'static str> {
    let lines = code
        .split(|&b| b == b'\n')
        .filter(|l| !l.is_empty())
        .count()
        .max(1);
    let long: usize = code
        .split(|&b| b == b'\n')
        .filter(|l| l.len() > 2_000)
        .map(<[u8]>::len)
        .sum();
    (code.len() / lines > 300 || long * 2 > code.len()).then_some(TOO_LONG)
}

/// Measures `code` as `file`, and says which entry of an in-memory `cache` it came from (or
/// was stored in); a disk cache and no cache return `None`.
fn measure_path(
    file: &SourceFile,
    code: &[u8],
    header_counts: bool,
    tests: &crate::testcode::TestRules,
    cache: Option<&Cache>,
) -> (Result<FileMetrics, Skipped>, Option<CacheKey>) {
    let (path, role) = (&file.path, &file.role);
    let Some(cache) = cache else {
        return (
            measure_code(
                file,
                &tests.inputs(file.language, file.grammar, &file.role, path, header_counts),
                code,
            ),
            None,
        );
    };
    let inputs = tests.inputs(file.language, file.grammar, role, path, header_counts);
    if let Some(disk) = &cache.disk {
        let key = crate::filecache::Store::key(role, code, &inputs);
        if let Some(found) = disk.get(&key) {
            return (relabel(found, path), None);
        }
        let measured = measure_code(file, &inputs, code);
        disk.put(&key, &measured);
        return (measured, None);
    }
    let key = Cache::key(role, code, inputs.is_test, header_counts);
    if let Some(found) = cache.get(&key, path) {
        return (found, Some(key));
    }
    let measured = measure_code(file, &inputs, code);
    cache.put(key.clone(), &measured);
    (measured, Some(key))
}

fn measure_code(
    file: &SourceFile,
    inputs: &crate::testcode::MeasureInputs,
    code: &[u8],
) -> Result<FileMetrics, Skipped> {
    let skip = |reason: String| Skipped {
        path: file.path.to_string_lossy().into_owned(),
        reason,
    };
    let SourceFile { path, role, .. } = file;
    if inputs.header_counts && crate::generated::header_says_so(code, Some(inputs.language)) {
        return Err(skip(SAYS_GENERATED.into()));
    }
    if let Some(why) = too_long(code) {
        return Err(skip(why.into()));
    }
    let cancel = big_code_analysis::ParseCancel::new();
    let _watch = watchdog::watch(cancel.clone(), PARSE_LIMIT);
    let measured = cancel.run(|| measure_file(path, role, code, inputs));
    if cancel.is_cancelled() {
        return Err(skip(format!(
            "parsing took over {} s (tree-sitter's error recovery on this file)",
            PARSE_LIMIT.as_secs()
        )));
    }
    measured.map_err(|e| skip(format!("{e:#}")))
}

/// A file whose parse and measuring run longer than this is skipped. tree-sitter's error
/// recovery takes many minutes on some malformed files (a compiler's test cases), and one such
/// file held a whole study for hours; well-formed files of 50,000 lines take seconds.
const PARSE_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// One thread that cancels the parses that pass their deadline: big-code-analysis' cancel flag
/// is read by tree-sitter's progress callback, but something else must set it.
mod watchdog {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use big_code_analysis::ParseCancel;

    struct Entry {
        deadline: Instant,
        cancel: ParseCancel,
        done: Arc<AtomicBool>,
    }

    static PENDING: OnceLock<Mutex<Vec<Entry>>> = OnceLock::new();

    /// Ends the watch when dropped.
    pub struct Watch(Arc<AtomicBool>);

    impl Drop for Watch {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    /// Cancels `cancel` once `limit` has passed, unless the returned watch is dropped first.
    pub fn watch(cancel: ParseCancel, limit: Duration) -> Watch {
        let pending = PENDING.get_or_init(|| {
            let _ = std::thread::Builder::new()
                .name("fp-parse-watchdog".into())
                .spawn(check_every_half_second);
            Mutex::new(Vec::new())
        });
        let done = Arc::new(AtomicBool::new(false));
        pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(Entry {
                deadline: Instant::now() + limit,
                cancel,
                done: done.clone(),
            });
        Watch(done)
    }

    fn check_every_half_second() {
        loop {
            std::thread::sleep(Duration::from_millis(500));
            let Some(pending) = PENDING.get() else {
                continue;
            };
            let now = Instant::now();
            pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .retain(|e| {
                    if e.done.load(Ordering::Relaxed) {
                        return false;
                    }
                    if now >= e.deadline {
                        e.cancel.cancel();
                        return false;
                    }
                    true
                });
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn cancels_past_the_deadline_and_not_before() {
            let late = ParseCancel::new();
            let _w = watch(late.clone(), Duration::ZERO);
            let early = ParseCancel::new();
            let w = watch(early.clone(), Duration::ZERO);
            drop(w);
            std::thread::sleep(Duration::from_millis(1_200));
            assert!(late.is_cancelled());
            assert!(!early.is_cancelled());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_reuses_unchanged_files_under_another_root() {
        let tmp = std::env::temp_dir().join(format!("fp-cache-test-{}", std::process::id()));
        let (a, b) = (tmp.join("a"), tmp.join("b"));
        for d in [&a, &b] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("same.py"), "def f(x):\n    return x\n").unwrap();
        }
        std::fs::write(a.join("changed.py"), "def g():\n    return 1\n").unwrap();
        std::fs::write(
            b.join("changed.py"),
            "def g():\n    if True:\n        return 2\n",
        )
        .unwrap();
        let rules = crate::testcode::TestRules::default();
        let cache = Cache::default();
        let cached = |root: &PathBuf| {
            measure_all_cached(std::slice::from_ref(root), &[], &rules, Some(&cache))
                .unwrap()
                .0
        };
        let plain = |root: &PathBuf| {
            measure_all(std::slice::from_ref(root), &[], &rules)
                .unwrap()
                .0
        };
        let first = cached(&a);
        assert_eq!(cache.files.lock().unwrap().len(), 2);
        let second = cached(&b);
        // same.py came from the cache (one new entry, for b's changed.py), under b's path.
        assert_eq!(cache.files.lock().unwrap().len(), 3);
        let show = |fs: &[FileMetrics]| format!("{fs:?}");
        assert_eq!(show(&first), show(&plain(&a)));
        assert_eq!(show(&second), show(&plain(&b)));
        assert!(second.iter().all(|f| f.path.contains("/b/")));
        assert!(cache.paths.lock().unwrap().is_empty());
        cache.scope("other tests");
        assert!(cache.files.lock().unwrap().is_empty());
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn path_cache_reads_listed_changed_paths_and_a_fresh_tree_starts_afresh() {
        let tmp = std::env::temp_dir().join(format!("fp-walk-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let root = tmp.join("r");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("same.py"), "def f(x):\n    return x\n").unwrap();
        std::fs::write(root.join("changed.py"), "def g():\n    return 1\n").unwrap();
        let rules = crate::testcode::TestRules::default();
        let cache = Cache::default();
        let plain = || {
            measure_all(std::slice::from_ref(&root), &[], &rules)
                .unwrap()
                .0
        };
        let cached = || {
            measure_all_cached(std::slice::from_ref(&root), &[], &rules, Some(&cache))
                .unwrap()
                .0
        };
        cache.begin_snapshot();
        cache.start_fresh_paths();
        let first = cached();
        assert_eq!(format!("{first:?}"), format!("{:?}", plain()));
        assert_eq!(cache.paths.lock().unwrap().len(), 2);
        // The reused tree lists only changed.py as changed: it is read again, while same.py is
        // served from its path.
        std::fs::write(
            root.join("changed.py"),
            "def g():\n    return 1\n\ndef h():\n    return 2\n",
        )
        .unwrap();
        cache.begin_snapshot();
        cache.reuse_paths(&[PathBuf::from("changed.py")]);
        // A sentinel change that is deliberately absent from the diff proves the path hit
        // avoids reading same.py, rather than merely finding the same content in the cache.
        std::fs::write(root.join("same.py"), "def sentinel():\n    return 99\n").unwrap();
        let second = cached();
        std::fs::write(root.join("same.py"), "def f(x):\n    return x\n").unwrap();
        assert_eq!(format!("{second:?}"), format!("{:?}", plain()));
        // A tree exported afresh starts afresh even though same.py is not listed: it is read.
        std::fs::write(
            root.join("same.py"),
            "def f(x):\n    if x:\n        return x\n    return 0\n",
        )
        .unwrap();
        cache.begin_snapshot();
        cache.start_fresh_paths();
        let third = cached();
        assert_eq!(format!("{third:?}"), format!("{:?}", plain()));
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    /// The same file at the same place within two roots, one of which `[tests] files` names.
    #[test]
    fn cache_keeps_apart_a_file_that_tests_files_names() {
        let tmp = std::env::temp_dir().join(format!("fp-walk-listed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        for dir in ["a", "b"] {
            std::fs::create_dir_all(tmp.join(dir)).unwrap();
            std::fs::write(tmp.join(dir).join("m.py"), "x = 1\n").unwrap();
        }
        let config = crate::config::Tests {
            files: vec!["/b/m.py".into()],
            ..crate::config::Tests::default()
        };
        let roots = [tmp.join("a"), tmp.join("b")];
        let rules = crate::testcode::TestRules::new(&config)
            .unwrap()
            .with_base(crate::globs::Base::new(Some(&tmp), &roots));
        let cache = Cache::default();
        for (root, is_test) in [(&roots[0], false), (&roots[1], true)] {
            let (files, _) =
                measure_all_cached(std::slice::from_ref(root), &[], &rules, Some(&cache)).unwrap();
            assert_eq!(files[0].is_test, is_test, "{root:?}");
        }
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn cache_drops_entries_unused_by_recent_snapshots() {
        let cache = Cache::default();
        let entry = |path: &str| {
            (
                Cache::key(Path::new(path), path.as_bytes(), false, true),
                Err(Skipped {
                    path: path.to_owned(),
                    reason: "test".into(),
                }),
            )
        };
        // Snapshots 1 and 2 add three files; snapshot 2 uses `a` again.
        cache.begin_snapshot();
        for (key, measured) in [entry("a"), entry("b")] {
            cache.put(key, &measured);
        }
        cache.begin_snapshot();
        let (ka, _) = entry("a");
        assert!(cache.get(&ka, Path::new("/a")).is_some());
        let (kc, mc) = entry("c");
        cache.put(kc.clone(), &mc);
        assert_eq!(cache.len(), 3);
        // Snapshots 3 and 4 use only `a`: keeping the last two snapshots drops `b` and `c`.
        for _ in 0..2 {
            cache.begin_snapshot();
            assert!(cache.get(&ka, Path::new("/a")).is_some());
            cache.evict_unused(2);
        }
        assert_eq!(cache.len(), 1);
        assert!(cache.get(&ka, Path::new("/a")).is_some());
        let (kb, _) = entry("b");
        assert!(cache.get(&kb, Path::new("/b")).is_none());
        assert!(cache.get(&kc, Path::new("/c")).is_none());
    }

    #[test]
    fn history_keeps_generated_files_when_asked_to() {
        let code = b"# @generated\nx = 1\n".to_vec();
        for keep_generated in [false, true] {
            let left_out = LeftOut {
                keep_generated,
                ..Default::default()
            };
            let visible = Visible::new(Path::new("/r"), &[], Arc::new(left_out)).unwrap();
            let kept = visible.keep(Path::new("a.py"), Some(code.clone()));
            assert_eq!(kept.is_some(), keep_generated);
        }
    }

    #[test]
    fn lines_too_long_for_a_person() {
        assert_eq!(too_long(b"const a = 1;\nconst b = 2;\n"), None);
        let bundle = format!("var a={};\n", "x,".repeat(1500));
        assert!(too_long(bundle.as_bytes()).is_some());
        let wide = format!("{}\n", "a;".repeat(200)).repeat(3);
        assert!(too_long(wide.as_bytes()).is_some());
        // One long table line in a hand-written file doesn't make it machine-written.
        let mixed = format!("{}{}\n", "let x = 1;\n".repeat(2000), "1,".repeat(1500));
        assert_eq!(too_long(mixed.as_bytes()), None);
    }
}
