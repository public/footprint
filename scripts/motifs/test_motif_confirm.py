#!/usr/bin/env python3
"""Known-answer tests for the locked confirmation and multiplicity gates."""
import importlib.util
import os
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).parent))
if os.environ.get('RESEARCH_WHEELS'):
    sys.path.insert(0, os.environ['RESEARCH_WHEELS'])
spec = importlib.util.spec_from_file_location('motif_confirm', Path(__file__).with_name('motif_confirm.py'))
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)


class Confirmation(unittest.TestCase):
    def test_fdr_family_and_holdout_direction(self):
        original = m.conditional_logit
        def fake(rows):
            marker = rows[0]['marker']
            if marker == 'unestimable':
                return {'status':'unestimable', 'informative_strata':0}
            return {'status':'ok', 'pvalue':0.001, 'odds_ratio':(2 if marker != 'opposite' else 0.5),
                    'interval':(1.1,3.0), 'informative_strata':(2 if rows[0]['held'] else 4)}
        m.conditional_logit = fake
        try:
            train = [[{'marker':'strong','held':False}], [{'marker':'unestimable','held':False}]]
            held = [[{'marker':'opposite','held':True}], [{'marker':'strong','held':True}]]
            events = []
            result = m.confirm(train, held, lambda phase, index, value: events.append((phase, index)))
            self.assertEqual(events, [('discovery',0),('discovery',1),('heldout',0)])
            self.assertAlmostEqual(result[0]['discovery']['qvalue'], .002)
            self.assertTrue(result[0]['advanced'])
            self.assertFalse(result[0]['heldout_confirmed'])
            self.assertFalse(result[1]['advanced'])
            self.assertIsNone(result[1]['heldout'])
        finally:
            m.conditional_logit = original

    def test_motif_rows_do_not_shift_candidate_indices(self):
        rows = [{'task':'t', 'config':'c', 'passed':1, 'length':5, 'motifs':[0,1], 'turns':7, 'tokens':12}]
        self.assertEqual(m.select_motif(rows, 1)[0]['motif'], 1)
        self.assertEqual(m.select_motif(rows, 0)[0]['motif'], 0)
        self.assertNotIn('motif', rows[0])

    def test_summary_preserves_unestimable_checks_and_cost(self):
        rows = [{'task':'a', 'config':'c', 'passed':1, 'motifs':[0], 'length':1, 'turns':2, 'tokens':3},
                {'task':'a', 'config':'c', 'passed':1, 'motifs':[1], 'length':2, 'turns':5, 'tokens':8}]
        result = m.summarize(rows, 0)
        self.assertEqual(result['task_mh']['status'], 'unestimable')
        self.assertEqual(result['task_config_mh']['status'], 'unestimable')
        self.assertEqual(result['passing_turns']['difference'], 3)
        self.assertEqual(result['passing_tokens']['difference'], 5)

    def test_external_only_tests_heldout_confirmed_and_same_direction(self):
        original = m.conditional_logit
        m.conditional_logit = lambda rows: {'status':'ok', 'pvalue':.01, 'odds_ratio':2,
                                             'informative_strata':2}
        try:
            prior = [{'discovery':{'odds_ratio':2}, 'heldout_confirmed':True},
                     {'discovery':{'odds_ratio':2}, 'heldout_confirmed':False}]
            results = m.external(prior, [[{'anything':1}], []])
            self.assertTrue(results[0]['cross_confirmed'])
            self.assertIsNone(results[1]['estimate'])
        finally:
            m.conditional_logit = original

    def test_empty_families(self):
        self.assertEqual(m.confirm([], []), [])
        with self.assertRaises(ValueError): m.confirm([[]], [])


if __name__ == '__main__':
    unittest.main()
