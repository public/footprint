import copy
import importlib.util
import json
import pathlib
import unittest

spec = importlib.util.spec_from_file_location("check", pathlib.Path(__file__).with_name("check.py"))
check = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check)

A, B = "a" * 40, "b" * 40


def function(name):
    return {"path": "x.py", "name": name, "ordinal": 0, "line": 1, "end_line": 9,
            "language": "Python", "test": False, "tokens": 70}


def records():
    exposure = {
        "members": [{"function": function("f"), "partners": [
            {"function": function("g"), "state": "omitted", "edited": False, "run": 60,
             "tokens": 70}]}],
        "omitted": [function("g")],
        "co_edited": [],
        "missed": True,
        "removal": {"removes_copies": False, "pairs": []},
        "dead_at_parent": {"incomplete": False, "files": [
            {"path": "x.py", "status": "measured", "definitions": []}]},
        "candidates": [dict(function("h"), clone="none")],
        "unknown": [],
    }
    return [
        {"record": "header", "schema": check.SCHEMA, "fp_version": "0.1.0", "head": B,
         "since": None, "until": None, "shallow": False},
        {"record": "change", "change": B, "parent": A, "time": 1, "merge": False,
         "status": "measured", "copies_missed": 1, "literal_cases_unread": 0,
         "edited_any_clone_group": True, "clone_groups_edited": 1, "exposure": exposure},
        {"record": "end", "changes": 1},
    ]


def run(found):
    check.check([json.dumps(r) for r in found])


class Tests(unittest.TestCase):
    def test_a_whole_file_passes(self):
        run(records())

    def refused(self, edit):
        found = copy.deepcopy(records())
        edit(found)
        with self.assertRaises(check.Invalid):
            run(found)

    def test_a_cut_file_is_refused(self):
        self.refused(lambda r: r.pop())

    def test_short_ids_are_refused(self):
        self.refused(lambda r: r[1].update(change="abc123"))

    def test_an_unmeasured_change_has_no_exposure(self):
        self.refused(lambda r: r[1].update(status="failed"))

    def test_missed_is_not_false_when_a_copy_was_omitted(self):
        self.refused(lambda r: r[1]["exposure"].update(missed=False))

    def test_unknown_needs_a_reason(self):
        self.refused(lambda r: r[1]["exposure"]["removal"].update(removes_copies=None))

    def test_unmeasured_dead_code_is_null_not_empty(self):
        self.refused(lambda r: r[1]["exposure"]["dead_at_parent"]["files"][0].update(
            status="unsupported"))

    def test_extra_keys_are_refused(self):
        self.refused(lambda r: r[1]["exposure"].update(fixed_later=True))


def lineage():
    place = {"path": "x.py", "name": "f", "ordinal": 0, "line": 1, "end_line": 9}
    return [
        {"record": "header", "schema": check.LINEAGE, "fp_version": "0.1.0", "end": B,
         "observed": 5, "shallow": False},
        {"record": "function", "id": "one", "start": A, "until": 4, "selected": place,
         "outcome": "followed", "reason": None, "commits": 1, "last": place, "stopped": None,
         "events": [{"change": B, "time": 1, "merge": False, "in_window": True, "edited": True,
                     "place": place}]},
        {"record": "end", "functions": 1},
    ]


class LineageTests(unittest.TestCase):
    def test_a_whole_file_passes(self):
        run(lineage())

    def refused(self, **changed):
        found = copy.deepcopy(lineage())
        found[1].update(changed)
        with self.assertRaises(check.Invalid):
            run(found)

    def test_a_reason_belongs_to_its_outcome(self):
        self.refused(reason="deleted")

    def test_a_removal_says_where(self):
        self.refused(outcome="removed", reason="deleted")

    def test_no_fix_or_outcome_field_is_let_in(self):
        self.refused(fixed_later=True)


class HistoryTests(unittest.TestCase):
    def records(self, **changed):
        record = {"record": "function", "parent": A, "from": A, "born": False,
                  "edits": [{"change": B, "fix": True}],
                  "function": {"path": "x.py", "name": "f", "ordinal": 0, "line": 1,
                               "end_line": 9}}
        record.update(changed)
        return [{"record": "header", "schema": check.HISTORY}, record,
                {"record": "end", "functions": 1}]

    def test_a_whole_file_passes(self):
        run(self.records())

    def test_an_unknown_function_has_no_count(self):
        with self.assertRaises(check.Invalid):
            run(self.records(unknown="shallow"))

    def test_a_cut_file_is_refused(self):
        with self.assertRaises(check.Invalid):
            run(self.records()[:-1])


if __name__ == "__main__":
    unittest.main()
