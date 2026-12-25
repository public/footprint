//! Reading the published activity summary in a box with no database (docs/data-loop.md,
//! section 5): the repository's own package `fp-activity-NAME`, fetched with `mf`, cached for a
//! day, and used only while it is at most a week old. Every failure is silent and quick: fp
//! runs inside hooks, so a missing `mf`, a 403, a bad hash or a slow forge changes nothing.
//!
//! fp is not only run in our boxes, and `mf` is also other programs' name, so it is started only
//! where the forge is set up: `MF_URL` is set and `origin` is a repository on it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::activity::{FORMAT, VERSION};
use crate::db::{FileActivity, RepoActivity};

/// A cached summary is used without fetching for this long.
const FRESH: Duration = Duration::from_secs(24 * 3600);
/// After a failed fetch, don't try again for this long.
const RETRY: Duration = Duration::from_secs(600);
/// The whole fetch gets this long.
const BUDGET: Duration = Duration::from_secs(5);
/// A summary older than this many days is not used.
pub const STALE_DAYS: i64 = 7;

/// Which summary was read: its dates and age.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SummaryInfo {
    pub generated: String,
    pub from: String,
    pub to: String,
    pub age_days: i64,
}

impl SummaryInfo {
    /// `from the activity summary of 2026-12-22 (1 day old, 2026-09-23 to 2026-12-21)`.
    pub fn text(&self) -> String {
        let n = self.age_days;
        format!(
            "from the activity summary of {} ({n} day{} old, {} to {})",
            self.generated,
            if n == 1 { "" } else { "s" },
            self.from,
            self.to
        )
    }
}

/// Days since 1970-01-01 of a `YYYY-MM-DD` date.
pub fn days(date: &str) -> Option<i64> {
    let mut p = date.split('-');
    let (y, m, d): (i64, i64, i64) = (
        p.next()?.parse().ok()?,
        p.next()?.parse().ok()?,
        p.next()?.parse().ok()?,
    );
    if p.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// Today's date, UTC, `YYYY-MM-DD`.
pub fn today() -> String {
    let secs = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The summary for the repository at `root`, if there is one to use: not switched off
/// (`FP_ACTIVITY=off`), `MF_URL` is set and the repository's `origin` is on that forge, and a
/// cached or fetched file is at most `STALE_DAYS` old. Without `MF_URL` or an `origin` nothing
/// is said; an `origin` elsewhere gets one line on stderr, so the summary isn't lost silently.
pub fn load(root: &Path) -> Option<(RepoActivity, SummaryInfo)> {
    if std::env::var("FP_ACTIVITY").is_ok_and(|v| v == "off") {
        return None;
    }
    let forge = forge_url()?;
    let origin = origin_url(root)?;
    let Some(name) = name_on_forge(&origin, &forge) else {
        crate::sanitize::eprintln(format_args!(
            "fp: activity summary left out: {}",
            why_left_out(&origin, &forge)
        ));
        return None;
    };
    let dir = cache_dir()?;
    let file = dir.join(format!("activity-{name}.json"));
    let fresh = age(&file).is_some_and(|a| a < FRESH);
    if !fresh && !recently_failed(&dir, &name) {
        std::fs::create_dir_all(&dir).ok()?;
        if fetch(root, &name, &file).is_none() {
            mark_failed(&dir, &name);
        }
    }
    parse(&std::fs::read_to_string(&file).ok()?, &today())
}

/// Read a summary file's text, as of `today`.
pub fn parse(text: &str, today: &str) -> Option<(RepoActivity, SummaryInfo)> {
    let v: Value = serde_json::from_str(text).ok()?;
    if v["format"] != FORMAT || v["version"].as_u64()? > u64::from(VERSION) {
        return None;
    }
    let date = |k: &str| v[k].as_str().map(str::to_owned);
    let info = SummaryInfo {
        generated: date("generated")?,
        from: date("from")?,
        to: date("to")?,
        age_days: days(today)? - days(&date("generated")?)?,
    };
    if !(0..=STALE_DAYS).contains(&info.age_days) {
        return None;
    }
    let n = |f: &Value, k: &str| f[k].as_u64().unwrap_or(0);
    let mut out = RepoActivity {
        sessions: v["sessions"].as_u64().unwrap_or(0),
        tasks: v["tasks"].as_u64().unwrap_or(0),
        summary: Some(info.clone()),
        ..RepoActivity::default()
    };
    for f in v["files"].as_array()? {
        out.files.insert(
            f["path"].as_str()?.to_owned(),
            FileActivity {
                reads: n(f, "reads"),
                read_bytes: n(f, "read_bytes"),
                edited_in: n(f, "edited_in"),
                tasks: n(f, "tasks"),
            },
        );
    }
    Some((out, info))
}

/// Best effort, and nothing to say when it fails: remember that a fetch failed.
fn mark_failed(dir: &Path, name: &str) -> Option<()> {
    std::fs::write(dir.join(format!("activity-{name}.failed")), "").ok()
}

/// Best effort: stop a child that ran out of time.
fn reap(child: &mut std::process::Child) -> Option<()> {
    child.kill().ok()?;
    child.wait().ok().map(|_| ())
}

/// Best effort: clear scratch files.
fn remove(dir: &Path) -> Option<()> {
    std::fs::remove_dir_all(dir).ok()
}

fn age(path: &Path) -> Option<Duration> {
    SystemTime::now()
        .duration_since(std::fs::metadata(path).ok()?.modified().ok()?)
        .ok()
}

fn recently_failed(dir: &Path, name: &str) -> bool {
    age(&dir.join(format!("activity-{name}.failed"))).is_some_and(|a| a < RETRY)
}

fn cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("footprint"))
}

/// `origin`'s URL as the repository's configuration has it, if there is one.
fn origin_url(root: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["config", "--get", "remote.origin.url"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let url = String::from_utf8(out.stdout).ok()?;
    Some(url.trim().to_owned()).filter(|u| !u.is_empty())
}

/// `MF_URL` without the white space around it; `None` when that leaves nothing.
fn forge_url() -> Option<String> {
    let url = std::env::var("MF_URL").ok()?;
    Some(url.trim().to_owned()).filter(|u| !u.is_empty())
}

/// NAME, when `origin` is `FORGE/git/NAME` (`.git` and a trailing `/` optional): the same scheme
/// and host in any case, the same port as written, the same path, and no user name or password.
fn name_on_forge(origin: &str, forge: &str) -> Option<String> {
    let (scheme, rest) = origin.split_once("://")?;
    let (forge_scheme, forge_rest) = forge.split_once("://")?;
    let (host, path) = rest.split_once('/')?;
    let (forge_host, forge_path) = forge_rest.split_once('/').unwrap_or((forge_rest, ""));
    if !scheme.eq_ignore_ascii_case(forge_scheme)
        || !host.eq_ignore_ascii_case(forge_host)
        || host.contains('@')
    {
        return None;
    }
    let forge_path = forge_path.strip_suffix('/').unwrap_or(forge_path);
    let path = if forge_path.is_empty() {
        path
    } else {
        path.strip_prefix(forge_path)?.strip_prefix('/')?
    };
    let last = path.strip_prefix("git/")?;
    let last = last.strip_suffix('/').unwrap_or(last);
    let name = last.strip_suffix(".git").unwrap_or(last);
    (!name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)))
    .then(|| name.to_owned())
}

/// Why `origin`, which `name_on_forge` refused, has no summary. When a user name in either URL
/// is all that is in the way, say so: the two URLs printed without it would look the same.
fn why_left_out(origin: &str, forge: &str) -> String {
    let (bare_origin, bare_forge) = (without_user_name(origin), without_user_name(forge));
    let only_a_user_name = name_on_forge(
        bare_origin.as_deref().unwrap_or(origin),
        bare_forge.as_deref().unwrap_or(forge),
    )
    .is_some();
    match (only_a_user_name, bare_origin, bare_forge) {
        (true, Some(_), None) => {
            "origin's URL holds a user name (expected MF_URL/git/NAME without one)".to_owned()
        }
        (true, None, Some(_)) => "MF_URL holds a user name (set it without one)".to_owned(),
        (true, Some(_), Some(_)) => {
            "origin's URL and MF_URL hold a user name (expected both without one)".to_owned()
        }
        _ => format!(
            "origin {} isn't on MF_URL {} (/git/NAME)",
            without_secrets(origin),
            without_secrets(forge)
        ),
    }
}

/// `url` without the user name (and password) before its host, if it has one.
fn without_user_name(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let (_, host) = authority.rsplit_once('@')?;
    Some(format!("{scheme}://{host}{path}"))
}

/// A URL fit to print: without what may hold a token (user name, password, query, fragment).
/// Everything up to the last `@` goes, so a `/` or `@` inside a password doesn't leak it. A `?`
/// or `#` before that `@` may open a query or fragment that holds it, or be part of a password:
/// which can't be told, so then only the scheme is printed.
fn without_secrets(url: &str) -> String {
    let is_scheme = |s: &str| {
        s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    };
    let (scheme, rest) = match url.find("://") {
        Some(i) if is_scheme(&url[..i]) => url.split_at(i + "://".len()),
        _ => ("", url),
    };
    let rest = match rest.rsplit_once('@') {
        Some((before, _)) if before.contains(['?', '#']) => "...",
        found => {
            let after = found.map_or(rest, |(_, after)| after);
            after.split(['?', '#']).next().unwrap_or_default()
        }
    };
    format!("{scheme}{rest}")
}

/// Run `mf` in `root` with the time left; its standard output, if it succeeded.
fn mf(root: &Path, args: &[&str], deadline: Instant) -> Option<Vec<u8>> {
    let program = std::env::var("FP_MF").unwrap_or_else(|_| "mf".into());
    let mut command = Command::new(program);
    // mf gets the URL that was checked: it can't read one with white space after it.
    if let Some(forge) = forge_url() {
        command.env("MF_URL", forge);
    }
    let mut child = command
        .args(args)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        std::io::Read::read_to_end(&mut stdout, &mut buf).map(|_| buf)
    });
    loop {
        match child.try_wait().ok()? {
            Some(status) if status.success() => return reader.join().ok()?.ok(),
            Some(_) => return None,
            None if Instant::now() >= deadline => {
                reap(&mut child);
                return None;
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Download the newest version of `fp-activity-NAME` into `file`, checked against its manifest.
fn fetch(root: &Path, name: &str, file: &Path) -> Option<()> {
    let deadline = Instant::now() + BUDGET;
    let package = format!("fp-activity-{name}");
    let list = mf(root, &["--json", "package", "list", &package], deadline)?;
    let versions: Value = serde_json::from_slice(&list).ok()?;
    let version = versions.as_array()?.first()?["version"]
        .as_str()?
        .to_owned();
    let tmp = file.with_extension("download");
    std::fs::create_dir_all(&tmp).ok()?;
    let get = |what: &str| -> Option<Vec<u8>> {
        let to = tmp.join(what);
        mf(
            root,
            &[
                "package",
                "download",
                &package,
                &version,
                what,
                "-o",
                to.to_str()?,
            ],
            deadline,
        )?;
        std::fs::read(to).ok()
    };
    let result = (|| {
        let manifest: Value = serde_json::from_slice(&get("activity.manifest.json")?).ok()?;
        let body = get("activity.json")?;
        let ok = manifest["sha256"] == hex(&body).as_str()
            && manifest["bytes"].as_u64() == Some(body.len() as u64)
            && manifest["format"] == FORMAT;
        ok.then(|| std::fs::write(file.with_extension("new"), &body).ok())??;
        std::fs::rename(file.with_extension("new"), file).ok()
    })();
    remove(&tmp);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_round_trip_and_ages_count_days() {
        assert_eq!(days("1970-01-01"), Some(0));
        assert_eq!(days("2026-12-22").unwrap() - days("2026-12-21").unwrap(), 1);
        assert_eq!(days("2027-01-01").unwrap() - days("2026-12-31").unwrap(), 1);
        assert_eq!(days("nope"), None);
        let t = today();
        assert_eq!(t.len(), 10);
        assert_eq!(
            days(&t).map(|d| d >= days("2026-12-22").unwrap()),
            Some(true)
        );
    }

    fn summary(generated: &str, version: u64) -> String {
        format!(
            r#"{{"format":"fp-activity","version":{version},"repo":"r","from":"2026-09-23","to":"2026-12-21","generated":"{generated}","head":"h","sessions":2,"tasks":3,"truncated":false,
            "files":[{{"path":"src/a.rs","reads":4,"read_bytes":90000,"edits":1,"edited_in":1,"failed_edits":0,"failed_checks":0,"tasks":3,"future_field":1}}]}}"#
        )
    }

    #[test]
    fn only_a_repository_on_the_forge_has_a_name() {
        let forge = "https://forge.example:20000";
        for origin in [
            "https://forge.example:20000/git/demo.git",
            "https://forge.example:20000/git/demo",
            "https://forge.example:20000/git/demo.git/",
            "HTTPS://Forge.Example:20000/git/demo.git",
        ] {
            for forge in [forge.to_owned(), format!("{forge}/")] {
                assert_eq!(
                    name_on_forge(origin, &forge).as_deref(),
                    Some("demo"),
                    "{origin} {forge}"
                );
            }
        }
        assert_eq!(
            name_on_forge("http://h/Mf/git/demo", "http://h/Mf/").as_deref(),
            Some("demo")
        );
        assert_eq!(name_on_forge("http://h/mf/git/demo", "http://h/Mf"), None);
        for origin in [
            "https://forge.example:20001/git/demo.git",
            "https://forge.example/git/demo.git",
            "https://forge.example:200000/git/demo.git",
            "https://forge.example:20000.evil/git/demo.git",
            "https://forge.example.evil:20000/git/demo.git",
            "http://forge.example:20000/git/demo.git",
            "https://u:t@forge.example:20000/git/demo.git",
            "https://forge.example:20000/git/a/demo.git",
            "https://forge.example:20000/Git/demo.git",
            "https://forge.example:20000/gitx/demo.git",
            "https://forge.example:20000/git/",
            "https://forge.example:20000/git/.git",
            "git@forge.example:git/demo.git",
            "/srv/git/demo.git",
        ] {
            assert_eq!(name_on_forge(origin, forge), None, "{origin}");
        }
        assert_eq!(name_on_forge("https://forge.example/git/demo", ""), None);
    }

    #[test]
    fn a_printed_url_holds_no_user_name_password_or_query() {
        for (url, shown) in [
            ("https://github.com/a/b", "https://github.com/a/b"),
            ("https://bob:s3cret@h:1/a/b.git", "https://h:1/a/b.git"),
            ("https://bob:s3/c@ret@h/a", "https://h/a"),
            ("https://h/a?token=s3cret#x", "https://h/a"),
            ("git@github.com:a/b.git", "github.com:a/b.git"),
            ("/srv/git/b.git", "/srv/git/b.git"),
        ] {
            assert_eq!(without_secrets(url), shown);
        }
    }

    #[test]
    fn an_at_sign_after_a_query_or_fragment_leaks_nothing() {
        for (url, shown) in [
            ("https://h/a?u=a@b.com&token=S3CRET", "https://..."),
            ("https://h/a#me@b.com&token=S3CRET", "https://..."),
            // A password may hold these too, so the host after it is not printed either.
            ("https://bob:p@ss?S3@CRET@h/a", "https://..."),
            ("https://bob:p@ss#S3CRET@h/a", "https://..."),
            ("https://bob:p@ss@S3CRET@h/a?q=1", "https://h/a"),
            ("git@h:a.git?u=a@b.com&token=S3CRET", "..."),
            // No scheme: the "://" is in the query.
            ("bob:S3CRET@h:a.git?u=https://x", "h:a.git"),
            ("h:a.git?token=S3CRET&u=https://x", "h:a.git"),
        ] {
            assert_eq!(without_secrets(url), shown, "{url}");
        }
    }

    #[test]
    fn a_user_name_in_mf_url_matches_no_origin() {
        // The same user name on both sides: only the check for `@` refuses this.
        assert_eq!(
            name_on_forge("https://bob@h:1/git/demo", "https://bob@h:1"),
            None
        );
    }

    #[test]
    fn a_summary_reads_with_its_age_and_ignores_unknown_fields() {
        let (a, info) = parse(&summary("2026-12-22", 1), "2026-12-23").unwrap();
        assert_eq!(a.files["src/a.rs"].read_bytes, 90_000);
        assert_eq!((a.sessions, a.tasks), (2, 3));
        assert_eq!(info.age_days, 1);
        assert!(
            info.text().contains("1 day old, 2026-09-23 to 2026-12-21"),
            "{}",
            info.text()
        );
    }

    #[test]
    fn stale_future_and_newer_summaries_are_not_used() {
        assert!(
            parse(&summary("2026-12-22", 1), "2026-12-30").is_none(),
            "8 days"
        );
        assert!(
            parse(&summary("2026-12-22", 1), "2026-12-29").is_some(),
            "7 days"
        );
        assert!(
            parse(&summary("2026-12-22", 1), "2026-12-21").is_none(),
            "from the future"
        );
        assert!(
            parse(&summary("2026-12-22", 2), "2026-12-22").is_none(),
            "a newer version"
        );
        assert!(parse("not json", "2026-12-22").is_none());
    }
}
