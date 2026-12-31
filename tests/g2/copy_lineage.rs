//! The research function follower (research note 51, `scripts/copy-exposures`) on synthetic
//! histories with known answers.

use footprint::lineage::{Options, Request, follow};
use serde_json::Value;

use super::copy_exposures::{EXTRA, Repo, git, other, total};

/// The commit time of every `Repo::commit`.
const TIME: i64 = 1_767_225_600;
const LATER: i64 = TIME + 1_000_000;

/// A function like none of the others.
const CHECK: &str = "def gone(node, seen):
    if node in seen:
        return False
    seen.add(node)
    for child in node.children:
        if not gone(child, seen):
            return False
    assert node.parent is None or node in node.parent.children, node
    return len(seen) > 0 and not node.broken and node.depth < 40
";

/// A request for the function `name` of `path` at `start`, its lines read from that file.
fn request(repo: &Repo, start: &str, path: &str, name: &str, until: i64) -> Request {
    let code = git(&repo.root, &["show", &format!("{start}:{path}")]);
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
    Request {
        id: format!("{path}:{name}"),
        start: start.to_owned(),
        path: path.to_owned(),
        name: name.to_owned(),
        ordinal: 0,
        line: line + 1,
        end_line: end + 1,
        until,
    }
}

/// The function records, in the requests' order.
fn run(repo: &Repo, requests: &[Request], observed: i64) -> Vec<Value> {
    let options = Options {
        end: git(&repo.root, &["rev-parse", "HEAD"]),
        observed,
    };
    let mut out = Vec::new();
    follow(&repo.root, requests, &options, &mut out).unwrap();
    let mut again = Vec::new();
    follow(&repo.root, requests, &options, &mut again).unwrap();
    assert_eq!(out, again, "the same input gives the same bytes");
    let text = String::from_utf8(out).unwrap();
    let schema =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/copy-exposures/check.py");
    let file = repo.root.join(".git/lineage.jsonl");
    std::fs::write(&file, &text).unwrap();
    let status = std::process::Command::new("python3")
        .args(["-I", "-B"])
        .arg(schema)
        .arg(&file)
        .status()
        .unwrap();
    assert!(status.success(), "{text}");
    let mut records: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    records.pop();
    records.remove(0);
    records
}

fn outcome(r: &Value) -> (&str, &str) {
    (
        r["outcome"].as_str().unwrap(),
        r["reason"].as_str().unwrap_or(""),
    )
}

/// `(change, edited, path, name)` of each event.
fn events(r: &Value) -> Vec<(&str, bool, &str, &str)> {
    r["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["change"].as_str().unwrap(),
                e["edited"].as_bool().unwrap(),
                e["place"]["path"].as_str().unwrap(),
                e["place"]["name"].as_str().unwrap(),
            )
        })
        .collect()
}

#[test]
fn a_function_is_followed_through_moves_edits_merges_and_gaps() {
    let repo = Repo::new();
    repo.write("a.py", &total("total_a", ""));
    repo.write("b.py", &total("total_b", ""));
    repo.write("d.py", &other("load", "table"));
    let base = repo.commit("base");
    repo.write("a.py", &total("total_a", EXTRA));
    repo.commit("feat: one copy");
    repo.write("README.md", "notes\n");
    repo.commit("docs: no code");
    // Lines move and comments come; the function is the same.
    let moved_down = format!(
        "# about\n\n\n{}",
        total("total_b", "").replace("    seen = []\n", "    # kept\n    seen = []\n")
    );
    repo.write("b.py", &moved_down);
    repo.commit("docs: comments");
    repo.remove("b.py");
    repo.write("moved.py", &total("total_bee", ""));
    let moved = repo.commit("refactor: move");
    git(&repo.root, &["checkout", "-q", "-b", "side"]);
    repo.write("moved.py", &total("total_bee", EXTRA));
    repo.commit("fix: on the branch");
    git(&repo.root, &["checkout", "-q", "main"]);
    git(
        &repo.root,
        &["merge", "-q", "--no-ff", "-m", "Merge side", "side"],
    );
    let merge = git(&repo.root, &["rev-parse", "HEAD"]);

    let requests = [
        request(&repo, &base, "b.py", "total_b", LATER),
        request(&repo, &base, "d.py", "load", LATER),
    ];
    let found = run(&repo, &requests, LATER);
    assert_eq!(outcome(&found[0]), ("followed", ""), "{}", found[0]);
    assert_eq!(
        events(&found[0]),
        [
            (moved.as_str(), false, "moved.py", "total_bee"),
            (merge.as_str(), true, "moved.py", "total_bee"),
        ]
    );
    assert_eq!(found[0]["events"][1]["merge"], true);
    assert_eq!(found[0]["commits"], 5);
    assert_eq!(found[0]["last"]["path"], "moved.py");
    assert_eq!(outcome(&found[1]), ("followed", ""));
    assert!(events(&found[1]).is_empty());

    // Not yet observed to the end of the follow-up: what was seen stays, the outcome is unknown.
    let found = run(&repo, &requests, TIME);
    assert_eq!(outcome(&found[0]), ("incomplete", "window_not_observed"));
    assert_eq!(events(&found[0]).len(), 2);

    // `until` is exclusive: nothing at it or later is read.
    let early = [request(&repo, &base, "b.py", "total_b", TIME)];
    let found = run(&repo, &early, TIME);
    assert_eq!(outcome(&found[0]), ("followed", ""));
    assert_eq!(found[0]["commits"], 0);
    assert_eq!(found[0]["last"]["path"], "b.py");
}

#[test]
fn an_edit_is_a_change_of_syntax() {
    let repo = Repo::new();
    repo.write("a.py", &total("total_a", ""));
    let base = repo.commit("base");
    // A local renamed: the clone search would not see it.
    repo.write("a.py", &total("total_a", "").replace("seen", "kept"));
    let renamed = repo.commit("fix: a local");
    // One line leaves the loop: only its indentation changes.
    let dedented = total("total_a", "    total += 1\n");
    repo.write(
        "a.py",
        &dedented
            .replace("seen", "kept")
            .replace("    total += 1\n", "        total += 1\n"),
    );
    let added = repo.commit("feat: in the loop");
    repo.write("a.py", &dedented.replace("seen", "kept"));
    let out = repo.commit("fix: after the loop");
    let found = run(
        &repo,
        &[request(&repo, &base, "a.py", "total_a", LATER)],
        LATER,
    );
    let changes: Vec<_> = events(&found[0]).iter().map(|e| (e.0, e.1)).collect();
    assert_eq!(
        changes,
        [
            (renamed.as_str(), true),
            (added.as_str(), true),
            (out.as_str(), true)
        ],
        "{}",
        found[0]
    );
}

#[test]
fn removed_and_ambiguous_are_told_apart() {
    let repo = Repo::new();
    repo.write("a.py", &total("total_a", ""));
    repo.write("b.py", &total("total_b", ""));
    repo.write("d.py", &other("load", "table"));
    repo.write("e.py", CHECK);
    repo.write("s.py", "def tiny(x):\n    return x\n");
    let base = repo.commit("base");
    // Two copies become one shared function.
    repo.remove("a.py");
    repo.remove("b.py");
    repo.write("shared.py", &total("total_shared", ""));
    let merged = repo.commit("refactor: share");
    // One function is deleted, another now stands in two places, a short one moves.
    repo.remove("e.py");
    repo.remove("d.py");
    repo.write("f.py", &other("load", "table"));
    repo.write("g.py", &other("load", "table"));
    repo.remove("s.py");
    repo.write("t.py", "def tiny(x):\n    return x\n");
    repo.commit("refactor: scatter");

    let requests = [
        request(&repo, &base, "a.py", "total_a", LATER),
        request(&repo, &base, "b.py", "total_b", LATER),
        request(&repo, &base, "d.py", "load", LATER),
        request(&repo, &base, "e.py", "gone", LATER),
        request(&repo, &base, "s.py", "tiny", LATER),
    ];
    let found = run(&repo, &requests, LATER);
    let mut shared = [outcome(&found[0]), outcome(&found[1])];
    shared.sort_unstable();
    assert_eq!(
        shared,
        [("removed", "deleted"), ("removed", "merged")],
        "{found:?}"
    );
    assert_eq!(found[0]["stopped"]["change"], merged.as_str());
    assert_eq!(
        outcome(&found[2]),
        ("ambiguous", "duplicate"),
        "{}",
        found[2]
    );
    assert_eq!(outcome(&found[3]), ("removed", "deleted"), "{}", found[3]);
    assert_eq!(
        outcome(&found[4]),
        ("ambiguous", "several_possible"),
        "{}",
        found[4]
    );
}

#[test]
fn a_split_function_and_what_cannot_be_read_are_not_guessed() {
    let repo = Repo::new();
    let first = total("part_one", "");
    let second = other("part_two", "table");
    let body = |f: &str| f.split_once('\n').unwrap().1.to_owned();
    let joined = format!(
        "def both(items, limit, path, options):\n{}{}",
        body(&first).replace("    return total, seen\n", ""),
        body(&second)
    );
    repo.write("a.py", &joined);
    repo.write("b.py", &total("total_b", ""));
    let base = repo.commit("base");
    repo.write("a.py", &format!("{first}\n\n{second}"));
    repo.commit("refactor: split");
    repo.write("b.py", "def total_b(items, limit:\n    return (\n");
    repo.commit("wip: broken");

    let good = request(&repo, &base, "b.py", "total_b", LATER);
    let mut wrong = good.clone();
    wrong.end_line += 1;
    let mut unknown = good.clone();
    unknown.start = "0".repeat(40);
    let requests = [
        request(&repo, &base, "a.py", "both", LATER),
        good,
        wrong,
        unknown,
    ];
    let found = run(&repo, &requests, LATER);
    assert_eq!(outcome(&found[0]), ("ambiguous", "split"), "{}", found[0]);
    assert_eq!(
        outcome(&found[1]),
        ("incomplete", "parse_error"),
        "{}",
        found[1]
    );
    assert_eq!(outcome(&found[2]), ("incomplete", "not_found"));
    assert_eq!(outcome(&found[3]), ("incomplete", "start_not_on_history"));
}

/// What one commit that rewrites `path` from `before` to `after` does to the function `name`
/// found at `lines` of `before`.
fn one_commit(path: &str, name: &str, lines: (usize, usize), before: &str, after: &str) -> Value {
    let repo = Repo::new();
    repo.write(path, before);
    let base = repo.commit("base");
    repo.write(path, after);
    repo.commit("change");
    let request = Request {
        id: "one".to_owned(),
        start: base,
        path: path.to_owned(),
        name: name.to_owned(),
        ordinal: 0,
        line: lines.0,
        end_line: lines.1,
        until: LATER,
    };
    run(&repo, &[request], LATER).remove(0)
}

fn edits(record: &Value) -> Vec<Option<bool>> {
    record["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["edited"].as_bool())
        .collect()
}

/// A method long enough for the clone search, with `body` as further lines.
fn method(name: &str, body: &str) -> String {
    format!(
        "class Store:
    def {name}(self, items, limit):
        total = 0
        seen = []
        for item in items:
            if item.size > limit:
                seen.append(item.name)
                continue
            total += item.size * 2
        print(\"%d of %d items\" % (total, len(items)))
{body}        return total, seen
"
    )
}

#[test]
fn text_beside_escapes_and_in_format_specifiers_is_an_edit() {
    for (was, is) in [
        ("print(\"hello\\n\" % seen)", "print(\"goodbye\\n\" % seen)"),
        (
            "print(b\"hello\\n\" + seen)",
            "print(b\"goodbye\\n\" + seen)",
        ),
        ("\"\"\"A \\\\ b.\"\"\"", "\"\"\"A \\\\ c.\"\"\""),
        ("print(f\"v={total:.2f}\")", "print(f\"v={total:.3f}\")"),
        ("print(f\"{seen!r:>10}\")", "print(f\"{seen!r:>12}\")"),
    ] {
        let before = method("add", &format!("        {was}\n"));
        let after = method("add", &format!("        {is}\n"));
        let found = one_commit("a.py", "Store.add", (2, 12), &before, &after);
        assert_eq!(edits(&found), [Some(true)], "{was}: {found}");
    }
}

#[test]
fn a_rename_masks_only_what_is_the_function() {
    let renamed = |old: &str, new: &str, was: &str, is: &str| {
        let before = method(old, &format!("        {was}\n"));
        let after = method(new, &format!("        {is}\n"));
        let found = one_commit("a.py", &format!("Store.{old}"), (2, 12), &before, &after);
        assert_eq!(found["outcome"], "followed", "{found}");
        edits(&found)
    };
    // A local and another object's member of the same name stay as they are.
    let same = "self.file.total()";
    assert_eq!(renamed("total", "add_up", same, same), [Some(false)]);
    assert_eq!(
        renamed("close", "shutdown", "close(seen)", "close(seen)"),
        [Some(false)]
    );
    // A call of itself follows the rename.
    assert_eq!(
        renamed(
            "save",
            "persist",
            "self.save(seen, 1)",
            "self.persist(seen, 1)"
        ),
        [Some(false)]
    );
    // Whether these are the function cannot be told.
    assert_eq!(
        renamed(
            "save",
            "persist",
            "self.db.save(seen)",
            "self.db.persist(seen)"
        ),
        [None]
    );
}

const RUN: &str = "export function run(a: Item[], b: Item[]) {
  b.forEach((item) => {
    const size = item.width * item.height;
    if (size > 10 && !item.hidden) {
      a.push({ name: item.name, size, at: item.position });
    }
  });
}
";

const FILTER: &str = "  const c = a.filter((entry) => {
    return entry.kind === \"draft\" || entry.owner == null;
  });
";

const REWRITTEN: &str = "  b.forEach((item) => {
    log.write(`${item.id}`, new Date(), [item.tags, item.parent]);
    while (item.queue.length) item.queue.pop()?.cancel(true);
    delete cache[item.key];
  });
}
";

#[test]
fn unnamed_functions_are_not_followed_by_their_order() {
    // Another closure comes before a rewritten one.
    let head = "export function run(a: Item[], b: Item[]) {\n";
    let after = format!("{head}{FILTER}{REWRITTEN}");
    let found = one_commit("a.ts", "run.<anonymous>", (2, 7), RUN, &after);
    assert_eq!(
        outcome(&found),
        ("ambiguous", "several_possible"),
        "{found}"
    );

    // Of two, the first is deleted and the second rewritten: neither is taken for the other.
    let second = "  a.map((x) => {
    return { key: x.key, label: x.label.trim(), total: x.n * 3 };
  });
}
";
    let before = RUN.replace("  });\n}\n", &format!("  }});\n{second}"));
    let after = format!(
        "{head}  a.map((x) => {{
    throw new RangeError(`no ${{x}}`, {{ cause: [typeof x, void 0] }});
  }});
}}
"
    );
    for (lines, ordinal) in [((2, 7), 0), ((8, 10), 1)] {
        let repo = Repo::new();
        repo.write("a.ts", &before);
        let base = repo.commit("base");
        repo.write("a.ts", &after);
        repo.commit("change");
        let request = Request {
            id: "one".to_owned(),
            start: base,
            path: "a.ts".to_owned(),
            name: "run.<anonymous>".to_owned(),
            ordinal,
            line: lines.0,
            end_line: lines.1,
            until: LATER,
        };
        let found = run(&repo, &[request], LATER).remove(0);
        assert_eq!(
            outcome(&found),
            ("ambiguous", "several_possible"),
            "{found}"
        );
    }
}

#[test]
fn jsx_text_counts_as_it_is_rendered() {
    let board = |open: &str, close: &str, pad: &str, text: &str| {
        format!(
            "export function Board({{ items }}: Props) {{
  return (
{open}    <ul>
{pad}      {{items.map((item) => (
{pad}        <li key={{item.id}} title={{item.title}} onClick={{() => open(item.id, item.board)}}>
{pad}          <span className=\"by\">
{pad}            {text} {{item.author}} on
{pad}            the {{item.board}} board
{pad}          </span>
{pad}        </li>
{pad}      ))}}
    </ul>
{close}  );
}}
"
        )
    };
    let before = board("", "", "", "Added by");
    for (after, want) in [
        (
            board("    <div>\n", "    </div>\n", "    ", "Added by"),
            vec![],
        ),
        (board("", "", "", "Made by"), vec![Some(true)]),
    ] {
        let found = one_commit("a.tsx", "Board.<anonymous>", (4, 11), &before, &after);
        assert_eq!(outcome(&found), ("followed", ""), "{found}");
        assert_eq!(edits(&found), want, "{found}");
    }
}

#[test]
fn renaming_a_named_function_value_is_no_edit() {
    let arrow = |name: &str| {
        format!(
            "const {name} = (items: Item[], limit: number) => {{
  let total = 0;
  const seen: string[] = [];
  for (const item of items) {{
    if (item.size > limit) {{
      seen.push(item.name);
      continue;
    }}
    total += item.size * 2;
  }}
  console.log(`${{total}} of ${{items.length}} items`);
  return {{ total, seen }};
}};
"
        )
    };
    let found = one_commit("a.ts", "sum", (1, 13), &arrow("sum"), &arrow("addUp"));
    assert_eq!(outcome(&found), ("followed", ""), "{found}");
    assert_eq!(edits(&found), [Some(false)], "{found}");
}

/// Commits the index as it is: what `add -A` would do to an entry that is no file is not wanted.
fn commit_index(repo: &Repo) -> String {
    git(&repo.root, &["commit", "-q", "-m", "no file"]);
    git(&repo.root, &["rev-parse", "HEAD"])
}

/// Puts a submodule or a link (`mode`) at `at` in the index.
fn no_file(repo: &Repo, mode: &str, object: &str, at: &str) {
    let entry = format!("{mode},{object},{at}");
    git(
        &repo.root,
        &["update-index", "--add", "--cacheinfo", &entry],
    );
}

/// A repository where `ignore = all` hides the submodule `at` from git's diff, or does not; and
/// what a submodule or a link (`mode`) there points to.
fn pointing(mode: &str, ignored: bool, at: &str) -> (Repo, String) {
    let repo = Repo::new();
    if ignored {
        repo.write(
            ".gitmodules",
            &format!("[submodule \"m\"]\n\tpath = {at}\n\turl = ./m\n\tignore = all\n"),
        );
    }
    repo.write("target", "other.py");
    let first = repo.commit("first");
    let object = if mode == "160000" {
        first
    } else {
        git(&repo.root, &["hash-object", "-w", "target"])
    };
    (repo, object)
}

const NO_FILES: [(&str, bool); 3] = [("160000", false), ("160000", true), ("120000", false)];

#[test]
fn a_path_that_becomes_no_file_is_unread_not_unchanged_or_removed() {
    for (mode, ignored) in NO_FILES {
        // The function's file itself, or the directory it is in.
        for (path, at) in [("a.py", "a.py"), ("lib/a.py", "lib")] {
            let (repo, object) = pointing(mode, ignored, at);
            std::fs::create_dir_all(repo.root.join("lib")).unwrap();
            repo.write(path, &total("total_a", ""));
            let base = repo.commit("base");
            git(&repo.root, &["update-index", "--force-remove", path]);
            repo.remove(path);
            no_file(&repo, mode, &object, at);
            let gone = commit_index(&repo);
            let found = run(
                &repo,
                &[request(&repo, &base, path, "total_a", LATER)],
                LATER,
            );
            let case = format!("{mode} {ignored} {path}: {}", found[0]);
            assert_eq!(outcome(&found[0]), ("incomplete", "unread"), "{case}");
            assert_eq!(found[0]["stopped"]["change"], gone.as_str(), "{case}");
            assert_eq!(found[0]["commits"], 0, "{case}");
        }
    }
}

#[test]
fn a_deletion_beside_a_new_submodule_or_link_is_not_verified() {
    for (mode, ignored) in NO_FILES {
        let (repo, object) = pointing(mode, ignored, "vendor");
        repo.write("a.py", &total("total_a", ""));
        repo.write("b.py", CHECK);
        let base = repo.commit("base");
        git(&repo.root, &["update-index", "--force-remove", "a.py"]);
        repo.remove("a.py");
        no_file(&repo, mode, &object, "vendor");
        commit_index(&repo);
        let requests = [
            request(&repo, &base, "a.py", "total_a", LATER),
            request(&repo, &base, "b.py", "gone", LATER),
        ];
        let found = run(&repo, &requests, LATER);
        let case = format!("{mode} {ignored}: {found:?}");
        assert_eq!(outcome(&found[0]), ("incomplete", "unread"), "{case}");
        // A function whose file the commit left is followed.
        assert_eq!(outcome(&found[1]), ("followed", ""), "{case}");
    }
}

#[test]
fn a_file_that_stops_being_read_is_unread_not_removed() {
    let code = total("total_a", "");
    for after in [
        format!("# @generated\n{code}"),
        format!("# @generated\n{}", total("total_a", EXTRA)),
        format!("{code}\nTABLE = \"{}\"\n", "x".repeat(200_000)),
    ] {
        let found = one_commit("a.py", "total_a", (1, code.lines().count()), &code, &after);
        let start: String = after.chars().take(200).collect();
        assert_eq!(
            outcome(&found),
            ("incomplete", "unread"),
            "{start}: {found}"
        );
    }
    // Read as before: the deletion is one.
    let found = one_commit("a.py", "total_a", (1, code.lines().count()), &code, CHECK);
    assert_eq!(outcome(&found), ("removed", "deleted"), "{found}");
}
