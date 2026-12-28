//! Helpers shared by unit tests: a scratch folder that removes itself and a time limit for
//! tests that drive child processes.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

/// Removes a test's scratch folder at the end, also when an assertion fails.
pub(crate) struct Scratch(pub(crate) PathBuf);

impl Scratch {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self(path)
    }
}

impl std::ops::Deref for Scratch {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for Scratch {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Run a test body that drives a real child process in a worker thread and wait at most
/// 120 seconds for it: if the stream protocol stops draining or misses its end mark, the
/// child hangs forever and the test fails at this limit instead of blocking the test runner.
/// 120 seconds is generous, since a CI machine can be several times slower than a workstation.
pub(crate) fn within<T: Send + 'static>(
    what: &str,
    body: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(body());
    });
    match rx.recv_timeout(Duration::from_secs(120)) {
        Ok(value) => value,
        Err(RecvTimeoutError::Timeout) => panic!("{what} timed out after 120 seconds"),
        Err(RecvTimeoutError::Disconnected) => panic!("{what} panicked before returning"),
    }
}
