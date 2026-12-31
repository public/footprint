"""Tests of match.py on made-up exposures and histories."""
import copy
import hashlib
import importlib.util
import json
import os
import pathlib
import subprocess
import tempfile
import unittest

spec = importlib.util.spec_from_file_location("match", pathlib.Path(__file__).with_name("match.py"))
match = importlib.util.module_from_spec(spec)
spec.loader.exec_module(match)

DAY = match.DAY
NOW = 1000 * DAY
# Commit n of the made-up history, a day apart but for the first, which is long before.
CHAIN = [(format(n + 1, "040x"), NOW - 400 * DAY if n == 0 else NOW - (200 - n) * DAY)
         for n in range(100)]
AT = 20  # the change under study: CHAIN[AT]


def function(name, path="a/x.py", tokens=100, clone=None):
    f = {"path": path, "name": name, "ordinal": 0, "line": 1, "end_line": 9,
         "language": "Python", "test": False, "tokens": tokens}
    return f if clone is None else dict(f, clone=clone)


def change(at=AT, member=None, candidates=(), removes=False):
    member = member or function("copy")
    edited = function("edited")
    return {"record": "change", "change": CHAIN[at][0], "parent": CHAIN[at - 1][0],
            "time": CHAIN[at][1], "merge": False, "status": "measured", "copies_missed": 1,
            "literal_cases_unread": 0, "edited_any_clone_group": True, "clone_groups_edited": 1,
            "exposure": {
                "members": [{"function": edited, "partners": [
                    {"function": member, "state": "omitted", "edited": False, "run": 60,
                     "tokens": 90}]}],
                "omitted": [member], "co_edited": [], "missed": True,
                "removal": {"removes_copies": removes, "pairs": [] if removes is False else [
                    {"a": edited, "b": member, "callee": None,
                     "state": "member_deleted" if removes else "ambiguous"}]},
                "dead_at_parent": {"incomplete": False, "files": []},
                "candidates": list(candidates),
                "unknown": ["removal"] if removes is None else []}}


def quiet(chain, at):
    """The row of a commit nothing is measured for."""
    measures = ("copies_missed", "literal_cases_unread", "edited_any_clone_group",
                "clone_groups_edited", "exposure")
    return {"record": "change", "change": chain[at][0],
            "parent": chain[at - 1][0] if at else None, "time": chain[at][1], "merge": False,
            "status": "no_code" if at else "root", **dict.fromkeys(measures)}


def exposures(*changes, chain=CHAIN, since=None, until=None):
    """The file of `chain`: `changes` first, then a quiet row for every other commit."""
    given = {c["change"] for c in changes}
    rows = [*changes, *[quiet(chain, at) for at, (c, t) in enumerate(chain)
                        if c not in given and (since is None or t >= since)
                        and (until is None or t < until)]]
    return [{"record": "header", "schema": match.check.SCHEMA, "fp_version": "0.1.0",
             "head": chain[-1][0], "since": since, "until": until, "shallow": False},
            *rows, {"record": "end", "changes": len(rows)}]


def past(c, f, edits=(), fix=(), born=False, start=0):
    return {"record": "function", "parent": c["parent"],
            "function": {k: f[k] for k in match.PLACE}, "from": CHAIN[start][0], "born": born,
            "edits": [{"change": CHAIN[n][0], "fix": n in fix} for n in edits]}


def history(*functions):
    return [{"record": "header", "schema": match.HISTORY}, *functions,
            {"record": "end", "functions": len(functions)}]


def plain(n, **kw):
    return function(f"c{n}", clone="none", **kw)


def known(c, *more):
    """History without edits for the member and candidates of `c`."""
    e = c["exposure"]
    return [past(c, f, *more) for f in e["omitted"] + e["candidates"]]


def run(changes, functions=None, project="p", snapshot=NOW, chain=CHAIN):
    return match.match_project(project, exposures(*changes, chain=chain),
                               None if functions is None else history(*functions), chain, False,
                               snapshot)


def names(row, arm="comparators"):
    return [f["name"] for f in row[arm]["drawn"]]


class Tests(unittest.TestCase):
    def test_up_to_three_are_drawn_the_same_whatever_the_order(self):
        c = change(candidates=[plain(n) for n in range(8)])
        sets, _ = run([c], known(c))
        self.assertEqual(len(names(sets[0])), 3)
        other = copy.deepcopy(c)
        other["exposure"]["candidates"].reverse()
        self.assertEqual(names(run([other], known(other)[::-1])[0][0]), names(sets[0]))
        found = [names(match.match_project("p", exposures(c), history(*known(c)), CHAIN, False,
                                           NOW, seed)[0][0]) for seed in range(20)]
        self.assertGreater(len({tuple(f) for f in found}), 1)

    def test_without_history_nothing_is_matched_and_nothing_is_zero(self):
        c = change(candidates=[plain(1)])
        for functions in (None, []):
            sets, attrition = run([c], functions)
            row = sets[0]
            self.assertEqual(row["reason"], "member_history_unknown")
            self.assertEqual(row["history_unknown"], "no_record")
            self.assertIsNone(row["stratum"]["edits"])
            self.assertIsNone(row["stratum"]["fix"])
            self.assertEqual(row["comparators"]["drawn"], [])
            self.assertEqual(row["comparators"]["pool"]["structural"], 1)
            summary = match.summary(sets, attrition)
            self.assertEqual(summary["rows"]["member_history_unknown"], 1)
            self.assertEqual(summary["unmatched"]["edits_unknown"], 1)
            self.assertEqual(summary["unmatched"]["edits"]["0"], 0)

    def test_history_that_does_not_reach_back_is_unknown(self):
        c = change(candidates=[plain(1)])
        member, candidate = c["exposure"]["omitted"][0], c["exposure"]["candidates"][0]
        # CHAIN[1] is within 180 days of the change.
        sets, _ = run([c], [past(c, member, start=1), past(c, candidate)])
        self.assertEqual(sets[0]["history_unknown"], "insufficient_history")
        sets, _ = run([c], [past(c, member), past(c, candidate, start=1)])
        self.assertEqual(sets[0]["comparators"]["reason"], "candidate_history_unknown")
        unsure = {"record": "function", "parent": c["parent"],
                  "function": {k: member[k] for k in match.PLACE}, "unknown": "ambiguous"}
        self.assertEqual(run([c], [unsure])[0][0]["history_unknown"], "producer_unknown")
        # Born inside the 180 days: the whole of it is known.
        sets, _ = run([c], [past(c, member, born=True, start=1),
                            past(c, candidate, born=True, start=2)])
        self.assertEqual(names(sets[0]), ["c1"])

    def test_future_information_is_refused(self):
        c = change(candidates=[plain(1)])
        member = c["exposure"]["omitted"][0]
        for at in (AT, AT + 1):  # the change itself, and a later commit
            with self.assertRaisesRegex(match.Invalid, "not information from before"):
                run([c], [past(c, member, edits=[at])])
        with self.assertRaisesRegex(match.Invalid, "after the parent"):
            run([c], [past(c, member, born=True, start=AT)])
        for where, key in ((1, "fixed_later"), (1, "fixed_ever")):
            found = exposures(copy.deepcopy(c))
            found[where][key] = True
            with self.assertRaises(match.Invalid):
                match.match_project("p", found, None, CHAIN, False, NOW)
        record = dict(past(c, member), fixed_later=True)
        with self.assertRaises(match.Invalid):
            run([c], [record])
        with self.assertRaisesRegex(match.Invalid, "no omitted copy or candidate"):
            run([c], [past(c, function("other"))])

    def test_later_changes_do_not_alter_earlier_sets(self):
        pool = [plain(n) for n in range(5)]
        first = change(candidates=pool)
        later = change(AT + 1, function("copy2"), pool)
        alone, _ = run([first], known(first))
        both, _ = run([first, later], known(first) + known(later))
        self.assertEqual(alone[0], both[0])
        # Without replacement: two are left for the second.
        self.assertEqual(len(names(both[1])), 2)
        self.assertFalse(set(names(both[0])) & set(names(both[1])))
        third = change(AT + 2, function("copy3"), pool)
        sets, _ = run([first, later, third], known(first) + known(later) + known(third))
        self.assertEqual(sets[2]["comparators"]["reason"], "all_used")

    def test_strata(self):
        wrong = [plain(1, path="b/y.py"), plain(2, tokens=142), plain(3), plain(4),
                 function("copy5", clone="edited_group")]
        c = change(candidates=[*wrong, plain(6, tokens=141), function("u", clone="untouched_group")])
        functions = [past(c, f, edits=[5] if f["name"] == "c3" else [5, 6] if f["name"] == "c4"
                          else [], fix=[5] if f["name"] == "c3" else [])
                     for f in c["exposure"]["omitted"] + c["exposure"]["candidates"]]
        sets, attrition = run([c], functions)
        self.assertEqual(names(sets[0]), ["c6"])
        self.assertEqual(names(sets[0], "untouched"), ["u"])
        balance = match.summary(sets, attrition)["arms"]["comparators"]["balance"]
        self.assertEqual(balance["variables"]["relation=same_file"]["smd"], 0.0)
        self.assertIsNone(balance["variables"]["tokens"]["smd"])
        self.assertEqual([match.edit_bin(n) for n in range(5)], ["0", "1", "2-3", "2-3", "4+"])

    def test_edits_older_than_180_days_are_not_counted(self):
        chain = list(CHAIN)
        chain[1] = (chain[1][0], NOW - 399 * DAY)
        c = change(candidates=[plain(1)])
        member, candidate = c["exposure"]["omitted"][0], c["exposure"]["candidates"][0]
        sets, _ = run([c], [past(c, member, edits=[1], fix=[1]), past(c, candidate)], chain=chain)
        self.assertEqual((sets[0]["stratum"]["edits"], sets[0]["stratum"]["fix"]), ("0", False))
        self.assertEqual(names(sets[0]), ["c1"])

    def test_repeats_removals_and_the_period(self):
        first, again = change(), change(AT + 1)
        removal = change(AT + 2, function("r"), removes=True)
        unsure = change(AT + 3, function("s"), removes=None)
        far = change(90, candidates=[])  # 61 days and more after the first
        sets, attrition = run([first, again, removal, unsure, far])
        self.assertEqual([s["reason"] for s in sets],
                         ["member_history_unknown", "repeat_within_60_days",
                          "member_history_unknown", "member_history_unknown"])
        self.assertTrue(sets[2]["removal_unknown"])
        self.assertEqual((attrition["measured"], attrition["removes_copies"]), (5, 1))
        # A snapshot at which the last change has not had its 60 days.
        _, attrition = run([first, far], snapshot=CHAIN[-1][1])
        self.assertEqual(attrition["measured"], 1)

    def test_an_unknown_candidate_is_no_empty_stratum(self):
        c = change(candidates=[plain(1), plain(2)])
        member, one, two = (c["exposure"]["omitted"] + c["exposure"]["candidates"])
        other = past(c, one, edits=[5])
        unsure = {"record": "function", "parent": c["parent"],
                  "function": {k: two[k] for k in match.PLACE}, "unknown": "ambiguous"}
        for second, reason in ((unsure, "candidate_history_unknown"),
                               (past(c, two, edits=[5]), "no_candidate_in_stratum")):
            sets, attrition = run([c], [past(c, member), other, second])
            self.assertEqual(sets[0]["comparators"]["reason"], reason)
            arm = match.summary(sets, attrition)["arms"]["comparators"]
            self.assertEqual({r: arm[r] for r in match.ARM_REASONS},
                             {r: int(r == reason) for r in match.ARM_REASONS})
        # One that could not be drawn again anyway changes nothing.
        first = change(candidates=[plain(1)])
        later = change(AT + 1, function("copy2"), [plain(1), plain(2)])
        unsure_later = {"record": "function", "parent": later["parent"],
                        "function": {k: one[k] for k in match.PLACE}, "unknown": "ambiguous"}
        sets, _ = run([first, later], known(first) + [
            past(later, later["exposure"]["omitted"][0]), unsure_later,
            past(later, two, edits=[5])])
        self.assertEqual(sets[1]["comparators"]["reason"], "no_candidate_in_stratum")

    def test_rows_must_be_the_history_of_the_period(self):
        c = change(candidates=[plain(1)])
        until, snapshot = CHAIN[-2][1], NOW - 50 * DAY

        def matched(found, at=NOW, shallow=False):
            end = {"record": "end", "changes": len(found) - 2}
            return match.match_project("p", [*found[:-1], end], None, CHAIN, shallow, at)

        def refused(found, why, at=NOW, shallow=False):
            with self.assertRaisesRegex(match.Invalid, why):
                matched(found, at, shallow)

        whole = exposures(c)
        _, attrition = matched(whole)
        self.assertEqual(attrition["root"] + attrition["no_code"] + attrition["measured"], 100)
        # A row of any status gone: the root's, a quiet one, a failed one, the newest.
        failed = [dict(r, status="failed") if r.get("change") == CHAIN[50][0] else r
                  for r in whole]
        self.assertEqual(matched(failed)[1]["failed"], 1)
        for gone in (CHAIN[0][0], CHAIN[50][0], CHAIN[-1][0]):
            refused([r for r in failed if r.get("change") != gone], "1 commits of the period")
        refused([*whole[:-1], whole[2], whole[-1]], "repeated change")
        refused([*whole[:-1], dict(quiet(CHAIN, 99), change="f" * 40), whole[-1]],
                "not this history")
        bounded = exposures(c, since=NOW - 500 * DAY, until=until)
        matched(bounded, snapshot)
        refused([*bounded[:-1], quiet(CHAIN, 98), bounded[-1]], "outside the file's since",
                snapshot)
        # A shallow clone must reach past the start of the period: what it hides is in it else.
        refused(whole, "shallow", shallow=True)
        matched(whole, NOW + 26 * DAY, shallow=True)

    def test_projects_are_drawn_apart(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, chain = repository(tmp)
            pool = [plain(n) for n in range(3)]
            c = change(1, candidates=pool)
            c.update(change=chain[1][0], parent=chain[0][0], time=chain[1][1])
            found = exposures(c, chain=chain)
            write(f"{tmp}/e", found)
            write(f"{tmp}/h", history(*[dict(f, parent=chain[0][0], **{"from": chain[0][0]},
                                             born=True) for f in known(c)]))
            manifest = [{"project": p, "repo": repo, "exposures": f"{tmp}/e",
                         "history": f"{tmp}/h", "snapshot": chain[1][1] + 61 * DAY,
                         "head": chain[-1][0], "since": None, "until": None}
                        for p in ("one", "two")]
            write(f"{tmp}/m", manifest)
            self.assertEqual(match.main([f"{tmp}/m", f"{tmp}/out"]), 0)
            out = pathlib.Path(f"{tmp}/out").read_bytes()
            write(f"{tmp}/m", manifest[::-1])
            self.assertEqual(match.main([f"{tmp}/m", f"{tmp}/again"]), 0)
            self.assertEqual(out, pathlib.Path(f"{tmp}/again").read_bytes())
            records = [json.loads(line) for line in out.splitlines()]
            sets = [r for r in records if r["record"] == "set"]
            self.assertEqual([len(s["comparators"]["drawn"]) for s in sets], [3, 3])
            self.assertEqual(records[-2]["pooled"]["rows"]["changes"], 2)
            self.assertEqual(records[0]["inputs"][0]["exposures_sha256"],
                             hashlib.sha256(pathlib.Path(f"{tmp}/e").read_bytes()).hexdigest())
            # A file made at another head, or with other bounds, is not matched.
            for key, value in (("head", chain[0][0]), ("since", 0), ("until", 10 ** 9)):
                write(f"{tmp}/m", [dict(manifest[0], **{key: value})])
                self.assertEqual(match.main([f"{tmp}/m", f"{tmp}/other"]), 1, key)
                self.assertFalse(os.path.exists(f"{tmp}/other"))
            write(f"{tmp}/m", manifest)
            write(f"{tmp}/h", history(dict(known(c)[0], parent=chain[0][0])))
            self.assertEqual(match.main([f"{tmp}/m", f"{tmp}/bad"]), 1)
            self.assertFalse(os.path.exists(f"{tmp}/bad"))


def repository(tmp):
    repo = f"{tmp}/repo"
    env = dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.invalid",
               GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.invalid",
               GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")
    subprocess.run(["git", "init", "-q", repo], check=True, env=env)
    for n in (1, 2):
        dated = dict(env, GIT_COMMITTER_DATE=f"@{n * DAY} +0000")
        subprocess.run(["git", "-C", repo, "commit", "-q", "--allow-empty", "-m", str(n)],
                       check=True, env=dated)
    return repo, match.first_parent(repo, "HEAD")[0]


def write(path, records):
    pathlib.Path(path).write_text("".join(json.dumps(r) + "\n" for r in records), encoding="utf-8")


if __name__ == "__main__":
    unittest.main()
