#!/usr/bin/env python3
"""covariates.py on a synthetic repository and pull requests. Needs git and fp (FP=path)."""

import gzip
import json
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
FP = os.environ.get("FP", "fp")
BODY = "Generated with a secret-body-marker"


class Covariates(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = tmp.name
        self.clone = os.path.join(self.dir, "clone")
        self.git("init", "-q", "-b", "main", self.clone, at=self.dir)
        plain = self.commit("add the reader")
        typed = self.commit("fix: close the file")
        worded = self.commit("a bug in the reader")
        bot = self.commit("chore: bump", email="dependabot[bot]@users.noreply.github.com")
        trailer = self.commit("more\n\nCo-authored-by: Claude <noreply@example.com>")
        self.git("switch", "-q", "-c", "side")
        side = self.commit("on the side")
        self.git("switch", "-q", "main")
        self.git("merge", "-q", "--no-ff", "-m", "Merge the side", "side")
        self.head = self.git("rev-parse", "HEAD")
        self.side = side
        self.ids = [plain, typed, worded, bot, trailer, self.head]
        self.dump = self.write_dump([{"change": c, "time": 1, "change_measures": None,
                                      "values": {"patch_lines": 3.0, "code_files_changed": 1.0,
                                                 "modules_spanned": 1.0}}
                                     for c in self.ids])
        self.prs = os.path.join(self.dir, "prs.jsonl.gz")
        with gzip.open(self.prs, "wt") as f:
            for pr in ({"number": 1, "merge_commit": typed, "author": {"login": "someone"},
                        "body": "plain"},
                       {"number": 2, "merge_commit": bot,
                        "author": {"login": "updater", "bot": True}},
                       {"number": 3, "head": side, "author": {"login": "someone"}, "body": BODY}):
                f.write(json.dumps(pr) + "\n")
        # Reading either would fail: they are not gzip files.
        for name in ("reviews.jsonl.gz", "review_comments.jsonl.gz"):
            with open(os.path.join(self.dir, name), "w") as f:
                f.write("review outcomes")

    def git(self, *args, at=None):
        env = {**os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
               "GIT_AUTHOR_NAME": "A", "GIT_AUTHOR_EMAIL": "a@example.com",
               "GIT_COMMITTER_NAME": "A", "GIT_COMMITTER_EMAIL": "a@example.com"}
        return subprocess.run(["git", "-C", at or self.clone, *args], check=True, env=env,
                              capture_output=True, text=True).stdout.strip()

    def commit(self, message, email="a@example.com"):
        self.git("commit", "-q", "--allow-empty", "-m", message, f"--author=A <{email}>")
        return self.git("rev-parse", "HEAD")

    def write_dump(self, rows):
        path = os.path.join(self.dir, "dump.jsonl")
        with open(path, "w") as f:
            for row in rows:
                f.write(json.dumps(row) + "\n")
        return path

    def command(self, clone, out):
        return [sys.executable, "-I", "-B", os.path.join(HERE, "covariates.py"), self.dump,
                self.prs, clone, self.head, out, "--project", "o/n", "--fp", FP]

    def run_tool(self, clone=None):
        out = os.path.join(self.dir, "out.jsonl")
        p = subprocess.run(self.command(clone or self.clone, out), capture_output=True, text=True)
        if p.returncode:
            self.assertFalse(os.path.exists(out))
            return p.stderr, None
        with open(out) as f:
            text = f.read()
        return text, [json.loads(line) for line in text.splitlines()]

    def test_rows(self):
        text, rows = self.run_tool()
        self.assertIsNotNone(rows, text)
        self.assertEqual([r["change"] for r in rows], self.ids)
        self.assertEqual(rows[0], {
            "project": "o/n", "change": self.ids[0], "patch_lines": 3.0,
            "code_files_changed": 1.0, "modules_spanned": 1.0, "pr_join": "unjoined",
            "agent_rule": None, "commit_bot": False, "pr_bot": None, "fix": "none"})
        got = [(r["pr_join"], r["agent_rule"], r["commit_bot"], r["pr_bot"], r["fix"])
               for r in rows[1:]]
        self.assertEqual(got, [
            ("merge_commit", None, False, False, "type"),
            ("unjoined", None, False, None, "keyword"),
            # join's rules call any "[bot]" an agent; the bot fields keep it apart.
            ("merge_commit", "commit-author", True, True, "none"),
            ("unjoined", "co-author", False, None, "none"),
            ("second_parent", "pr-body", False, False, "none"),
        ])
        for hidden in (BODY, "secret", "example.com", "close the file", "someone"):
            self.assertNotIn(hidden, text)

    def write_prs(self, *prs):
        with gzip.open(self.prs, "wt") as f:
            for pr in prs:
                f.write(json.dumps(pr) + "\n")

    def test_an_unknown_author_is_not_a_non_bot(self):
        change = self.ids[1]
        self.write_dump([{"change": change}])
        for author, want in (({"login": "someone", "bot": False}, False),
                             ({"login": "x[bot]", "bot": False}, True),
                             ({"login": None, "bot": True}, True),
                             ({"login": None, "bot": False}, None),
                             ({"login": ""}, None),
                             (None, None)):
            with self.subTest(author=author):
                self.write_prs({"number": 1, "merge_commit": change, "author": author})
                _, rows = self.run_tool()
                self.assertEqual((rows[0]["pr_join"], rows[0]["pr_bot"]), ("merge_commit", want))
                os.remove(os.path.join(self.dir, "out.jsonl"))
        self.write_prs()
        _, rows = self.run_tool()
        self.assertEqual((rows[0]["pr_join"], rows[0]["pr_bot"]), ("unjoined", None))

    def test_a_malformed_author_is_refused(self):
        for author in ("someone", {"login": 7}, {"login": "a", "bot": "false"}):
            with self.subTest(author=author):
                self.write_prs({"number": 1, "merge_commit": self.ids[1], "author": author})
                text, rows = self.run_tool()
                self.assertIsNone(rows)
                self.assertIn("malformed author", text)

    def test_an_earlier_output_is_not_taken_for_a_new_one(self):
        out = os.path.join(self.dir, "out.jsonl")
        with open(out, "w") as f:
            f.write("earlier")
        p = subprocess.run(self.command(self.clone, out), capture_output=True, text=True)
        self.assertEqual(p.returncode, 1)
        self.assertIn("exists already", p.stderr)
        with open(out) as f:
            self.assertEqual(f.read(), "earlier")

    def test_a_size_the_dump_lacks_is_unknown(self):
        self.write_dump([{"change": self.ids[0], "values": {"patch_lines": None}}])
        _, rows = self.run_tool()
        self.assertEqual([rows[0][k] for k in ("patch_lines", "code_files_changed",
                                               "modules_spanned")], [None] * 3)

    def test_refused(self):
        good = {"change": self.ids[0], "values": {}}
        for rows, why in (
                ([{**good, "fixed_later": False}], "fixed_later"),
                ([{**good, "clone_history": []}], "clone_history"),
                ([{**good, "fixed_ever": None}], "fixed_ever"),
                ([good, good], "listed twice"),
                ([[good]], "not an object"),
                ([{**good, "values": None}], "values is not an object"),
                ([{**good, "values": []}], "values is not an object"),
                ([{**good, "values": {"patch_lines": "3"}}], "values.patch_lines"),
                ([{**good, "values": {"modules_spanned": True}}], "values.modules_spanned"),
                ([{**good, "values": {"code_files_changed": float("nan")}}],
                 "values.code_files_changed"),
                ([{"change": 10 ** 40}], "full commit id"),
                ([{"change": self.ids[0][:12]}], "full commit id"),
                ([{"change": self.side}], "first-parent"),
        ):
            with self.subTest(why):
                self.write_dump(rows)
                text, got = self.run_tool()
                self.assertIsNone(got)
                self.assertIn(why, text)

    def test_a_shallow_clone_is_refused(self):
        shallow = os.path.join(self.dir, "shallow")
        self.git("clone", "-q", "--depth", "1", "file://" + self.clone, shallow, at=self.dir)
        self.write_dump([{"change": self.head}])
        text, rows = self.run_tool(shallow)
        self.assertIsNone(rows)
        self.assertIn("shallow", text)


if __name__ == "__main__":
    unittest.main()
