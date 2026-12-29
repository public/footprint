#!/usr/bin/env python3
"""Synthetic known-answer tests for window scoring."""
import importlib.util
import json
from pathlib import Path
import tempfile
import sys
import unittest
sys.path.insert(0,str(Path(__file__).parent))
spec=importlib.util.spec_from_file_location('stretch_score',Path(__file__).with_name('stretch_score.py'))
m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)

class Score(unittest.TestCase):
    def test_confusion_and_uncertain_are_reported(self):
        truth=['locate','reproduce','uncertain','fix']
        predicted=['locate','locate','fix','circling']
        report=m.metrics(truth,predicted)
        self.assertEqual(report['scored'],3)
        self.assertEqual(report['uncertain'],1)
        self.assertEqual(report['accuracy'],1/3)
        self.assertEqual(report['labels']['locate']['support'],1)
        self.assertEqual(report['labels']['reproduce']['recall'],0)
        self.assertIsNone(report['labels']['circling']['recall'])
        self.assertEqual(report['confusion']['reproduce']['locate'],1)

    def test_writer_refuses_untested_or_changed_source(self):
        spec=importlib.util.spec_from_file_location('write_stretches',Path(__file__).with_name('write_stretches.py'))
        writer=importlib.util.module_from_spec(spec);spec.loader.exec_module(writer)
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp); report=root/'report.json'
            report.write_text(json.dumps({'baseline':{'accuracy':.8},'candidate':{'accuracy':.9}}))
            (root/'step-labels.manifest.json').write_text(json.dumps({'files':{'steps.jsonl':{'sha256':'0'*64}}}))
            (root/'steps.jsonl').write_text('changed')
            with self.assertRaisesRegex(ValueError,'pinned manifest'):
                writer.main(root,report,root/'out.jsonl')
            self.assertFalse((root/'out.jsonl').exists())

    def test_no_population_labels_if_candidate_does_not_beat_baseline(self):
        with self.assertRaisesRegex(ValueError,'did not beat'):
            m.require_win({'baseline':{'accuracy':.8},'candidate':{'accuracy':.8}})
        m.require_win({'baseline':{'accuracy':.8},'candidate':{'accuracy':.9}})

    def test_full_output_has_stable_order_and_no_outcomes(self):
        steps=[{'run':run,'n':i,'kind':'thought'} for run in ('b','a') for i in range(2)]
        labels=[{'run':s['run'],'n':s['n'],'role':'read','result':'ok'} for s in steps]
        rows=m.all_rows(steps,labels)
        self.assertEqual([r['run'] for r in rows],['a','b'])
        self.assertTrue(all(r['candidate']=='locate' and r['baseline']=='locate' for r in rows))
        self.assertTrue(all('resolved' not in r for r in rows))

    def test_phase_state_persists_across_window_boundaries(self):
        steps=[{'run':'r','n':i,'kind':'thought'} for i in range(10)]
        labels=[{'run':'r','n':i,'role':('edit' if i==1 else 'test' if i==7 else 'thought'),
                 'result':('failed' if i==7 else 'ok')} for i in range(10)]
        result=m.classify(steps,labels)
        self.assertEqual(result[('r',8)]['baseline'],'circling')
        self.assertEqual(result[('r',8)]['candidate'],'locate')

if __name__=='__main__': unittest.main()
