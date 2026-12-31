//! The research history producer (research note 51, `scripts/copy-exposures`) on synthetic
//! histories with known answers.

use std::path::{Path, PathBuf};
use std::process::Command;

use footprint::exposures::{Options, extract};
use footprint::lineage::history::trace;
use serde_json::{Value, json};

use super::copy_exposures::{EXTRA, Repo, git, other, total};

const DAY: i64 = 86_400;
const START: i64 = 1_700_000_000;

/// Commits the tree `day` days after the start.
fn commit(repo: &Repo, day: i64, message: &str) -> String {
    git(&repo.root, &["add", "-A"]);
    dated(
        &repo.root,
        day,
        &["commit", "-q", "--allow-empty", "-m", message],
    );
    git(&repo.root, &["rev-parse", "HEAD"])
}

fn dated(root: &Path, day: i64, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .env(
            "GIT_COMMITTER_DATE",
            format!("@{} +0000", START + day * DAY),
        )
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// The place of the function `name` in `path` as it is now.
fn place(repo: &Repo, path: &str, name: &str) -> Value {
    let code = std::fs::read_to_string(repo.root.join(path)).unwrap();
    let lines: Vec<&str> = code.lines().collect();
    let line = lines
        .iter()
        .position(|l| l.starts_with(&format!("def {name}(")))
        .unwrap();
    let after = lines[line + 1..]
        .iter()
        .position(|l| l.starts_with("def "))
        .map_or(lines.len(), |n| line + 1 + n);
    let end = lines[..after]
        .iter()
        .rposition(|l| !l.trim().is_empty())
        .unwrap();
    json!({"path": path, "name": name, "ordinal": 0, "line": line + 1, "end_line": end + 1})
}

/// The history of `functions` of the head, for a change made on `day`: what the producer reads
/// of an exposure file.
fn history(repo: &Repo, day: i64, functions: &[Value]) -> Vec<Value> {
    let parent = git(&repo.root, &["rev-parse", "HEAD"]);
    repo.write("later.txt", "the change\n");
    let change = commit(repo, day, "fix: later than the history");
    let exposures = [
        json!({"record": "header", "head": change}),
        json!({"record": "change", "change": change, "parent": parent,
               "time": START + day * DAY,
               "exposure": {"omitted": [functions[0]], "candidates": &functions[1..]}}),
        json!({"record": "end"}),
    ]
    .map(|r| r.to_string())
    .join("\n");
    let records = produce(&repo.root, &exposures);
    assert_eq!(records.len(), functions.len() + 2);
    records[1..records.len() - 1].to_vec()
}

/// The producer's records on a clone of the last `depth` commits, the newest of them the
/// change, made on `day`.
fn shallow(repo: &Repo, depth: &str, day: i64, functions: &[Value]) -> Vec<Value> {
    let copy = repo.root.join(".git/shallow-copy");
    let _ = std::fs::remove_dir_all(&copy);
    let url = format!("file://{}", repo.root.display());
    git(
        &repo.root,
        &[
            "clone",
            "-q",
            "--depth",
            depth,
            &url,
            copy.to_str().unwrap(),
        ],
    );
    let change = git(&copy, &["rev-parse", "HEAD"]);
    let parent = git(&copy, &["rev-parse", "HEAD^"]);
    let exposures = [
        json!({"record": "header", "head": change}),
        json!({"record": "change", "change": change, "parent": parent, "time": START + day * DAY,
               "exposure": {"omitted": functions, "candidates": null}}),
        json!({"record": "end"}),
    ]
    .map(|r| r.to_string())
    .join("\n");
    produce(&copy, &exposures)
}

fn produce(root: &Path, exposures: &str) -> Vec<Value> {
    let mut out = Vec::new();
    trace(root, exposures, &mut out).unwrap();
    let mut again = Vec::new();
    trace(root, exposures, &mut again).unwrap();
    assert_eq!(out, again, "the same input gives the same bytes");
    let file = root.join(".git/history.jsonl");
    std::fs::write(&file, &out).unwrap();
    let status = Command::new("python3")
        .args(["-I", "-B"])
        .arg(script("check.py"))
        .arg(&file)
        .status()
        .unwrap();
    assert!(status.success());
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn script(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("scripts/copy-exposures")
        .join(name)
}

fn edits(record: &Value) -> Vec<(String, bool)> {
    record["edits"]
        .as_array()
        .unwrap_or_else(|| panic!("{record}"))
        .iter()
        .map(|e| {
            (
                e["change"].as_str().unwrap().to_owned(),
                e["fix"].as_bool().unwrap(),
            )
        })
        .collect()
}

/// A repository whose first commit, on day 0, holds an unrelated file.
fn start() -> (Repo, String) {
    let repo = Repo::new();
    repo.write("base.py", &other("load", "table"));
    let base = commit(&repo, 0, "base");
    (repo, base)
}

#[test]
fn known_edits_and_fixes_stop_at_the_window() {
    let (repo, _) = start();
    repo.write("a.py", &total("total_a", ""));
    repo.write("b.py", &total("total_b", ""));
    commit(&repo, 1, "add both");
    repo.write("a.py", &total("total_a", EXTRA));
    commit(&repo, 10, "fix: before the window");
    repo.write("x.txt", "x\n");
    let old = commit(&repo, 99, "docs");
    repo.write(
        "a.py",
        &total("total_a", EXTRA).replace("item.value < 0", "item.value != 0"),
    );
    let fix = commit(&repo, 100, "fix: refuse any nonzero value");
    repo.write(
        "a.py",
        &total("total_a", EXTRA).replace("item.value < 0", "item.value > 0"),
    );
    let feature = commit(&repo, 200, "feat: only positive values");
    let functions = [
        place(&repo, "a.py", "total_a"),
        place(&repo, "b.py", "total_b"),
    ];
    // The change is on day 280: the window opens on day 100, its first moment included.
    let records = history(&repo, 280, &functions);
    assert_eq!(records[0]["from"], old.as_str());
    assert_eq!(records[0]["born"], false);
    assert_eq!(edits(&records[0]), [(fix, true), (feature, false)]);
    // Known to be unedited.
    assert_eq!(records[1]["from"], old.as_str());
    assert_eq!(edits(&records[1]), []);
}

#[test]
fn a_creation_is_no_edit_and_a_move_keeps_the_history() {
    let (repo, _) = start();
    repo.write("a.py", &total("total_a", ""));
    let born = commit(&repo, 100, "fix: add a");
    repo.write("a.py", &total("total_a", EXTRA));
    let edit = commit(&repo, 101, "fix: clamp");
    repo.remove("a.py");
    repo.write("moved.py", &total("total_moved", EXTRA));
    commit(&repo, 102, "refactor: move and rename a");
    let records = history(&repo, 200, &[place(&repo, "moved.py", "total_moved")]);
    assert_eq!(records[0]["from"], born.as_str(), "{}", records[0]);
    assert_eq!(records[0]["born"], true);
    assert_eq!(edits(&records[0]), [(edit, true)]);
}

#[test]
fn a_merge_is_one_change_against_its_first_parent() {
    let (repo, _) = start();
    repo.write("a.py", &total("total_a", ""));
    commit(&repo, 1, "add a");
    git(&repo.root, &["switch", "-q", "-c", "side"]);
    repo.write("a.py", &total("total_a", EXTRA));
    commit(&repo, 101, "fix: on the branch");
    git(&repo.root, &["switch", "-q", "main"]);
    dated(
        &repo.root,
        102,
        &["merge", "-q", "--no-ff", "side", "-m", "merge side"],
    );
    let merge = git(&repo.root, &["rev-parse", "HEAD"]);
    let records = history(&repo, 250, &[place(&repo, "a.py", "total_a")]);
    assert_eq!(edits(&records[0]), [(merge, false)]);
}

#[test]
fn what_may_not_be_new_is_unknown() {
    // Renamed and rewritten: the old name left.
    let (repo, _) = start();
    repo.write("a.py", &total("total_a", ""));
    commit(&repo, 1, "add a");
    repo.write("a.py", &other("rewritten", "seen"));
    commit(&repo, 100, "rewrite");
    let records = history(&repo, 150, &[place(&repo, "a.py", "rewritten")]);
    assert_eq!(
        records[0]["unknown"], "ambiguous:another_name_left",
        "{}",
        records[0]
    );
    assert!(records[0].get("edits").is_none());

    // Split off: it holds a line a function that stays no longer does.
    let (repo, _) = start();
    repo.write("a.py", &total("total_a", ""));
    commit(&repo, 1, "add a");
    let part = "def part(items):
    for item in items:
        if item.value < 0:
            raise ValueError(item.name)
    return len(items)
";
    let kept = total("total_a", "").replace("raise ValueError(item.name)", "part(items)");
    repo.write("a.py", &format!("{kept}\n\n{part}"));
    commit(&repo, 100, "split");
    let records = history(&repo, 150, &[place(&repo, "a.py", "part")]);
    assert_eq!(
        records[0]["unknown"], "ambiguous:lines_moved",
        "{}",
        records[0]
    );

    // Renamed, with a wrapper left under the old name: the body keeps its history, and the
    // wrapper is not taken for new.
    let (repo, _) = start();
    repo.write("a.py", &total("total_a", ""));
    let born = commit(&repo, 100, "add a");
    let wrapper = "def total_a(items, limit):
    return moved(items, limit)
";
    repo.write("a.py", &format!("{wrapper}\n\n{}", total("moved", "")));
    commit(&repo, 101, "wrap");
    let records = history(
        &repo,
        150,
        &[
            place(&repo, "a.py", "moved"),
            place(&repo, "a.py", "total_a"),
        ],
    );
    assert_eq!(records[0]["from"], born.as_str(), "{}", records[0]);
    assert!(records[1]["unknown"].is_string(), "{}", records[1]);

    // Removed and brought back.
    let (repo, _) = start();
    repo.write("a.py", &total("total_a", ""));
    commit(&repo, 1, "add a");
    repo.remove("a.py");
    commit(&repo, 100, "remove a");
    repo.write("a.py", &total("total_a", ""));
    commit(&repo, 101, "bring a back");
    let records = history(&repo, 150, &[place(&repo, "a.py", "total_a")]);
    assert_eq!(
        records[0]["unknown"], "ambiguous:removed_before",
        "{}",
        records[0]
    );
}

#[test]
fn a_short_or_shallow_history_is_unknown() {
    let repo = Repo::new();
    repo.write("a.py", &total("total_a", ""));
    commit(&repo, 0, "import");
    repo.write("x.txt", "x\n");
    commit(&repo, 90, "docs");
    repo.write("x.txt", "y\n");
    commit(&repo, 100, "docs");
    let functions = [place(&repo, "a.py", "total_a")];
    let records = history(&repo, 120, &functions);
    assert_eq!(records[0]["unknown"], "history_start");

    let records = shallow(&repo, "2", 120, &functions);
    assert_eq!(records[1]["unknown"], "shallow");
}

#[test]
fn code_that_an_older_commit_took_away_is_not_new() {
    // Removed, and added under another name two commits later.
    let (repo, _) = start();
    repo.write("a.py", &total("total_a", ""));
    commit(&repo, 1, "add a");
    repo.remove("a.py");
    commit(&repo, 100, "remove a");
    repo.write("c.py", &total("sum_all", ""));
    commit(&repo, 101, "add c");
    let records = history(&repo, 150, &[place(&repo, "c.py", "sum_all")]);
    assert_eq!(
        records[0]["unknown"], "ambiguous:removed_before",
        "{}",
        records[0]
    );

    // The same of a file fp does not parse, renamed to one it does.
    let (repo, _) = start();
    repo.write("a.pyx", &total("total_a", ""));
    commit(&repo, 1, "add a");
    repo.remove("a.pyx");
    repo.write("a.py", &total("total_a", ""));
    commit(&repo, 100, "rename");
    let records = history(&repo, 150, &[place(&repo, "a.py", "total_a")]);
    assert_eq!(
        records[0]["unknown"], "ambiguous:lines_moved",
        "{}",
        records[0]
    );
}

#[test]
fn code_moved_out_of_an_unparsed_file_that_stays_is_not_new() {
    // In one commit, then in two.
    for two in [false, true] {
        let (repo, _) = start();
        repo.write("a.pyx", &total("total_a", ""));
        commit(&repo, 1, "add a");
        repo.write("a.pyx", "# rest stays\n");
        if two {
            commit(&repo, 100, "take a out");
        }
        repo.write("a.py", &total("total_a", ""));
        commit(&repo, 101, "add a");
        let records = history(&repo, 150, &[place(&repo, "a.py", "total_a")]);
        let why = if two { "removed_before" } else { "lines_moved" };
        assert_eq!(
            records[0]["unknown"],
            format!("ambiguous:{why}"),
            "{}",
            records[0]
        );
    }
}

#[test]
fn a_file_that_becomes_a_directory_or_back_is_read() {
    for dir_first in [false, true] {
        let (repo, _) = start();
        let (file, inner) = (repo.root.join("t"), repo.root.join("t/y"));
        let write = |dir: bool| {
            if dir {
                std::fs::create_dir(&file).unwrap();
                std::fs::write(&inner, "inner\n").unwrap();
            } else {
                std::fs::write(&file, "plain\n").unwrap();
            }
        };
        write(dir_first);
        commit(&repo, 1, "add t");
        if dir_first {
            std::fs::remove_dir_all(&file).unwrap();
        } else {
            std::fs::remove_file(&file).unwrap();
        }
        write(!dir_first);
        repo.write("a.py", &total("total_a", ""));
        let born = commit(&repo, 100, "swap t, add a");
        let records = history(&repo, 150, &[place(&repo, "a.py", "total_a")]);
        assert_eq!(records[0]["from"], born.as_str(), "{}", records[0]);
    }
}

#[test]
fn a_path_that_was_a_submodule_or_a_link_is_unread() {
    for mode in ["160000", "120000"] {
        let (repo, base) = start();
        let sha = if mode == "160000" {
            base
        } else {
            repo.write("target", "base.py");
            git(&repo.root, &["hash-object", "-w", "target"])
        };
        let entry = format!("{mode},{sha},v.py");
        git(
            &repo.root,
            &["update-index", "--add", "--cacheinfo", &entry],
        );
        dated(&repo.root, 1, &["commit", "-q", "-m", "no file at v.py"]);
        repo.write("v.py", &total("total_a", ""));
        commit(&repo, 100, "a file at v.py");
        let records = history(&repo, 150, &[place(&repo, "v.py", "total_a")]);
        assert_eq!(
            records[0]["unknown"], "incomplete:unread",
            "{mode}: {}",
            records[0]
        );
    }
}

#[test]
fn a_submodule_git_is_told_to_ignore_is_still_seen_to_go() {
    // Where it goes from: beside the new function, or the function's own path.
    for at in ["lib", "v.py"] {
        let (repo, base) = start();
        repo.write(
            ".gitmodules",
            &format!("[submodule \"m\"]\n\tpath = {at}\n\turl = ./m\n\tignore = all\n"),
        );
        git(&repo.root, &["add", ".gitmodules"]);
        let entry = format!("160000,{base},{at}");
        git(
            &repo.root,
            &["update-index", "--add", "--cacheinfo", &entry],
        );
        dated(&repo.root, 1, &["commit", "-q", "-m", "a submodule"]);
        git(&repo.root, &["update-index", "--force-remove", at]);
        repo.write("v.py", &total("total_a", ""));
        commit(&repo, 100, "the code out of the submodule");
        let records = history(&repo, 150, &[place(&repo, "v.py", "total_a")]);
        assert_eq!(
            records[0]["unknown"], "incomplete:unread",
            "{at}: {}",
            records[0]
        );
    }
}

#[test]
fn a_path_under_what_was_a_link_is_unread() {
    let (repo, _) = start();
    repo.write("moved.py", &total("total_a", ""));
    repo.write("target", "elsewhere");
    let link = git(&repo.root, &["hash-object", "-w", "target"]);
    std::fs::remove_file(repo.root.join("target")).unwrap();
    git(&repo.root, &["add", "moved.py"]);
    let entry = format!("120000,{link},lib");
    git(
        &repo.root,
        &["update-index", "--add", "--cacheinfo", &entry],
    );
    dated(&repo.root, 1, &["commit", "-q", "-m", "lib is a link"]);
    git(&repo.root, &["update-index", "--force-remove", "lib"]);
    std::fs::create_dir(repo.root.join("lib")).unwrap();
    std::fs::rename(repo.root.join("moved.py"), repo.root.join("lib/a.py")).unwrap();
    commit(&repo, 100, "lib is a directory");
    let records = history(&repo, 150, &[place(&repo, "lib/a.py", "total_a")]);
    assert_eq!(records[0]["unknown"], "incomplete:unread", "{}", records[0]);
}

#[test]
fn a_creation_in_a_shallow_clone_short_of_the_window_is_unknown() {
    let (repo, _) = start();
    repo.write("x.txt", "x\n");
    commit(&repo, 100, "docs");
    repo.write("a.py", &total("total_a", ""));
    commit(&repo, 101, "add a");
    let functions = [place(&repo, "a.py", "total_a")];
    let records = history(&repo, 150, &functions);
    assert_eq!(records[0]["born"], true, "{}", records[0]);
    let records = shallow(&repo, "3", 150, &functions);
    assert_eq!(records[1]["unknown"], "shallow", "{}", records[1]);
}

#[test]
fn a_file_that_did_not_parse_leaves_it_unknown() {
    let (repo, _) = start();
    repo.write("a.py", &total("total_a", ""));
    commit(&repo, 1, "add a");
    repo.write("a.py", "def total_a(items, limit:\n    return (\n");
    commit(&repo, 100, "break");
    repo.write("a.py", &total("total_a", ""));
    commit(&repo, 101, "mend");
    let records = history(&repo, 150, &[place(&repo, "a.py", "total_a")]);
    assert_eq!(
        records[0]["unknown"], "incomplete:parse_error",
        "{}",
        records[0]
    );
}

#[test]
fn extract_history_and_match() {
    let (set, without) = matched(0);
    assert_eq!(set["member"]["name"], "total_b", "{set}");
    // The later fix of this very function is no part of its history.
    assert_eq!(set["stratum"]["edits"], "0", "{set}");
    assert_eq!(set["stratum"]["fix"], false, "{set}");
    assert_eq!(set["comparators"]["drawn"][0]["name"], "count_b", "{set}");
    assert_eq!(without["reason"], "member_history_unknown");

    // The same history begun within the window: the producer says it does not know.
    let (set, _) = matched(300);
    assert_eq!(set["reason"], "member_history_unknown", "{set}");
    assert_eq!(set["history_unknown"], "producer_unknown", "{set}");
    assert!(set["stratum"]["edits"].is_null());
}

/// The first matched set of a change on day 400, with the producer's history and with none, of
/// a repository whose first commit is made on day `first`.
fn matched(first: i64) -> (Value, Value) {
    let repo = Repo::new();
    repo.write("a.py", &total("total_a", ""));
    repo.write("b.py", &total("total_b", ""));
    // A comparator: of a size with them, no copy of anything.
    repo.write("e.py", &other("count_b", "len(rows)"));
    commit(&repo, first, "import");
    repo.write("x.txt", "x\n");
    commit(&repo, first.max(100), "docs");
    repo.write("a.py", &total("total_a", EXTRA));
    commit(&repo, 400, "feat: clamp a");
    repo.write("b.py", &total("total_b", EXTRA));
    let later = commit(&repo, 401, "fix: clamp b too");

    let mut exposures = Vec::new();
    let options = Options {
        head: later.clone(),
        ..Options::default()
    };
    extract(&repo.root, &options, &mut exposures).unwrap();
    let exposures = String::from_utf8(exposures).unwrap();
    let records = produce(&repo.root, &exposures);
    let lines = records
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");

    let dir = repo.root.join(".git");
    let out = dir.join("matches.jsonl");
    let run = |history: Option<&str>| -> Value {
        std::fs::write(dir.join("exposures.jsonl"), &exposures).unwrap();
        let history = history.map(|text| {
            std::fs::write(dir.join("history.jsonl"), text).unwrap();
            dir.join("history.jsonl")
        });
        let manifest = json!({"project": "p", "repo": repo.root,
            "exposures": dir.join("exposures.jsonl"), "history": history,
            "snapshot": START + 461 * DAY, "head": later, "since": null, "until": null});
        std::fs::write(dir.join("manifest.jsonl"), manifest.to_string()).unwrap();
        let status = Command::new("python3")
            .args(["-I", "-B"])
            .arg(script("match.py"))
            .arg(dir.join("manifest.jsonl"))
            .arg(&out)
            .status()
            .unwrap();
        assert!(status.success());
        std::fs::read_to_string(&out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .find(|r| r["record"] == "set")
            .unwrap()
    };
    (run(Some(&lines)), run(None))
}
