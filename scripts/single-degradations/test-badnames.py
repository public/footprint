#!/usr/bin/env python3
"""Tests against synthetic input only."""
import hashlib
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location('badnames', Path(__file__).with_name('badnames.py'))
builder = importlib.util.module_from_spec(spec)
spec.loader.exec_module(builder)


class Renaming(unittest.TestCase):
    def test_local_and_signature(self):
        source = b'''offset = 5
def run(value=offset, *, option=1):
    amount = value + option
    return amount
'''
        result, count = builder.rewrite(source)
        self.assertEqual(count, 1)
        self.assertIn(b'def run(value=offset, *, option=1):', result)
        self.assertIn(b'x1 = value + option', result)
        self.assertIn(b'return x1', result)
        ns = {}
        exec(result, ns)
        self.assertEqual(ns['run'](option=3), 8)

    def test_skip_nested_scopes_and_collisions(self):
        source = b'''def f(value):
    amount = value
    return [amount for item in range(amount)]

def g(x1):
    amount = x1
    return amount
'''
        result, count = builder.rewrite(source)
        self.assertEqual(count, 1)
        self.assertIn(b'return [amount for item in range(amount)]', result)
        self.assertIn(b'x2 = x1', result)
        self.assertIn(b'return x2', result)

    def test_defaults_are_not_local_references(self):
        result, _ = builder.rewrite(b'def f(value=amount):\n    amount = value\n    return amount\n')
        self.assertIn(b'def f(value=amount):', result)

    def test_pinned_input_and_target_guards(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            path = root / 'variants/large-clean-codebase/invoicing/a.py'
            path.parent.mkdir(parents=True)
            path.write_text('x = 1\n')
            rel = path.relative_to(root).as_posix()
            manifest = {'files': {rel: {'sha256': hashlib.sha256(path.read_bytes()).hexdigest()}}}
            (root/'clean-vs-messy.manifest.json').write_text(json.dumps(manifest))
            with self.assertRaisesRegex(ValueError, 'unsafe target'):
                builder.build(root, path.parent/'nested')
            path.write_text('x = 2\n')
            with self.assertRaisesRegex(ValueError, 'changed input'):
                builder.build(root, root/'out')
            self.assertFalse((root/'out').exists())


if __name__ == '__main__':
    unittest.main()
