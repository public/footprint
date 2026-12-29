#!/usr/bin/env python3
"""Self-test the generator on invented data; no dataset code is run."""
import ast
import hashlib
import json
import subprocess
import sys
import tempfile
from pathlib import Path

GENERATOR = Path(__file__).with_name('dead.py')


def run(source: Path, output: Path) -> subprocess.CompletedProcess:
    return subprocess.run([sys.executable, '-I', str(GENERATOR), str(source), str(output)],
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=False)


def main() -> None:
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        source = root / 'source'
        original = source / 'variants/large-clean-codebase/invoicing/core/money.py'
        original.parent.mkdir(parents=True)
        original.write_text('CENT = 1\n')
        rel = original.relative_to(source).as_posix()
        manifest = {'files': {rel: {'sha256': hashlib.sha256(original.read_bytes()).hexdigest()}}}
        (source / 'clean-vs-messy.manifest.json').write_text(json.dumps(manifest))
        nested = original.parent.parent / 'nested-output'
        assert run(source, nested).returncode != 0
        assert not nested.exists()
        out = root / 'out'
        assert run(source, out).returncode == 0
        assert original.read_text() == 'CENT = 1\n'
        text = (out / 'invoicing/core/money.py').read_text()
        assert text.startswith(original.read_text())
        names = [n.name for n in ast.parse(text).body if isinstance(n, ast.FunctionDef)]
        assert names == ['to_cents', 'from_cents', 'check_positive']
        assert run(source, out).returncode != 0
        original.write_text('CENT = 2\n')
        assert run(source, root / 'changed').returncode != 0
        assert not (root / 'changed').exists()
        original.write_text('CENT = 1\n')
        original.with_name('surprise.py').write_text('x = 1\n')
        assert run(source, root / 'extra').returncode != 0
        assert not (root / 'extra').exists()
    print('dead-variant generator self-test passed')


if __name__ == '__main__':
    main()
