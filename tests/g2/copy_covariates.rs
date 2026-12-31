//! The covariates of the copy study (research note 51, `scripts/copy-covariates`): its own
//! synthetic tests, run with the `fp` built here.

use std::path::Path;
use std::process::Command;

#[test]
fn covariates_of_a_synthetic_project() {
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/copy-covariates/test_covariates.py");
    let out = Command::new("python3")
        .args(["-I", "-B"])
        .arg(script)
        .env("FP", env!("CARGO_BIN_EXE_fp"))
        .output()
        .expect("python3 runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
