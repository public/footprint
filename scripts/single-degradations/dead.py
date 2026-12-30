#!/usr/bin/env python3
# Contains text from zguesmi/clean-vs-messy-code-for-ai-agents,
# commit a06816e54741f525870b068db22b4e3ee1e3ea80 (Apache-2.0).
# We changed the upstream text for this generator; see THIRD-PARTY-NOTICES.md.
"""Build the dead-helper variant from a manifest-verified clean package.

This copies and edits text; it never imports or executes the package being copied.
"""
import argparse
import hashlib
import json
import shutil
from pathlib import Path

RELATIVE_TREE = 'variants/large-clean-codebase'
HELPERS = '''\n\ndef to_cents(amount: Decimal) -> int:
    """Return an amount as a whole number of cents."""
    return int(round_to_cents(amount) * 100)


def from_cents(cents: int) -> Decimal:
    """Return a whole number of cents as an amount with two decimals."""
    return Decimal(cents).scaleb(-2).quantize(CENT)


def check_positive(value: object, field: str) -> Decimal:
    """Return value as a Decimal that is above zero. Raise ValueError if it is not."""
    amount = to_decimal(value, field)
    if amount <= 0:
        raise ValueError(f"{field} must be above zero")
    return amount
'''


def build(source: Path, target: Path) -> None:
    """Verify every input against the package manifest, then create a new tree."""
    tree = source / RELATIVE_TREE
    manifest = json.loads((source / 'clean-vs-messy.manifest.json').read_text())['files']
    expected = {name for name in manifest if name.startswith(RELATIVE_TREE + '/')}
    if not expected:
        raise ValueError('manifest contains no clean tree')
    seen = set()
    for path in sorted(tree.rglob('*')):
        if path.is_symlink():
            raise ValueError(f'symlink in input: {path}')
        if not path.is_file():
            continue
        rel = path.relative_to(source).as_posix()
        seen.add(rel)
        entry = manifest.get(rel)
        if entry is None or hashlib.sha256(path.read_bytes()).hexdigest() != entry['sha256']:
            raise ValueError(f'unpinned or changed input: {rel}')
    if seen != expected:
        raise ValueError(f'missing inputs: {sorted(expected - seen)}')
    if target.exists():
        raise FileExistsError(f'refusing to overwrite {target}')
    if tree.resolve() == target.resolve() or tree.resolve() in target.resolve().parents:
        raise ValueError('output must not be inside the input tree')
    if not (tree / 'invoicing/core/money.py').is_file():
        raise ValueError('expected money module is missing')
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copytree(tree, target)
    path = target / 'invoicing/core/money.py'
    with path.open('a', encoding='utf-8') as out:
        out.write(HELPERS)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path, help='unpacked clean-vs-messy package')
    parser.add_argument('output', type=Path, help='new output directory; must not exist')
    args = parser.parse_args()
    build(args.source, args.output)


if __name__ == '__main__':
    main()
