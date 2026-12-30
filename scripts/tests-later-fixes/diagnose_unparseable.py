#!/usr/bin/env python3
"""Post-hoc failure breakdown for rows marked unparseable; Git data only.

Usage: python3 -I diagnose_unparseable.py HISTORIES CLASSIFIER ROWS_JSONL
This repeats classification only for excluded rows. It does not change the
study's classifications or estimate, and requires the same Git objects.
"""
import collections
import json
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).parent))
import testfix


class RecordingOutput:
    def __init__(self, source):
        self.source = source
        self.errors = []

    def readline(self):
        line = self.source.readline()
        result = json.loads(line)
        if 'error' in result:
            self.errors.append(result['error'])
        return line


def has_binary(numstat):
    return any(entry.split(b'\t', 2)[0] == b'-'
               for entry in numstat.split(b'\0') if entry)


def diagnose(rows, histories, parser):
    result = collections.defaultdict(collections.Counter)
    for row in rows:
        if row['status'] != 'unparseable':
            continue
        repo, sha = histories / (row['project'] + '.git'), row['change']
        parent = testfix.git(repo, 'show', '-s', '--format=%P', sha).decode().strip().split()[0]
        numstat = testfix.git(repo, 'diff', '--no-ext-diff', '--no-textconv', '--no-renames',
                              '--numstat', '-z', parent, sha, '--')
        parser.stdout.errors.clear()
        status, _ = testfix.classify_commit(repo, sha, parser)
        if status != 'unparseable':
            raise ValueError('classification no longer matches raw row')
        if has_binary(numstat):
            reason = 'binary'
        elif parser.stdout.errors:
            reason = 'classifier: ' + parser.stdout.errors[0]
        else:
            reason = 'other unparseable'
        result[row['project']][reason] += 1
    return dict(result)


def main(histories, classifier, rows):
    with rows.open() as f:
        records = [json.loads(line) for line in f]
    with subprocess.Popen([str(classifier)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, bufsize=1) as child:
        parser = type('Parser', (), {})()
        parser.stdin = child.stdin
        parser.stdout = RecordingOutput(child.stdout)
        result = diagnose(records, histories, parser)
        child.stdin.close()
        if child.wait() != 0:
            raise RuntimeError('classifier failed')
    print(json.dumps(result, indent=2, sort_keys=True))


if __name__ == '__main__':
    if len(sys.argv) != 4:
        raise SystemExit(__doc__)
    main(*(Path(arg) for arg in sys.argv[1:]))
