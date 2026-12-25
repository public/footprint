//! fp in a box with no database: the repository's published activity summary gives the agent
//! findings, with its age; without one fp's output is what it was (docs/data-loop.md, section 5).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use sha2::{Digest, Sha256};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fp-activity-read-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn git(repo: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

/// The forge the test repository's `origin` is on.
const FORGE: &str = "https://forge.example:20000";

struct Box {
    dir: PathBuf,
    repo: PathBuf,
}

impl Box {
    /// A repository named `demo` by its origin, with no database anywhere.
    fn new(name: &str) -> Box {
        let dir = temp(name);
        let repo = dir.join("work");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        git(&repo, &["init", "-q"]);
        git(
            &repo,
            &[
                "remote",
                "add",
                "origin",
                "https://forge.example:20000/git/demo.git",
            ],
        );
        std::fs::write(repo.join("src/a.rs"), "pub fn a() -> u32 {\n    1\n}\n").unwrap();
        std::fs::write(repo.join("src/b.rs"), "pub fn b() -> u32 {\n    2\n}\n").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-qm", "init"]);
        std::fs::create_dir_all(dir.join("xdg")).unwrap();
        Box { dir, repo }
    }

    /// The summary file's text, generated `age` days ago.
    fn summary(age: i64) -> String {
        let today = footprint::activity_fetch::days(&footprint::activity_fetch::today()).unwrap();
        let generated = date(today - age);
        format!(
            r#"{{"files":[{{"edited_in":1,"edits":1,"failed_checks":0,"failed_edits":0,"path":"src/a.rs","read_bytes":90000,"reads":4,"tasks":3}}],"format":"fp-activity","from":"2026-09-23","generated":"{generated}","head":"h","repo":"demo","sessions":2,"tasks":3,"to":"2026-12-21","truncated":false,"version":1}}"#
        )
    }

    /// A stand-in `mf` serving `fixture` as the package's newest version; `bad` corrupts the
    /// manifest's hash; `FP_MF_LOG` records each call.
    fn mf(&self, body: &str, bad: bool) -> PathBuf {
        let fix = self.dir.join("fixture");
        std::fs::create_dir_all(&fix).unwrap();
        std::fs::write(fix.join("activity.json"), body).unwrap();
        let sha = if bad {
            "0".repeat(64)
        } else {
            Sha256::digest(body.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        };
        std::fs::write(
            fix.join("activity.manifest.json"),
            format!(r#"{{"package":"fp-activity-demo","format":"fp-activity","bytes":{},"sha256":"{sha}"}}"#, body.len()),
        )
        .unwrap();
        let script = format!(
            r#"#!/bin/sh
echo "$@" >> "{log}"
printf '[%s]\n' "$MF_URL" >> "{log}.url"
[ "$1" = --json ] && {{ echo '[{{"version":"2026-12-22","pinned":false}}]'; exit 0; }}
# package download PKG VERSION FILE -o OUT
[ "$2" = download ] && {{ cp "{fix}/$5" "$7"; exit 0; }}
exit 1
"#,
            log = self.dir.join("mf.log").display(),
            fix = fix.display()
        );
        let path = self.dir.join("mf");
        std::fs::write(&path, script).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn calls(&self) -> usize {
        std::fs::read_to_string(self.dir.join("mf.log")).map_or(0, |t| t.lines().count())
    }

    fn fp(&self, mf: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_fp"))
            .env("XDG_DATA_HOME", self.dir.join("xdg"))
            .env("XDG_CACHE_HOME", self.dir.join("cache"))
            .env("FP_MF", mf)
            .env("MF_URL", FORGE)
            .env_remove("FP_ACTIVITY")
            .current_dir(&self.repo)
            .args(args)
            .output()
            .unwrap()
    }
}

fn date(days: i64) -> String {
    // The inverse of `days`, for tests only.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
}

fn json(o: &Output) -> Value {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

fn text(o: &Output) -> String {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn a_summary_gives_the_agent_findings_with_its_age_in_the_overview_plan_and_show() {
    let b = Box::new("with");
    let mf = b.mf(&Box::summary(1), false);
    let mf = mf.to_str().unwrap();

    let v = json(&b.fp(mf, &["--json"]));
    let read = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["kind"] == "read_heavy" && f["path"] == "src/a.rs")
        .unwrap_or_else(|| panic!("no read_heavy: {}", v["findings"]));
    assert_eq!(
        (read["source"].as_str(), read["evidence"]["reads"].as_u64()),
        (Some("agents"), Some(4))
    );
    assert_eq!(v["measured"]["agent_summary"]["age_days"], 1);
    assert_eq!(v["measured"]["agent_summary"]["to"], "2026-12-21");

    let overview = text(&b.fp(mf, &[]));
    assert!(
        overview.contains("from the activity summary of")
            && overview.contains("1 day old, 2026-09-23 to 2026-12-21"),
        "{overview}"
    );
    let plan = text(&b.fp(mf, &["plan", "src/a.rs"]));
    assert!(
        plan.contains("agents    from the activity summary of"),
        "{plan}"
    );
    let show = text(&b.fp(mf, &["show", "src/a.rs"]));
    assert!(
        show.contains("agents    from the activity summary of") && show.contains("read"),
        "{show}"
    );

    // It was fetched once and cached for a day: later runs ask mf nothing.
    let calls = b.calls();
    assert_eq!(calls, 3, "list, manifest, summary: {calls}");
}

#[test]
fn without_a_summary_the_output_is_what_it_was() {
    let b = Box::new("without");
    let baseline = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_fp"))
            .env("XDG_DATA_HOME", b.dir.join("xdg"))
            .env("XDG_CACHE_HOME", b.dir.join("cache"))
            .env("FP_ACTIVITY", "off")
            .current_dir(&b.repo)
            .args(args)
            .output()
            .unwrap();
        text(&o)
    };
    let (overview, plan, show) = (
        baseline(&[]),
        baseline(&["plan", "src/a.rs"]),
        baseline(&["show", "src/a.rs"]),
    );
    assert!(
        !overview.contains("activity summary")
            && !plan.contains("agents    ")
            && !show.contains("agents    ")
    );

    // No mf at all, mf failing, a hash that doesn't match, a stale summary, a newer version, and
    // all as without.
    let failing = b.dir.join("failing");
    std::fs::write(&failing, "#!/bin/sh\nexit 1\n").unwrap();
    let cases: Vec<(&str, String)> = vec![
        ("/nonexistent/mf", String::new()),
        ("failing", String::new()),
        ("bad hash", Box::summary(1)),
        ("stale", Box::summary(9)),
        (
            "newer",
            Box::summary(1).replace("\"version\":1", "\"version\":2"),
        ),
    ];
    for (what, body) in cases {
        let cache = b.dir.join("cache");
        let _ = std::fs::remove_dir_all(&cache);
        let mf = match what {
            "/nonexistent/mf" => what.to_owned(),
            "failing" => {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&failing, std::fs::Permissions::from_mode(0o755)).unwrap();
                failing.to_str().unwrap().to_owned()
            }
            _ => b.mf(&body, what == "bad hash").to_str().unwrap().to_owned(),
        };
        let started = std::time::Instant::now();
        assert_eq!(text(&b.fp(&mf, &[])), overview, "{what}");
        assert_eq!(text(&b.fp(&mf, &["plan", "src/a.rs"])), plan, "{what}");
        assert_eq!(text(&b.fp(&mf, &["show", "src/a.rs"])), show, "{what}");
        assert!(started.elapsed().as_secs() < 30, "{what} was slow");
    }
}

#[test]
fn a_cached_summary_is_used_without_mf_and_a_failure_is_not_retried_at_once() {
    let b = Box::new("cache");
    let mf = b.mf(&Box::summary(2), false);
    assert_eq!(
        json(&b.fp(mf.to_str().unwrap(), &["--json"]))["measured"]["agent_summary"]["age_days"],
        2
    );
    // Later: the cache answers, mf is gone.
    let v = json(&b.fp("/nonexistent/mf", &["--json"]));
    assert_eq!(v["measured"]["agent_summary"]["age_days"], 2);

    // A forge that fails once is left alone for a while: one call, not one per run.
    let c = Box::new("failed-once");
    let failing = c.mf(&Box::summary(1), true);
    for _ in 0..3 {
        text(&c.fp(failing.to_str().unwrap(), &[]));
    }
    assert!(c.calls() <= 3, "{}", c.calls());
}

impl Box {
    /// The fake `mf` as the only setting: it is first on PATH, `FP_MF` unset, and `MF_URL` as
    /// given (`None`: unset). Returns the exit code, standard output and standard error.
    fn on_path(&self, mf_url: Option<&str>, args: &[&str]) -> Ran {
        let path = std::env::join_paths(std::iter::once(self.dir.clone()).chain(
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
        ))
        .unwrap();
        let mut c = Command::new(env!("CARGO_BIN_EXE_fp"));
        c.env("XDG_DATA_HOME", self.dir.join("xdg"))
            .env("XDG_CACHE_HOME", self.dir.join("cache"))
            .env("PATH", path)
            .env_remove("FP_MF")
            .env_remove("FP_ACTIVITY")
            .env_remove("MF_URL")
            .current_dir(&self.repo)
            .args(args);
        if let Some(url) = mf_url {
            c.env("MF_URL", url);
        }
        ran(c.output().unwrap())
    }

    /// The same command with the summary switched off: what fp says when there is none.
    fn off(&self, args: &[&str]) -> Ran {
        ran(Command::new(env!("CARGO_BIN_EXE_fp"))
            .env("XDG_DATA_HOME", self.dir.join("xdg"))
            .env("XDG_CACHE_HOME", self.dir.join("cache"))
            .env("FP_ACTIVITY", "off")
            .current_dir(&self.repo)
            .args(args)
            .output()
            .unwrap())
    }

    fn clear_cache(&self) {
        let _ = std::fs::remove_dir_all(self.dir.join("cache"));
    }
}

type Ran = (Option<i32>, String, String);

fn ran(o: Output) -> Ran {
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    (o.status.code(), text(&o.stdout), text(&o.stderr))
}

/// What fp says about an `origin` that isn't on `MF_URL`; both as printed.
fn left_out(origin: &str, forge: &str) -> String {
    format!("fp: activity summary left out: origin {origin} isn't on MF_URL {forge} (/git/NAME)\n")
}

/// One command of each kind that reads the summary.
const COMMANDS: [&[&str]; 8] = [
    &[],
    &["plan", "src/a.rs"],
    &["review"],
    &["review", "--staged", "--hint"],
    &["show", "src/a.rs"],
    &["couple", "one", "two"],
    &["check", "--findings", "all"],
    &["--json"],
];

#[test]
fn mf_is_started_only_where_the_forge_is_set_up() {
    let b = Box::new("setup");
    b.mf(&Box::summary(1), false);
    // Two branches for couple, and a staged change for the commit hook's review.
    git(&b.repo, &["branch", "one"]);
    git(&b.repo, &["branch", "two"]);
    std::fs::write(b.repo.join("src/a.rs"), "pub fn a() -> u32 {\n    3\n}\n").unwrap();
    git(&b.repo, &["add", "-A"]);

    let mut wrong = Vec::new();
    for args in COMMANDS {
        let off = b.off(args);
        assert!(matches!(off.0, Some(0 | 1)), "{args:?}: {off:?}");

        b.clear_cache();
        let before = b.calls();
        let got = b.on_path(None, args);
        if b.calls() != before {
            wrong.push(format!("{args:?}: mf was started without MF_URL"));
        }
        if got != off {
            wrong.push(format!("{args:?}: output differs from FP_ACTIVITY=off"));
        }

        // The same command does ask once the forge is set up, so the count above means something.
        b.clear_cache();
        let before = b.calls();
        b.on_path(Some(FORGE), args);
        assert_eq!(b.calls() - before, 3, "{args:?}: list, manifest, summary");
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn another_forge_an_empty_setting_or_no_origin_starts_no_mf() {
    let b = Box::new("elsewhere");
    b.mf(&Box::summary(1), false);
    let ok = format!("{FORGE}/git/demo.git");
    let off = b.off(&[]);
    // MF_URL, origin, and origin as the line on stderr shows it (`None`: no line).
    let shown_as_is = |url: &'static str, origin: &'static str| (url, origin, Some(origin));
    let cases = [
        (
            "https://other.example:20000",
            ok.as_str(),
            Some(ok.as_str()),
        ),
        ("", ok.as_str(), None),
        shown_as_is(FORGE, "https://forge.example:20001/git/demo.git"),
        shown_as_is(FORGE, "https://forge.example:200000/git/demo.git"),
        shown_as_is(FORGE, "https://forge.example/git/demo.git"),
        shown_as_is(FORGE, "https://forge.example.evil:20000/git/demo.git"),
        shown_as_is(FORGE, "https://forge.example:20000/git/a/demo.git"),
        (
            FORGE,
            "git@forge.example:git/demo.git",
            Some("forge.example:git/demo.git"),
        ),
    ];
    let mut wrong = Vec::new();
    for (url, origin, shown) in cases {
        git(&b.repo, &["remote", "set-url", "origin", origin]);
        b.clear_cache();
        let got = b.on_path(Some(url), &[]);
        let line = shown.map_or_else(String::new, |o| left_out(o, url));
        if b.calls() != 0 {
            wrong.push(format!("mf was started: MF_URL={url:?} origin={origin}"));
            std::fs::remove_file(b.dir.join("mf.log")).unwrap();
        }
        if (got.0, &got.1, &got.2) != (off.0, &off.1, &(off.2.clone() + &line)) {
            wrong.push(format!(
                "MF_URL={url:?} origin={origin}: wanted {line:?}, got {:?}",
                got.2
            ));
        }
    }
    // On the forge but for the user name: that is what the line says, and it shows neither.
    git(
        &b.repo,
        &[
            "remote",
            "set-url",
            "origin",
            "https://bob:s3cret@forge.example:20000/git/demo.git",
        ],
    );
    b.clear_cache();
    let got = b.on_path(Some(FORGE), &[]);
    let line = "fp: activity summary left out: origin's URL holds a user name (expected MF_URL/git/NAME without one)\n";
    assert!(
        !got.2.contains("bob") && !got.2.contains("s3cret"),
        "{}",
        got.2
    );
    if b.calls() != 0 || (got.0, &got.1, &got.2) != (off.0, &off.1, &(off.2.clone() + line)) {
        wrong.push(format!("userinfo: {:?}", got.2));
    }
    git(&b.repo, &["remote", "remove", "origin"]);
    b.clear_cache();
    let got = b.on_path(Some(FORGE), &[]);
    if b.calls() != 0 || got != b.off(&[]) {
        wrong.push(format!("no origin: {:?}", got.2));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_line_about_another_forge_is_printed_once_and_only_when_it_is_the_reason() {
    let b = Box::new("line");
    b.mf(&Box::summary(1), false);
    git(&b.repo, &["branch", "one"]);
    git(&b.repo, &["branch", "two"]);
    std::fs::write(b.repo.join("src/a.rs"), "pub fn a() -> u32 {\n    3\n}\n").unwrap();
    git(&b.repo, &["add", "-A"]);
    let other = "https://other.example:20000";
    let line = left_out("https://forge.example:20000/git/demo.git", other);
    let mut wrong = Vec::new();
    for args in COMMANDS {
        let off = b.off(args);
        let got = b.on_path(Some(other), args);
        if (got.0, &got.1, &got.2) != (off.0, &off.1, &(off.2.clone() + &line)) {
            wrong.push(format!("{args:?}: {:?}", got.2));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    // Left out for another reason: nothing to say.
    let no_agents = b.on_path(Some(other), &["--no-agents"]);
    assert_eq!(no_agents, b.off(&["--no-agents"]));
    assert!(!no_agents.2.contains("activity summary"), "{}", no_agents.2);
    let off = b.off(&[]);
    assert!(!off.2.contains("activity summary"), "{}", off.2);
    let switched_off = ran(Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", b.dir.join("xdg"))
        .env("XDG_CACHE_HOME", b.dir.join("cache"))
        .env("MF_URL", other)
        .env("FP_ACTIVITY", "off")
        .current_dir(&b.repo)
        .output()
        .unwrap());
    assert_eq!(switched_off, off);
    // A local database wins over the summary.
    std::fs::create_dir_all(b.dir.join("xdg/footprint")).unwrap();
    drop(
        footprint::db::open(
            &b.dir.join("xdg/footprint/footprint.db"),
            Default::default(),
        )
        .unwrap(),
    );
    let with_db = b.on_path(Some(other), &[]);
    assert!(!with_db.2.contains("activity summary"), "{}", with_db.2);
    assert_eq!(b.calls(), 0);
}

#[test]
fn a_cached_summary_is_not_read_without_the_setting_and_is_kept() {
    let b = Box::new("cached-unset");
    b.mf(&Box::summary(1), false);
    let (_, with, _) = b.on_path(Some(FORGE), &[]);
    assert!(with.contains("from the activity summary of"), "{with}");
    let file = b.dir.join("cache/footprint/activity-demo.json");
    assert!(file.is_file());

    let without = b.on_path(None, &[]);
    assert_eq!(without, b.off(&[]));
    assert!(!without.1.contains("activity summary"), "{}", without.1);
    assert!(file.is_file(), "the cache is left alone");
}

#[test]
fn a_user_name_in_mf_url_is_named_as_the_reason_and_not_printed() {
    let b = Box::new("forge-user");
    b.mf(&Box::summary(1), false);
    let off = b.off(&[]);
    let with_user = "https://bob:s3cret@forge.example:20000";
    let mut wrong = Vec::new();
    for (origin, why) in [
        (
            "https://forge.example:20000/git/demo.git",
            "MF_URL holds a user name (set it without one)",
        ),
        (
            "https://bob:s3cret@forge.example:20000/git/demo.git",
            "origin's URL and MF_URL hold a user name (expected both without one)",
        ),
    ] {
        git(&b.repo, &["remote", "set-url", "origin", origin]);
        let got = b.on_path(Some(with_user), &[]);
        let line = format!("fp: activity summary left out: {why}\n");
        assert!(
            !got.2.contains("bob") && !got.2.contains("s3cret"),
            "{}",
            got.2
        );
        if (got.0, &got.1, &got.2) != (off.0, &off.1, &(off.2.clone() + &line)) {
            wrong.push(format!("{origin}: {:?}", got.2));
        }
    }
    assert_eq!(b.calls(), 0);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn white_space_around_mf_url_is_dropped_for_fp_and_for_mf() {
    let b = Box::new("space");
    b.mf(&Box::summary(1), false);
    let got = b.on_path(Some(&format!(" {FORGE}\n")), &[]);
    assert!(got.1.contains("from the activity summary of"), "{got:?}");
    let seen = std::fs::read_to_string(b.dir.join("mf.log.url")).unwrap();
    assert_eq!(seen, format!("[{FORGE}]\n").repeat(3));
    // Nothing but white space is no setting.
    b.clear_cache();
    assert_eq!(b.on_path(Some(" \n"), &[]), b.off(&[]));
    assert_eq!(b.calls(), 3);
}
