#!/usr/bin/env python3
"""Confirm previously frozen motifs on discovery and held-out tasks.

Usage: RESEARCH_WHEELS=DIR python3 -I analyze_motifs.py INPUT SPLIT FROZEN LOCK OUTDIR
Inputs are data, never imported or executed. OUTDIR must not exist. Per-candidate
estimates and per-fold predictive results are flushed before the final report.
"""
import hashlib
import json
import os
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).parent))
if os.environ.get('RESEARCH_WHEELS'):
    sys.path.insert(0, os.environ['RESEARCH_WHEELS'])

from freeze_motifs import records
from motif_confirm import confirm, select_motif, summarize
from motif_models import nested_cv
from motif_pipeline import chains, feature_rows


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def check_lock(frozen_path, lock):
    if digest(frozen_path) != lock['frozen_sha256']:
        raise ValueError('candidate digest differs from preregistered lock')


def checked_inputs(source, split_path, frozen_path):
    frozen = json.loads(frozen_path.read_text())
    if digest(split_path) != frozen['split_sha256'] or digest(source / 'runs.jsonl') != frozen['input_sha256']:
        raise ValueError('split or run metadata digest changed')
    for name in ('steps.jsonl', 'labels.jsonl'):
        if digest(source / name) != frozen[name + '_sha256']:
            raise ValueError(f'{name} digest changed')
    split = json.loads(split_path.read_text())
    return frozen, split


def main(source, split_path, frozen_path, lock_path, output):
    check_lock(frozen_path, json.loads(lock_path.read_text()))
    frozen, split = checked_inputs(source, split_path, frozen_path)
    metadata = records(source / 'runs.jsonl')
    if len({row['run'] for row in metadata}) != len(metadata):
        raise ValueError('duplicate run ID')
    held = set(split['holdout'])
    training = [row for row in metadata if row['task'] not in held]
    validation = [row for row in metadata if row['task'] in held]
    if sorted(row['run'] for row in training) != frozen['training_runs']:
        raise ValueError('training run set changed')
    sequences, files, omissions = chains(records(source / 'steps.jsonl'), records(source / 'labels.jsonl'))
    if set(sequences) != {row['run'] for row in metadata}:
        raise ValueError('metadata and labelled runs do not match')
    candidates = frozen['candidates']
    train = feature_rows(training, sequences, files, candidates, frozen['hmm'])
    test = feature_rows(validation, sequences, files, candidates, frozen['hmm'])
    output.mkdir(parents=True, exist_ok=False)
    with (output / 'features.jsonl').open('x') as out:
        for row in train + test:
            out.write(json.dumps(row, allow_nan=False) + '\n')
    with (output / 'estimates.jsonl').open('x', buffering=1) as checkpoint:
        def save(phase, index, result):
            checkpoint.write(json.dumps({'phase': phase, 'candidate': index, 'result': result}, allow_nan=False) + '\n')
            checkpoint.flush()
        train_motifs = [select_motif(train, i) for i in range(len(candidates))]
        test_motifs = [select_motif(test, i) for i in range(len(candidates))]
        results = confirm(train_motifs, test_motifs, save)
        for i, result in enumerate(results):
            result['candidate'] = candidates[i]
            result['discovery_checks'] = summarize(train, i)
            if result['advanced']:
                result['heldout_checks'] = summarize(test, i)
            save('summary', i, result)
    with (output / 'folds.jsonl').open('x', buffering=1) as out:
        # nested_cv's result has one entry per fold. Its candidates and HMM are
        # derived from that fold's training rows, not its test rows.
        def save_fold(result):
            out.write(json.dumps(result, allow_nan=False) + '\n')
            out.flush()
        nested_cv(training, sequences, files, checkpoint=save_fold)
    report = {'frozen_sha256':digest(frozen_path), 'training_runs':len(train), 'heldout_runs':len(test),
              'omitted_paths_all_runs':omissions, 'candidates':results}
    with (output / 'report.json').open('x') as out:
        json.dump(report, out, indent=2, allow_nan=False)
        out.write('\n')
    print(f'Wrote confirmation and cross-validation results to {output}')


if __name__ == '__main__':
    if len(sys.argv) != 6:
        raise SystemExit(__doc__)
    main(*(Path(arg) for arg in sys.argv[1:]))
