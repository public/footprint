#!/usr/bin/env python3
"""Known-answer, made-up data tests of the descriptive harness profile."""
import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('harness_profile', Path(__file__).with_name('harness_profile.py'))
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)


class Profile(unittest.TestCase):
    def test_raw_rule_roles_and_cached_label_coverage(self):
        labels = [{'run':'a','role':'read'}, {'run':'a','role':'thought','llm':'thought','llm_label':'plan'},
                  {'run':'b','role':'thought','llm':'thought'}]
        runs = [{'run':'a','task':'t1'}, {'run':'b','task':'t2'}]
        profile = m.profile(labels, runs)
        self.assertEqual(profile['steps'], 3)
        self.assertEqual(profile['rule_roles'], {'read':1,'thought':2})
        self.assertEqual(profile['needs_cached_label'], 2)
        self.assertEqual(profile['cached_label_present'], 1)
        self.assertEqual(profile['runs'], 2)
        self.assertEqual(profile['distinct_run_ids'], 2)
        self.assertEqual(profile['duplicate_run_rows'], 0)
        self.assertEqual(profile['tasks'], 2)


if __name__ == '__main__':
    unittest.main()
