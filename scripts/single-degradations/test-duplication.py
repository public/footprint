#!/usr/bin/env python3
"""Guard tests using synthetic files, never dataset code."""
import hashlib
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location('duplication', Path(__file__).with_name('duplication.py'))
builder = importlib.util.module_from_spec(spec)
spec.loader.exec_module(builder)


class Guards(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.tree = self.root/'variants/large-clean-codebase'
        self.file = self.tree/'invoicing/a.py'
        self.file.parent.mkdir(parents=True)
        self.file.write_text('"""Example."""\nx = 1\n')
        rel = self.file.relative_to(self.root).as_posix()
        manifest = {'files': {rel: {'sha256': hashlib.sha256(self.file.read_bytes()).hexdigest()}}}
        (self.root/'clean-vs-messy.manifest.json').write_text(json.dumps(manifest))

    def test_changed_input_rejected(self):
        self.file.write_text('x = 2\n')
        with self.assertRaisesRegex(ValueError, 'changed input'):
            builder.build(self.root, self.root/'out')
        self.assertFalse((self.root/'out').exists())

    def test_nested_target_rejected(self):
        with self.assertRaisesRegex(ValueError, 'unsafe target'):
            builder.build(self.root, self.tree/'out')
        self.assertFalse((self.tree/'out').exists())

    def test_insert_import_after_docstring(self):
        result = builder.imports('"""Description."""\nx = 1\n', 'import math\n')
        ns = {}
        exec(result, ns)
        self.assertEqual(ns['__doc__'], 'Description.')
        self.assertEqual(ns['x'], 1)

    def test_only_unique_replacement(self):
        builder.TARGET = self.tree
        with self.assertRaisesRegex(ValueError, 'expected unique fragment'):
            builder.replace('a.py', 'missing', 'replacement')
        self.assertEqual(self.file.read_text(), '"""Example."""\nx = 1\n')
        builder.replace('a.py', 'x = 1', 'x = 2')
        self.assertIn('x = 2', self.file.read_text())


if __name__ == '__main__':
    unittest.main()
