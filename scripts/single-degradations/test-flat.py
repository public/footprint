#!/usr/bin/env python3
"""Exercise the flat generator's input and output guards on synthetic files."""
import hashlib
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location('flat_builder', Path(__file__).with_name('flat.py'))
flat = importlib.util.module_from_spec(spec)
spec.loader.exec_module(flat)


class Guards(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.tree = self.root / 'variants/large-clean-codebase'
        self.file = self.tree / 'invoicing/core/money.py'
        self.file.parent.mkdir(parents=True)
        self.file.write_text('VALUE = 1\n')
        self.relative = self.file.relative_to(self.root).as_posix()
        self.manifest = self.root / 'clean-vs-messy.manifest.json'
        self.pin()

    def pin(self):
        self.manifest.write_text(json.dumps({'files': {self.relative: {
            'sha256': hashlib.sha256(self.file.read_bytes()).hexdigest()}}}))

    def test_changed_input_rejected_before_output(self):
        self.file.write_text('VALUE = 2\n')
        output = self.root / 'out'
        with self.assertRaisesRegex(RuntimeError, 'changed or unpinned'):
            flat.build(self.root, output)
        self.assertFalse(output.exists())

    def test_nested_output_rejected_before_copy(self):
        output = self.tree / 'nested-output'
        with self.assertRaisesRegex(ValueError, 'inside the input'):
            flat.build(self.root, output)
        self.assertFalse(output.exists())

    def test_missing_manifest_entries_rejected(self):
        self.manifest.write_text(json.dumps({'files': {}}))
        with self.assertRaisesRegex(ValueError, 'no clean tree'):
            flat.build(self.root, self.root / 'out')


if __name__ == '__main__':
    unittest.main()
