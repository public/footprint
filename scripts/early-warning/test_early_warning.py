#!/usr/bin/env python3
"""Known-answer tests on made-up runs. Needs RESEARCH_WHEELS, so CI does not run it."""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import early_warning as ew
import numpy as np


def step(n, role="read", result="ok"):
    return {"n": n, "role": role, "result": result, "target": "new", "test_file": False}


def run(task, i, failed, early="ok", length=15, config="a"):
    steps = [step(n, "edit" if n < 3 else "read", early if n < 3 else "ok") for n in range(length)]
    return {"task": task, "config": config, "model": "m", "failed": failed, "steps": steps}


class Known(unittest.TestCase):
    def test_nothing_after_step_k_is_a_feature(self):
        short = run("t", 0, True, length=11)
        long = run("t", 0, True, length=10)
        long["steps"] += [step(n, "test", "failed") for n in range(10, 90)]
        for kind in ew.MODELS:
            self.assertEqual(ew.features(short, 10, kind), ew.features(long, 10, kind), kind)

    def test_a_run_of_k_steps_is_left_out(self):
        runs = [run(t, i, i % 2 == 0, length=10 if i == 0 else 15) for t in "abc" for i in range(4)]
        out = ew.evaluate(runs, 10)
        self.assertEqual((out["runs"], out["left_out"], out["left_out_failed"]), (9, 3, 3))

    def test_the_held_out_task_does_not_train(self):
        runs = [run("a", i, True) for i in range(4)] + [run("b", i, False) for i in range(4)]
        p = ew.out_of_task(runs, 10, "majority")
        self.assertEqual(list(p), [0.0] * 4 + [1.0] * 4)

    def test_a_planted_early_sign_passes_the_rule(self):
        runs = [run(t, i, i % 2 == 0, "not_applied" if i % 2 == 0 else "ok")
                for t in "abcdefgh" for i in range(8)]
        out = ew.evaluate(runs, 10)
        self.assertTrue(out["rule"]["go_on"], out["rule"])
        self.assertEqual(out["models"]["candidate"]["warning"]["precision"], 1.0)
        self.assertEqual(out["models"]["candidate"]["warning"]["recall"], 1.0)

    def test_a_sign_the_configuration_already_gives_does_not(self):
        runs = [run(t, i, i % 2 == 0, "not_applied" if i % 2 == 0 else "ok", config=str(i % 2))
                for t in "abcdefgh" for i in range(8)]
        out = ew.evaluate(runs, 10)
        self.assertFalse(out["rule"]["go_on"], out["rule"])

    def test_threshold_and_auc(self):
        p = np.array([0.1] * 10 + [0.9] * 10)
        failed = np.array([False] * 10 + [True] * 10)
        self.assertEqual(ew.threshold(p, failed), 0.9)
        self.assertIsNone(ew.threshold(p, np.zeros(20, dtype=bool)))
        self.assertIsNone(ew.threshold(p[:9], failed[:9]))
        self.assertEqual(ew.auc(p, failed)[0], 1.0)
        self.assertEqual(ew.auc(p, failed, [0] * 10 + [1] * 10), (None, 0))


if __name__ == "__main__":
    unittest.main()
