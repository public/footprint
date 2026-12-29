//! A scratch folder in the shared temporary folder that removes itself when dropped.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// Removes a scratch directory it created when dropped, so an error or panic doesn't leave it
/// behind.
pub(crate) struct ScratchDir {
    path: PathBuf,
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
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

/// A scratch folder made on first use; a failure leaves it unmade, and a later call tries
/// again. Its folder is removed on drop, like [`ScratchDir`].
pub(crate) struct LazyScratch {
    prefix: &'static str,
    /// Where to make it; the shared temporary folder when `None`.
    parent: Option<PathBuf>,
    dir: Option<ScratchDir>,
}

impl LazyScratch {
    pub(crate) fn new(prefix: &'static str) -> Self {
        Self {
            prefix,
            parent: None,
            dir: None,
        }
    }

    /// A scratch folder in `parent` instead of the shared temporary folder, so a test can
    /// look only at the folders its own call made.
    #[cfg(test)]
    pub(crate) fn in_dir(prefix: &'static str, parent: PathBuf) -> Self {
        Self {
            prefix,
            parent: Some(parent),
            dir: None,
        }
    }

    /// The folder, made on the first successful call.
    pub(crate) fn get(&mut self) -> Result<&ScratchDir> {
        if self.dir.is_none() {
            let made = match &self.parent {
                Some(parent) => ScratchDir::create_in(parent, self.prefix)?,
                None => ScratchDir::create(self.prefix)?,
            };
            self.dir = Some(made);
        }
        Ok(self.dir.as_ref().expect("scratch folder made above"))
    }
}

/// Serializes unit tests that look at folders with one of fp's scratch prefixes in the shared
/// temporary folder (or that create them while another test looks).
#[cfg(test)]
pub(crate) static TEST_SCRATCH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Scratch;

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
    fn a_scratch_dir_is_removed_when_its_owner_panics() {
        let parent = std::env::temp_dir().join(format!("fp-scratch-panic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&parent);
        let _cleanup = Scratch::new(parent.clone());
        std::fs::create_dir_all(&parent).unwrap();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
        let seen_in = seen.clone();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let guard = ScratchDir::create_in(&parent, "fp-panic").unwrap();
            *seen_in.lock().unwrap() = Some(guard.path().to_path_buf());
            panic!("test panic");
        }));
        let path = seen.lock().unwrap().clone().unwrap();
        assert!(result.is_err());
        assert!(!path.exists(), "scratch folder left after panic");
    }

    #[test]
    fn a_failed_creation_keeps_a_foreign_folder() {
        let parent = std::env::temp_dir().join(format!("fp-scratch-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&parent);
        let _cleanup = Scratch::new(parent.clone());
        std::fs::create_dir_all(&parent).unwrap();
        let pid = std::process::id();
        // A name is at NAME_MAX for counters 0..=9 and one byte too long at 10.
        let tail = format!("-{pid}-0");
        let prefix = "x".repeat(255 - tail.len());
        let foreign = parent.join(format!("{prefix}-{pid}-0"));
        let marker = foreign.join("keep.txt");
        for n in 0..10 {
            std::fs::create_dir(parent.join(format!("{prefix}-{pid}-{n}"))).unwrap();
        }
        std::fs::write(&marker, "x").unwrap();
        let err = match ScratchDir::create_in(&parent, &prefix) {
            Ok(_) => panic!("creation succeeded with every name occupied or too long"),
            Err(e) => e,
        };
        assert!(
            format!("{err:#}").contains("creating scratch folder"),
            "{err:#}"
        );
        assert!(marker.exists(), "a foreign scratch folder was removed");
        for n in 0..10 {
            assert!(parent.join(format!("{prefix}-{pid}-{n}")).is_dir());
        }
    }
}
