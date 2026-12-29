#!/usr/bin/env python3
"""Verify the pinned dumps and prepare their preregistered strata for the Rust runner."""
import datetime
import hashlib
import json
import math
import pathlib
import sys

MANIFEST_SHA256 = 'ba2c4490313880bbc4d925f8237183fe6387a954a5872888bd13418ad3666bfc'
PROJECTS = ('PrefectHQ-prefect', 'mlflow-mlflow', 'oven-sh-bun', 'beads',
            'microsoft-vscode', 'stablyai-orca', 'storytold-filmcraft',
            'storytold-lightcraft', 'storytold-photocraft',
            'storytold-vectorcraft', 'tangency-labs-solidcraft')
FIELDS = ('patch_lines', 'code_files_changed', 'modules_spanned', 'swallowed',
          'fn_cyclomatic_max', 'config_gates', 'paired_operations',
          'io_database', 'io_process', 'io_network', 'io_files')


def number(value):
    return isinstance(value, (float, int)) and not isinstance(value, bool) and math.isfinite(value)


def prepare(raw):
    excluded = dict(outcome=0, time=0, size=0)
    missing = dict.fromkeys(FIELDS, 0)
    rows = []
    for row in raw:
        if not isinstance(row.get('fixed_later'), bool):
            excluded['outcome'] += 1
            continue
        time = row.get('time')
        try:
            if not number(time):
                raise ValueError('invalid time')
            dt = datetime.datetime.fromtimestamp(time, datetime.timezone.utc)
        except (ValueError, OverflowError, OSError):
            excluded['time'] += 1
            continue
        values = row.get('values') or {}
        size = values.get('patch_lines')
        if not number(size) or size < 0:
            excluded['size'] += 1
            continue
        clean = {}
        for field in FIELDS:
            value = values.get(field)
            if not number(value):
                missing[field] += 1
                value = 0
            clean[field] = value
        rows.append(dict(change=row['change'], time=time, fixed_later=row['fixed_later'],
                         quarter=f'{dt.year:04}-Q{(dt.month - 1) // 3 + 1}', values=clean))
    rows.sort(key=lambda r: (r['values']['patch_lines'], r['time'], r['change']))
    for rank, row in enumerate(rows):
        row['quartile'] = 4 * rank // len(rows)
    return dict(total=len(raw), exclusions=excluded, missing=missing, rows=rows)


def main(directory):
    root = pathlib.Path(directory)
    manifest_bytes = (root / 'github-outcomes.manifest.json').read_bytes()
    if hashlib.sha256(manifest_bytes).hexdigest() != MANIFEST_SHA256:
        raise ValueError('unexpected manifest hash')
    manifest = json.loads(manifest_bytes)
    projects = {}
    for project in PROJECTS:
        filename = project + '.jsonl'
        data = (root / filename).read_bytes()
        if hashlib.sha256(data).hexdigest() != manifest['files'][filename]['sha256']:
            raise ValueError('unexpected dump hash: ' + filename)
        projects[project] = prepare([json.loads(line) for line in data.splitlines()])
    json.dump(projects, sys.stdout, sort_keys=True, separators=(',', ':'))
    print()


if __name__ == '__main__':
    if len(sys.argv) != 2:
        raise SystemExit('usage: prepare.py DATASET_DIRECTORY')
    main(sys.argv[1])
