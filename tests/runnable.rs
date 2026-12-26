//! The helper for files that tests run (common/runnable.rs). Whether a kernel refuses a busy file
//! is not tested: not all do. What is, is that the file at the path is a new one.

#[path = "common/runnable.rs"]
mod runnable;

use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

fn script(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("script");
    std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
    // Not the mode `executable` sets, so it has to be kept.
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o750)).unwrap();
    path
}

#[test]
fn the_file_to_run_is_not_the_one_still_open_for_writing() {
    let path = script("runnable");
    let mut writer = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    let before = std::fs::metadata(&path).unwrap();
    runnable::fresh_copy(&path);
    let after = std::fs::metadata(&path).unwrap();
    assert_ne!(after.ino(), before.ino());
    assert_eq!(after.mode(), before.mode());
    // The handle is on the old file: what it writes doesn't reach the one that runs.
    writer.write_all(b"exit 1\n").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"#!/bin/sh\nexit 0\n");
    assert!(Command::new(&path).status().unwrap().success());
}

#[test]
#[should_panic(expected = "to run it")]
fn a_failed_cp_fails_the_test() {
    let path = script("runnable-cp");
    runnable::fresh_copy(&path.with_file_name("missing"));
}

#[test]
#[should_panic(expected = "to run it")]
fn a_failed_mv_fails_the_test() {
    let path = script("runnable-mv");
    // cp puts its copy inside this directory, and mv can't put a directory over a file.
    std::fs::create_dir(path.with_file_name("script.copy")).unwrap();
    runnable::fresh_copy(&path);
}
