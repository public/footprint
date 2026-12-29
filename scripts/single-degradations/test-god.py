#!/usr/bin/env python3
"""Guard and dispatcher tests using only synthetic data."""
import hashlib
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location('god_builder', Path(__file__).with_name('god.py'))
god = importlib.util.module_from_spec(spec)
spec.loader.exec_module(god)


class Builder(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.tree = self.root / 'variants/large-clean-codebase'
        self.file = self.tree / 'invoicing/example.py'
        self.file.parent.mkdir(parents=True)
        self.file.write_text('VALUE = 1\n')
        name = self.file.relative_to(self.root).as_posix()
        self.manifest = self.root / 'clean-vs-messy.manifest.json'
        self.manifest.write_text(json.dumps({'files': {name: {'sha256': hashlib.sha256(self.file.read_bytes()).hexdigest()}}}))

    def test_changed_source_rejected_before_copy(self):
        self.file.write_text('VALUE = 2\n')
        output = self.root / 'out'
        with self.assertRaisesRegex(ValueError, 'changed input'):
            god.build(self.root, output)
        self.assertFalse(output.exists())

    def test_nested_output_rejected_before_copy(self):
        output = self.tree / 'nested'
        with self.assertRaisesRegex(ValueError, 'unsafe target'):
            god.build(self.root, output)
        self.assertFalse(output.exists())

    def test_dispatch_preserves_signature_defaults_and_fallthrough(self):
        self.file.write_text('''class Example:
    def add(self, x, *, y=2):
        """Synthetic method."""
        return x + y

    def maybe(self, value):
        if value:
            return 4
''')
        god.TARGET = self.tree
        god.dispatch('example.py', 'Example', '_operation', ['add', 'maybe'])
        namespace = {}
        exec(self.file.read_text(), namespace)
        example = namespace['Example']()
        self.assertEqual(example.add(3), 5)
        self.assertEqual(example.add(3, y=4), 7)
        self.assertEqual(example.maybe(True), 4)
        self.assertIsNone(example.maybe(False))
        self.assertEqual(example.add.__doc__, 'Synthetic method.')


if __name__ == '__main__':
    unittest.main()
