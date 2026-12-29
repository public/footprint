#!/usr/bin/env python3
"""Add fold prevalence accounting without refitting or changing any model."""
import json
import os
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).parent))
if os.environ.get('RESEARCH_WHEELS'):
    sys.path.insert(0, os.environ['RESEARCH_WHEELS'])
from motif_stats import fold


def summarize(rows):
    results = []
    for t in range(3):
        for c in range(3):
            train, test = fold(rows, t, c)
            def prevalence(indexes):
                return sum(rows[i]['passed'] for i in indexes) / len(indexes) if indexes else None
            results.append({'task_fold':t, 'config_fold':c, 'train_runs':len(train), 'test_runs':len(test),
                            'train_prevalence':prevalence(train), 'test_prevalence':prevalence(test)})
    return results


def main(frozen, features, output):
    ids = set(json.loads(frozen.read_text())['training_runs'])
    with features.open() as source:
        rows = [row for line in source if (row := json.loads(line))['run'] in ids]
    if len(rows) != len(ids):
        raise ValueError('training features missing or duplicate')
    with output.open('x') as target:
        json.dump(summarize(rows), target, indent=2)
        target.write('\n')


if __name__ == '__main__':
    if len(sys.argv) != 4:
        raise SystemExit('usage: fold_summary.py FROZEN FEATURES OUT_JSON')
    main(*(Path(arg) for arg in sys.argv[1:]))
