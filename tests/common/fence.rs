//! A test project that lies below the checkout (cargo's default `target/tmp`) must not be read as
//! part of the checkout's repository: `fence` makes it a repository of its own, so fp finds its
//! files, history, `footprint.toml` and calibration there and never footprint's own above it.
// Each test crate that includes this file uses one of its functions.
#![allow(dead_code)]

use std::path::Path;
use std::process::Command;

pub fn fence(root: &Path) {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["init", "-q"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
