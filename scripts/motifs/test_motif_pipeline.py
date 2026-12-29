#!/usr/bin/env python3
"""Outcome-blind pipeline tests using made-up traces."""
import importlib.util
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).parent))
if os.environ.get('RESEARCH_WHEELS'):
    sys.path.insert(0, os.environ['RESEARCH_WHEELS'])
spec = importlib.util.spec_from_file_location('motif_pipeline', Path(__file__).with_name('motif_pipeline.py'))
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)


class Pipeline(unittest.TestCase):
    def test_join_and_paths(self):
        steps = [{'run':'r', 'n':0, 'kind':'call', 'tool':'read', 'args':{'path':'src/a.py'}},
                 {'run':'r', 'n':1, 'kind':'thought'},
                 {'run':'r', 'n':2, 'kind':'call', 'tool':'edit', 'args':{'path':'src/./a.py'}},
                 {'run':'r', 'n':3, 'kind':'call', 'tool':'read', 'args':{'path':'../outside.py'}}]
        labels = [{'run':'r', 'n':0, 'role':'read', 'target':'new', 'result':'ok'},
                  {'run':'r', 'n':1, 'role':'thought', 'target':'none', 'result':'ok', 'llm_label':'plan'},
                  {'run':'r', 'n':2, 'role':'edit', 'target':'same', 'result':'ok'},
                  {'run':'r', 'n':3, 'role':'read', 'target':'new', 'result':'ok'}]
        seq, files, omitted = m.chains(steps, labels)
        self.assertEqual(seq['r'][1], ('plan','none','ok'))
        self.assertEqual(files['r']['src/a.py'], [seq['r'][0], seq['r'][2]])
        self.assertEqual(omitted['rejected_explicit'], 1)

    def test_missing_or_duplicate_labels_fail_closed(self):
        step = {'run':'r', 'n':0, 'kind':'thought'}
        label = {'run':'r','n':0,'role':'thought','target':'none','result':'ok'}
        with self.assertRaises(ValueError): m.chains([step], [])
        with self.assertRaises(ValueError): m.chains([step], [label, label])

    def test_freeze_cli_refuses_changed_input(self):
        spec = importlib.util.spec_from_file_location('freeze_motifs', Path(__file__).with_name('freeze_motifs.py'))
        cli = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cli)
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            (folder / 'runs.jsonl').write_text('{}\n')
            split = folder / 'split.json'
            split.write_text(json.dumps({'input_sha256':'0'*64}))
            with self.assertRaisesRegex(ValueError, 'digest'):
                cli.main(folder, split, folder / 'out.json')
            self.assertFalse((folder / 'out.json').exists())

    def test_frozen_candidate_digest_is_locked(self):
        spec = importlib.util.spec_from_file_location('analyze_motifs', Path(__file__).with_name('analyze_motifs.py'))
        cli = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cli)
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'frozen.json'; path.write_text('changed')
            with self.assertRaisesRegex(ValueError, 'candidate digest'):
                cli.check_lock(path, {'frozen_sha256':'0'*64})

    def test_analysis_checks_frozen_input_digests(self):
        import hashlib
        spec = importlib.util.spec_from_file_location('analyze_motifs', Path(__file__).with_name('analyze_motifs.py'))
        cli = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cli)
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            for name in ('runs.jsonl','steps.jsonl','labels.jsonl','split.json'):
                (folder / name).write_text('original')
            digest = lambda name: hashlib.sha256((folder / name).read_bytes()).hexdigest()
            frozen = {'split_sha256':digest('split.json'), 'input_sha256':digest('runs.jsonl'),
                      'steps.jsonl_sha256':digest('steps.jsonl'), 'labels.jsonl_sha256':digest('labels.jsonl')}
            frozen_path = folder / 'frozen.json'; frozen_path.write_text(json.dumps(frozen))
            (folder / 'steps.jsonl').write_text('changed')
            with self.assertRaisesRegex(ValueError, 'steps.jsonl digest'):
                cli.checked_inputs(folder, folder / 'split.json', frozen_path)

    def test_holdout_is_filtered_before_join(self):
        metadata = [{'run':'train','task':'a'}, {'run':'test','task':'b'}]
        steps = [{'run':'train','n':0,'kind':'thought'}, {'run':'test','n':0,'kind':'thought'}]
        labels = [{'run':'train','n':0,'role':'thought','target':'none','result':'ok'}]
        selected = m.select_training(metadata, steps, labels, {'b'})
        self.assertEqual([r['run'] for r in selected[0]], ['train'])
        self.assertEqual(selected[1], steps[:1])
        self.assertEqual(selected[2], labels)

    def test_freeze_excludes_holdout_and_writes_candidates_before_outcomes(self):
        meta = [{'run':f'r{i}', 'task':f't{i}', 'config':'c'} for i in range(8)]
        steps = [{'run':f'r{i}', 'n':n, 'kind':'thought'} for i in range(8) for n in range(6)]
        labels = [{'run':f'r{i}', 'n':n, 'role': ('read' if n < 3 else 'edit'),
                   'target':'none', 'result':'ok'} for i in range(8) for n in range(6)]
        frozen = m.freeze(meta, steps, labels, {'t7'})
        self.assertNotIn('r7', frozen['training_runs'])
        self.assertEqual(len(frozen['training_runs']), 7)
        self.assertTrue(any(c['family'] == 'run' for c in frozen['candidates']))
        self.assertNotIn('passed', str(frozen))

    def test_discovery_uses_only_supplied_training_tasks(self):
        x = ('read','new','ok'); y = ('edit','same','ok'); z = ('search','new','ok')
        metadata = [{'run':f'r{i}', 'task':f't{i}'} for i in range(4)]
        sequences = {f'r{i}':[x,y] for i in range(4)}
        sequences['heldout'] = [z,z]
        streamed = []
        found = m.discover(metadata, sequences, {}, checkpoint=lambda family, pattern, support: streamed.append((family, pattern, support)))
        self.assertIn(('run', (x,y), 4), streamed)
        run_patterns = [c for c in found if c['family'] == 'run']
        self.assertEqual(run_patterns[0]['pattern'], (x,y))
        self.assertEqual(run_patterns[0]['task_support'], 4)
        self.assertFalse(any(c['pattern'] == (z,z) for c in run_patterns))

    def test_streamed_top_64_matches_full_sort(self):
        original = m.mine
        generated = [((('x', str(i), 'ok'), ('y','none','ok')), (i % 9) + 4) for i in range(250)]
        def fake(data, minimum_tasks, max_gap, max_length, retain, checkpoint):
            for pattern, support in generated:
                checkpoint(pattern, support)
            return {}
        m.mine = fake
        try:
            got = [c for c in m.discover([{'run':'r','task':'t'}], {'r':[]}, {}) if c['family']=='run']
            expected = sorted(generated, key=lambda item:(-item[1], item[0]))[:64]
            self.assertEqual([(c['pattern'],c['task_support']) for c in got], expected)
        finally:
            m.mine = original

    def test_feature_rows_preserve_outcomes_and_length(self):
        meta = [{'run':'r','task':'t','config':'c','resolved':True, 'usage':{'model_calls':3,'tokens':{'total':10}}}]
        seq = {'r':[('read','new','ok'),('edit','same','ok')]}
        candidates = [{'family':'run', 'pattern':(('read','new','ok'),('edit','same','ok'))}]
        rows = m.feature_rows(meta, seq, {}, candidates, None)
        self.assertEqual(rows[0]['motifs'], [1])
        self.assertEqual((rows[0]['passed'], rows[0]['length'], rows[0]['turns'], rows[0]['tokens']), (1,2,3,10))

    def test_motifs_are_per_run_and_per_file_not_cross_file(self):
        candidate = {'family':'file','pattern':(('read','new','ok'), ('edit','same','ok'))}
        chains = {'a.py':[('read','new','ok')], 'b.py':[('edit','same','ok')]}
        self.assertEqual(m.present(candidate, [], chains), 0)
        chains['a.py'].append(('edit','same','ok'))
        self.assertEqual(m.present(candidate, [], chains), 1)


if __name__ == '__main__':
    unittest.main()
