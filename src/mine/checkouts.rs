//! Which git checkout, and which repository, a path an agent named is in.
//!
//! A path is in the nearest checkout above it: a directory with a `.git`, a worktree standing
//! for the repository its `.git` file points to. Agents often work in worktrees that are
//! deleted once their branch merges, so a transcript mined later names paths whose checkout
//! is gone. `Checkouts` remembers the worktrees a transcript created (`git worktree add`),
//! with the repository it ran in, and places paths under them as if they were still there.
//! A path under a deleted directory nothing in the transcript accounts for is dropped, as a
//! path outside every checkout is.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::shell;
use crate::resolve::normalise;

/// Where a path is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The checkout's root: the repository's own, or a worktree's.
    pub root: PathBuf,
    /// The repository the checkout belongs to.
    pub repo: PathBuf,
    /// The path relative to `root` (empty for the root itself).
    pub rel: String,
}

/// Worktrees learned from a transcript: root to repository, `None` when the transcript gave
/// two different repositories for one root.
#[derive(Clone, Debug, Default)]
pub struct Checkouts {
    known: HashMap<PathBuf, Option<PathBuf>>,
    /// Each checkout root's branch, as the transcript last set it (a worktree's `-b`, a
    /// `git checkout -b` run in it).
    branches: HashMap<PathBuf, String>,
    /// Read each checkout's branch from disk as it is now: true for the hook, which runs as
    /// the agent works, never for a transcript read back later.
    live: bool,
}

impl Checkouts {
    /// For records made as the agent works: every checkout's branch is the one on disk now.
    pub fn live() -> Self {
        Self {
            live: true,
            ..Self::default()
        }
    }

    pub fn is_live(&self) -> bool {
        self.live
    }

    /// Remember the worktrees a shell command line run in `cwd` added. The repository is the
    /// one the `git worktree add` ran in (its `-C` directory, an earlier `cd` target or
    /// `cwd`), as placed now; nothing is learned when that is in no known checkout, or when a
    /// path holds a variable or glob.
    pub fn learn(&mut self, cwd: &Path, command: &str) {
        for add in shell::worktree_adds(command) {
            let dir = add.dir.as_deref().unwrap_or(".");
            if unresolved(dir) || unresolved(&add.path) {
                continue;
            }
            let Some(run_in) = absolute(cwd, dir) else {
                continue;
            };
            let (Some(place), Some(root)) =
                (self.locate(&run_in, "."), absolute(&run_in, &add.path))
            else {
                continue;
            };
            if root == place.root {
                continue;
            }
            if let Some(b) = &add.branch {
                self.branches.insert(root.clone(), b.clone());
            }
            let repo = Some(place.repo);
            let entry = self.known.entry(root).or_insert_with(|| repo.clone());
            if *entry != repo {
                *entry = None;
            }
        }
        for switch in shell::branch_switches(command) {
            let dir = switch.dir.as_deref().unwrap_or(".");
            if unresolved(dir) {
                continue;
            }
            if let Some(place) = absolute(cwd, dir).and_then(|d| self.locate(&d, ".")) {
                self.branches.insert(place.root, switch.branch);
            }
        }
    }

    /// The branch the transcript put checkout `root` on, if it did.
    pub fn branch(&self, root: &Path) -> Option<&str> {
        self.branches.get(root).map(String::as_str)
    }

    /// Where `path` (relative to `cwd`) is: in the deeper of the nearest checkout on disk
    /// and the nearest worktree learned. `None` outside both, or when the nearest learned
    /// worktree is ambiguous.
    pub fn locate(&self, cwd: &Path, path: &str) -> Option<Place> {
        let abs = absolute(cwd, path)?;
        let live = abs.ancestors().find(|d| d.join(".git").exists());
        let learned = abs
            .ancestors()
            .find_map(|d| self.known.get(d).map(|repo| (d, repo)));
        let (root, repo) = match (live, learned) {
            (Some(l), Some((k, repo))) if k != l && k.starts_with(l) => (k, repo.clone()?),
            (None, Some((k, repo))) => (k, repo.clone()?),
            (Some(l), _) => (l, repository(l)),
            (None, None) => return None,
        };
        let rel = abs.strip_prefix(root).ok()?.to_string_lossy().into_owned();
        Some(Place {
            root: root.to_path_buf(),
            repo,
            rel,
        })
    }
}

/// A path holding something only a shell could resolve: a variable, a command or a glob.
fn unresolved(path: &str) -> bool {
    path.contains(['$', '`', '*', '?', '[', '{'])
}

/// `path` made absolute against `cwd`, with `~` expanded, reading a `..` through a link as the
/// kernel reads it.
pub fn absolute(cwd: &Path, path: &str) -> Option<PathBuf> {
    let expanded = match path.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME").map(|h| PathBuf::from(h).join(rest))?,
        None if path == "~" => std::env::var_os("HOME").map(PathBuf::from)?,
        None => PathBuf::from(path),
    };
    let joined = cwd.join(expanded);
    Some(normalise(&crate::history::resolved(&joined)))
}

/// The repository a checkout on disk belongs to: itself, or for a worktree, the repository
/// its `.git` file points to (`gitdir: <repository>/.git/worktrees/<name>`).
pub(crate) fn repository(root: &Path) -> PathBuf {
    let dot_git = root.join(".git");
    if !dot_git.is_file() {
        return root.to_path_buf();
    }
    std::fs::read_to_string(&dot_git)
        .ok()
        .and_then(|t| {
            let target = PathBuf::from(t.trim().strip_prefix("gitdir:")?.trim());
            let git_dir = target
                .ancestors()
                .find(|a| a.file_name().is_some_and(|n| n == ".git"))?;
            git_dir.parent().map(Path::to_path_buf)
        })
        .unwrap_or_else(|| root.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fp-checkouts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn place(root: &Path, repo: &Path, rel: &str) -> Option<Place> {
        Some(Place {
            root: root.to_path_buf(),
            repo: repo.to_path_buf(),
            rel: rel.to_owned(),
        })
    }

    /// Worktrees added with `cd`, `git -C` and from the shell's own directory, all deleted.
    #[test]
    fn deleted_worktrees_belong_to_the_repository_that_added_them() {
        let dir = temp("deleted");
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let gone = dir.join("work");
        let mut c = Checkouts::default();
        c.learn(
            &dir,
            &format!(
                "cd {} && git worktree add {}/a -b a",
                repo.display(),
                gone.display()
            ),
        );
        c.learn(
            &dir,
            &format!("git -C {} worktree add ../work/b", repo.display()),
        );
        c.learn(&repo.join("src"), "git worktree add -b c ../../work/c");
        // A worktree added from inside a deleted one belongs to the same repository.
        c.learn(&gone.join("a"), "git worktree add ../d");
        let found: Vec<_> = ["a", "b", "c", "d"]
            .iter()
            .map(|w| c.locate(&gone.join(w), "src/x.rs"))
            .collect();
        let _ = std::fs::remove_dir_all(&dir);
        for (w, got) in ["a", "b", "c", "d"].iter().zip(found) {
            assert_eq!(got, place(&gone.join(w), &repo, "src/x.rs"), "{w}");
        }
    }

    #[test]
    fn without_evidence_a_deleted_path_is_dropped() {
        let dir = temp("unknown");
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let gone = dir.join("work");
        let mut c = Checkouts::default();
        // Added from a directory in no repository.
        c.learn(&dir, "git worktree add work/a");
        // A path the shell would have expanded.
        c.learn(&repo, "git worktree add $W/b");
        c.learn(&repo, "git worktree add work-*/c");
        // One path given for two repositories.
        let other = dir.join("other");
        std::fs::create_dir_all(other.join(".git")).unwrap();
        c.learn(&repo, &format!("git worktree add {}/e", gone.display()));
        c.learn(&other, &format!("git worktree add {}/e", gone.display()));
        let found: Vec<_> = ["a", "b", "c", "e", "never-added"]
            .iter()
            .map(|w| c.locate(&gone.join(w), "x.rs"))
            .collect();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(found, [None, None, None, None, None]);
    }

    /// A path through a link and up (`lnk/../...`) is where the kernel goes, not beside the
    /// link.
    #[test]
    fn a_path_through_a_link_and_up_is_in_the_checkout_the_kernel_reaches() {
        let dir = temp("link-dotdot");
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join("sub")).unwrap();
        std::fs::write(repo.join("sub/x.rs"), "").unwrap();
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let a = dir.join("a");
        std::fs::create_dir_all(&a).unwrap();
        std::os::unix::fs::symlink("../repo/sub", a.join("lnk")).unwrap();
        let got = Checkouts::default().locate(&a, "lnk/../sub/x.rs");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(got, place(&repo, &repo, "sub/x.rs"));
    }

    /// A deleted worktree inside a live repository is placed in the worktree, not the
    /// repository around it; a live checkout under the same root wins.
    #[test]
    fn the_deeper_checkout_wins() {
        let dir = temp("deeper");
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let outer = dir.join("outer");
        std::fs::create_dir_all(outer.join(".git")).unwrap();
        let mut c = Checkouts::default();
        c.learn(
            &repo,
            &format!("git worktree add {}/trees/t", outer.display()),
        );
        let inner = c.locate(&outer, "trees/t/src/x.rs");
        let beside = c.locate(&outer, "src/y.rs");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(inner, place(&outer.join("trees/t"), &repo, "src/x.rs"));
        assert_eq!(beside, place(&outer, &outer, "src/y.rs"));
    }
}
