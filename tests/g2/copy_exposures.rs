//! The research exposure extractor (research note 51, `scripts/copy-exposures`) on a synthetic
//! history with known answers.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use footprint::exposures::{Options, extract};
use serde_json::{Value, json};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .output()
        .expect("running git");
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// A function long enough for the clone search; `tail` is a line inside the loop.
pub(super) fn total(name: &str, tail: &str) -> String {
    format!(
        "def {name}(items, limit):
    total = 0
    seen = []
    for item in items:
        if item.kind == 'x' and item.value > limit:
            total += item.value * item.weight
            seen.append(item.name)
        elif item.value < 0:
            raise ValueError(item.name)
        else:
            total -= item.penalty
{tail}    return total, seen
"
    )
}

/// A function of about the same size that is no copy of `total`.
pub(super) fn other(name: &str, last: &str) -> String {
    format!(
        "def {name}(path, options):
    with open(path) as handle:
        rows = [line.split(options.sep) for line in handle]
    table = {{row[0]: row[1:] for row in rows if row}}
    while table and options.trim:
        key = sorted(table)[-1]
        del table[key]
        options.trim -= 1
    print(len(table), options.sep, path)
    return {last}
"
    )
}

pub(super) const EXTRA: &str = "    total = max(total, limit)\n";
const CALLS: &str = "def shared_total(items, limit):
    return sum(item.value for item in items if item.value > limit)
";

pub(super) struct Repo {
    pub(super) root: PathBuf,
    _scratch: Scratch,
}

impl Repo {
    pub(super) fn new() -> Repo {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "fp-copy-exposures-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let scratch = Scratch(root.clone());
        git(&root, &["init", "-q", "-b", "main"]);
        Repo {
            root,
            _scratch: scratch,
        }
    }

    pub(super) fn write(&self, path: &str, text: &str) {
        std::fs::write(self.root.join(path), text).unwrap();
    }

    pub(super) fn remove(&self, path: &str) {
        std::fs::remove_file(self.root.join(path)).unwrap();
    }

    pub(super) fn commit(&self, message: &str) -> String {
        git(&self.root, &["add", "-A"]);
        git(
            &self.root,
            &["commit", "-q", "--allow-empty", "-m", message],
        );
        git(&self.root, &["rev-parse", "HEAD"])
    }

    fn extract(&self, head: &str) -> String {
        let mut out = Vec::new();
        let options = Options {
            head: head.to_owned(),
            ..Options::default()
        };
        extract(&self.root, &options, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    }
}

fn names(list: &Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|f| {
            format!(
                "{}:{}",
                f["path"].as_str().unwrap(),
                f["name"].as_str().unwrap()
            )
        })
        .collect()
}

fn pair_states(record: &Value) -> Vec<String> {
    record["exposure"]["removal"]["pairs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["state"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_synthetic_history_gives_the_known_exposures() {
    let repo = Repo::new();
    let dead = "def _never_used(x):\n    return x\n";
    repo.write("a.py", &format!("{}\n\n{dead}", total("total_a", "")));
    repo.write("b.py", &total("total_b", ""));
    repo.write("c.py", &total("total_c", ""));
    repo.write("d.py", &other("load", "table"));
    let base = repo.commit("base");

    // Only one copy is edited: the other two are left out.
    repo.write("a.py", &format!("{}\n\n{dead}", total("total_a", EXTRA)));
    let omitted = repo.commit("feat: clamp a");

    // The second gets the same edit: the third alone is left out.
    let flip = |text: String| text.replace("item.value < 0", "item.value != 0");
    repo.write(
        "a.py",
        &format!("{}\n\n{dead}", flip(total("total_a", EXTRA))),
    );
    repo.write("b.py", &flip(total("total_b", "")));
    let both = repo.commit("fix: refuse any nonzero value");

    // A function that is no copy is edited.
    repo.write("d.py", &other("load", "len(table)"));
    let negative = repo.commit("fix: return the count");

    // A move with a rename.
    repo.remove("c.py");
    repo.write("moved.py", &total("total_moved", ""));
    let moved = repo.commit("refactor: move c");

    // No code.
    repo.write("README.md", "hello\n");
    let text = repo.commit("docs: readme");

    // A split of an unrelated function, on a side branch, merged.
    git(&repo.root, &["switch", "-q", "-c", "side"]);
    repo.write(
        "d.py",
        &format!(
            "def size(table):\n    return len(table)\n\n\n{}",
            other("load", "size(table)")
        ),
    );
    repo.commit("refactor: split load");
    git(&repo.root, &["switch", "-q", "main"]);
    git(
        &repo.root,
        &["merge", "-q", "--no-ff", "side", "-m", "merge side"],
    );
    let merge = git(&repo.root, &["rev-parse", "HEAD"]);

    // One copy is deleted.
    repo.remove("moved.py");
    let deleted = repo.commit("chore: drop the moved copy");

    // The two left are consolidated into a shared function.
    repo.write("shared.py", CALLS);
    for (path, name) in [("a.py", "total_a"), ("b.py", "total_b")] {
        repo.write(
            path,
            &format!(
                "from shared import shared_total\n\n\ndef {name}(items, limit):\n    return shared_total(items, limit), []\n"
            ),
        );
    }
    let consolidated = repo.commit("refactor: share the total");

    // A copy is added and then one is broken so it can't be parsed.
    repo.write("e.py", &total("total_e", ""));
    repo.write("f.py", &total("total_f", ""));
    repo.commit("feat: two copies");
    // One of them is split, and no longer a copy: not a removal.
    repo.write(
        "e.py",
        "def total_e(items, limit):\n    return left_part(items), right_part(limit)\n\n\ndef left_part(items):\n    return len(items)\n\n\ndef right_part(limit):\n    return limit\n",
    );
    let split = repo.commit("refactor: split e");
    repo.write("e.py", &total("total_e", ""));
    repo.commit("revert: put e back");
    repo.write("e.py", &total("total_e", EXTRA));
    repo.write("f.py", "def total_f(items, limit:\n    return (\n");
    let broken = repo.commit("feat: half written");

    let out = repo.extract(&broken);
    assert_eq!(out, repo.extract(&broken), "the output is deterministic");
    let records: Vec<Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(records[0]["record"], "header");
    assert_eq!(records[0]["head"], broken.as_str());
    let changes = &records[1..records.len() - 1];
    assert_eq!(records.last().unwrap()["changes"], changes.len());
    let of = |id: &str| -> &Value { changes.iter().find(|r| r["change"] == id).unwrap() };

    assert_eq!(of(&base)["status"], "root");
    assert_eq!(of(&text)["status"], "no_code");
    assert!(of(&text)["exposure"].is_null());
    assert_eq!(of(&merge)["merge"], true);
    assert_eq!(of(&merge)["status"], "measured");

    let r = &of(&omitted)["exposure"];
    assert_eq!(r["missed"], true);
    assert_eq!(names(&r["omitted"]), ["b.py:total_b", "c.py:total_c"]);
    assert_eq!(of(&omitted)["copies_missed"], 2);
    assert!(names(&r["co_edited"]).is_empty());
    assert_eq!(r["removal"]["removes_copies"], false);
    let dead_names: Vec<&str> = r["dead_at_parent"]["files"][0]["definitions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["name"].as_str().unwrap())
        .collect();
    assert!(dead_names.contains(&"_never_used"), "{dead_names:?}");
    let candidates = r["candidates"].as_array().unwrap();
    assert!(
        candidates
            .iter()
            .any(|c| c["name"] == "load" && c["clone"] == "none"),
        "{candidates:?}"
    );
    assert!(candidates.iter().all(|c| c["name"] != "total_a"));

    let r = &of(&both)["exposure"];
    assert_eq!(names(&r["co_edited"]), ["a.py:total_a", "b.py:total_b"]);
    assert_eq!(names(&r["omitted"]), ["c.py:total_c"]);

    let r = &of(&negative)["exposure"];
    assert_eq!(r["missed"], false);
    assert!(r["members"].as_array().unwrap().is_empty());
    assert!(r["candidates"].is_null());

    let r = &of(&moved)["exposure"];
    assert_eq!(r["removal"]["removes_copies"], false, "{r}");
    assert_eq!(r["missed"], false);

    assert_eq!(of(&merge)["exposure"]["removal"]["removes_copies"], false);

    let r = of(&deleted);
    assert_eq!(r["exposure"]["removal"]["removes_copies"], true);
    assert_eq!(pair_states(r), ["member_deleted", "member_deleted"]);

    let r = of(&consolidated);
    assert_eq!(r["exposure"]["removal"]["removes_copies"], true, "{r}");
    assert_eq!(pair_states(r), ["shared_call"]);
    assert_eq!(
        r["exposure"]["removal"]["pairs"][0]["callee"],
        "shared_total"
    );

    let r = of(&split);
    assert_eq!(pair_states(r), ["diverged"], "{r}");
    assert_eq!(r["exposure"]["removal"]["removes_copies"], false);

    let r = &of(&broken)["exposure"];
    assert!(r["missed"].is_null(), "{r}");
    assert!(r["removal"]["removes_copies"].is_null(), "{r}");
    assert!(
        r["unknown"]
            .as_array()
            .unwrap()
            .iter()
            .any(|u| u == "parse_error:f.py")
    );

    // The schema check of the tool reads what the extractor writes.
    let file = repo.root.join(".git/exposures.jsonl");
    std::fs::write(&file, &out).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/copy-exposures/check.py");
    let checked = Command::new("python3")
        .args(["-I", "-B"])
        .arg(script)
        .arg(&file)
        .output()
        .expect("running python3");
    assert!(checked.status.success(), "{checked:?}");
}

/// Two copies of one name, rewritten by `body_a` and `body_b`; the change's record.
fn rewritten(extra: (&str, &str), body_a: &str, body_b: &str) -> Value {
    rewritten_from("", extra, body_a, body_b)
}

/// `rewritten`, with `before` in both copies ahead of the change.
fn rewritten_from(before: &str, extra: (&str, &str), body_a: &str, body_b: &str) -> Value {
    let repo = Repo::new();
    repo.write("a.py", &total("total", before));
    repo.write("b.py", &total("total", before));
    repo.write(extra.0, extra.1);
    repo.commit("base");
    for (path, body) in [("a.py", body_a), ("b.py", body_b)] {
        repo.write(path, &format!("def total(items, limit):\n{body}"));
    }
    let head = repo.commit("refactor: rewrite both");
    let out = repo.extract(&head);
    out.lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|r| r["change"] == head.as_str())
        .unwrap()
}

#[test]
fn a_shared_call_is_one_project_function_and_nothing_less() {
    let store = (
        "store.py",
        "class Store:\n    def get(self, key):\n        return key\n",
    );
    // Another receiver's method of the same name ties to nothing: unknown, not a removal.
    let r = rewritten(
        store,
        "    return items.get(limit)\n",
        "    seen = {}\n    return seen.get(limit)\n",
    );
    assert_eq!(pair_states(&r), ["ambiguous"], "{r}");
    assert!(r["exposure"]["removal"]["removes_copies"].is_null());

    // A bare call never calls a method: the built-in and the imported name stay what they are.
    let methods = (
        "door.py",
        "class Door:\n    def open(self):\n        return 1\n\n    def join(self):\n        return 2\n",
    );
    let r = rewritten(
        methods,
        "    return open(items)\n",
        "    with open(limit) as handle:\n        return handle\n",
    );
    assert_eq!(pair_states(&r), ["diverged"], "{r}");
    let r = rewritten(
        methods,
        "    from os.path import join\n    return join(items)\n",
        "    from os.path import join\n    return join(limit, limit)\n",
    );
    assert_eq!(pair_states(&r), ["diverged"], "{r}");

    // A free function in a file the caller does not import is not known to be the one.
    let r = rewritten(
        ("table.py", "def join(a):\n    return a\n"),
        "    from os.path import join\n    return join(items)\n",
        "    from os.path import join\n    return join(limit, limit)\n",
    );
    assert_eq!(pair_states(&r), ["ambiguous"], "{r}");

    // What was another object's method before is a new call of the helper.
    let r = rewritten_from(
        "    return items.total()\n",
        ("shared.py", "def total(items, limit):\n    return limit\n"),
        "    import shared\n    return shared.total(items, limit)\n",
        "    import shared\n    return shared.total(items, limit)\n",
    );
    assert_eq!(pair_states(&r), ["shared_call"], "{r}");

    // A comment or a string calls nothing.
    let r = rewritten(
        ("shared.py", CALLS),
        "    # shared_total(items, limit)\n    return items\n",
        "    return 'shared_total(items, limit)'\n",
    );
    assert_eq!(pair_states(&r), ["diverged"], "{r}");

    // Both delegate to a helper of their own name.
    let shared = ("shared.py", "def total(items, limit):\n    return limit\n");
    let r = rewritten(
        shared,
        "    import shared\n    return shared.total(items, limit)\n",
        "    import shared\n    return shared.total(items, limit)\n",
    );
    assert_eq!(pair_states(&r), ["shared_call"], "{r}");
    assert_eq!(r["exposure"]["removal"]["removes_copies"], true);
}

#[test]
fn a_call_both_copies_already_made_is_not_new_when_places_shift() {
    let repo = Repo::new();
    let helper = "def helper(x):\n    return x\n";
    let a = |unused: &str, body: &str| {
        format!("{unused}def total_a(items, limit):\n{body}\n\n{helper}")
    };
    let b = |body: &str| format!("from a import helper\n\n\ndef total_b(items, limit):\n{body}");
    let before = "    helper(items)\n";
    repo.write(
        "a.py",
        &a(
            "def unused():\n    return 0\n\n\n",
            total("x", before).split_once('\n').unwrap().1,
        ),
    );
    repo.write("b.py", &b(total("x", before).split_once('\n').unwrap().1));
    repo.commit("base");
    repo.write("a.py", &a("", "    return helper(items)\n"));
    repo.write("b.py", &b("    return helper(limit), limit\n"));
    let head = repo.commit("refactor: rewrite both");
    let out = repo.extract(&head);
    let r: Value = out
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|r| r["change"] == head.as_str())
        .unwrap();
    assert_eq!(pair_states(&r), ["diverged"], "{r}");
}

#[test]
fn a_bare_go_call_is_no_method() {
    let repo = Repo::new();
    let go = |name: &str, body: &str| {
        format!("package p\n\nfunc {name}(items []Item, ch chan int, limit int) int {{\n{body}}}\n")
    };
    let long = "\ttotal := 0\n\tfor _, item := range items {\n\t\tif item.Kind == 1 && item.Value > limit {\n\t\t\ttotal += item.Value * item.Weight\n\t\t} else if item.Value < 0 {\n\t\t\tpanic(item.Name)\n\t\t} else {\n\t\t\ttotal -= item.Penalty\n\t\t}\n\t}\n\treturn total\n";
    repo.write("a.go", &go("totalA", long));
    repo.write("b.go", &go("totalB", long));
    repo.write(
        "s.go",
        "package p\n\ntype Server struct{}\n\nfunc (s *Server) close() {}\n",
    );
    repo.commit("base");
    repo.write("a.go", &go("totalA", "\tclose(ch)\n\treturn 0\n"));
    repo.write("b.go", &go("totalB", "\tdefer close(ch)\n\treturn limit\n"));
    let head = repo.commit("refactor: rewrite both");
    let out = repo.extract(&head);
    let r: Value = out
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|r| r["change"] == head.as_str())
        .unwrap();
    assert_eq!(pair_states(&r), ["diverged"], "{r}");
}

#[test]
fn a_copy_deleted_while_the_other_is_edited_is_gone_not_omitted() {
    let repo = Repo::new();
    repo.write("a.py", &total("total_a", ""));
    repo.write("b.py", &total("total_b", ""));
    repo.commit("base");
    repo.write("a.py", &total("total_a", EXTRA));
    repo.remove("b.py");
    let head = repo.commit("refactor: keep one");
    let out = repo.extract(&head);
    let r: Value = out
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|r| r["change"] == head.as_str())
        .unwrap();
    assert_eq!(r["exposure"]["members"][0]["partners"][0]["state"], "gone");
    assert_eq!(r["exposure"]["missed"], false);
    assert_eq!(pair_states(&r), ["member_deleted"]);
}

#[test]
fn the_head_must_be_a_full_commit_id() {
    let repo = Repo::new();
    repo.write("a.py", "x = 1\n");
    let head = repo.commit("base");
    for bad in [&head[..12], "HEAD", "-x"] {
        let options = Options {
            head: bad.to_owned(),
            ..Options::default()
        };
        assert!(
            extract(&repo.root, &options, &mut Vec::new()).is_err(),
            "{bad}"
        );
    }
}

/// The exposure record of the change that `alter` makes after two copies, `a.py` and
/// `lib/b.py`, were committed.
fn after_two_copies(edit: bool, alter: impl Fn(&Repo, &str)) -> Value {
    let repo = Repo::new();
    std::fs::create_dir(repo.root.join("lib")).unwrap();
    repo.write("a.py", &total("total_a", ""));
    repo.write("lib/b.py", &total("total_b", ""));
    let base = repo.commit("base");
    if edit {
        repo.write("a.py", &total("total_a", EXTRA));
        git(&repo.root, &["add", "a.py"]);
    }
    alter(&repo, &base);
    git(&repo.root, &["commit", "-q", "-m", "change"]);
    let head = git(&repo.root, &["rev-parse", "HEAD"]);
    let out = repo.extract(&head);
    serde_json::from_str(out.lines().nth(2).unwrap()).unwrap()
}

/// Puts a submodule or a link (`mode`) in the index at `at`, where a file or directory was.
fn make_no_file(repo: &Repo, mode: &str, object: &str, at: &str) {
    git(&repo.root, &["rm", "-q", "-r", "--cached", at]);
    let entry = format!("{mode},{object},{at}");
    git(
        &repo.root,
        &["update-index", "--add", "--cacheinfo", &entry],
    );
}

#[test]
fn a_copy_that_is_no_longer_read_is_not_removed() {
    let b = total("total_b", "");
    let write = |repo: &Repo, text: &str| {
        repo.write("lib/b.py", text);
        git(&repo.root, &["add", "lib/b.py"]);
    };
    let link = |repo: &Repo| {
        repo.write("target", "../a.py");
        let object = git(&repo.root, &["hash-object", "-w", "target"]);
        repo.remove("target");
        object
    };
    type Alter<'a> = Box<dyn Fn(&Repo, &str) + 'a>;
    let cases: Vec<(&str, Alter)> = vec![
        (
            "generated",
            Box::new(|r, _| write(r, &format!("# @generated\n{b}"))),
        ),
        (
            "long",
            Box::new(|r, _| write(r, &format!("{b}\nT = \"{}\"\n", "x".repeat(200_000)))),
        ),
        (
            "submodule",
            Box::new(|r, base| make_no_file(r, "160000", base, "lib/b.py")),
        ),
        (
            "symlink",
            Box::new(|r, _| make_no_file(r, "120000", &link(r), "lib/b.py")),
        ),
        (
            "in a submodule",
            Box::new(|r, base| make_no_file(r, "160000", base, "lib")),
        ),
        (
            "behind a link",
            Box::new(|r, _| make_no_file(r, "120000", &link(r), "lib")),
        ),
        (
            "ignored submodule",
            Box::new(|r, base| {
                r.write(
                    ".gitmodules",
                    "[submodule \"m\"]\n\tpath = lib\n\turl = ./m\n\tignore = all\n",
                );
                git(&r.root, &["add", ".gitmodules"]);
                make_no_file(r, "160000", base, "lib");
            }),
        ),
    ];
    for (name, alter) in &cases {
        for edit in [false, true] {
            let record = after_two_copies(edit, alter);
            let case = format!("{name} {edit}: {record}");
            assert_eq!(record["status"], "measured", "{case}");
            let e = &record["exposure"];
            assert_eq!(e["removal"]["removes_copies"], Value::Null, "{case}");
            assert_eq!(pair_states(&record), ["ambiguous"], "{case}");
            assert_eq!(e["unknown"], json!(["removal", "unread"]), "{case}");
            if edit {
                assert_eq!(e["members"][0]["partners"][0]["state"], "unread", "{case}");
                assert_eq!(e["missed"], Value::Null, "{case}");
            }
        }
    }

    // A deletion is one, also beside a submodule that is new.
    for edit in [false, true] {
        let record = after_two_copies(edit, |r, base| {
            git(&r.root, &["rm", "-q", "lib/b.py"]);
            let entry = format!("160000,{base},m");
            git(&r.root, &["update-index", "--add", "--cacheinfo", &entry]);
        });
        assert_eq!(pair_states(&record), ["member_deleted"], "{record}");
        let e = &record["exposure"];
        assert_eq!(e["removal"]["removes_copies"], true, "{record}");
        assert_eq!(e["unknown"], json!([]), "{record}");
    }
    // And so is one whose copy stops being read in the same change.
    let record = after_two_copies(false, |r, _| {
        git(&r.root, &["rm", "-q", "a.py"]);
        write(r, &format!("# @generated\n{b}"));
    });
    assert_eq!(pair_states(&record), ["member_deleted"], "{record}");
    assert_eq!(record["exposure"]["removal"]["removes_copies"], true);
}

#[test]
fn a_copy_moved_to_where_it_is_not_read_is_not_removed() {
    let b = total("total_b", "");
    let generated = format!("# @generated\n{b}");
    let renamed = format!("# @generated\n{}", total("total_moved", ""));
    let reworked = format!("# @generated\n{}", total("total_b", EXTRA));
    let small = "# @generated\ndef total_b(items, limit):\n    return limit\n";
    // Where the copy goes, and what it says there; `b.py` is deleted.
    let moves: [(&str, &str); 8] = [
        ("vendor/b.py", &b),
        (".hidden/b.py", &b),
        ("b.txt", &b),
        ("b_gen.py", &generated),
        ("vendor/c.py", &renamed),
        ("b_gen.py", &reworked),
        ("b_gen.py", small),
        // A generated file that was there takes it in.
        ("old_gen.py", &format!("# @generated\nX = 1\n\n\n{b}")),
    ];
    for (to, text) in moves {
        for edit in [false, true] {
            let record = after_two_copies(edit, |r, _| {
                std::fs::create_dir_all(r.root.join(to).parent().unwrap()).unwrap();
                r.write(to, text);
                git(&r.root, &["rm", "-q", "lib/b.py"]);
                git(&r.root, &["add", to]);
            });
            let case = format!("{to} {edit} {text:.40}: {record}");
            let e = &record["exposure"];
            assert_eq!(e["removal"]["removes_copies"], Value::Null, "{case}");
            assert_eq!(pair_states(&record), ["ambiguous"], "{case}");
            assert_eq!(e["unknown"], json!(["removal", "unread"]), "{case}");
            if edit {
                assert_eq!(e["members"][0]["partners"][0]["state"], "unread", "{case}");
                assert_eq!(e["missed"], Value::Null, "{case}");
            }
        }
    }

    // A readable move is followed, and a deletion is one beside a skipped file that does not
    // hold the function: new and unrelated, or one that held it before.
    let moved = after_two_copies(false, |r, _| {
        r.write("c.py", &b);
        git(&r.root, &["rm", "-q", "lib/b.py"]);
        git(&r.root, &["add", "c.py"]);
    });
    assert!(pair_states(&moved).is_empty(), "{moved}");
    assert_eq!(moved["exposure"]["removal"]["removes_copies"], false);
    let unrelated = format!("# @generated\n{}", other("load", "table"));
    let record = after_two_copies(false, |r, _| {
        r.write("gen.py", &unrelated);
        r.write("notes.txt", "gone\n");
        git(&r.root, &["rm", "-q", "lib/b.py"]);
        git(&r.root, &["add", "gen.py", "notes.txt"]);
    });
    assert_eq!(pair_states(&record), ["member_deleted"], "{record}");
    assert_eq!(record["exposure"]["removal"]["removes_copies"], true);
    assert_eq!(record["exposure"]["unknown"], json!([]), "{record}");
}

#[test]
fn a_skipped_file_that_cannot_be_read_whole_leaves_its_language_unknown() {
    let broken = "# @generated\ndef (:\n    ][\n";
    for (to, states, removes) in [
        ("gen.py", "ambiguous", Value::Null),
        // Python does not go into TypeScript.
        ("gen.ts", "member_deleted", Value::Bool(true)),
    ] {
        let record = after_two_copies(false, |r, _| {
            r.write(to, broken);
            git(&r.root, &["rm", "-q", "lib/b.py"]);
            git(&r.root, &["add", to]);
        });
        assert_eq!(pair_states(&record), [states], "{to}: {record}");
        let e = &record["exposure"];
        assert_eq!(e["removal"]["removes_copies"], removes, "{to}: {record}");
    }
}

#[test]
fn a_move_the_tree_export_or_a_holding_file_hides_is_not_a_removal() {
    // `export-ignore` keeps the destination out of the tree that is measured.
    let record = after_two_copies(false, |r, _| {
        r.write(".gitattributes", "gen/** export-ignore\n");
        std::fs::create_dir_all(r.root.join("gen")).unwrap();
        r.write("gen/b.py", &total("total_moved", EXTRA));
        git(&r.root, &["rm", "-q", "lib/b.py"]);
        git(&r.root, &["add", ".gitattributes", "gen/b.py"]);
    });
    assert_eq!(pair_states(&record), ["ambiguous"], "{record}");
    assert_eq!(
        record["exposure"]["unknown"],
        json!(["removal", "unread"]),
        "{record}"
    );

    // The skipped file held a copy already, and holds one more: renamed on the way.
    let repo = Repo::new();
    std::fs::create_dir(repo.root.join("vendor")).unwrap();
    repo.write("a.py", &total("total_a", ""));
    repo.write("b.py", &total("total_b", ""));
    repo.write("vendor/x.py", &total("total_x", ""));
    repo.commit("base");
    repo.remove("b.py");
    repo.write(
        "vendor/x.py",
        &format!("{}\n\n{}", total("total_x", ""), total("total_moved", "")),
    );
    let head = repo.commit("vendor b");
    let out = repo.extract(&head);
    let record: Value = serde_json::from_str(out.lines().nth(2).unwrap()).unwrap();
    assert_eq!(pair_states(&record), ["ambiguous"], "{record}");
}

#[test]
fn a_vendored_copy_that_was_there_before_hides_no_deletion() {
    let repo = Repo::new();
    std::fs::create_dir(repo.root.join("vendor")).unwrap();
    repo.write("a.py", &total("total_a", ""));
    repo.write("b.py", &total("total_b", ""));
    repo.write("vendor/b.py", &total("total_b", ""));
    repo.commit("base");
    repo.remove("b.py");
    repo.write("vendor/b.py", &format!("{}\nX = 1\n", total("total_b", "")));
    let head = repo.commit("delete b, touch the vendored one");
    let out = repo.extract(&head);
    let record: Value = serde_json::from_str(out.lines().nth(2).unwrap()).unwrap();
    assert_eq!(pair_states(&record), ["member_deleted"], "{record}");
}
