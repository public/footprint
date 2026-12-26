//! The CI test step's prior-failures runner (scripts/ci/prior-failures-test.sh), driven with a
//! fake cargo that logs its arguments and fails any run that names `cmd::fails_now`.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Run the runner; returns (exit success, the fake cargo's invocations, one per line).
fn run(prior: Option<&str>, bisect: bool) -> (bool, Vec<String>) {
    let dir = scratch();
    let log = dir.join("log");
    let fake = dir.join("cargo");
    fs::write(
        &fake,
        format!(
            "#!/bin/sh\necho \"$*\" >> {}\ncase \"$*\" in *--exact*cmd::fails_now*) exit 101;; esac\n",
            log.display()
        ),
    )
    .unwrap();
    Command::new("chmod").arg("+x").arg(&fake).status().unwrap();
    let mut cmd = Command::new("sh");
    cmd.arg(root().join("scripts/ci/prior-failures-test.sh"))
        .env("CARGO", &fake)
        .env_remove("CARGO_FLAGS")
        .env_remove("MF_PRIOR_FAILURES")
        .env_remove("MF_BISECT");
    if let Some(p) = prior {
        cmd.env("MF_PRIOR_FAILURES", p);
    }
    if bisect {
        cmd.env("MF_BISECT", "1");
    }
    let ok = cmd.output().unwrap().status.success();
    let calls = fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect();
    (ok, calls)
}

fn scratch() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "fp-prior-failures-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn fixture() -> String {
    root()
        .join("tests/fixtures/prior-failures/prior.jsonl")
        .display()
        .to_string()
}

#[test]
fn unset_or_empty_runs_the_plain_suite() {
    let empty = scratch().join("empty.jsonl");
    fs::write(&empty, "").unwrap();
    for prior in [None, Some(empty.to_str().unwrap())] {
        let (ok, calls) = run(prior, false);
        assert!(ok);
        assert_eq!(calls, ["test --offline --locked --no-fail-fast"]);
    }
}

#[test]
fn failed_tests_run_first_then_the_rest() {
    let (ok, calls) = run(Some(&fixture()), false);
    assert!(!ok, "the earlier-failed test still fails");
    assert_eq!(calls.len(), 2);
    assert!(calls[0].contains("--exact cmd::fails_now cmd::passes_now"));
    assert!(calls[1].contains("--skip cmd::fails_now --skip cmd::passes_now"));
    assert!(calls[0].contains("--no-fail-fast") && calls[1].contains("--no-fail-fast"));
}

#[test]
fn bisect_stops_after_named_tests_when_one_failed() {
    let (ok, calls) = run(Some(&fixture()), true);
    assert!(!ok);
    assert_eq!(calls.len(), 1, "the rest of the suite must not run");
    assert!(calls[0].contains("cmd::passes_now"), "all named tests run");
}

#[test]
fn bisect_with_all_passing_runs_the_full_suite() {
    let f = scratch().join("p.jsonl");
    fs::write(&f, "{\"name\":\"cmd::passes_now\"}\n").unwrap();
    let (ok, calls) = run(Some(f.to_str().unwrap()), true);
    assert!(ok);
    assert_eq!(calls.len(), 2, "named tests, then the rest");
}
