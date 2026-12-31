"""Tests of freeze.py and blind.py on made-up repositories and files."""
import copy
import importlib.util
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import time
import unittest
import unittest.mock

HERE = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("freeze", HERE / "freeze.py")
freeze = importlib.util.module_from_spec(spec)
spec.loader.exec_module(freeze)
blind, DAY = freeze.blind, freeze.DAY

SNAPSHOT = "2027-03-01T00:00:00Z"
T = freeze.utc(SNAPSHOT, "T")
SINCE, UNTIL = T - 425 * DAY, T - 60 * DAY
SECRET = "SENTINEL-OUTCOME"
ENV = dict({k: v for k, v in os.environ.items() if not k.startswith("GIT_")}, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.invalid",
           GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.invalid",
           GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")


def git(repo, *args, at=None):
    env = ENV if at is None else dict(ENV, GIT_COMMITTER_DATE=f"@{at} +0000")
    return subprocess.run(["git", "-C", str(repo), *args], check=True, env=env,
                          capture_output=True, text=True).stdout.strip()


def repository(path, times):
    git(".", "init", "-q", "-b", "main", str(path))
    for n, at in enumerate(times):
        git(path, "commit", "-q", "--allow-empty", "-m", str(n), at=at)
    return git(path, "rev-parse", "HEAD")


def row(change):
    """A dump row with an outcome in every field that carries one."""
    measures = {key: 0 for key in blind.MEASURES}
    measures.update(pairs_added=[], copies_left_out=[], repeat_places_added=[],
                    repeat_places_left_out=[], edited_any_clone_group=False, dead=None)
    return {"change": change, "time": 5, "change_measures": measures,
            "values": {"patch_lines": 3, "later_fixes": SECRET},
            "fixed_later": SECRET, "fixed_ever": SECRET, "observed": SECRET,
            "clone_history": [{"event": SECRET}]}


class Fixture:
    """A tool checkout, one project, an archive and the manifest that freezes them."""

    def __init__(self, tmp, times=(SINCE - DAY, SINCE + DAY, UNTIL - DAY, T - DAY)):
        self.tmp = pathlib.Path(tmp)
        self.tool, self.repo = self.tmp / "tool", self.tmp / "project"
        git(".", "init", "-q", "-b", "main", str(self.tool))
        (self.tool / "Cargo.toml").write_text('[package]\nversion = "0.1.0"\n')
        git(self.tool, "add", "-A")
        git(self.tool, "commit", "-q", "-m", "tool")
        head = repository(self.repo, times)
        git(self.repo, "remote", "add", "origin", "https://example.invalid/o/p.git")
        (self.tmp / "text.tar").write_bytes(b"archive")
        revision = git(self.tool, "rev-parse", "HEAD")
        self.freeze = {
            "schema": freeze.SCHEMA,
            "revisions": dict.fromkeys(freeze.REVISIONS, revision),
            "fp_version": "0.1.0",
            "seeds": dict(freeze.SEEDS),
            "commands": dict(freeze.COMMANDS),
            "archives": [{"package": "p-text", "version": "1", "file": "text.tar",
                          "sha256": freeze.sha256(self.tmp / "text.tar")}],
            "projects": [{"id": "o/p", "remote": "https://example.invalid/o/p.git",
                          "default_branch": "main", "head": head,
                          "pin": f"{head}\trefs/heads/main", "snapshot": SNAPSHOT,
                          "since": SINCE, "until": UNTIL, "max_changes": 3}]}
        self.repos = {"o/p": str(self.repo)}
        self.calls, self.envs = [], []
        self.exposure_header = {}
        self.moves = False

    def runner(self, argv, cwd, env, stdout=None, stderr=None):
        """Stands in for the three builds; the matcher is the real one."""
        self.calls.append(argv)
        self.envs.append(env)
        release = pathlib.Path(env["CARGO_TARGET_DIR"]) / "release"
        (release / "examples").mkdir(parents=True, exist_ok=True)
        for name in ("fp", "examples/copy-exposures", "examples/copy-history"):
            (release / name).write_bytes(name.encode())
        p = self.freeze["projects"][0]
        chain = [(c, int(t)) for c, t in (line.split() for line in freeze.git(
            self.repo, "log", "--first-parent", "--reverse", "--format=%H %ct",
            p["head"]).splitlines())]
        if argv[0] == "cargo":
            out = pathlib.Path(argv[argv.index("--dump") + 1])
            out.write_text("".join(json.dumps(row(c)) + "\n" for c, _ in chain[1:]))
            stdout.write(SECRET.encode())
            return 0
        name = pathlib.Path(argv[3]).name
        if name == "extract.py":
            header = {"record": "header", "schema": "fp-copy-exposures/1", "fp_version": "0.1.0",
                      "head": p["head"], "since": p["since"], "until": p["until"],
                      "shallow": False, **self.exposure_header}
            rows = [{"record": "change", "change": c, "parent": chain[n - 1][0], "time": t,
                     "merge": False, "status": "no_code", "copies_missed": None,
                     "literal_cases_unread": None, "edited_any_clone_group": None,
                     "clone_groups_edited": None, "exposure": None}
                    for n, (c, t) in enumerate(chain) if p["since"] <= t < p["until"]]
            write(argv[6], [header, *rows, {"record": "end", "changes": len(rows)}])
        elif name == "history.py":
            write(argv[6], [{"record": "header", "schema": "fp-copy-history/1"},
                            {"record": "end", "functions": 0}])
            if self.moves:
                git(self.repo, "commit", "-q", "--allow-empty", "-m", "later", at=T - 1)
        else:
            return subprocess.run([*argv[:3], str(HERE / name), *argv[4:]], env=env).returncode
        return 0

    def run(self, work="work"):
        write(self.tmp / "freeze.json", [self.freeze])
        freeze.run(self.tmp / "freeze.json", self.repos, self.tmp / work, self.tmp, self.tool,
                   self.runner)
        return self.tmp / work


def write(path, records):
    pathlib.Path(path).write_text("".join(json.dumps(r) + "\n" for r in records))


class Manifest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.f = Fixture(tmp.name)

    def refused(self, message, change):
        found = copy.deepcopy(self.f.freeze)
        change(found, found["projects"][0])
        with self.assertRaisesRegex(freeze.Invalid, message):
            freeze.check(found)

    def test_the_manifest_alone(self):
        freeze.check(self.f.freeze)
        self.refused("unknown", lambda f, p: p.update(extra=1))
        self.refused("not filled in", lambda f, p: p.update(head="<full commit id>"))
        self.refused("malformed", lambda f, p: p.update(head=p["head"][:12]))
        self.refused("ls-remote", lambda f, p: p.update(pin="0" * 40 + "\trefs/heads/main"))
        self.refused("since and until", lambda f, p: p.update(since=p["since"] + 1))
        self.refused("since and until", lambda f, p: p.update(until=T))
        self.refused("YYYY", lambda f, p: p.update(snapshot="2027-03-01"))
        self.refused("one commit", lambda f, p: f["revisions"].update(matcher="0" * 40))
        self.refused("seeds", lambda f, p: f["seeds"].update(matching=1))
        self.refused("commands", lambda f, p: f["commands"].update(dump="fp calibrate"))
        self.refused("twice", lambda f, p: f["projects"].append(
            dict(p, id="O/P", remote=p["remote"].replace("o/p", "O/P"))))
        self.refused("project id", lambda f, p: p.update(remote="https://example.invalid/x/p.git"))

    def test_the_template_is_the_shape_and_is_not_filled_in(self):
        template = freeze.read_json(HERE / "freeze.template.json")
        self.assertEqual(set(template), set(self.f.freeze))
        self.assertEqual(set(template["projects"][0]), set(self.f.freeze["projects"][0]))
        self.assertEqual(template["commands"], freeze.COMMANDS)
        self.assertEqual(template["seeds"], freeze.SEEDS)
        with self.assertRaisesRegex(freeze.Invalid, "not filled in"):
            freeze.check(template)


class Verify(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.f = Fixture(tmp.name)

    def refused(self, message):
        with self.assertRaisesRegex(freeze.Invalid, message):
            freeze.verify(self.f.freeze, self.f.repos, self.f.tmp, self.f.tool)

    def test_what_is_on_disk_is_what_was_frozen(self):
        found = freeze.verify(self.f.freeze, self.f.repos, self.f.tmp, self.f.tool)
        self.assertEqual(found["o/p"][1], {"in_425_days": 3, "max_changes": 3})

    def test_an_older_or_newer_head_is_refused(self):
        for ref in ("HEAD~1", "HEAD"):
            if ref == "HEAD":
                git(self.f.repo, "commit", "-q", "--allow-empty", "-m", "new", at=T - 1)
            else:
                git(self.f.repo, "reset", "-q", "--hard", ref)
            self.refused("not at the pinned head")
            git(self.f.repo, "reset", "-q", "--hard", self.f.freeze["projects"][0]["head"])

    def test_other_states_are_refused(self):
        p = self.f.freeze["projects"][0]
        git(self.f.repo, "remote", "set-url", "origin", "https://example.invalid/fork.git")
        self.refused("remote")
        git(self.f.repo, "remote", "set-url", "origin", p["remote"])
        git(self.f.repo, "switch", "-q", "-c", "side")
        self.refused("default branch")
        git(self.f.repo, "switch", "-q", "main")
        (self.f.repo / "footprint.toml").write_text("")
        self.refused("has changes")
        (self.f.repo / "footprint.toml").unlink()
        git(self.f.repo, "replace", "HEAD~1", "HEAD~2")
        self.refused("replace refs")
        git(self.f.repo, "replace", "-d", git(self.f.repo, "rev-parse", "HEAD~1"))
        p["max_changes"] = 4
        self.refused("max_changes must be 3")
        p["max_changes"] = 3
        (self.f.tmp / "text.tar").write_bytes(b"newer")
        self.refused("archive")
        (self.f.tmp / "text.tar").write_bytes(b"archive")
        (self.f.tool / "new").write_text("")
        self.refused("has changes")
        git(self.f.tool, "add", "-A")
        git(self.f.tool, "commit", "-q", "-m", "moved on")
        self.refused("frozen revision")

    def test_a_clock_out_of_order_widens_the_dump(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        f = Fixture(tmp.name, times=(SINCE + DAY, SINCE - DAY, T - DAY))
        f.freeze["projects"][0]["max_changes"] = 3
        found = freeze.verify(f.freeze, f.repos, f.tmp, f.tool)
        self.assertEqual(found["o/p"][1], {"in_425_days": 2, "max_changes": 3})

    def test_a_head_after_the_snapshot_is_refused(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.f = Fixture(tmp.name, times=(SINCE + DAY, T + 1))
        self.refused("later than the snapshot")


class Run(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.f = Fixture(tmp.name)

    def test_outcomes_stay_in_the_restricted_directory(self):
        work = self.f.run()
        restricted, view = work / "restricted", work / "view"
        for private in (restricted, restricted / "o__p"):
            self.assertEqual(private.stat().st_mode & 0o077, 0)
        receipt = json.loads((view / "receipt.json").read_text())
        self.assertEqual(receipt["freeze_sha256"], freeze.sha256(self.f.tmp / "freeze.json"))
        self.assertEqual(len(receipt["binaries_sha256"]), 3)
        self.assertIn(SECRET, (restricted / "o__p" / "dump.jsonl").read_text())
        self.assertIn(SECRET, (restricted / "o__p" / "dump.out").read_text())
        files = [path for path in view.rglob("*") if path.is_file()]
        self.assertEqual(sorted(path.name for path in files),
                         ["dump-view.jsonl", "exposures.jsonl", "history.jsonl",
                          "match-manifest.jsonl", "matches.jsonl", "receipt.json"])
        for path in files:
            text = path.read_text()
            for word in (SECRET, "fixed_later", "fixed_ever", "observed", "clone_history"):
                self.assertNotIn(word, text, path.name)
        seen = json.loads((view / "o__p" / "dump-view.jsonl").read_text().splitlines()[0])
        self.assertEqual(sorted(seen), ["change", "change_measures", "time", "values"])
        self.assertEqual(seen["values"], dict.fromkeys(blind.SIZES) | {"patch_lines": 3})
        p = self.f.freeze["projects"][0]
        dump, extract = self.f.calls[0], self.f.calls[1]
        self.assertEqual(dump[dump.index("--max-changes") + 1], "3")
        self.assertEqual(extract[6], str(view / "o__p" / "exposures.jsonl"))
        self.assertEqual(extract[-4:], ["--since", str(SINCE), "--until", str(UNTIL)])
        self.assertIn(p["head"], extract)
        self.assertFalse(any("follow" in word for call in self.f.calls for word in call[:4]))
        with self.assertRaisesRegex(freeze.Invalid, "exists already"):
            self.f.run()

    def test_what_is_inherited_does_not_choose_the_build(self):
        inherited = {"CARGO_TARGET_DIR": "/elsewhere", "CARGO_BUILD_TARGET_DIR": "/elsewhere",
                     "RUSTFLAGS": "--cfg x", "RUSTC_WRAPPER": "w", "RUSTC": "other",
                     "CARGO_ENCODED_RUSTFLAGS": "x", "GIT_DIR": "/elsewhere"}
        with unittest.mock.patch.dict(os.environ, inherited):
            work = self.f.run()
        for env in self.f.envs:
            self.assertEqual(env["CARGO_TARGET_DIR"], str(work.resolve() / "build"))
            self.assertEqual(env["RUSTC_WRAPPER"], "")
            for name in ("CARGO_BUILD_TARGET_DIR", "RUSTFLAGS", "RUSTC",
                         "CARGO_ENCODED_RUSTFLAGS", "GIT_DIR"):
                self.assertNotIn(name, env)

    def test_repos_that_is_no_object_is_refused(self):
        self.f.repos = [str(self.f.repo)]
        with self.assertRaisesRegex(freeze.Invalid, "REPOS"):
            self.f.run()

    def test_other_bounds_in_the_exposures_are_refused(self):
        for key, value in (("head", "0" * 40), ("since", None), ("until", T), ("shallow", True),
                           ("fp_version", "0.0.9")):
            self.f.exposure_header = {key: value}
            with self.assertRaisesRegex(freeze.Invalid, f"{key} is not frozen"):
                self.f.run(f"work-{key}")
            self.assertFalse((self.f.tmp / f"work-{key}" / "view" / "matches.jsonl").exists())

    def test_a_clone_that_moves_during_the_run_leaves_no_receipt(self):
        self.f.moves = True
        with self.assertRaisesRegex(freeze.Invalid, "not at the pinned head"):
            self.f.run()
        self.assertFalse((self.f.tmp / "work" / "view" / "receipt.json").exists())


class Blind(unittest.TestCase):
    def refused(self, change):
        found = row("a" * 40)
        change(found)
        with tempfile.TemporaryDirectory() as tmp:
            write(f"{tmp}/dump", [found])
            with self.assertRaises(blind.Refused) as caught:
                blind.blind(f"{tmp}/dump", f"{tmp}/view")
            self.assertNotIn(SECRET, str(caught.exception))
            self.assertFalse(os.path.exists(f"{tmp}/view"))

    def test_nothing_unknown_passes(self):
        definition = {"path": "a.py", "name": "f", "line": 1, "kind": "function",
                      "confidence": "high"}
        dead = dict.fromkeys(("added", "added_low", "orphaned", "orphaned_low",
                              "became_test_only"), 0)
        dead.update(added_defs=[definition], orphaned_defs=[], became_test_only_defs=[])
        found = row("a" * 40)
        found["change_measures"]["dead"] = dead
        self.assertEqual(blind.view(found)["change_measures"]["dead"], dead)
        self.refused(lambda r: r.update(later_fixed=SECRET))
        self.refused(lambda r: r.update(time=SECRET))
        self.refused(lambda r: r.update(change=SECRET))
        self.refused(lambda r: r["values"].update(patch_lines=SECRET))
        self.refused(lambda r: r["change_measures"].update(fixed=SECRET))
        self.refused(lambda r: r["change_measures"].update(copies_missed=SECRET))
        self.refused(lambda r: r["change_measures"].update(
            dead=dict(dead, added_defs=[dict(definition, fixed=SECRET)])))
        self.refused(lambda r: r["change_measures"].update(
            dead=dict(dead, added_defs=[dict(definition, confidence=SECRET)])))

    def test_an_earlier_view_is_not_left_to_pass_for_this_one(self):
        with tempfile.TemporaryDirectory() as tmp:
            write(f"{tmp}/dump", [row("a" * 40)])
            blind.blind(f"{tmp}/dump", f"{tmp}/view")
            with self.assertRaisesRegex(blind.Refused, "exists"):
                blind.blind(f"{tmp}/dump", f"{tmp}/view")

    def test_a_line_that_is_not_json_is_not_quoted(self):
        with tempfile.TemporaryDirectory() as tmp:
            pathlib.Path(f"{tmp}/dump").write_text(f'{{"{SECRET}": \n')
            done = subprocess.run([sys.executable, "-I", "-B", str(HERE / "blind.py"),
                                   f"{tmp}/dump", f"{tmp}/view"], capture_output=True, text=True)
            self.assertEqual(done.returncode, 1)
            self.assertNotIn(SECRET, done.stdout + done.stderr)


if __name__ == "__main__":
    unittest.main()
