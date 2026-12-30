#!/usr/bin/env python3
"""Synthetic tests for the post-hoc exclusion breakdown."""
import io
import pathlib
import sys
import unittest
from unittest.mock import patch
sys.path.insert(0, str(pathlib.Path(__file__).parent))
import diagnose_unparseable as diag


class Tests(unittest.TestCase):
    def test_binary_numstat(self):
        self.assertTrue(diag.has_binary(b'1\t2\ta.rs\0-\t-\timage.png\0'))
        self.assertFalse(diag.has_binary(b'1\t2\ta.rs\0'))

    def test_classifier_error_and_status_guard(self):
        rows = [{'status': 'unparseable', 'project': 'p', 'change': 'abc'},
                {'status': 'included', 'project': 'p', 'change': 'def'}]
        parser = type('Parser', (), {})()
        parser.stdout = diag.RecordingOutput(io.StringIO())
        def git(_repo, *args):
            return b'parent\n' if args[0] == 'show' else b'1\t2\ta.rs\0'
        def classify(_repo, _sha, current):
            current.stdout.errors.append('Rust syntax tree has errors')
            return 'unparseable', None
        with patch.object(diag.testfix, 'git', git), patch.object(diag.testfix, 'classify_commit', classify):
            result = diag.diagnose(rows, pathlib.Path('histories'), parser)
            self.assertEqual(result['p']['classifier: Rust syntax tree has errors'], 1)
        with patch.object(diag.testfix, 'git', git), patch.object(diag.testfix, 'classify_commit', return_value=('included', {})):
            with self.assertRaises(ValueError):
                diag.diagnose(rows, pathlib.Path('histories'), parser)


if __name__ == '__main__':
    unittest.main()
