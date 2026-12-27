//! Sets `FP_BUILD_ID`: a hash of everything this build of fp is made of that cargo knows
//! (its source, manifest, lock file, compiler, target and features). The measurement cache
//! (`src/filecache.rs`) only reads what a build of the same id wrote; the executable's own
//! length and time are added at run time.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            files(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn main() {
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=Cargo.lock");
    let mut all = Vec::new();
    files(Path::new("src"), &mut all);
    all.extend(["build.rs", "Cargo.toml", "Cargo.lock"].map(PathBuf::from));
    all.sort();
    let mut h = Sha256::new();
    for p in &all {
        h.update(p.to_string_lossy().as_bytes());
        h.update(std::fs::read(p).unwrap_or_default());
    }
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    if let Ok(v) = std::process::Command::new(rustc).arg("-vV").output() {
        h.update(&v.stdout);
    }
    for var in ["TARGET", "PROFILE", "OPT_LEVEL"] {
        h.update(std::env::var(var).unwrap_or_default());
    }
    let mut features: Vec<_> = std::env::vars()
        .filter(|(k, _)| k.starts_with("CARGO_FEATURE_"))
        .collect();
    features.sort();
    h.update(format!("{features:?}"));
    let id: String = h
        .finalize()
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect();
    println!("cargo:rustc-env=FP_BUILD_ID={id}");
}
