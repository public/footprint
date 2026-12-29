#!/usr/bin/env python3
"""Made-up-only tests of the preregistered standard estimators."""
import importlib.util
import json
import os
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).parent))
if os.environ.get('RESEARCH_WHEELS'):
    sys.path.insert(0, os.environ['RESEARCH_WHEELS'])
spec = importlib.util.spec_from_file_location('motif_models', Path(__file__).with_name('motif_models.py'))
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)


class Models(unittest.TestCase):
    def test_hmm_fixed_vocabulary_and_binary_candidates(self):
        sequences = [('a','a','a','b','b','b') for _ in range(10)]
        model, vocabulary, info = m.fit_hmm(sequences)
        self.assertEqual(len(vocabulary), 2)
        self.assertEqual(info['states'], 3)
        decoder = m.decoder_for_unknown(model, len(vocabulary))
        unknown_sequence = m.np.asarray([[vocabulary['a']], [len(vocabulary)], [vocabulary['b']]])
        self.assertTrue(m.np.isfinite(decoder.score(unknown_sequence)))
        self.assertTrue(m.np.allclose(decoder.emissionprob_[:, len(vocabulary)], 1e-12, rtol=1e-9, atol=0))
        self.assertEqual(model.emissionprob_[:, len(vocabulary)].tolist(), [0., 0., 0.])
        from unittest.mock import patch
        with patch.object(m, 'decoder_for_unknown', wraps=m.decoder_for_unknown) as use_decoder:
            features = m.hmm_features(model, vocabulary, ('a','unknown','b'))
            use_decoder.assert_called_once_with(model, len(vocabulary))
        with patch.object(m, 'decoder_for_unknown', wraps=m.decoder_for_unknown) as use_decoder:
            m.hmm_features(model, vocabulary, ('a','b'))
            use_decoder.assert_not_called()
        self.assertEqual(len(features), 12)
        self.assertTrue(all(value in (0, 1) for value in features.values()))
        restored, restored_vocab = m.load_hmm(json.loads(json.dumps(m.dump_hmm(model, vocabulary))))
        self.assertEqual(m.hmm_features(restored, restored_vocab, ('a','unknown','b')), features)

    def test_nested_candidate_mining_uses_only_training_folds(self):
        metadata = []
        sequences = {}
        for task in range(9):
            for config in range(9):
                for outcome in (0, 1):
                    run = f'{task}-{config}-{outcome}'
                    metadata.append({'run':run, 'task':f't{task}', 'config':f'c{config}', 'resolved':bool(outcome)})
                    label = ('edit' if outcome else 'read', 'new', 'ok')
                    sequences[run] = [label] * 3
        events = []
        results = m.nested_cv(metadata, sequences, {}, checkpoint=lambda result: events.append(result['task_fold']))
        self.assertEqual(len(events), 9)
        self.assertEqual(len(results), 9)
        self.assertTrue(any(r['status'] == 'ok' and r['auc'] > .9 for r in results))
        for result in results:
            if result['status'] == 'ok':
                self.assertFalse(set(result['train_tasks']) & set(result['test_tasks']))
                self.assertFalse(set(result['train_configs']) & set(result['test_configs']))

    def test_boosting_cv_no_mixed_side_rows(self):
        rows = []
        for t in range(15):
            for c in range(15):
                for y in (0, 1):
                    rows.append({'task':f't{t}', 'config':f'c{c}', 'passed':y, 'x':float(y)})
        result = m.boost_cv(rows, ['x'])
        self.assertEqual(len(result), 9)
        self.assertTrue(any(f['status'] == 'ok' for f in result))
        for f in result:
            if f['status'] == 'ok':
                self.assertGreater(f['auc'], 0.9)
                self.assertGreater(f['importance']['x'], 0)


if __name__ == '__main__':
    unittest.main()
