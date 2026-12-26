//! For files that a test runs. Linux can refuse to run a file while anything has it open for
//! writing ("Text file busy"). Tests run as threads, so a process that one of them starts while
//! another writes a script holds a copy of that handle until it execs: closing the file doesn't
//! end it, and renaming the file keeps the one the handle is on. Here a child process copies the
//! file and renames the copy into place, so the test process never had the new file open for
//! writing and none of its children can.
//!
//! Seen once, on a real kernel. The gVisor our own boxes run on does not refuse, so a run in one
//! can't show it.

// Each test crate uses a different part of this.
#![allow(dead_code)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

/// Write `content` to `path` as an executable that can be run at once.
pub fn executable(path: &Path, content: impl AsRef<[u8]>) {
    std::fs::write(path, content).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    fresh_copy(path);
}

/// Put a copy of the file at `path`, with the same bytes and mode, in its place. For a file that
/// something in this process has written, fp's installer included, before it is run.
pub fn fresh_copy(path: &Path) {
    let status = Command::new("sh")
        .args([
            "-c",
            "cp -p \"$1\" \"$1.copy\" && mv -f \"$1.copy\" \"$1\"",
            "sh",
        ])
        .arg(path)
        .status()
        .expect("running sh");
    assert!(
        status.success(),
        "copying {} to run it: {status}",
        path.display()
    );
}
