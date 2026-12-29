#!/usr/bin/env python3
"""Synthetic examples for the outcome-blind motif primitives."""
import importlib.util
import itertools
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('motif_core', Path(__file__).with_name('motif_core.py'))
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)


class Core(unittest.TestCase):
    def test_paths_are_conservative_and_normalized(self):
        step = {'kind': 'call', 'tool': 'bash', 'args': {'command': 'cat src/./a.py /etc/passwd ../bad.py $FILE "src/b.py"'}}
        self.assertEqual(m.paths(step), {'src/a.py', 'src/b.py'})
        self.assertEqual(m.paths({'kind':'call', 'tool':'edit', 'args':{'path':'src/a.py'}}), {'src/a.py'})
        self.assertEqual(m.paths({'kind':'call', 'tool':'edit', 'args':{'path':'src/*.py'}}), set())

    def test_omissions_are_counted(self):
        step = {'kind':'call', 'tool':'edit', 'args':{'path':'../outside.py'}}
        found, counts = m.extract_paths(step)
        self.assertEqual(found, set())
        self.assertEqual(counts['rejected_explicit'], 1)
        malformed = {'kind':'call', 'tool':'bash', 'args':{'command':'cat "unterminated'}}
        self.assertEqual(m.extract_paths(malformed)[1]['malformed_command'], 1)

    def test_gap_and_alternative_occurrences(self):
        self.assertTrue(m.contains(('a','a','x','b'), ('a','b'), max_gap=1))
        self.assertFalse(m.contains(('a','x','x','b'), ('a','b'), max_gap=1))
        self.assertTrue(m.contains(('a','x','x','b'), ('a','b'), max_gap=2))

    def test_support_is_unique_tasks_and_chains_are_separate(self):
        sequences = [('t1', ('a','b')), ('t1', ('a','b')), ('t2', ('a','b')), ('t3', ('a','c'))]
        found = m.mine(sequences, minimum_tasks=2, max_gap=0, max_length=3)
        self.assertEqual(found[('a','b')], 2)
        self.assertNotIn(('a','c'), found)
        self.assertNotIn(('b','a'), found)
        self.assertNotIn(('a','b','a'), found)
        observed = []
        discarded = m.mine(sequences, minimum_tasks=2, max_gap=0, max_length=3,
                           retain=False, checkpoint=lambda pattern, support: observed.append((pattern, support)))
        self.assertEqual(discarded, {})
        self.assertEqual(dict(observed), found)

    def test_mining_matches_brute_force_gapped_subsequences(self):
        data = [('a', ('x','y','x','z')), ('a', ('z','x','y')),
                ('b', ('x','z','y','z')), ('c', ('x','y','z','y'))]
        expected = {}
        for size in (2,3):
            for pattern in itertools.product(('x','y','z'), repeat=size):
                tasks = set()
                for task, sequence in data:
                    for indexes in itertools.combinations(range(len(sequence)), size):
                        if all(b-a <= 2 for a,b in zip(indexes,indexes[1:])) and tuple(sequence[i] for i in indexes) == pattern:
                            tasks.add(task)
                            break
                if len(tasks) >= 2:
                    expected[pattern] = len(tasks)
        self.assertEqual(m.mine(data, minimum_tasks=2, max_gap=1, max_length=3), expected)

    def test_windows_are_fixed_and_allow_overlaps(self):
        sequence = [('search','new','ok')] * 3 + [('edit','same','not_applied')] * 2 + [('test','none','failed')] * 2 + [('thought','none','ok')] * 3
        self.assertEqual(m.windows(sequence), {'search_no_read', 'failed_edits', 'failed_checks'})
        self.assertNotIn('search_no_read', m.windows(sequence[:-1] + [('read','same','ok')]))
        self.assertEqual(m.windows([('search','new','ok')] * 2), set())

    def test_split_fixed_before_outcomes(self):
        self.assertEqual(m.holdout(['c','a','b','d']), m.holdout(['d','b','c','a']))
        self.assertEqual(len(m.holdout(['a','b','c','d','e'])), 2)


if __name__ == '__main__':
    unittest.main()
