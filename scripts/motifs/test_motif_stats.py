#!/usr/bin/env python3
"""Known-answer tests with made-up data, no trajectory outcomes."""
import importlib.util
import os
from pathlib import Path
import sys
import unittest

if os.environ.get('RESEARCH_WHEELS'):
    sys.path.insert(0, os.environ['RESEARCH_WHEELS'])
spec = importlib.util.spec_from_file_location('motif_stats', Path(__file__).with_name('motif_stats.py'))
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)


class Stats(unittest.TestCase):
    def test_bh_preserves_order_and_monotonicity(self):
        self.assertEqual(m.bh([0.04, 0.001, 0.03, 0.8]), [0.05333333333333334, 0.004, 0.05333333333333334, 0.8])

    def test_mantel_haenszel_known_answer(self):
        rows = []
        for task in ['one', 'two']:
            for motif, passed, n in [(1, 1, 6), (1, 0, 2), (0, 1, 2), (0, 0, 4)]:
                rows.extend({'task': task, 'config': 'A', 'motif': motif, 'passed': passed} for _ in range(n))
        result = m.mantel_haenszel(rows, ('task',))
        self.assertEqual(result['informative_strata'], 2)
        self.assertAlmostEqual(result['odds_ratio'], 6.0)
        self.assertLess(result['interval'][0], 6)
        self.assertGreater(result['interval'][1], 6)

    def test_conditional_logit_balanced_known_answer(self):
        rows = [{'task': f't{t}', 'motif': motif, 'passed': passed, 'length': length}
                for t in range(6) for motif in (0, 1) for passed in (0, 1)
                for length in (1, 2, 4, 8)]
        result = m.conditional_logit(rows)
        self.assertEqual(result['status'], 'ok')
        self.assertEqual(result['informative_strata'], 6)
        self.assertAlmostEqual(result['odds_ratio'], 1.0, places=4)
        self.assertLess(result['interval'][0], 1.0)
        self.assertGreater(result['interval'][1], 1.0)

    def test_empty_and_noninformative_are_unestimable(self):
        self.assertEqual(m.mantel_haenszel([], ('task',))['status'], 'unestimable')
        rows = [{'task':'t', 'config':'A', 'motif':1, 'passed':1}]
        self.assertEqual(m.mantel_haenszel(rows, ('task',))['status'], 'unestimable')
        self.assertEqual(m.conditional_logit(rows)['status'], 'unestimable')

    def test_passing_cost_only_and_task_weighting(self):
        rows = [{'task':'a','motif':0,'passed':1,'turns':2}, {'task':'a','motif':1,'passed':1,'turns':5},
                {'task':'b','motif':0,'passed':1,'turns':4}, {'task':'b','motif':1,'passed':1,'turns':7},
                {'task':'a','motif':1,'passed':0,'turns':1000}]
        result = m.passing_cost(rows, 'turns', repeats=30)
        self.assertEqual(result['tasks'], 2)
        self.assertEqual(result['difference'], 3.0)
        self.assertEqual(result['interval'], (3.0, 3.0))
        self.assertEqual(result['passing_runs'], 4)

    def test_fold_no_cross_contamination(self):
        rows = [{'task':f't{t}', 'config':f'c{c}'} for t in range(6) for c in range(6)]
        for task_fold in range(3):
            for config_fold in range(3):
                train, test = m.fold(rows, task_fold, config_fold)
                self.assertFalse({rows[i]['task'] for i in train} & {rows[i]['task'] for i in test})
                self.assertFalse({rows[i]['config'] for i in train} & {rows[i]['config'] for i in test})
                self.assertLessEqual(len(train) + len(test), len(rows))


if __name__ == '__main__':
    unittest.main()
