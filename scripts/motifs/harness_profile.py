#!/usr/bin/env python3
"""Descriptive coverage of two rule-labelled trajectory datasets; no outcome tests."""
from collections import Counter
import json
from pathlib import Path
import sys


def profile(labels, runs):
    roles = Counter()
    needs = cached = total = 0
    for label in labels:
        total += 1
        roles[label['role']] += 1
        needs += bool(label.get('llm'))
        cached += bool(label.get('llm_label'))
    runs = list(runs)
    unique_runs = len({r['run'] for r in runs})
    return {'steps':total, 'runs':len(runs), 'distinct_run_ids':unique_runs,
            'duplicate_run_rows':len(runs)-unique_runs, 'tasks':len({r['task'] for r in runs}),
            'rule_roles':dict(sorted(roles.items())), 'needs_cached_label':needs,
            'cached_label_present':cached}


def records(path):
    with path.open() as source:
        for line in source:
            if line.strip():
                yield json.loads(line)


def main(a, b, output):
    comparison = {'rebench':profile(records(a/'labels.jsonl'), records(a/'runs.jsonl')),
                  'swe_gym':profile(records(b/'labels.jsonl'), records(b/'runs.jsonl')),
                  'note':'Descriptive comparison only; no motif, outcome or external confirmation test.'}
    with output.open('x') as target:
        json.dump(comparison, target, indent=2)
        target.write('\n')


if __name__ == '__main__':
    if len(sys.argv) != 4:
        raise SystemExit('usage: harness_profile.py REBENCH_DIR GYM_DIR OUT_JSON')
    main(*(Path(arg) for arg in sys.argv[1:]))
