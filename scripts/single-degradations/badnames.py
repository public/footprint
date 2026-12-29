#!/usr/bin/env python3
"""Copy a verified clean tree and obscure simple local bindings only."""
import argparse
import ast
import hashlib
import json
import shutil
from pathlib import Path



def rewrite(data):
    source = data.decode('utf-8')
    root = ast.parse(source)
    lines = data.splitlines(keepends=True)
    positions = []
    counts = 0
    forbidden = (ast.Lambda, ast.ListComp, ast.SetComp, ast.DictComp, ast.GeneratorExp,
                 ast.Global, ast.Nonlocal, ast.Import, ast.ImportFrom, ast.Try, ast.TryStar,
                 ast.ClassDef, ast.AsyncFunctionDef, ast.Match)
    for fn in (n for n in ast.walk(root) if isinstance(n, ast.FunctionDef)):
        descendants = list(ast.walk(fn))
        if any(isinstance(n, forbidden) for n in descendants) or sum(isinstance(n, ast.FunctionDef) for n in descendants) != 1:
            continue
        names = [n for statement in fn.body for n in ast.walk(statement) if isinstance(n, ast.Name)]
        if any(n.id in {'locals', 'globals', 'exec', 'eval', 'vars'} for n in names):
            continue
        params = {a.arg for a in fn.args.posonlyargs + fn.args.args + fn.args.kwonlyargs}
        if fn.args.vararg: params.add(fn.args.vararg.arg)
        if fn.args.kwarg: params.add(fn.args.kwarg.arg)
        used = {n.id for n in names} | params
        assigned = sorted({n.id for n in names if isinstance(n.ctx, ast.Store)} - params)
        assigned = [n for n in assigned if len(n) > 2 and not n.startswith('_')]
        mapping = {}
        number = 1
        for name in assigned:
            while f'x{number}' in used:
                number += 1
            mapping[name] = f'x{number}'
            used.add(f'x{number}')
            number += 1
        for n in names:
            if n.id in mapping:
                positions.append((n.lineno - 1, n.col_offset, n.end_col_offset, n.id.encode(), mapping[n.id].encode()))
        counts += len(mapping)
    for line, start, end, old, new in sorted(positions, reverse=True):
        assert lines[line][start:end] == old, (line, old, lines[line])
        lines[line] = lines[line][:start] + new + lines[line][end:]
    result = b''.join(lines)
    ast.parse(result)
    return result, counts


def build(source: Path, target: Path):
    tree = source / 'variants/large-clean-codebase'
    manifest = json.loads((source/'clean-vs-messy.manifest.json').read_text())['files']
    expected = {k for k in manifest if k.startswith('variants/large-clean-codebase/')}
    if not expected: raise ValueError('empty manifest')
    seen = set()
    for p in sorted(tree.rglob('*')):
        if p.is_symlink(): raise ValueError('symlink')
        if p.is_file():
            n = p.relative_to(source).as_posix(); seen.add(n)
            if n not in expected or hashlib.sha256(p.read_bytes()).hexdigest() != manifest[n]['sha256']:
                raise ValueError(f'changed input: {n}')
    if seen != expected: raise ValueError('missing inputs')
    if target.exists() or tree.resolve() in target.resolve().parents: raise ValueError('unsafe target')
    shutil.copytree(tree, target)
    count = files = 0
    for p in sorted((target/'invoicing').rglob('*.py')):
        before = p.read_bytes(); after, n = rewrite(before)
        if before != after:
            p.write_bytes(after); count += n; files += 1
    print('renamed local bindings', count, 'files', files)

if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path)
    parser.add_argument('target', type=Path)
    args = parser.parse_args()
    build(args.source, args.target)
