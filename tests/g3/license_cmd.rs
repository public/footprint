//! `fp license` prints fp's licence and THIRD-PARTY-NOTICES.md, compiled into the binary (fp-8h5),
//! so a copy without the repository still has them. The notices' own currency is checked by
//! scripts/third-party-notices.py --check (CI) and scripts/ci/test-third-party-notices.

use std::process::Command;

fn license() -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .arg("license")
        // Outside any repository: the command needs none.
        .current_dir(std::env::temp_dir())
        .output()
        .expect("run fp license");
    assert!(
        out.status.success(),
        "fp license failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stderr.is_empty());
    String::from_utf8(out.stdout).expect("utf-8")
}

#[test]
fn prints_the_licence_then_the_third_party_notices() {
    let text = license();
    let own = text
        .find("Copyright (c) 2026 Alex Stapleton")
        .expect("fp's licence");
    let notices = text.find("# Third-party notices").expect("the notices");
    assert!(own < notices);
}

#[test]
fn the_notices_hold_ported_code_projects_and_crates() {
    let text = license();
    // A project fp's code follows, with the author's own copyright line.
    assert!(text.contains("Copyright (c) 2023 Jean-François Lépine"));
    assert!(text.contains("https://github.com/Halleck45/ast-metrics"));
    // A test layout copied from another project.
    assert!(text.contains("Copyright (c) 2018 Egon Elbre"));
    // A crate with a licence of its own, and where the source of an MPL-2.0 one is.
    assert!(text.contains("| `big-code-analysis` | 2.6.0 | `MPL-2.0` |"));
    assert!(text.contains("https://github.com/dekobon/big-code-analysis"));
    // Code compiled into fp that is not in a licence file, and the standard library.
    assert!(text.contains("The author disclaims copyright to this source code"));
    assert!(text.contains("Copyright (c) The Rust Project Developers"));
}

#[test]
fn help_lists_the_command_and_other_output_stays() {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .arg("--help")
        .output()
        .expect("run fp --help");
    let help = String::from_utf8_lossy(&out.stdout);
    assert!(help.contains("license"), "{help}");
}

#[test]
fn prints_exactly_the_committed_files() {
    let want = format!(
        "{}\n{}",
        include_str!("../../LICENSE"),
        include_str!("../../THIRD-PARTY-NOTICES.md")
    );
    assert_eq!(license(), want);
}
