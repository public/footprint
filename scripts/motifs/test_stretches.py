#!/usr/bin/env python3
"""Made-up-only tests for outcome-blind intent stretches."""
import importlib.util
from pathlib import Path
import unittest
spec=importlib.util.spec_from_file_location('stretches',Path(__file__).with_name('stretches.py'))
m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)

class Stretches(unittest.TestCase):
    def test_windows_and_sampling_distinct_runs(self):
        steps=[{'run':r,'n':i,'kind':'thought','text':'x'} for r in ('a','b','c') for i in range(10)]
        metadata=[{'run':r,'task':'t','resolved':(r=='a')} for r in ('a','b','c')]
        windows=m.windows(steps)
        self.assertEqual([len(x['steps']) for x in windows if x['run']=='a'],[8,2])
        chosen=m.sample(windows,metadata)
        self.assertEqual(len(chosen),2)
        self.assertEqual(len({x['run'] for x in chosen}),2)
        self.assertEqual(chosen,m.sample(list(reversed(windows)),list(reversed(metadata))))
        view=m.render(chosen)
        self.assertNotIn('resolved',view)
        self.assertNotIn('"run"',view)
        self.assertNotIn('"task"',view)

    def test_baseline_state_transitions(self):
        labels=[('read','ok'),('edit','ok'),('test','failed'),('thought','ok'),
                ('test','passed'),('thought','ok')]
        self.assertEqual(m.phase_labels(labels),['locate','fix','circling','circling','fix','fix'])

    def test_failed_edit_does_not_start_baseline_edit_phase(self):
        labels=[('edit','not_applied'),('test','failed'),('thought','ok')]
        self.assertEqual(m.phase_labels(labels), ['locate','locate','locate'])

    def test_fixed_candidate_and_window_tie(self):
        self.assertEqual(m.candidate([('read','ok')]),'locate')
        self.assertEqual(m.candidate([('test','failed')]),'reproduce')
        self.assertEqual(m.candidate([('edit','ok'),('test','passed')]),'fix')
        self.assertEqual(m.candidate([('edit','ok'),('test','failed'),('build','failed')]),'circling')
        self.assertEqual(m.modal(['fix','locate']),'locate')

if __name__=='__main__': unittest.main()
