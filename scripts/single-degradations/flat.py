#!/usr/bin/env python3
# Contains text from zguesmi/clean-vs-messy-code-for-ai-agents,
# commit a06816e54741f525870b068db22b4e3ee1e3ea80 (Apache-2.0).
# We changed the upstream text for this generator; see THIRD-PARTY-NOTICES.md.
"""Build a flat candidate from pinned sources, without importing dataset code."""
import argparse
import ast
import hashlib
import json
import shutil
from collections import defaultdict
from graphlib import TopologicalSorter
from pathlib import Path

def build(source: Path, target: Path) -> None:
    tree = source / 'variants/large-clean-codebase'
    root = tree / 'invoicing'
    manifest = json.loads((source / 'clean-vs-messy.manifest.json').read_text())['files']
    expected = {n for n in manifest if n.startswith('variants/large-clean-codebase/')}
    if not expected:
        raise ValueError('manifest contains no clean tree')
    seen = set()
    for p in sorted(tree.rglob('*')):
        if p.is_symlink():
            raise RuntimeError(f'symlink in source: {p}')
        if p.is_file():
            rel = p.relative_to(source).as_posix()
            seen.add(rel)
            if rel not in manifest or hashlib.sha256(p.read_bytes()).hexdigest() != manifest[rel]['sha256']:
                raise RuntimeError(f'changed or unpinned input {rel}')
    if seen != expected:
        raise RuntimeError(f'missing inputs {sorted(expected - seen)}')
    if target.exists():
        raise FileExistsError('refusing to overwrite candidate')
    if tree.resolve() == target.resolve() or tree.resolve() in target.resolve().parents:
        raise ValueError('output must not be inside the input tree')

    files = {p.relative_to(root).with_suffix('').as_posix().replace('/', '.'): p
             for p in root.rglob('*.py') if p.name != '__init__.py'}

    def group(mod):
        first = mod.split('.')[0]
        if first == 'core':
            return 'models' if mod == 'core.errors' else 'utils'
        if first in {'customers', 'catalog', 'tax', 'discounts', 'documents'}:
            return 'models'
        if first in {'invoices', 'credit_notes'}:
            return 'invoice'
        if first in {'orders', 'subscriptions', 'payments', 'reporting'}:
            return {'reporting': 'reports'}.get(first, first)
        if first == 'rendering':
            return {'layout': 'models', 'invoice_text': 'orders', 'credit_note_text': 'invoice',
                    'reminder_text': 'subscriptions', 'report_text': 'reports',
                    'statement_text': 'reports'}[mod.split('.')[1]]
        raise ValueError(mod)

    def imports(node):
        mod = node.module.removeprefix('invoicing.')
        if mod in files:
            return [mod]
        out = [mod + '.' + a.name for a in node.names]
        if not all(m in files for m in out):
            raise ValueError(f'unknown import {node.module}: {out}')
        return out

    graph = defaultdict(set)
    for name, p in sorted(files.items()):
        graph[name]
        for n in ast.parse(p.read_text()).body:
            if isinstance(n, ast.ImportFrom) and n.module and n.module.startswith('invoicing.'):
                for dep in imports(n):
                    if name == 'credit_notes.crediting' and dep == 'orders.conversion':
                        continue
                    if group(name) == group(dep):
                        graph[name].add(dep)
    order = list(TopologicalSorter({name: sorted(deps) for name, deps in sorted(graph.items())}).static_order())

    def rewrite(name, p):
        text = p.read_text()
        parsed = ast.parse(text)
        lines = text.splitlines(keepends=True)
        replacements = []
        # The private function name occurs in two formerly separate namespaces.
        if name == 'rendering.statement_text':
            for node in ast.walk(parsed):
                if isinstance(node, ast.Name) and node.id == '_open_items':
                    line = lines[node.lineno - 1]
                    assert line[node.col_offset:node.end_col_offset] == '_open_items'
                    lines[node.lineno - 1] = line[:node.col_offset] + '_statement_open_items' + line[node.end_col_offset:]
                elif isinstance(node, ast.FunctionDef) and node.name == '_open_items':
                    line = lines[node.lineno - 1]
                    assert 'def _open_items(' in line
                    lines[node.lineno - 1] = line.replace('def _open_items(', 'def _statement_open_items(', 1)
        if parsed.body and isinstance(parsed.body[0], ast.Expr) and isinstance(parsed.body[0].value, ast.Constant) and isinstance(parsed.body[0].value.value, str):
            n = parsed.body[0]
            replacements.append((n.lineno, n.end_lineno, ''))
        for node in ast.walk(parsed):
            if not isinstance(node, ast.ImportFrom) or not node.module or not node.module.startswith('invoicing.'):
                continue
            mods = imports(node)
            indent = ' ' * node.col_offset
            if name == 'credit_notes.crediting' and mods == ['orders.conversion']:
                replacement = indent + 'from invoicing.models import SHIPPING_SKU\n'
            elif len(mods) > 1 or node.module in {'invoicing.rendering', 'invoicing.orders', 'invoicing.invoices', 'invoicing.subscriptions'}:
                pieces = []
                for alias, dep in zip(node.names, mods):
                    if group(dep) == group(name):
                        pieces.append(f'{alias.asname or alias.name} = _sys.modules[__name__]')
                    else:
                        pieces.append(f'import invoicing.{group(dep)} as {alias.asname or alias.name}')
                replacement = indent + ('; '.join(pieces)) + '\n'
            elif group(mods[0]) == group(name) and node.col_offset == 0:
                replacement = ''
            else:
                # Keep names/parenthesized layout exactly; only change the module path.
                replacement = ''.join(lines[node.lineno - 1:node.end_lineno]).replace(node.module, 'invoicing.' + group(mods[0]), 1)
            replacements.append((node.lineno, node.end_lineno, replacement))
        if name == 'orders.conversion':
            found = [n for n in parsed.body if isinstance(n, ast.Assign) and any(isinstance(t, ast.Name) and t.id == 'SHIPPING_SKU' for t in n.targets)]
            assert len(found) == 1 and ast.literal_eval(found[0].value) == 'SHIPPING'
            n = found[0]
            replacements.append((n.lineno, n.end_lineno, 'from invoicing.models import SHIPPING_SKU\n'))
        for start, end, replacement in sorted(replacements, reverse=True):
            lines[start - 1:end] = [replacement]
        return ''.join(lines)

    # Prepare all text before touching the output tree.
    chunks = defaultdict(list)
    for name in order:
        chunks[group(name)].append(rewrite(name, files[name]))
    new_modules = {g: 'import sys as _sys\n\n' + ('SHIPPING_SKU = "SHIPPING"\n\n' if g == 'models' else '') + '\n\n'.join(chunks[g]) for g in chunks}
    root_source = (root / '__init__.py').read_text()
    root_ast = ast.parse(root_source)
    lines = root_source.splitlines(keepends=True)
    for node in sorted([n for n in root_ast.body if isinstance(n, ast.ImportFrom) and n.module and n.module.startswith('invoicing.')], key=lambda n: n.lineno, reverse=True):
        deps = imports(node)
        assert len(deps) == 1
        fragment = ''.join(lines[node.lineno - 1:node.end_lineno]).replace(node.module, 'invoicing.' + group(deps[0]), 1)
        lines[node.lineno - 1:node.end_lineno] = [fragment]
    new_init = ''.join(lines)
    for name, text in new_modules.items():
        ast.parse(text, filename=name + '.py')
    ast.parse(new_init, filename='__init__.py')
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copytree(tree, target)
    shutil.rmtree(target / 'invoicing')
    (target / 'invoicing').mkdir()
    (target / 'invoicing/__init__.py').write_text(new_init)
    for name, text in new_modules.items():
        (target / 'invoicing' / (name + '.py')).write_text(text)
    print('created flat candidate with', len(new_modules), 'modules from', len(files), 'verified source modules')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path, help='unpacked pinned package')
    parser.add_argument('output', type=Path, help='new output directory')
    args = parser.parse_args()
    build(args.source, args.output)


if __name__ == '__main__':
    main()
