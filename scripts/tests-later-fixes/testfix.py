#!/usr/bin/env python3
"""Predeclared test-change study; git sources are read, never executed."""
import collections
import hashlib
import json
import math
import os
import pathlib
import random
import re
import subprocess
import sys

MANIFEST = 'ba2c4490313880bbc4d925f8237183fe6387a954a5872888bd13418ad3666bfc'
PROJECTS = {'beads': 'beads', 'filmcraft': 'storytold-filmcraft',
            'photocraft': 'storytold-photocraft', 'prefect': 'PrefectHQ-prefect'}
EXTENSIONS = {'py', 'pyi', 'ts', 'mts', 'cts', 'tsx', 'js', 'mjs', 'cjs', 'jsx', 'rs', 'go'}
IGNORED_DIRS = {'vendor', 'node_modules', 'dist', 'build', 'target', 'generated', '__generated__'}
IGNORED_FILES = {'Cargo.lock', 'package-lock.json', 'yarn.lock', 'pnpm-lock.yaml', 'uv.lock', 'poetry.lock'}
MECHANICAL = re.compile(r'^(?:chore(?:\([^)]*\))?:\s*)?(?:format(?:ting)?|reformat|lint|bump|update dependencies|update deps|update lockfile|regenerate|generated)', re.I)
HUNK = re.compile(r'^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@')
SEED, REPLICATES = 20261229, 2000


def mechanical(subject):
    return bool(MECHANICAL.search(subject.strip()))


def changed_lines(patch):
    old, new, in_hunk = 0, 0, False
    removed, added = [], []
    # Git patches are LF-delimited; splitlines() would also split control and
    # Unicode separators that may occur inside a single source line.
    for line in patch.split('\n'):
        hunk = HUNK.match(line)
        if line.startswith('diff --git '):
            in_hunk = False
        elif hunk:
            old, new = map(int, hunk.groups())
            in_hunk = True
        elif in_hunk and line.startswith('-'):
            removed.append(old)
            old += 1
        elif in_hunk and line.startswith('+'):
            added.append(new)
            new += 1
        elif in_hunk and line.startswith(' '):
            old += 1
            new += 1
    return removed, added


def git(repo, *args):
    env = dict(os.environ, GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL='/dev/null',
               GIT_NO_REPLACE_OBJECTS='1', GIT_TERMINAL_PROMPT='0', GIT_LITERAL_PATHSPECS='1')
    return subprocess.run(['git', '-C', str(repo), *args], check=True, env=env,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE).stdout


def object_available(repo, oid):
    """Only a confirmed missing object is a history exclusion; failures abort."""
    if not re.fullmatch(r'[0-9a-f]{40}', oid):
        raise ValueError('invalid object id')
    env = dict(os.environ, GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL='/dev/null',
               GIT_NO_REPLACE_OBJECTS='1', GIT_TERMINAL_PROMPT='0')
    cmd = ['git', '-C', str(repo), 'cat-file', '--batch-check']
    p = subprocess.run(cmd, input=(oid + '\n').encode(), stdout=subprocess.PIPE,
                       stderr=subprocess.PIPE, env=env, check=True)
    response = p.stdout.decode('ascii').strip().split()
    if response == [oid, 'missing']:
        if p.stderr:
            raise RuntimeError(f'git object lookup failed: {p.stderr.decode("utf-8", "replace")}')
        return False
    if len(response) != 3 or response[0] != oid or response[1] != 'commit':
        raise RuntimeError(f'unexpected git object response: {p.stdout!r}')
    return True


def excluded_path(path):
    parts = pathlib.PurePosixPath(path).parts
    return bool(set(parts) & IGNORED_DIRS or (parts and parts[-1] in IGNORED_FILES))


def blob(repo, rev, path):
    # A path absent from the tree is an addition/deletion; an unavailable blob
    # for a present path is an error, never an empty file.
    entry = git(repo, 'ls-tree', '-z', '--full-tree', rev, '--', path)
    if not entry:
        return ''
    mode = entry.split(b' ', 1)[0]
    if mode not in (b'100644', b'100755'):
        raise ValueError('not a regular file')
    return git(repo, 'show', f'{rev}:{path}').decode('utf-8')


def classify_commit(repo, sha, parser):
    try:
        if not object_available(repo, sha):
            return 'history', None
        headers = git(repo, 'cat-file', 'commit', sha).split(b'\n\n', 1)[0].split(b'\n')
        parents = [line[7:].decode('ascii') for line in headers if line.startswith(b'parent ')]
        if not parents:
            return 'history', None
        parent = parents[0]
        if not object_available(repo, parent):
            return 'history', None
        subject = git(repo, 'show', '-s', '--format=%s', sha).decode('utf-8').strip()
        if not subject:
            return 'history', None
        if mechanical(subject):
            return 'mechanical', None
        raw = git(repo, 'diff', '--no-ext-diff', '--no-textconv', '--no-renames',
                  '--numstat', '-z', parent, sha, '--')
    except UnicodeError:
        return 'history', None
    try:
        entries = []
        for entry in raw.split(b'\0'):
            if not entry:
                continue
            added, removed, path = entry.split(b'\t', 2)
            if added == b'-' or removed == b'-':
                return 'unparseable', None
            entries.append((path.decode('utf-8'), int(added), int(removed)))
        production, tests = 0, 0
        for path, expected_added, expected_removed in entries:
            if excluded_path(path) or path.rsplit('.', 1)[-1] not in EXTENSIONS:
                continue
            patch = git(repo, 'diff', '--no-ext-diff', '--no-textconv', '--no-renames',
                        '--unified=0', parent, sha, '--', path).decode('utf-8')
            removed, added = changed_lines(patch)
            if len(removed) != expected_removed or len(added) != expected_added:
                # Git may select different hunks for default and zero context.
                # Compare against numstat produced with the same context as the
                # patch; -U0 also emits a patch after the NUL-terminated stat.
                stat = git(repo, 'diff', '--no-ext-diff', '--no-textconv', '--no-renames',
                           '--numstat', '-z', '--unified=0', parent, sha, '--', path)
                fields = stat.split(b'\0', 1)[0].split(b'\t', 2)
                if len(fields) != 3 or fields[2] != path.encode('utf-8'):
                    return 'unparseable', None
                if (fields[0], fields[1]) != (str(len(added)).encode(), str(len(removed)).encode()):
                    return 'unparseable', None
            if not removed and not added:
                continue
            old, new = ('', '')
            if path.endswith('.rs'):
                old, new = blob(repo, parent, path), blob(repo, sha, path)
            request = dict(path=path, old=old, new=new, removed=removed, added=added)
            parser.stdin.write(json.dumps(request) + '\n')
            parser.stdin.flush()
            response = json.loads(parser.stdout.readline())
            if 'error' in response:
                return 'unparseable', None
            production += response['production']
            tests += response['tests']
        if production == 0:
            return 'no-production-code', None
        return 'included', dict(production_lines=production, test=tests > 0)
    except (UnicodeError, ValueError, KeyError, BrokenPipeError):
        return 'unparseable', None


def mh_ratio(rows):
    by_band = collections.defaultdict(list)
    for row in rows:
        by_band[row['band']].append(row)
    num = den = 0.0
    for band in by_band.values():
        no = [r for r in band if not r['test']]
        yes = [r for r in band if r['test']]
        if not no or not yes:
            continue
        n = len(no) + len(yes)
        num += sum(r['fixed'] for r in no) * len(yes) / n
        den += sum(r['fixed'] for r in yes) * len(no) / n
    return num / den if den > 0 else None


def summarize(rows):
    rows.sort(key=lambda r: (r['production_lines'], r['change']))
    for i, row in enumerate(rows):
        row['band'] = 4 * i // len(rows)
    bands = [[r for r in rows if r['band'] == b] for b in range(4)]
    valid = [b for b in bands if any(r['test'] for r in b) and any(not r['test'] for r in b)]
    table = []
    for b in bands:
        table.append({('with_test' if flag else 'without_test'):
                      dict(n=sum(r['test'] == flag for r in b),
                           fixed=sum(r['fixed'] for r in b if r['test'] == flag))
                      for flag in (False, True)})
    contributing = [r for b in valid for r in b]
    ratio = mh_ratio(contributing)
    out = dict(bands=table, contributing_bands=len(valid), contributing_rows=len(contributing),
               ratio=ratio, ratio_status='finite' if ratio is not None else 'undefined-or-infinite',
               group_counts={'with_test':sum(r['test'] for r in contributing),
                             'without_test':sum(not r['test'] for r in contributing)})
    rng = random.Random(SEED)
    draws = []
    for _ in range(REPLICATES):
        sample = [r for band in valid for r in rng.choices(band, k=len(band))]
        value = mh_ratio(sample)
        if value is not None and math.isfinite(value):
            draws.append(value)
    draws.sort()
    out['bootstrap_finite'] = len(draws)
    out['bootstrap95'] = ([draws[int(.025 * len(draws))], draws[int(.975 * len(draws)) - 1]]
                          if len(draws) >= .95 * REPLICATES else None)
    out['informative'] = len(valid) > 0 and min(out['group_counts'].values()) >= 30
    return out


def main(dataset, histories, classifier, raw_output):
    root = pathlib.Path(dataset)
    manifest = (root / 'github-outcomes.manifest.json').read_bytes()
    if hashlib.sha256(manifest).hexdigest() != MANIFEST:
        raise ValueError('manifest hash mismatch')
    files = json.loads(manifest)['files']
    all_results = {}
    with pathlib.Path(raw_output).open('x', encoding='utf-8') as raw, subprocess.Popen(
            [classifier], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1) as parser:
        for label, project in PROJECTS.items():
            print('processing ' + label, file=sys.stderr, flush=True)
            filename = project + '.jsonl'
            data = (root / filename).read_bytes()
            if hashlib.sha256(data).hexdigest() != files[filename]['sha256']:
                raise ValueError('input hash mismatch: ' + filename)
            items = [json.loads(line) for line in data.splitlines()]
            counts = collections.Counter()
            retained = []
            for item in items:
                outcome, sha = item.get('fixed_later'), item['change']
                if item.get('observed') is not True or not isinstance(outcome, bool):
                    counts['outcome'] += 1
                    continue
                reason, values = classify_commit(pathlib.Path(histories) / (label + '.git'), sha, parser)
                counts[reason] += 1
                record = dict(project=label, change=sha, status=reason)
                if values is not None:
                    record.update(values, fixed=outcome)
                    retained.append(record.copy())
                raw.write(json.dumps(record, sort_keys=True) + '\n')
                raw.flush()
            all_results[label] = dict(total=len(items), exclusions={k:counts[k] for k in
                ('outcome', 'history', 'mechanical', 'no-production-code', 'unparseable')},
                analyzed=counts['included'], results=summarize(retained))
        parser.stdin.close()
        if parser.wait() != 0:
            raise RuntimeError('classifier failed')
    print(json.dumps(dict(seed=SEED, replicates=REPLICATES, projects=all_results), indent=2, sort_keys=True))


if __name__ == '__main__':
    if len(sys.argv) != 5:
        raise SystemExit('usage: testfix.py DATASET HISTORIES CLASSIFIER RAW_JSONL')
    try:
        main(*sys.argv[1:])
    except subprocess.CalledProcessError as exc:
        print(f'git command failed: {exc.cmd!r}\n{(exc.stderr or b"").decode("utf-8", "replace")}', file=sys.stderr)
        raise SystemExit(1) from exc
