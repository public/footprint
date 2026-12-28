//! Each sampled change's edited files with fp's metrics as they were before it: the table
//! that says whether a metric predicts how far a change spreads.
//!
//! For each sampled commit that stands for one change, the commit's parent is exported with
//! `git archive` into a temporary directory and measured there, so the metrics are the ones an
//! agent starting that change would have seen. Each code file the commit modified (not added)
//! becomes one row: its metrics at the parent, and the change's spread.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::git::CommitRecord;
use crate::project::{self, Project};

/// One edited file of one change.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Row {
    pub kind: String,
    pub commit: String,
    pub path: String,
    pub language: crate::lang::Language,
    /// The change: files, code files and modules it touched, and lines added plus deleted.
    pub files_changed: usize,
    pub code_files_changed: usize,
    pub modules_changed: usize,
    pub lines_changed: u64,
    /// Lines added plus deleted in this file.
    pub file_lines_changed: u64,
    /// The file's metrics at the parent.
    pub metrics: Metrics,
    /// Whether a fix within the window blamed this change to this file (`fp mine szz`);
    /// `None` when not asked, or when the change is too recent to tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reworked: Option<bool>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Metrics {
    pub sloc: u64,
    pub bytes: u64,
    pub lexical_tokens: u64,
    #[serde(default)]
    pub code_tokens: u64,
    pub test_tokens: u64,
    pub max_cognitive: u64,
    /// Most branches (cyclomatic complexity) in one of its code functions.
    #[serde(default)]
    pub max_branches: u64,
    /// Deepest block nesting in one of its code functions.
    #[serde(default)]
    pub max_nesting: u32,
    /// Lines of its functions that share tokens with a copy elsewhere, and their share of its
    /// lines (`crate::clones`).
    #[serde(default)]
    pub duplicated_lines: u64,
    #[serde(default)]
    pub duplicated_share: f64,
    /// Rules of its functions repeated in other functions, and the lines they cover
    /// (`crate::repeats`); `None` in a dump made before, which is not 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeated_rules: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule_lines: Option<u64>,
    /// Dead code (`crate::dead`), high and medium items only (not `dead_low`); `None` where the
    /// sweep did not run, which is not 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dead_definitions: Option<u64>,
    /// Lines of high and medium dead items over the code lines (low items left out); `None`
    /// where the sweep did not run, which is not 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dead_density: Option<f64>,
    /// Dead code (`crate::dead`); `None` where the sweep did not run, which is not 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dead_high: Option<u64>,
    /// Dead code (`crate::dead`); `None` where the sweep did not run, which is not 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dead_medium: Option<u64>,
    /// Dead code (`crate::dead`); `None` where the sweep did not run, which is not 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dead_low: Option<u64>,
    /// Dead code (`crate::dead`); `None` where the sweep did not run, which is not 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_only_definitions: Option<u64>,

    /// Its interface: items it exports, and how many other files import by name.
    /// The most disconnected method groups in one of its types (LCOM4).
    #[serde(default)]
    pub max_lcom4: usize,
    /// Counts from the syntax tree (`crate::hazards`).
    #[serde(default)]
    pub hazards: crate::hazards::Hazards,
    #[serde(default)]
    pub exported_items: usize,
    #[serde(default)]
    pub used_items: usize,
    pub functions: usize,
    pub afferent: usize,
    #[serde(default)]
    pub test_dependents: usize,
    /// Tests reach it: test files linked to it, or inline tests.
    #[serde(default)]
    pub tested: bool,
    pub efferent: usize,
    pub reach_tokens: u64,
    pub cycle_size: usize,
    /// Most distinct imported names any of its functions uses.
    pub max_imported_names: usize,
    /// Mean over its functions with a ratio.
    pub mean_external_ratio: Option<f64>,
    pub mean_definition_span: Option<f64>,
}

pub struct Options {
    /// How many commits to sample, evenly spaced through the eligible ones.
    pub sample: usize,
    pub exclude: Vec<String>,
    pub hops: usize,
    /// Sample bots' commits too (an agent may commit as one).
    pub include_bots: bool,
}

/// Commits worth sampling: they stand for one change, aren't a bot's, have a parent, and
/// modify at least one code file fp reads.
pub fn eligible(commits: &[CommitRecord], include_bots: bool) -> Vec<&CommitRecord> {
    commits
        .iter()
        .filter(|c| c.skipped.is_none() && (include_bots || !c.bot) && !c.parent.is_empty())
        .filter(|c| c.files.iter().any(|f| f.language.is_some()))
        .collect()
}

/// `n` items spread evenly through `items`, first and last included.
pub fn spread<T: Copy>(items: &[T], n: usize) -> Vec<T> {
    if n == 0 || items.is_empty() {
        return Vec::new();
    }
    if n >= items.len() {
        return items.to_vec();
    }
    let step = (items.len() - 1) as f64 / (n - 1).max(1) as f64;
    let mut picked: Vec<usize> = (0..n).map(|i| (i as f64 * step).round() as usize).collect();
    picked.dedup();
    picked.into_iter().map(|i| items[i]).collect()
}

/// Rows for the sampled commits of `repo`, calling `progress` after each commit.
pub fn join(
    repo: &Path,
    commits: &[CommitRecord],
    options: &Options,
    mut progress: impl FnMut(usize, usize),
) -> Result<Vec<Row>> {
    // `git archive` run in a subdirectory exports that subtree alone, with paths from it, while
    // history's are from the repository's root.
    let repo = &crate::history::whole_repo(repo);
    let pool = eligible(commits, options.include_bots);
    let sample = spread(&pool, options.sample);
    let scratch = ScratchDir::create("fp-join")?;
    let mut rows = Vec::new();
    for (i, commit) in sample.iter().enumerate() {
        if !super::git::is_object_id(&commit.parent) {
            bail!("refusing parent id {:?}", commit.parent);
        }
        let tree = scratch_tree(scratch.path());
        let tree_guard = ScratchDir::new(tree.clone());
        export(repo, &commit.parent, &tree)?;
        let result = rows_for(commit, &tree, options);
        drop(tree_guard);
        rows.extend(result?);
        progress(i + 1, sample.len());
    }
    Ok(rows)
}

/// Removes a scratch directory it created when dropped, so an error or panic doesn't leave it
/// behind.
pub(crate) struct ScratchDir {
    path: std::path::PathBuf,
}

impl ScratchDir {
    /// Makes a new scratch folder in the shared temporary folder: `PREFIX-<pid>-0`,
    /// `PREFIX-<pid>-1`, ... until `create_dir` succeeds. A path already there, a file or a
    /// link too, is skipped, so a folder this did not make is never removed. Use `new` only for
    /// a tree inside a folder this created.
    pub(crate) fn create(prefix: &str) -> Result<Self> {
        Self::create_in(&std::env::temp_dir(), prefix)
    }

    fn create_in(parent: &Path, prefix: &str) -> Result<Self> {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating scratch folder {}", parent.display()))?;
        let mut n = 0usize;
        loop {
            let path = parent.join(format!("{prefix}-{}-{n}", std::process::id()));
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => {
                    return Err(e)
                        .with_context(|| format!("creating scratch folder {}", path.display()));
                }
            }
        }
    }

    /// Removes `path` on drop, for a tree inside a folder `create` made; never call this for a
    /// path in the shared temporary folder.
    pub(crate) fn new(path: std::path::PathBuf) -> Self {
        Self { path }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// A fresh directory name under `scratch`: a counter, never anything read from a repository.
pub(crate) fn scratch_tree(scratch: &Path) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    scratch.join(
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .to_string(),
    )
}

/// Write `revision`'s tree into `dir`.
pub(crate) fn export(repo: &Path, revision: &str, dir: &Path) -> Result<()> {
    // A revision is an object id or a ref name; never something git would read as an option.
    if revision.starts_with('-') || revision.contains('\0') {
        bail!("refusing revision {revision:?}");
    }
    std::fs::create_dir_all(dir)?;
    let mut archive = crate::diff_text::archive_command(repo)
        .args(["archive", "--format=tar", revision])
        .stdout(Stdio::piped())
        .spawn()
        .context("running git archive")?;
    let stdout = archive.stdout.take().context("git archive output")?;
    let untar = Command::new("tar")
        .arg("-x")
        .arg("-C")
        .arg(dir)
        .stdin(stdout)
        .status()
        .context("running tar")?;
    let archived = archive.wait()?;
    if !archived.success() || !untar.success() {
        bail!("exporting {revision} failed");
    }
    Ok(())
}

fn rows_for(commit: &CommitRecord, tree: &Path, options: &Options) -> Result<Vec<Row>> {
    let project = Project::load(
        &[tree.to_path_buf()],
        &project::Options {
            exclude: options.exclude.clone(),
            hops: options.hops,
            history: false,
            agents_db: None,
            vendored: false,
            history_days: None,
            config: None,
            test_timings: None,
            cache: None,
            splits: false,
            clones: true,
            clone_tokens: false,
            quiet_unreadable: false,
        },
    )?;
    let (files, graph) = (&project.files, &project.graph);
    let root = crate::resolve::normalise(&std::path::absolute(tree)?);
    let rel = |p: &str| -> Option<String> {
        let abs = crate::resolve::normalise(&std::path::absolute(p).ok()?);
        Some(abs.strip_prefix(&root).ok()?.to_string_lossy().into_owned())
    };
    let index: std::collections::HashMap<String, usize> = files
        .iter()
        .enumerate()
        .filter_map(|(i, f)| Some((rel(&f.path)?, i)))
        .collect();

    let modules: BTreeSet<&str> = commit.files.iter().map(|f| f.module.as_str()).collect();
    let lines_changed: u64 = commit
        .files
        .iter()
        .map(|f| f.added.unwrap_or(0) + f.deleted.unwrap_or(0))
        .sum();
    let code_files = commit.files.iter().filter(|f| f.language.is_some()).count();

    let mut rows = Vec::new();
    for change in &commit.files {
        // The file as it was before: under its old name if the commit renamed it.
        let before = change.renamed_from.as_deref().unwrap_or(&change.path);
        let Some(&id) = index.get(before) else {
            continue;
        };
        let f = &files[id];
        let g = &graph.files[id];
        let mean =
            |xs: Vec<f64>| (!xs.is_empty()).then(|| xs.iter().sum::<f64>() / xs.len() as f64);
        rows.push(Row {
            kind: "change_file".into(),
            commit: commit.commit.clone(),
            path: change.path.clone(),
            language: f.language,
            files_changed: commit.files.len(),
            code_files_changed: code_files,
            modules_changed: modules.len(),
            lines_changed,
            file_lines_changed: change.added.unwrap_or(0) + change.deleted.unwrap_or(0),
            reworked: None,
            metrics: Metrics {
                sloc: f.sloc,
                bytes: f.bytes,
                lexical_tokens: f.lexical_tokens,
                code_tokens: f.code_tokens,
                test_tokens: f.test_tokens,
                max_cognitive: f.max_cognitive,
                max_branches: f.max_branches,
                max_nesting: f.max_nesting,
                duplicated_lines: f.duplicated_lines,
                duplicated_share: f.duplicated_share,
                repeated_rules: f.repeated_rules,
                rule_lines: f.rule_lines,
                dead_definitions: f.dead_definitions,
                dead_density: f.dead_density,
                dead_high: f.dead_high,
                dead_medium: f.dead_medium,
                dead_low: f.dead_low,
                test_only_definitions: f.test_only_definitions,
                max_lcom4: f.max_lcom4,
                hazards: f.hazards.clone(),
                exported_items: g.exported_items,
                used_items: g.used_items,
                functions: f.functions.len(),
                afferent: g.afferent,
                test_dependents: g.test_dependents,
                tested: g.inline_tests || !g.tested_by.is_empty(),
                efferent: g.efferent,
                reach_tokens: g.reach_tokens,
                cycle_size: g.cycle_size,
                max_imported_names: f
                    .functions
                    .iter()
                    .map(|x| x.imported_names)
                    .max()
                    .unwrap_or(0),
                mean_external_ratio: mean(
                    f.functions
                        .iter()
                        .filter_map(|x| x.external_ratio)
                        .collect(),
                ),
                mean_definition_span: mean(
                    f.functions
                        .iter()
                        .filter_map(|x| x.definition_span)
                        .collect(),
                ),
            },
        });
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Scratch;

    static JOIN_SCRATCH_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn spreading_samples() {
        let items: Vec<usize> = (0..10).collect();
        assert_eq!(spread(&items, 3), [0, 5, 9]);
        assert_eq!(spread(&items, 1), [0]);
        assert_eq!(spread(&items, 20), items);
        assert!(spread(&items, 0).is_empty());
    }

    #[test]
    fn scratch_trees_are_counted_and_inside_scratch() {
        let scratch = Path::new("/tmp/fp-scratch-x");
        let (a, b) = (scratch_tree(scratch), scratch_tree(scratch));
        assert_ne!(a, b);
        for t in [a, b] {
            assert_eq!(t.parent(), Some(scratch));
            assert!(
                t.file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .parse::<usize>()
                    .is_ok()
            );
        }
    }

    #[test]
    fn concurrent_joins_do_not_remove_each_others_trees() {
        let _serial = JOIN_SCRATCH_TEST.lock().unwrap_or_else(|e| e.into_inner());
        fn repo(name: &str) -> (std::path::PathBuf, crate::mine::git::CommitRecord) {
            let dir = std::env::temp_dir()
                .join(format!("fp-join-concurrent-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let git = |args: &[&str]| -> String {
                let out = std::process::Command::new("git")
                    .arg("-C")
                    .arg(&dir)
                    .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                    .args(["-c", "commit.gpgsign=false"])
                    .args(args)
                    .output()
                    .unwrap();
                assert!(out.status.success(), "git {args:?}");
                String::from_utf8_lossy(&out.stdout).into_owned()
            };
            git(&["init", "-q", "-b", "main"]);
            std::fs::write(dir.join("a.rs"), "fn f() -> u8 { 1 }\n").unwrap();
            git(&["add", "-A"]);
            git(&["commit", "-q", "-m", "one"]);
            let head = git(&["rev-parse", "HEAD"]).trim().to_owned();
            let commit = crate::mine::git::CommitRecord {
                kind: "commit",
                commit: head.clone(),
                parent: head,
                time: 0,
                author: String::new(),
                skipped: None,
                bot: false,
                message: Default::default(),
                files: vec![crate::mine::git::FileChange {
                    path: "a.rs".into(),
                    renamed_from: None,
                    added: Some(1),
                    deleted: Some(0),
                    module: ".".into(),
                    language: Some(crate::lang::Language::Rust),
                }],
            };
            (dir, commit)
        }
        let (ra, ca) = repo("a");
        let (rb, cb) = repo("b");
        for _ in 0..8 {
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(6));
            let mut threads = Vec::new();
            for i in 0..6 {
                let (dir, commit) = if i % 2 == 0 {
                    (ra.clone(), ca.clone())
                } else {
                    (rb.clone(), cb.clone())
                };
                let barrier = barrier.clone();
                threads.push(std::thread::spawn(move || {
                    let options = Options {
                        sample: 1,
                        exclude: Vec::new(),
                        hops: 2,
                        include_bots: false,
                    };
                    barrier.wait();
                    let rows = join(&dir, &[commit], &options, |_, _| {});
                    assert!(rows.is_ok(), "{rows:?}");
                    assert!(!rows.unwrap().is_empty());
                }));
            }
            for t in threads {
                t.join().unwrap();
            }
        }
        let _ = std::fs::remove_dir_all(&ra);
        let _ = std::fs::remove_dir_all(&rb);
    }

    fn join_scratch_dirs() -> Vec<std::path::PathBuf> {
        let prefix = format!("fp-join-{}-", std::process::id());
        let mut dirs: Vec<_> = std::fs::read_dir(std::env::temp_dir())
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
    fn a_failed_export_removes_its_scratch_directory() {
        let _serial = JOIN_SCRATCH_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let repo = Scratch::new(
            std::env::temp_dir().join(format!("fp-join-failed-{}", std::process::id())),
        );
        let _ = std::fs::remove_dir_all(&*repo);
        std::fs::create_dir_all(&*repo).unwrap();
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&*repo)
            .args(["init", "-q", "-b", "main"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let parent = "f".repeat(40);
        let commit = crate::mine::git::CommitRecord {
            kind: "commit",
            commit: parent.clone(),
            parent: parent.clone(),
            time: 0,
            author: String::new(),
            skipped: None,
            bot: false,
            message: Default::default(),
            files: vec![crate::mine::git::FileChange {
                path: "a.rs".into(),
                renamed_from: None,
                added: Some(1),
                deleted: Some(0),
                module: ".".into(),
                language: Some(crate::lang::Language::Rust),
            }],
        };
        let options = Options {
            sample: 1,
            exclude: Vec::new(),
            hops: 1,
            include_bots: false,
        };
        let before = join_scratch_dirs();
        let err = join(&repo, &[commit], &options, |_, _| {}).unwrap_err();
        let err = format!("{err:#}");
        assert!(
            err.contains(&format!("exporting {parent} failed")),
            "error text changed: {err}"
        );
        assert_eq!(join_scratch_dirs(), before, "scratch directory left behind");
    }

    #[test]
    fn a_scratch_dir_skips_existing_folders_and_files() {
        let parent = std::env::temp_dir().join(format!("fp-scratch-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&parent);
        let _cleanup = Scratch::new(parent.clone());
        std::fs::create_dir_all(&parent).unwrap();
        let prefix = "fp-case";
        let existing = parent.join(format!("{prefix}-{}-0", std::process::id()));
        std::fs::create_dir_all(&existing).unwrap();
        let marker = existing.join("keep.txt");
        std::fs::write(&marker, "x").unwrap();
        let made = {
            let guard = ScratchDir::create_in(&parent, prefix).unwrap();
            let made = guard.path().to_path_buf();
            assert_ne!(made, existing);
            assert!(made.is_dir());
            made
        };
        assert!(!made.exists(), "created scratch folder left behind");
        assert!(marker.exists(), "existing scratch folder was removed");

        let file_parent = parent.join("file-case");
        std::fs::create_dir_all(&file_parent).unwrap();
        let existing_file = file_parent.join(format!("{prefix}-{}-0", std::process::id()));
        std::fs::write(&existing_file, "x").unwrap();
        let made_file = {
            let guard = ScratchDir::create_in(&file_parent, prefix).unwrap();
            let made = guard.path().to_path_buf();
            assert_ne!(made, existing_file);
            made
        };
        assert!(!made_file.exists());
        assert!(existing_file.is_file(), "existing file was removed");
    }

    #[test]
    fn two_scratch_dirs_alive_at_once_are_different() {
        let parent = std::env::temp_dir().join(format!("fp-scratch-two-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&parent);
        let _cleanup = Scratch::new(parent.clone());
        std::fs::create_dir_all(&parent).unwrap();
        let first = ScratchDir::create_in(&parent, "fp-two").unwrap();
        let second = ScratchDir::create_in(&parent, "fp-two").unwrap();
        assert_ne!(first.path(), second.path());
        assert!(first.path().is_dir() && second.path().is_dir());
    }

    #[test]
    fn join_refuses_a_parent_that_is_not_an_id() {
        let _serial = JOIN_SCRATCH_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let mut c = crate::mine::git::CommitRecord {
            kind: "commit",
            commit: "a".repeat(40),
            parent: "../../x".to_owned(),
            time: 0,
            author: String::new(),
            skipped: None,
            bot: false,
            message: Default::default(),
            files: vec![crate::mine::git::FileChange {
                path: "a.rs".into(),
                renamed_from: None,
                added: Some(1),
                deleted: Some(0),
                module: ".".into(),
                language: Some(crate::lang::Language::Rust),
            }],
        };
        let victim = std::env::temp_dir().join(format!("fp-join-victim-{}", std::process::id()));
        std::fs::create_dir_all(&victim).unwrap();
        c.parent = format!("../{}", victim.file_name().unwrap().to_string_lossy());
        let options = Options {
            sample: 1,
            exclude: Vec::new(),
            hops: 1,
            include_bots: true,
        };
        assert!(join(Path::new("."), &[c], &options, |_, _| {}).is_err());
        assert!(victim.exists());
        let _ = std::fs::remove_dir_all(&victim);
    }
}
