#!/usr/bin/env python3
"""Synthetic checks for descriptive fold accounting."""
import importlib.util
import os
from pathlib import Path
import sys
import unittest
sys.path.insert(0, str(Path(__file__).parent))
if os.environ.get('RESEARCH_WHEELS'):
    sys.path.insert(0, os.environ['RESEARCH_WHEELS'])
spec = importlib.util.spec_from_file_location('fold_summary', Path(__file__).with_name('fold_summary.py'))
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)


class Folds(unittest.TestCase):
    def test_prevalence_for_all_disjoint_folds(self):
        rows = [{'task':f't{t}', 'config':f'c{c}', 'passed':y} for t in range(9) for c in range(9) for y in (0,1)]
        folds = m.summarize(rows)
        self.assertEqual(len(folds), 9)
        for item in folds:
            if item['train_runs']:
                self.assertEqual(item['train_prevalence'], .5)
            if item['test_runs']:
                self.assertEqual(item['test_prevalence'], .5)
            self.assertLessEqual(item['train_runs'] + item['test_runs'], len(rows))


if __name__ == '__main__':
    unittest.main()
