//! `fp show` and `fp check` on the Rust fixture.

use crate::runnable_helper as runnable;

use crate::common;

use std::process::Command;

use common::Fixture;
use footprint::check::{Limits, check};
use footprint::show;

/// A fresh directory outside the checkout, so fp doesn't find the enclosing repository's config
/// or calibration (the default target directory is inside this repository), removed when dropped.
struct Temp(std::path::PathBuf);

impl std::ops::Deref for Temp {
    type Target = std::path::Path;

    fn deref(&self) -> &std::path::Path {
        &self.0
    }
}

impl AsRef<std::path::Path> for Temp {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}

impl AsRef<std::ffi::OsStr> for Temp {
    fn as_ref(&self) -> &std::ffi::OsStr {
        self.0.as_os_str()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp(name: &str) -> Temp {
    let dir = std::env::temp_dir().join(format!("fp-show-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Temp(dir)
}

#[test]
fn show_lists_neighbours_and_reach() {
    let fx = Fixture::load("rust");
    let id = fx.id("core/src/store.rs");
    let shown = show::shown(&fx.files, &fx.graph, id);
    let rel = |p: &str| fx.rel(fx.files.iter().position(|f| f.path == p).unwrap());
    let deps: Vec<String> = shown.dependencies.iter().map(|n| rel(n.path)).collect();
    assert_eq!(deps, ["core/src/kind.rs", "core/src/lib.rs"]);
    let users: Vec<String> = shown.dependents.iter().map(|n| rel(n.path)).collect();
    assert_eq!(users, ["app/src/cmd.rs", "app/src/main.rs"]);
    // lib.rs reaches kind.rs too, which store.rs already reaches directly.
    let reach: Vec<String> = shown.reach.iter().map(|n| rel(n.path)).collect();
    assert_eq!(reach, ["core/src/kind.rs", "core/src/lib.rs"]);
    assert!(shown.cycle.is_empty());

    let main = show::shown(&fx.files, &fx.graph, fx.id("app/src/main.rs"));
    assert_eq!(main.cycle.len(), 1);
    let text = show::text(&main);
    assert!(text.contains("in a dependency cycle with"));
    // Every function row carries its degrees of freedom as an exported interface.
    assert!(text.contains("  function") && text.contains(" dof"));
}

#[test]
fn check_reports_each_limit_crossed() {
    let fx = Fixture::load("rust");
    assert!(check(&fx.files, &fx.graph, &Limits::default()).is_empty());

    let limits = Limits {
        cycle_size: Some(1),
        imported_names: Some(1),
        ..Limits::default()
    };
    let found: Vec<(String, &str, u64)> = check(&fx.files, &fx.graph, &limits)
        .into_iter()
        .map(|v| (fx.rel(fx.id_of(&v.path)), v.limit, v.value))
        .collect();
    // The main.rs <-> cmd.rs cycle, reported once, at its first file.
    assert!(found.contains(&("app/src/cmd.rs".into(), "cycle-size", 2)));
    assert_eq!(found.iter().filter(|v| v.1 == "cycle-size").count(), 1);
}

#[test]
fn the_binary_exits_1_past_limits_and_0_within() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rust");
    let fp = env!("CARGO_BIN_EXE_fp");
    let within = Command::new(fp)
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args(["check", "--max-cycle-size", "2", root])
        .output()
        .unwrap();
    assert_eq!(within.status.code(), Some(0));
    // No limits is a mistake, not a pass.
    let none = Command::new(fp)
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args(["check", root])
        .output()
        .unwrap();
    assert_eq!(none.status.code(), Some(2));
    // --exclude leaves the app crate out, and its cycle with it.
    let excluded = Command::new(fp)
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args(["check", "--max-cycle-size", "1", "--exclude", "app/", root])
        .output()
        .unwrap();
    assert_eq!(excluded.status.code(), Some(0));
    let past = Command::new(fp)
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args(["check", "--max-cycle-size", "1", root])
        .output()
        .unwrap();
    assert_eq!(past.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&past.stdout).contains("cycle-size 2 > 1"));

    let shown = Command::new(fp)
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args([
            "show",
            &format!("{root}/core/src/store.rs"),
            "--root",
            root,
            "--json",
            "--no-history",
        ])
        .output()
        .unwrap();
    assert_eq!(shown.status.code(), Some(0));
    let json: serde_json::Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(json["graph"]["afferent"], 2);

    let missing = Command::new(fp)
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args(["show", "no/such/file.rs"])
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(2));
}

#[test]
fn vendored_and_generated_code_is_left_out_unless_asked() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/vendored");
    let fp = env!("CARGO_BIN_EXE_fp");
    let files = |extra: &[&str]| -> Vec<String> {
        let out = Command::new(fp)
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .args(["--json", "--no-history", "--no-agents"])
            .args(extra)
            .arg(root)
            .output()
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let mut paths: Vec<String> = v["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                let p = f["path"].as_str().unwrap();
                p.rsplit("fixtures/vendored/").next().unwrap().to_owned()
            })
            .collect();
        paths.sort();
        paths
    };
    assert_eq!(files(&[]), ["src/app.py"]);
    assert_eq!(
        files(&["--include-vendored"]),
        ["gen/schema.py", "src/app.py", "third_party/dep/src/lib.py"]
    );
}

#[test]
fn vendor_directories_are_left_out_by_default_and_measured_when_asked_or_named() {
    let root = temp("vendor-dirs");
    let root_arg = root.to_string_lossy().into_owned();
    for (path, text) in [
        ("src/app.py", "x = 1\n"),
        ("src/_vendor.py", "y = 1\n"),
        ("src/_vendor.rs", "pub fn helper() -> i32 {\n    1\n}\n"),
        ("vendor/top.py", "v = 1\n"),
        ("_vendor/root.py", "r = 1\n"),
        ("src/pip/_vendor/copied.py", "c = 1\n"),
        ("src/pip/_vendor/sub/inner.py", "i = 1\n"),
        ("third_party/dep/lib.py", "t = 1\n"),
        ("gen/schema.py", "g = 1\n"),
    ] {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    std::fs::write(root.join(".gitattributes"), "gen/** linguist-generated\n").unwrap();
    let fp = env!("CARGO_BIN_EXE_fp");
    let listed = |arg: &str, extra: &[&str]| -> Vec<String> {
        let out = Command::new(fp)
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .args(["--json", "--no-history", "--no-agents"])
            .args(extra)
            .arg(arg)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let mut paths: Vec<String> = v["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                f["path"]
                    .as_str()
                    .unwrap()
                    .strip_prefix(&root_arg)
                    .unwrap_or_else(|| panic!("path outside root: {}", f["path"]))
                    .trim_start_matches('/')
                    .to_owned()
            })
            .collect();
        paths.sort();
        paths
    };
    assert_eq!(
        listed(&root_arg, &[]),
        ["src/_vendor.py", "src/_vendor.rs", "src/app.py"]
    );
    assert_eq!(
        listed(&root_arg, &["--include-vendored"]),
        [
            "_vendor/root.py",
            "gen/schema.py",
            "src/_vendor.py",
            "src/_vendor.rs",
            "src/app.py",
            "src/pip/_vendor/copied.py",
            "src/pip/_vendor/sub/inner.py",
            "third_party/dep/lib.py",
            "vendor/top.py",
        ]
    );
    // Naming a vendored directory explicitly measures it, for vendor/ and _vendor/ alike.
    assert_eq!(
        listed(&format!("{root_arg}/vendor"), &[]),
        ["vendor/top.py"]
    );
    assert_eq!(
        listed(&format!("{root_arg}/_vendor"), &[]),
        ["_vendor/root.py"]
    );
    assert_eq!(
        listed(&format!("{root_arg}/src/pip/_vendor"), &[]),
        ["src/pip/_vendor/copied.py", "src/pip/_vendor/sub/inner.py"]
    );
}

#[test]
fn a_file_that_drops_errors_gets_a_swallowed_errors_finding() {
    let root = temp("swallowed_errors");
    let drops = (0..4)
        .map(|i| {
            format!("def f{i}():\n    try:\n        g()\n    except Exception:\n        pass\n")
        })
        .collect::<String>();
    std::fs::write(
        root.join("drops.py"),
        format!("def g():\n    return 1\n{drops}"),
    )
    .unwrap();
    std::fs::write(root.join("clean.py"), "def h():\n    return 2\n").unwrap();
    let fp = env!("CARGO_BIN_EXE_fp");
    let run = |args: &[&str]| {
        Command::new(fp)
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .args(args)
            .arg(&root)
            .output()
            .unwrap()
    };
    let out = run(&["--json", "--no-history"]);
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let flagged: Vec<&str> = json["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["kind"] == "swallowed_errors")
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(flagged.len(), 1, "{flagged:?}");
    assert!(flagged[0].ends_with("drops.py"));
    // It is a kind `fp check --findings` can fail on.
    assert_eq!(
        run(&["check", "--findings", "swallowed_errors"])
            .status
            .code(),
        Some(1)
    );
}

#[test]
fn fp_plan_says_whether_to_refactor_the_part_being_changed() {
    let root = temp("plan");
    let drops = (0..4)
        .map(|i| {
            format!("def f{i}():\n    try:\n        g()\n    except Exception:\n        pass\n")
        })
        .collect::<String>();
    std::fs::write(
        root.join("risky.py"),
        format!("{drops}def g():\n    return 1\n\n\ndef calm():\n    return 2\n"),
    )
    .unwrap();
    std::fs::write(root.join("clean.py"), "def h():\n    return 2\n").unwrap();
    let fp = env!("CARGO_BIN_EXE_fp");
    let plan = |args: &[&str]| {
        let out = Command::new(fp)
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .current_dir(&root)
            .arg("plan")
            .args(args)
            .args(["--root", "."])
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let both = plan(&["risky.py", "clean.py"]);
    assert!(
        both.contains("risky.py  CONSIDER REFACTORING FIRST"),
        "{both}"
    );
    assert!(both.contains("discards 4 errors"), "{both}");
    assert!(both.contains("clean.py  FINE TO CHANGE"), "{both}");
    assert!(both.contains("2 code files"), "{both}");
    // Targets fp doesn't read (markdown, extensionless scripts) don't fail the plan: they are
    // named once, and the rest is planned as usual.
    std::fs::write(root.join("README.md"), "# notes\n").unwrap();
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::write(root.join("docs/events.md"), "# events\n").unwrap();
    std::fs::create_dir_all(root.join("scripts/github-prs")).unwrap();
    std::fs::write(root.join("scripts/github-prs/join"), "#!/bin/sh\necho hi\n").unwrap();
    let mixed = plan(&[
        "risky.py",
        "README.md",
        "docs/events.md",
        "scripts/github-prs/join",
    ]);
    assert!(
        mixed.contains("risky.py  CONSIDER REFACTORING FIRST"),
        "{mixed}"
    );
    assert_eq!(mixed.matches("not measured").count(), 1, "{mixed}");
    assert!(
        mixed.contains(
            "not measured  README.md, docs/events.md, scripts/github-prs/join  (fp reads Python, TypeScript, Rust or Go code, not ignored)"
        ),
        "{mixed}"
    );
    // One code file with no usual partner has no list to settle.
    assert!(!mixed.contains("change "), "{mixed}");
    let only = plan(&["README.md"]);
    assert!(only.contains("not measured  README.md"), "{only}");
    assert!(!only.contains("change "), "{only}");
    let json = plan(&["README.md", "risky.py", "--json"]);
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["not_measured"][0], "README.md", "{json}");
    // Narrowed to a function with no discarded errors, the same file is fine to change.
    let calm = plan(&["risky.py#calm"]);
    assert!(calm.contains("FINE TO CHANGE"), "{calm}");
    // A finding below the bar for the narrowed part is a reference note, with the command that
    // lists it in full.
    let one = plan(&["risky.py#f0"]);
    assert!(one.contains("FINE TO CHANGE"), "{one}");
    assert!(
        one.contains(
            "  reference 1 note: swallowed_errors  (fp plan risky.py#f0 --all lists them)"
        ),
        "{one}"
    );
    // A finding below the finding floor is still not an absence: the label says the clean
    // result rests on uncalibrated research, not that the finding is absent.
    std::fs::write(
        root.join("one.py"),
        "def f():\n    try:\n        g()\n    except Exception:\n        pass\n\n\ndef g():\n    return 1\n",
    )
    .unwrap();
    let below = plan(&["one.py"]);
    assert!(below.contains("FINE TO CHANGE"), "{below}");
    assert!(
        below.contains("run fp calibrate before trusting a clean result here"),
        "{below}"
    );
    assert!(!below.contains("absence"), "{below}");
    // --where names the lines.
    let lines = plan(&["risky.py", "--where"]);
    assert!(lines.contains("swallowed_errors line 4"), "{lines}");
    // --why shows the strength of the purpose that decided it: swallowed_errors decides on
    // rework, in three studies of two outcomes (bun's review findings and later fixes are
    // the same sample, one study; its later-fix split follows when this temporary
    // directory is inside a repository whose calibration fp can read).
    let why = plan(&["risky.py", "--why"]);
    assert!(
        why.contains("swallowed_errors [strong; rework +0.10 ±0.03, 3 studies of 2 outcomes"),
        "{why}"
    );
}

#[test]
fn fp_review_reports_what_a_staged_change_added_and_never_fails() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("review");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .current_dir(&root)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    std::fs::write(root.join("a.py"), "def g():\n    return 1\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "base"]);
    let fp = env!("CARGO_BIN_EXE_fp");
    let review = |dir: &std::path::Path, args: &[&str]| {
        let out = Command::new(fp)
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .current_dir(dir)
            .arg("review")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    // A clean change in a language the research didn't measure: the hint labels that fp
    // can't vouch for it instead of saying nothing.
    std::fs::write(root.join("a.py"), "def g():\n    return 2\n").unwrap();
    git(&["add", "a.py"]);
    let clean = review(&root, &["--staged", "--hint"]);
    assert!(clean.contains("COMMIT AS IS"), "{clean}");
    assert!(
        clean.contains("not vouched for\n  a.py  fp's research on swallowed_errors"),
        "{clean}"
    );
    assert!(
        clean.contains(&format!(
            "yet (fp calibrate needs at least {} changes with code, this clone's history has none): don't take a clean result here as an all-clear",
            footprint::calibrate::MIN_CHANGES
        )),
        "{clean}"
    );
    // A change that swallows an error.
    std::fs::write(
        root.join("a.py"),
        "def g():\n    return 2\n\n\ndef h():\n    try:\n        g()\n    except Exception:\n        pass\n",
    )
    .unwrap();
    git(&["add", "a.py"]);
    let said = review(&root, &["--staged"]);
    assert!(said.contains("CONSIDER REFACTORING FIRST"), "{said}");
    assert!(said.contains("a.py:8  discards an error"), "{said}");
    // A small change bringing in many names the file didn't use gets a note; it doesn't decide.
    git(&["commit", "-q", "-m", "swallow"]);
    std::fs::write(
        root.join("a.py"),
        "def g():\n    return 2\n\n\ndef h():\n    try:\n        g()\n    except Exception:\n        pass\n\n\ndef k(alpha, beta, gamma):\n    return delta(alpha) + epsilon(beta, gamma, zeta)\n",
    )
    .unwrap();
    git(&["add", "a.py"]);
    let names = review(&root, &["--staged"]);
    assert!(names.contains("COMMIT AS IS"), "{names}");
    // For reference: a count, and the command that lists it.
    assert!(
        names.contains(
            "for reference  (fp review --staged --all lists them)\n  a.py  1 note: new_symbols\n"
        ),
        "{names}"
    );
    let names = review(&root, &["--staged", "--all"]);
    assert!(
        names.contains("brings in 7 names its files didn't use (alpha, beta, delta"),
        "{names}"
    );
    assert!(
        names.contains("past a studied Rust project's usual 0.13"),
        "{names}"
    );
    // Python: the research behind the deciding checks measured Rust and Go, and this repository
    // isn't calibrated, so finding none of them isn't something fp vouches for.
    assert!(
        names.contains("not vouched for\n  a.py  fp's research on swallowed_errors"),
        "{names}"
    );
    // One strong finding (a discarded error) and several weak ones (I/O calls, new names): the
    // strong one to act on, the rest for reference as counts.
    git(&["commit", "-q", "-m", "names"]);
    std::fs::write(
        root.join("a.py"),
        "import subprocess\n\n\ndef g():\n    return 2\n\n\ndef h():\n    try:\n        g()\n    except Exception:\n        pass\n\n\ndef k(alpha, beta, gamma):\n    return delta(alpha) + epsilon(beta, gamma, zeta)\n\n\ndef m():\n    try:\n        subprocess.run(['a'])\n    except OSError:\n        pass\n    open('f').read()\n    return open('g').read()\n",
    )
    .unwrap();
    git(&["add", "a.py"]);
    let tiers = review(&root, &["--staged"]);
    assert!(tiers.contains("CONSIDER REFACTORING FIRST"), "{tiers}");
    assert!(
        tiers.contains("act on this\n  a.py:22  discards an error: except OSError:\n"),
        "{tiers}"
    );
    assert!(
        tiers.contains("for reference  (fp review --staged --all lists them)\n  turns    changes like this cost about +"),
        "{tiers}"
    );
    assert!(
        tiers.contains("\n  a.py  3 notes: external_io, new_symbols\n"),
        "{tiers}"
    );
    // The added discarded error is present, so it isn't one whose absence isn't vouched for;
    // the other deciding checks the change didn't add still are.
    assert!(!tiers.contains("research on swallowed_errors"), "{tiers}");
    assert!(
        tiers
            .contains("fp's research on complex_function and paired_state measured no python code"),
        "{tiers}"
    );
    assert!(!tiers.contains("I/O call"), "{tiers}");
    let all = review(&root, &["--staged", "--all"]);
    assert!(
        all.contains("  note     a.py:21  1 process I/O call"),
        "{all}"
    );
    assert!(
        all.contains("  note     a.py:24  2 file I/O calls"),
        "{all}"
    );
    // A file fp can't parse is labelled, not passed over as clean; the hint says so too.
    git(&["reset", "-q", "--hard"]);
    std::fs::write(root.join("b.py"), "def b():\n    return 1\n").unwrap();
    git(&["add", "b.py"]);
    git(&["commit", "-q", "-m", "b"]);
    std::fs::write(
        root.join("b.py"),
        "def b():\n    return 1\n\ndef c(:\n    x = = 1\n",
    )
    .unwrap();
    git(&["add", "b.py"]);
    for args in [&["--staged"][..], &["--staged", "--hint"]] {
        let broken = review(&root, args);
        assert!(broken.contains("COMMIT AS IS"), "{broken}");
        assert!(
            broken.contains(
                "not vouched for\n  b.py  fp's parser couldn't make sense of the code at line 4: fp's checks may miss what the change adds past it\n"
            ),
            "{broken}"
        );
    }
    // Outside a repository, the hint is silent and still exits 0.
    // (The temporary directory, not the target directory, which sits inside this repository.)
    let outside = std::env::temp_dir().join(format!("fp-not-a-repo-{}", std::process::id()));
    std::fs::create_dir_all(&outside).unwrap();
    assert_eq!(review(&outside, &["--hint"]), "");
    let _ = std::fs::remove_dir_all(&outside);
}

#[test]
fn fp_review_notes_changed_files_it_does_not_measure_once() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-non-code");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .current_dir(&root)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(root.join("README.md"), "# notes\n").unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/x.rs"), "pub fn x() -> i32 {\n    2\n}\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "base"]);
    let fp = env!("CARGO_BIN_EXE_fp");
    let review = |args: &[&str]| {
        let out = Command::new(fp)
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .current_dir(&root)
            .arg("review")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::write(root.join("docs/notes.md"), "# more\n").unwrap();
    std::fs::write(root.join("README.md"), "# notes\nmore\n").unwrap();
    std::fs::write(root.join("src/x.rs"), "pub fn x() -> i32 {\n    1\n}\n").unwrap();
    git(&["add", "."]);
    let mixed = review(&["--staged"]);
    assert!(mixed.contains("fp review: COMMIT AS IS"), "{mixed}");
    assert_eq!(mixed.matches("not measured").count(), 1, "{mixed}");
    assert!(
        mixed.contains(
            "not measured  README.md, docs/notes.md  (fp reads Python, TypeScript, Rust or Go code, not ignored)"
        ),
        "{mixed}"
    );
    // JSON carries the same list.
    let json = review(&["--staged", "--json"]);
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    let names: Vec<&str> = value["not_measured"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(names, ["README.md", "docs/notes.md"], "{json}");
    // A change that only touches files fp doesn't read says so once and is silent in a hook.
    git(&["commit", "-q", "-m", "mixed"]);
    std::fs::write(root.join("README.md"), "# notes\nmore again\n").unwrap();
    git(&["add", "README.md"]);
    let only = review(&["--staged"]);
    assert!(
        only.contains(
            "fp review: no code files fp reads changed\nnot measured  README.md  (fp reads Python, TypeScript, Rust or Go code, not ignored)\n"
        ),
        "{only}"
    );
    assert_eq!(review(&["--staged", "--hint"]), "");
}

#[test]
fn fp_review_prints_one_line_when_clean_and_findings_in_full() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-clean");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .current_dir(&root)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/a.rs"), "pub fn a() -> i32 {\n    2\n}\n").unwrap();
    std::fs::write(root.join("src/b.rs"), "pub fn b() -> i32 {\n    2\n}\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "base"]);
    let fp = env!("CARGO_BIN_EXE_fp");
    let review = |args: &[&str]| {
        let out = Command::new(fp)
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .current_dir(&root)
            .arg("review")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    // Two clean Rust files: the verdict and count on one line, no reference tier.
    std::fs::write(root.join("src/a.rs"), "pub fn a() -> i32 {\n    1\n}\n").unwrap();
    std::fs::write(root.join("src/b.rs"), "pub fn b() -> i32 {\n    1\n}\n").unwrap();
    git(&["add", "."]);
    let clean = review(&["--staged"]);
    assert_eq!(clean, "fp review: COMMIT AS IS  (2 code files changed)\n");
    // A finding is still reported in full.
    std::fs::write(
        root.join("src/a.rs"),
        "pub fn a() -> i32 {\n    1\n}\n\npub fn bad() {\n    let _ = std::fs::read(\"x\");\n}\n",
    )
    .unwrap();
    git(&["add", "."]);
    let found = review(&["--staged"]);
    assert!(found.lines().count() > 1, "{found}");
    assert!(found.contains("CONSIDER REFACTORING FIRST"), "{found}");
    assert!(found.contains("act on this"), "{found}");
    assert!(found.contains("discards an error"), "{found}");
}

/// `fp review --base` compares with the merge base, not the base branch's moving tip.
#[test]
fn fp_review_base_diffs_from_the_merge_base_not_the_base_tip() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-merge-base");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .current_dir(&root)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    // The fork point has a discarded error in a.py.
    std::fs::write(
        root.join("a.py"),
        "def g():\n    try:\n        return 1\n    except Exception:\n        pass\n",
    )
    .unwrap();
    git(&["add", "a.py"]);
    git(&["commit", "-q", "-m", "base"]);
    // The branch adds its own discarded error in branch.py.
    git(&["checkout", "-q", "-b", "branch"]);
    std::fs::write(
        root.join("branch.py"),
        "def h():\n    try:\n        return 2\n    except Exception:\n        pass\n",
    )
    .unwrap();
    git(&["add", "branch.py"]);
    git(&["commit", "-q", "-m", "branch change"]);
    // Meanwhile main fixes a.py. Diffing against main's tip would blame the branch for
    // putting the old error back.
    git(&["checkout", "-q", "main"]);
    std::fs::write(root.join("a.py"), "def g():\n    return 1\n").unwrap();
    git(&["add", "a.py"]);
    git(&["commit", "-q", "-m", "fix a"]);
    git(&["checkout", "-q", "branch"]);
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .current_dir(&root)
        .args(["review", "--base", "main"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("branch.py"), "{said}");
    assert!(said.contains("discards an error"), "{said}");
    assert!(!said.contains("a.py"), "{said}");
}

/// A clean change fp can vouch for keeps the pre-commit hint silent.
#[test]
fn a_clean_vouched_change_keeps_the_pre_commit_hint_silent() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-hint-clean");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .current_dir(&root)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    std::fs::write(root.join("a.rs"), "fn g() -> i32 {\n    1\n}\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "base"]);
    std::fs::write(root.join("a.rs"), "fn g() -> i32 {\n    2\n}\n").unwrap();
    git(&["add", "a.rs"]);
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .current_dir(&root)
        .args(["review", "--staged", "--hint"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");
}

/// Which purposes decide a verdict is configuration: with no deciding purpose, a rework
/// finding says what the code costs instead, and the verdict never moves.
#[test]
fn fp_review_advises_on_what_a_note_costs_when_its_purpose_doesnt_decide() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-cost");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .current_dir(&root)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    std::fs::write(root.join("footprint.toml"), "[decide]\npurposes = []\n").unwrap();
    std::fs::write(root.join("a.py"), "def g():\n    return 1\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "base"]);
    let fp = env!("CARGO_BIN_EXE_fp");
    let review = |args: &[&str]| {
        let out = Command::new(fp)
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .current_dir(&root)
            .arg("review")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    // The same change that decides by default (rework) now only advises.
    std::fs::write(
        root.join("a.py"),
        "def g():\n    return 2\n\n\ndef h():\n    try:\n        g()\n    except Exception:\n        pass\n",
    )
    .unwrap();
    git(&["add", "a.py"]);
    let said = review(&["--staged"]);
    assert!(said.contains("COMMIT AS IS"), "{said}");
    assert!(
        said.contains(
            "cost     changes here were redone more often (swallowed_errors +0.10, research)"
        ),
        "{said}"
    );
    // And with rework deciding again, the line is gone: it decides the verdict instead.
    std::fs::write(root.join("footprint.toml"), "").unwrap();
    let said = review(&["--staged"]);
    assert!(said.contains("CONSIDER REFACTORING FIRST"), "{said}");
    assert!(!said.contains("cost     "), "{said}");
}

/// A change only counts as observed once the window has passed, and a fix only counts if it
/// came within the window: the same repository gives different outcomes with a 30-day and a
/// 40-day window, and auto falls back to 60 days with too few fix pairs to read.
#[test]
fn fp_calibrate_leaves_recent_changes_out_and_counts_fixes_within_the_window() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("calibrate-window");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let git = |args: &[&str], day: i64| {
        let date = format!("@{}", 1_767_225_600 + day * 86_400);
        let out = Command::new("git")
            .current_dir(&root)
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    // Ten files to change (a change is measured at its parent, so it has to change files that
    // exist there), and one test file, changed twice on its own.
    let mut text: Vec<String> = (0..10)
        .map(|m| format!("def base{m}():\n    return {m}\n"))
        .collect();
    for (m, t) in text.iter().enumerate() {
        std::fs::write(root.join(format!("m{m}.py")), t).unwrap();
    }
    std::fs::write(
        root.join("test_only.py"),
        "def test_seed():\n    assert True\n",
    )
    .unwrap();
    git(&["init", "-q", "-b", "main"], 0);
    git(&["add", "."], 0);
    git(&["commit", "-q", "-m", "feat: the files"], 0);
    // 60 changes, one every two days (days 2..120); five fixes at days 40..72, each 38 days
    // after the change it blames (days 2, 10, 18, 26, 34); two test-only commits (days 1, 3).
    let fixes: Vec<(i64, usize)> = (0..5usize).map(|j| (40 + 8 * j as i64, 4 * j)).collect();
    let mut events: Vec<(i64, bool, usize)> = (0..60usize)
        .map(|i| (2 * (i as i64 + 1), false, i))
        .chain(fixes.iter().map(|&(day, i)| (day, true, i)))
        .chain([(1, false, 1000), (3, false, 1001)])
        .collect();
    events.sort_by_key(|&(day, fix, _)| (day, fix));
    for (day, is_fix, i) in events {
        let m = i % 10;
        if is_fix {
            text[m] = text[m].replace(
                &format!(
                    "def f{i}():\n    try:\n        g()\n    except Exception:\n        pass\n"
                ),
                &format!("def f{i}():\n    g()\n"),
            );
            std::fs::write(root.join(format!("m{m}.py")), &text[m]).unwrap();
            git(&["add", "."], day);
            git(
                &[
                    "commit",
                    "-q",
                    "-m",
                    &format!("fix: f{i} lets g's errors through"),
                ],
                day,
            );
        } else if i >= 1000 {
            std::fs::write(
                root.join("test_only.py"),
                format!(
                    "def test_seed():\n    assert True\n\n\ndef test_added{i}():\n    assert True\n"
                ),
            )
            .unwrap();
            git(&["add", "."], day);
            git(&["commit", "-q", "-m", &format!("test: f{i}")], day);
        } else {
            let body = if i % 4 == 0 {
                "    try:\n        g()\n    except Exception:\n        pass\n".to_owned()
            } else {
                format!("    return {i}\n")
            };
            text[m].push_str(&format!("\n\ndef f{i}():\n{body}"));
            std::fs::write(root.join(format!("m{m}.py")), &text[m]).unwrap();
            git(&["add", "."], day);
            git(&["commit", "-q", "-m", &format!("feat: f{i}")], day);
        }
    }
    let fp = env!("CARGO_BIN_EXE_fp");
    let calibrate = |args: &[&str]| {
        let out = Command::new(fp)
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .current_dir(&root)
            .arg("calibrate")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        let cal: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("footprint.calibration.json")).unwrap(),
        )
        .unwrap();
        (said, err, cal)
    };
    let measured = |cal: &serde_json::Value| -> u64 {
        cal["changes"].as_u64().unwrap()
            + cal["unobserved"].as_u64().unwrap()
            + cal["without_code"].as_u64().unwrap()
    };
    // A 30-day window: HEAD is at day 120, so only code changes made by day 90 are observed
    // (50 of 67 measured), two had no measured code file left and 15 code changes are too young;
    // the fixes at 38 days are too late to count.
    let (said, err, cal) = calibrate(&["--window", "30"]);
    assert!(
        err.contains("tracing removed or changed lines in fixes to earlier commits, fix 1/5"),
        "{err}"
    );
    assert_eq!(cal["without_code"], 2, "{cal}");
    assert_eq!(measured(&cal), 67, "{cal}");
    assert_eq!(cal["window_days"], 30.0, "{cal}");
    assert_eq!(cal["window"], "given", "{cal}");
    assert_eq!(cal["changes"], 50, "{cal}");
    assert_eq!(cal["unobserved"], 15, "{cal}");
    assert_eq!(cal["later_fixed"], 0, "{cal}");
    assert_eq!(cal["date_control"], false, "{cal}");
    assert_eq!(cal["fix_delays"]["count"], 5, "{cal}");
    assert_eq!(cal["fix_delays"]["median_days"], 38.0, "{cal}");
    let first = said.lines().next().unwrap();
    assert!(
        first.starts_with("67 changes measured, 50 used, from ")
            && first.ends_with("; 0 of them fixed later"),
        "{first}"
    );
    assert!(
        said.contains(
            "left out: 2 with no code file left to measure (only tests or files fp leaves out, or code moved to one of those)"
        ),
        "{said}"
    );
    assert!(
        said.contains(
            "left out: 15 younger than the window (too early to say whether they needed a fix)"
        ),
        "{said}"
    );
    assert!(
        err.contains("measuring the version before 0/2")
            && err.contains("measuring the version before 1/2"),
        "{err}"
    );
    assert!(said.contains("window 30.0 days (given)"), "{said}");
    assert!(
        said.contains("only 50 changes remain after the window"),
        "{said}"
    );
    // A 40-day window: the fixes at 38 days count, and the five changes they blame are fixed
    // later.
    let (_said, _err, cal) = calibrate(&["--window", "40"]);
    assert_eq!(cal["changes"], 45, "{cal}");
    assert_eq!(cal["unobserved"], 20, "{cal}");
    assert_eq!(cal["without_code"], 2, "{cal}");
    assert_eq!(measured(&cal), 67, "{cal}");
    assert_eq!(cal["later_fixed"], 5, "{cal}");
    // Auto with only five fix pairs falls back to 60 days and says so.
    let (said, _err, cal) = calibrate(&["--window", "auto"]);
    assert_eq!(cal["window_days"], 60.0, "{cal}");
    assert_eq!(cal["window"], "fallback", "{cal}");
    assert_eq!(cal["changes"], 33, "{cal}");
    assert_eq!(cal["without_code"], 2, "{cal}");
    assert_eq!(measured(&cal), 67, "{cal}");
    assert_eq!(cal["later_fixed"], 5, "{cal}");
    assert!(
        said.contains("fewer than 20 fix pairs: using a 60-day window"),
        "{said}"
    );
    // And the date control can still be held with a window.
    let (_said, _err, cal) = calibrate(&["--window", "30", "--date-control"]);
    assert_eq!(cal["date_control"], true, "{cal}");
}

#[test]
fn install_hooks_says_hooks_are_disabled_when_core_hooks_path_is_not_a_directory() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("hooks-disabled");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&root)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    git(&["init", "-q"]);
    // /dev/null is a non-directory: git looks for hooks there and finds none.
    git(&["config", "core.hooksPath", "/dev/null"]);
    let fp = env!("CARGO_BIN_EXE_fp");
    let install = Command::new(fp)
        .current_dir(&root)
        .arg("install-hooks")
        .output()
        .unwrap();
    assert_eq!(install.status.code(), Some(0));
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&install.stdout),
        String::from_utf8_lossy(&install.stderr)
    );
    assert!(
        said.contains("hooks are disabled by core.hooksPath"),
        "{said}"
    );
    assert!(said.contains("not a directory"), "{said}");
    assert!(!root.join(".git/hooks/pre-commit").exists());
    assert!(!root.join(".git/hooks/post-checkout").exists());
    // The setting stays as it was.
    assert_eq!(
        git(&["config", "--get", "core.hooksPath"]).trim_end(),
        "/dev/null"
    );
}

#[test]
fn the_pre_commit_hint_advises_and_never_changes_whether_a_commit_goes_through() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("hint");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let fp = env!("CARGO_BIN_EXE_fp");
    // The hook finds fp on PATH.
    let path = format!(
        "{}:{}",
        std::path::Path::new(fp).parent().unwrap().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let git = |args: &[&str]| {
        Command::new("git")
            .current_dir(&root)
            .env("PATH", &path)
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap()
    };
    assert!(git(&["init", "-q"]).status.success());
    // Its own hooks directory: a machine-wide core.hooksPath (as on CI) must not receive the
    // test's hook.
    assert!(
        git(&["config", "core.hooksPath", ".git/hooks"])
            .status
            .success()
    );
    std::fs::write(root.join("a.py"), "def g():\n    return 1\n").unwrap();
    git(&["add", "."]);
    assert!(git(&["commit", "-q", "-m", "base"]).status.success());
    let install = Command::new(fp)
        .current_dir(&root)
        .arg("install-hooks")
        .output()
        .unwrap();
    assert!(install.status.success());
    // Twice is the same as once.
    Command::new(fp)
        .current_dir(&root)
        .arg("install-hooks")
        .output()
        .unwrap();
    let hook = std::fs::read_to_string(root.join(".git/hooks/pre-commit")).unwrap();
    assert_eq!(
        hook.matches("fp review --staged --hint").count(),
        2,
        "{hook}"
    ); // the two branches of one section
    // A change that discards an error: the commit goes through, with advice.
    std::fs::write(
        root.join("a.py"),
        "def g():\n    try:\n        return 1\n    except Exception:\n        pass\n",
    )
    .unwrap();
    git(&["add", "a.py"]);
    let commit = git(&["commit", "-m", "swallow"]);
    assert!(commit.status.success());
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&commit.stdout),
        String::from_utf8_lossy(&commit.stderr)
    );
    assert!(said.contains("CONSIDER REFACTORING FIRST"), "{said}");
    // A failing check before the section still stops the commit.
    let check = "{ echo 'the check before fp refuses' >&2; false; }";
    runnable::executable(
        &root.join(".git/hooks/pre-commit"),
        hook.replacen("#!/bin/sh\n", &format!("#!/bin/sh\n{check}\n"), 1),
    );
    std::fs::write(root.join("a.py"), "def g():\n    return 3\n").unwrap();
    git(&["add", "a.py"]);
    let blocked = git(&["commit", "-q", "-m", "blocked"]);
    assert!(!blocked.status.success());
    // Refused by the hook's check, not because git couldn't run the hook.
    let said = String::from_utf8_lossy(&blocked.stderr);
    assert!(said.contains("the check before fp refuses"), "{said}");
}

#[test]
fn a_new_branch_for_an_issue_gets_the_plan_hint_once() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("pickup");
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(root.with_extension("wt"));
    std::fs::create_dir_all(root.join("src")).unwrap();
    let fp = env!("CARGO_BIN_EXE_fp");
    let path = format!(
        "{}:{}",
        std::path::Path::new(fp).parent().unwrap().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&root)
            .env("PATH", &path)
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "core.hooksPath", ".git/hooks"]);
    std::fs::write(root.join("src/a.py"), "def f():\n    return 1\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "feat: a (Part of fp-zz9.1)"]);
    let install = Command::new(fp)
        .current_dir(&root)
        .arg("install-hooks")
        .output()
        .unwrap();
    assert!(install.status.success());
    let first = git(&["checkout", "-b", "agent/fp-zz9.2-next"]);
    assert!(first.contains("fp: starting fp-zz9.2"), "{first}");
    assert!(first.contains("src/a.py (1)"), "{first}");
    git(&["checkout", "main"]);
    let again = git(&["checkout", "agent/fp-zz9.2-next"]);
    assert!(!again.contains("fp: starting"), "{again}");
    let other = git(&["checkout", "-b", "feature/x"]);
    assert!(!other.contains("fp: starting"), "{other}");
    // A worktree started on a new branch gets it too.
    let wt = root.with_extension("wt");
    let added = git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "agent/fp-zz9.3-more",
        wt.to_str().unwrap(),
    ]);
    assert!(added.contains("fp: starting fp-zz9.3"), "{added}");
}

#[test]
fn fp_calibrate_writes_a_calibration_that_plan_reads() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("calibrate");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&root)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "core.hooksPath", ".git/hooks"]);
    // Ten files to change (a change is measured at its parent, so it has to change files that
    // exist there).
    let mut text: Vec<String> = (0..10)
        .map(|m| format!("def base{m}():\n    return {m}\n"))
        .collect();
    for (m, t) in text.iter().enumerate() {
        std::fs::write(root.join(format!("m{m}.py")), t).unwrap();
    }
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "feat: the files"]);
    for i in 0..40 {
        // Every fourth change discards an error; a later fix rewrites those lines.
        let body = if i % 4 == 0 {
            "    try:\n        g()\n    except Exception:\n        pass\n".to_owned()
        } else {
            format!("    return {i}\n")
        };
        text[i % 10].push_str(&format!("\n\ndef f{i}():\n{body}"));
        std::fs::write(root.join(format!("m{}.py", i % 10)), &text[i % 10]).unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", &format!("feat: f{i}")]);
    }
    for i in (0..40).step_by(8) {
        let m = i % 10;
        text[m] = text[m].replace(
            &format!("def f{i}():\n    try:\n        g()\n    except Exception:\n        pass\n"),
            &format!("def f{i}():\n    g()\n"),
        );
        std::fs::write(root.join(format!("m{m}.py")), &text[m]).unwrap();
        git(&["add", "."]);
        git(&[
            "commit",
            "-q",
            "-m",
            &format!("fix: f{i} lets g's errors through"),
        ]);
    }
    let fp = env!("CARGO_BIN_EXE_fp");
    let out = Command::new(fp)
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .current_dir(&root)
        .arg("calibrate")
        // No window: this fixture's 45 commits share one timestamp, so its fix delays are zero
        // and the date control holds every change.
        .args(["--window", "none"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("swallowed_errors"), "{said}");
    assert!(said.contains("45 changes from "), "{said}");
    assert!(!said.contains("changes measured"), "{said}");
    assert!(!said.contains("left out:"), "{said}");
    let cal: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("footprint.calibration.json")).unwrap(),
    )
    .unwrap();
    assert!(cal["changes"].as_u64().unwrap() >= 30, "{cal}");
    assert!(cal["later_fixed"].as_u64().unwrap() >= 1, "{cal}");
    // fp plan reads it: --why shows this repository's number beside the research's.
    let plan = |args: &[&str]| {
        let out = Command::new(fp)
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .current_dir(&root)
            .arg("plan")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let fresh = plan(&["m4.py", "--why"]);
    assert!(!fresh.contains("calibration"), "{fresh}");
    // A calibration whose commit is gone from the history says so, once.
    let file = root.join("footprint.calibration.json");
    let text = std::fs::read_to_string(&file).unwrap();
    let head = cal["head"].as_str().unwrap();
    std::fs::write(&file, text.replace(head, &"0".repeat(40))).unwrap();
    let stale = plan(&["m4.py"]);
    assert_eq!(stale.matches("run fp calibrate").count(), 1, "{stale}");
}

#[test]
fn show_lists_the_20_most_complex_functions_and_all_on_request() {
    let dir = temp("show-top-functions");
    // f0 has no branches, f24 has the most.
    let code: String = (0..25)
        .map(|i| {
            let body: String = (0..i)
                .map(|j| format!("    if x == {j}:\n        return {j}\n"))
                .collect();
            format!("def f{i}(x):\n{body}    return x\n\n")
        })
        .collect();
    let file = dir.join("m.py");
    std::fs::write(&file, code).unwrap();
    let run = |extra: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_fp"))
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .args(["show", "--root"])
            .arg(&dir)
            .arg(&file)
            .args(extra)
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    };
    let rows = |text: &str| text.lines().filter(|l| l.contains("m.py:")).count();
    let text = run(&[]);
    assert_eq!(rows(&text), 20);
    assert!(text.contains("25 functions"), "{text}");
    assert!(text.contains("and 5 more functions (--all lists them)"));
    assert!(text.contains(" f24") && !text.contains(" f0\n"));
    let all = run(&["--all"]);
    assert_eq!(rows(&all), 25);
    assert!(!all.contains("more functions"));

    let json: serde_json::Value = serde_json::from_str(&run(&["--json"])).unwrap();
    assert_eq!(json["file"]["functions"].as_array().unwrap().len(), 20);
    assert_eq!(json["functions_omitted"], 5);
    let json: serde_json::Value = serde_json::from_str(&run(&["--json", "--all"])).unwrap();
    assert_eq!(json["file"]["functions"].as_array().unwrap().len(), 25);
    assert!(json.get("functions_omitted").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// What `fp --json` measures and leaves out under `arg`: file names, and names with reasons.
fn measured(arg: &std::path::Path, extra: &[&str]) -> (Vec<String>, Vec<(String, String)>) {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args(["--json", "--no-history", "--no-agents"])
        .args(extra)
        .arg(arg)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let name = |f: &serde_json::Value| {
        let path = std::path::Path::new(f["path"].as_str().unwrap());
        path.file_name().unwrap().to_string_lossy().into_owned()
    };
    let mut files: Vec<String> = v["files"].as_array().unwrap().iter().map(name).collect();
    let mut skipped: Vec<(String, String)> = v["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (name(f), f["reason"].as_str().unwrap().to_owned()))
        .collect();
    files.sort();
    skipped.sort();
    (files, skipped)
}

#[test]
fn a_header_saying_the_file_is_generated_leaves_it_out() {
    // (name, header, code). The first five say so in a comment before any code.
    let generated = [
        (
            "protocol.py",
            "#!/usr/bin/env python3\n# DO NOT EDIT THIS FILE!\n#\n# This file is generated from the specification.\n",
            "def f():\n    return 1\n",
        ),
        (
            "parser.py",
            "# This is a generated file! Please edit the source file and rebuild\n",
            "def f():\n    return 1\n",
        ),
        (
            "client.ts",
            "/*\n * Copyright 2026 Somebody\n *\n * This file was automatically generated.\n */\n",
            "export function f() {\n  return 1;\n}\n",
        ),
        (
            "tables.rs",
            "/* Auto-generated by build.rs */\n",
            "pub fn f() -> u8 {\n    1\n}\n",
        ),
        (
            "strings.go",
            "// Copyright 2026 Somebody\n\n// Generated by mkstrings.\n// Do not edit.\n",
            "package x\n\nfunc F() int {\n\treturn 1\n}\n",
        ),
    ];
    // Hand-written, though they talk about generated files.
    let written = [
        (
            "doc_lists_test.py",
            "#!/usr/bin/env python3\n\"\"\"Tests for doc_lists.py.\"\"\"\nimport os\n",
            "BEGIN = \"<!-- generated by doc_lists.py; don't edit here -->\"\n",
        ),
        (
            "generator.py",
            "# Writes the tables.\n",
            "HEADER = \"\"\"\n# This file is generated. Do not edit.\n\"\"\"\n",
        ),
        (
            "reader.py",
            "# Reads the generated file schema.json.\n# Do not edit the generated output.\n",
            "def f():\n    return 1\n",
        ),
        ("careful.py", "# Do not edit.\n", "def f():\n    return 1\n"),
        (
            "docstring.py",
            "\"\"\"\nThis file is generated.\n\"\"\"\n",
            "def f():\n    return 1\n",
        ),
    ];
    let root = temp("generated-headers");
    for (name, header, code) in generated.iter().chain(&written) {
        std::fs::write(root.join(name), format!("{header}{code}")).unwrap();
    }
    // The older one-line mark.
    std::fs::write(
        root.join("stringer.go"),
        "// Code generated by stringer. DO NOT EDIT.\npackage x\n",
    )
    .unwrap();
    let names = |list: &[(&str, &str, &str)]| -> Vec<String> {
        let mut names: Vec<String> = list.iter().map(|f| f.0.to_owned()).collect();
        names.sort();
        names
    };
    let says_so = |names: &[String]| -> Vec<(String, String)> {
        let reason = "generated: its header says so".to_owned();
        names.iter().map(|n| (n.clone(), reason.clone())).collect()
    };

    let mut left_out = names(&generated);
    left_out.push("stringer.go".to_owned());
    left_out.sort();
    // Its lines say it is machine-written, whatever its header says.
    let bundle = format!("var a={};\n", "x,".repeat(1500));
    std::fs::write(root.join("bundle.js"), bundle).unwrap();
    let too_long = (
        "bundle.js".to_owned(),
        "minified or generated: its lines are too long for a person to have written".to_owned(),
    );
    let with_bundle = |mut skipped: Vec<(String, String)>| {
        skipped.push(too_long.clone());
        skipped.sort();
        skipped
    };
    let (files, skipped) = measured(&root, &[]);
    assert_eq!(files, names(&written));
    assert_eq!(skipped, with_bundle(says_so(&left_out)));

    // The flag measures what a header says is generated.
    let mut all = names(&written);
    all.extend(left_out.iter().cloned());
    all.sort();
    let (files, skipped) = measured(&root, &["--include-vendored"]);
    assert_eq!(files, all);
    assert_eq!(skipped, vec![too_long.clone()]);

    // So does naming the file, by a header of either kind.
    for name in ["parser.py", "stringer.go"] {
        let (files, skipped) = measured(&root.join(name), &[]);
        assert_eq!((files, skipped), (vec![name.to_owned()], vec![]));
    }
    let (files, skipped) = measured(&root.join("bundle.js"), &["--include-vendored"]);
    assert_eq!((files, skipped), (vec![], vec![too_long.clone()]));

    // Named beside its own directory, before it or after it, it is measured once.
    let parser = root.join("parser.py");
    let mut with_parser = names(&written);
    with_parser.push("parser.py".to_owned());
    with_parser.sort();
    let mut others = left_out.clone();
    others.retain(|name| name != "parser.py");
    let dir: &std::path::Path = &root;
    for (first, last) in [(parser.as_path(), dir), (dir, parser.as_path())] {
        let (files, skipped) = measured(last, &[first.to_str().unwrap()]);
        assert_eq!(files, with_parser, "{first:?}");
        assert_eq!(skipped, with_bundle(says_so(&others)), "{first:?}");
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// A code file moved to a test path is left out because no code file is left to measure there,
/// not because the change touched no code at all.
#[test]
fn fp_calibrate_renaming_code_to_a_test_says_no_code_file_left_to_measure() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("calibrate-rename");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&root)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q", "-b", "main"]);
    let mut text = "def base0():\n    return 0\n".to_owned();
    std::fs::write(root.join("m0.py"), &text).unwrap();
    std::fs::write(root.join("m1.py"), "def moved():\n    return 1\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "feat: the files"]);
    for i in 0..30 {
        text.push_str(&format!("\n\ndef f{i}():\n    return {i}\n"));
        std::fs::write(root.join("m0.py"), &text).unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", &format!("feat: f{i}")]);
    }
    git(&["mv", "m1.py", "m1_test.py"]);
    git(&["commit", "-q", "-m", "test: move the code to a test path"]);
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .current_dir(&root)
        .args(["calibrate", "--window", "none", "--dry-run"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("31 changes measured, 30 used"), "{said}");
    assert!(
        said.contains(
            "left out: 1 with no code file left to measure (only tests or files fp leaves out, or code moved to one of those)"
        ),
        "{said}"
    );
}

fn advice_git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn python_history(name: &str, changes: usize) -> Temp {
    let root = temp(name);
    advice_git(&root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join("a.py"), "def g():\n    return 0\n").unwrap();
    advice_git(&root, &["add", "."]);
    advice_git(&root, &["commit", "-q", "-m", "base"]);
    for i in 1..=changes {
        std::fs::write(root.join("a.py"), format!("def g():\n    return {i}\n")).unwrap();
        advice_git(&root, &["add", "a.py"]);
        advice_git(&root, &["commit", "-q", "-m", &format!("change {i}")]);
    }
    root
}

fn fp_says(dir: &std::path::Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "fp {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn assert_impossible_advice(said: &str, history: usize) {
    assert!(said.contains("can't be calibrated for "), "{said}");
    let has = if history == 0 {
        "this clone's history has none".to_owned()
    } else {
        format!("this clone's history has at most {history}")
    };
    assert!(
        said.contains(&format!(
            "yet (fp calibrate needs at least {} changes with code, {has}): don't take a clean result here as an all-clear",
            footprint::calibrate::MIN_CHANGES
        )),
        "{said}"
    );
    assert!(
        !said.contains("run fp calibrate before trusting a clean result here"),
        "{said}"
    );
}

fn assert_old_advice(said: &str) {
    assert!(said.contains("isn't calibrated for "), "{said}");
    assert!(
        said.contains(": run fp calibrate before trusting a clean result here"),
        "{said}"
    );
    assert!(!said.contains("can't be calibrated for "), "{said}");
}

#[test]
fn unstudied_advice_says_calibration_is_impossible_yet_in_plan_and_review() {
    let root = python_history("advice-short", 1); // two commits: the root and one change
    let plan = fp_says(&root, &["plan", "--root", ".", "--no-history", "a.py"]);
    assert_impossible_advice(&plan, 1);
    std::fs::write(root.join("a.py"), "def g():\n    return 99\n").unwrap();
    advice_git(&root, &["add", "a.py"]);
    let review = fp_says(&root, &["review", "--staged", "--no-history"]);
    assert!(review.contains("not vouched for"), "{review}");
    assert_impossible_advice(&review, 1);
}

#[test]
fn unstudied_advice_switches_at_the_calibration_limit() {
    for (changes, old) in [(29, false), (30, true), (31, true)] {
        let root = python_history(&format!("advice-limit-{changes}"), changes);
        let said = fp_says(&root, &["plan", "--root", ".", "--no-history", "a.py"]);
        if old {
            assert_old_advice(&said);
        } else {
            assert_impossible_advice(&said, changes);
        }
    }
}

#[test]
fn unstudied_advice_counts_first_parent_changes_when_merges_make_total_larger() {
    let root = temp("advice-merges");
    advice_git(&root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join("a.py"), "def g():\n    return 0\n").unwrap();
    advice_git(&root, &["add", "."]);
    advice_git(&root, &["commit", "-q", "-m", "base"]);
    advice_git(&root, &["checkout", "-q", "-b", "side"]);
    for i in 1..=15 {
        std::fs::write(root.join("side.py"), format!("def s():\n    return {i}\n")).unwrap();
        advice_git(&root, &["add", "side.py"]);
        advice_git(&root, &["commit", "-q", "-m", &format!("side {i}")]);
    }
    advice_git(&root, &["checkout", "-q", "main"]);
    for i in 1..=20 {
        std::fs::write(root.join("a.py"), format!("def g():\n    return {i}\n")).unwrap();
        advice_git(&root, &["add", "a.py"]);
        advice_git(&root, &["commit", "-q", "-m", &format!("main {i}")]);
    }
    advice_git(
        &root,
        &["merge", "--no-ff", "-q", "side", "-m", "merge side"],
    );
    let total: usize = advice_git(&root, &["rev-list", "--count", "HEAD"])
        .parse()
        .unwrap();
    assert!(total > footprint::calibrate::MIN_CHANGES, "{total}");
    let said = fp_says(&root, &["plan", "--root", ".", "--no-history", "a.py"]);
    assert_impossible_advice(&said, 21);
}

#[test]
fn stored_calibration_silences_both_unstudied_texts() {
    let root = python_history("advice-stored", 1);
    let plan = fp_says(&root, &["plan", "--root", ".", "--no-history", "a.py"]);
    assert_impossible_advice(&plan, 1);
    std::fs::write(root.join("a.py"), "def g():\n    return 99\n").unwrap();
    advice_git(&root, &["add", "a.py"]);
    let review = fp_says(&root, &["review", "--staged", "--no-history"]);
    assert_impossible_advice(&review, 1);
    let head = advice_git(&root, &["rev-parse", "HEAD"]);
    let findings: Vec<serde_json::Value> = [
        "swallowed_errors",
        "config_gates",
        "paired_state",
        "external_io",
        "complex_function",
        "wide_change",
    ]
    .into_iter()
    .map(|kind| {
        serde_json::json!({
            "kind": kind,
            "metric": kind,
            "estimate": 0.0,
            "se": 0.1,
        })
    })
    .collect();
    let calibration = serde_json::json!({
        "fp": "0.1.0",
        "head": head,
        "from": "2026-01-01",
        "to": "2026-01-02",
        "changes": 30,
        "later_fixed": 1,
        "findings": findings,
    });
    std::fs::write(
        root.join("footprint.calibration.json"),
        serde_json::to_string_pretty(&calibration).unwrap(),
    )
    .unwrap();
    for said in [
        fp_says(&root, &["plan", "--root", ".", "--no-history", "a.py"]),
        fp_says(&root, &["review", "--staged", "--no-history"]),
    ] {
        assert!(!said.contains("can't be calibrated for "), "{said}");
        assert!(
            !said.contains("run fp calibrate before trusting a clean result here"),
            "{said}"
        );
    }
}

fn variance_source(ext: &str, decl: &str) -> String {
    let template = r#"export function before(a: number): number {
  if (a > 0) { return a + 1; }
  return 0;
}

export class Before {
  methodOne(a: number): number {
    try { return a + 1; } catch (e) {}
    return a;
  }
}

DECL

export function after(a: number): number {
  if (a === 1) return 1;
  if (a === 2) return 2;
  if (a === 3) return 3;
  if (a === 4) return 4;
  if (a === 5) return 5;
  if (a === 6) return 6;
  if (a === 7) return 7;
  if (a === 8) return 8;
  if (a === 9) return 9;
  if (a === 10) return 10;
  if (a === 11) return 11;
  return 0;
}

export function drops(a: number): number {
  try { a += 1; } catch (e) {}
  try { a += 2; } catch (e) {}
  try { a += 3; } catch (e) {}
  return a;
}

export class After {
  methodThree(y: number): number { if (y > 1) { return y; } return 0; }
  methodFour(y: number): number { try { return y + 1; } catch (e) {} return y; }
}
"#;
    let mut source = template.replace("DECL", decl);
    if ext == "tsx" {
        source.push_str("export function View() { return <div />; }\n");
    }
    source
}

#[test]
fn typescript_variance_modifiers_keep_functions_methods_and_findings() {
    let root = temp("variance");
    let fp = env!("CARGO_BIN_EXE_fp");
    let run = |file: &str| -> serde_json::Value {
        let out = Command::new(fp)
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .current_dir(&root)
            .args(["--json", "--no-history", "--no-agents", file])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "fp --json {file}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let accepted = [
        (
            "ts",
            "export interface Foo<out O = unknown> { x: O; }",
            "export interface Foo<O = unknown> { x: O; }",
        ),
        (
            "ts",
            "export interface Foo<in O = unknown> { x: O; }",
            "export interface Foo<O = unknown> { x: O; }",
        ),
        (
            "ts",
            "export interface Foo<in out O = unknown> { x: O; }",
            "export interface Foo<O = unknown> { x: O; }",
        ),
        (
            "ts",
            "export interface Foo<in    out    O = unknown> { x: O; }",
            "export interface Foo<O = unknown> { x: O; }",
        ),
        (
            "ts",
            "export interface Foo<out T extends U> { x: T; }",
            "export interface Foo<T extends U> { x: T; }",
        ),
        (
            "ts",
            "export interface Foo<in A, out B = X> { a: A; b: B; }",
            "export interface Foo<A, B = X> { a: A; b: B; }",
        ),
        (
            "ts",
            "export type Box<out T> = { value: T };",
            "export type Box<T> = { value: T };",
        ),
        (
            "ts",
            "export class Box<out T> { value?: T; get(): T | undefined { return this.value; } }",
            "export class Box<T> { value?: T; get(): T | undefined { return this.value; } }",
        ),
        (
            "ts",
            "export class Pair<in out T> { value?: T; }",
            "export class Pair<T> { value?: T; }",
        ),
        (
            "ts",
            "export abstract class Base<in T> { abstract get(): T; }",
            "export abstract class Base<T> { abstract get(): T; }",
        ),
        (
            "ts",
            "export type Fn = <out T>(x: T) => T;",
            "export type Fn = <T>(x: T) => T;",
        ),
        (
            "ts",
            "export interface Foo<const out T> { x: T; }",
            "export interface Foo<const T> { x: T; }",
        ),
        (
            "ts",
            "export interface Foo<\n  out\n  T = unknown\n> {\n  x: T;\n}",
            "export interface Foo<\n     \n  T = unknown\n> {\n  x: T;\n}",
        ),
        (
            "ts",
            "export interface Foo<\n  in\n  out\n  T = unknown\n> {\n  x: T;\n}",
            "export interface Foo<\n    \n     \n  T = unknown\n> {\n  x: T;\n}",
        ),
        (
            "ts",
            "export interface Zod<out O = unknown, out I = unknown> extends Base { value: O; }",
            "export interface Zod<O = unknown, I = unknown> extends Base { value: O; }",
        ),
        (
            "tsx",
            "export interface Props<out T> { value: T }",
            "export interface Props<T> { value: T }",
        ),
    ];
    for (i, (ext, with, without)) in accepted.into_iter().enumerate() {
        let file = format!("case{i}.{ext}");
        std::fs::write(root.join(&file), variance_source(ext, with)).unwrap();
        let got = run(&file);
        std::fs::write(root.join(&file), variance_source(ext, without)).unwrap();
        let control = run(&file);
        assert!(
            got["files"][0].get("parse_error").is_none(),
            "parse_error for {with}: {}",
            got["files"][0]
        );
        assert_eq!(
            got["files"][0]["functions"], control["files"][0]["functions"],
            "functions for {with}"
        );
        assert_eq!(
            got["files"][0].get("types"),
            control["files"][0].get("types"),
            "types for {with}"
        );
        assert_eq!(got["findings"], control["findings"], "findings for {with}");
        assert!(
            got["files"][0]["functions"]
                .as_array()
                .is_some_and(|fs| fs.iter().any(|f| f["name"] == "after")),
            "following function for {with}: {}",
            got["files"][0]["functions"]
        );
    }
}

#[test]
fn unvouched_sentence_says_the_parser_could_not_make_sense_in_every_language() {
    let root = temp("parser-wording");
    let cases = [
        ("bad.py", "def f():\n    return 1\n", "def f(:\n    pass\n"),
        ("bad.rs", "fn f() {}\n", "fn f( {\n}\n"),
        ("bad.go", "package p\n", "func f( {\n}\n"),
        (
            "bad.js",
            "export function f() { return 1; }\n",
            "export function f( {\n}\n",
        ),
        (
            "bad.tsx",
            "export function f(): number { return 1; }\n",
            "export function f( {\n}\n",
        ),
        (
            "bad.ts",
            "export function f(): number { return 1; }\n",
            "export function f( {\n}\n",
        ),
    ];
    for (file, _, broken) in cases {
        std::fs::write(root.join(file), broken).unwrap();
        let said = fp_says(&root, &["plan", "--root", ".", "--no-history", file]);
        assert!(
            said.contains(
                "  unvouched fp's parser couldn't make sense of the code at line 1: findings past it may be missing"
            ),
            "{file}: {said}"
        );
        assert!(!said.contains("a syntax error at line"), "{file}: {said}");
    }
    let review_root = temp("parser-wording-review");
    advice_git(&review_root, &["init", "-q"]);
    for (file, valid, _) in cases {
        std::fs::write(review_root.join(file), valid).unwrap();
    }
    advice_git(&review_root, &["add", "."]);
    advice_git(&review_root, &["commit", "-q", "-m", "base"]);
    for (file, _, broken) in cases {
        std::fs::write(review_root.join(file), broken).unwrap();
    }
    advice_git(&review_root, &["add", "."]);
    let review = fp_says(&review_root, &["review", "--staged", "--no-history"]);
    for (file, _, _) in cases {
        assert!(
            review.contains(&format!(
                "  {file}  fp's parser couldn't make sense of the code at line 1: fp's checks may miss what the change adds past it"
            )),
            "{file}: {review}"
        );
    }
    assert!(!review.contains("a syntax error at line"), "{review}");
}
