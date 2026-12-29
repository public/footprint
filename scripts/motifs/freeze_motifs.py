#!/usr/bin/env python3
"""Freeze discovery candidates without reading any outcome into analysis.

Usage: RESEARCH_WHEELS=/path/to/unpacked/wheels python3 -I freeze_motifs.py \
       STEP_LABELS_DIR HELDOUT_JSON OUTPUT_JSON

The task IDs and the full metadata-file digest must match the earlier split.
Inputs are JSON data only; no code from them is executed. Refuse an existing
output. Run this once before examining outcome data or confirmation results.
"""
import hashlib
import json
import os
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).parent))
if os.environ.get('RESEARCH_WHEELS'):
    sys.path.insert(0, os.environ['RESEARCH_WHEELS'])

from motif_core import holdout
from motif_pipeline import freeze


def sha256(path):
    digest = hashlib.sha256()
    with path.open('rb') as source:
        for block in iter(lambda: source.read(1024 * 1024), b''):
            digest.update(block)
    return digest.hexdigest()


def records(path):
    with path.open(encoding='utf-8') as source:
        return [json.loads(line) for line in source if line.strip()]


def main(source, split_path, target):
    split = json.loads(split_path.read_text())
    runs_path = source / 'runs.jsonl'
    digest = sha256(runs_path)
    if digest != split['input_sha256']:
        raise ValueError('run metadata digest differs from preregistered split')
    metadata = [{key: row[key] for key in ('run', 'task', 'config')} for row in records(runs_path)]
    heldout = set(split['holdout'])
    if set(holdout([row['task'] for row in metadata])) != heldout:
        raise ValueError('held-out tasks differ from preregistered split')
    if len({row['task'] for row in metadata}) != split['tasks']:
        raise ValueError('task count differs from preregistration')
    raw_path = target.with_name(target.name + '.raw.jsonl')
    if target.exists():
        raise FileExistsError(target)
    with raw_path.open('x', buffering=1) as raw:
        def save(family, pattern, support):
            raw.write(json.dumps({'family':family, 'pattern':pattern, 'task_support':support}) + '\n')
        frozen = freeze(metadata, records(source / 'steps.jsonl'), records(source / 'labels.jsonl'), heldout,
                        checkpoint=save)
    frozen['raw_sha256'] = sha256(raw_path)
    frozen['split_sha256'] = sha256(split_path)
    frozen['input_sha256'] = digest
    for name in ('steps.jsonl', 'labels.jsonl'):
        frozen[name + '_sha256'] = sha256(source / name)
    with target.open('x', encoding='utf-8') as out:
        json.dump(frozen, out, indent=2, allow_nan=False)
        out.write('\n')
    print(f'Wrote locked candidate file {target}')


if __name__ == '__main__':
    if len(sys.argv) != 4:
        raise SystemExit(__doc__)
    main(*(Path(arg) for arg in sys.argv[1:]))
