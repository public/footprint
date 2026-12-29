#!/usr/bin/env python3
"""Earlier-commits-only, equal-count partner backtest; see plan.md."""
import collections
import json
import random
import re
import subprocess
import sys

HEADS = {
    'footprint': '5a61027f488f71675d18850ea389b0dae67fe020',
    'wicket': 'df6649304d714ed51ceb591e0e77f51f0f192b4c',
    'microforge': 'f771d4594625d20b3f4c875fb9153ceb88855d20',
}
CODE = {'rs', 'py', 'js', 'ts', 'tsx', 'jsx', 'go', 'java', 'c', 'h', 'cc',
        'cpp', 'mjs', 'cjs', 'rb', 'kt', 'swift', 'sh'}
SEED = 20261229
BOOTSTRAPS = 2000


def is_test(path):
    return bool(re.search(r'(^|/)(tests?|__tests__|spec)/|(^|/)test_|_test\.|\.test\.|\.spec\.|/tests?\.', path))


def is_code(path):
    return path.rsplit('.', 1)[-1] in CODE


def score_commits(head, commits):
    changes = collections.Counter()
    together = collections.defaultdict(collections.Counter)
    cases = []
    prior_commits = 0
    for index, files in enumerate(commits):
        if len(files) > 50:
            continue
        paths = sorted({f for f in files if f in head and (is_code(f) or is_test(f))})
        current = set(paths)
        for source in paths:
            if is_test(source) or not is_code(source) or changes[source] < 8:
                continue
            candidates = [(p, n) for p, n in together[source].items()
                          if n >= 2 and is_code(p) and not is_test(p)]
            candidates.sort(key=lambda pair: (-pair[1], pair[0]))
            candidates = [(p, n) for p, n in candidates[:5] if n >= 4]
            baseline = [p for p, n in candidates if n / changes[source] >= .7][:3]
            if not baseline:
                continue
            # Candidates are historic co-changers, so changes[p] and prior_commits are positive.
            def alternative_key(pair):
                path, count = pair
                share = count / changes[source]
                lift = share / (changes[path] / prior_commits)
                return (-share * lift, path)
            alternative = [p for p, _ in sorted(candidates, key=alternative_key)[:len(baseline)]]
            cases.append(dict(commit_index=index, source=source, baseline=baseline,
                              alternative=alternative,
                              baseline_hits=sum(p in current for p in baseline),
                              alternative_hits=sum(p in current for p in alternative)))
        for path in paths:
            changes[path] += 1
        for i, left in enumerate(paths):
            for right in paths[i + 1:]:
                together[left][right] += 1
                together[right][left] += 1
        prior_commits += 1
    return cases


def summarize(cases):
    grouped = collections.defaultdict(lambda: [0, 0, 0])
    overlap = 0
    for case in cases:
        values = grouped[case['commit_index']]
        values[0] += len(case['baseline'])
        values[1] += case['baseline_hits']
        values[2] += case['alternative_hits']
        overlap += len(set(case['baseline']) & set(case['alternative']))
    groups = list(grouped.values())
    n = sum(g[0] for g in groups)
    result = dict(queries=len(cases), commits=len(groups), named_each=n, overlap=overlap,
                  baseline_hits=sum(g[1] for g in groups), alternative_hits=sum(g[2] for g in groups))
    if n < 30 or len(groups) < 2:
        result['unavailable'] = 'fewer than 30 names or two scored commits'
        return result
    result['baseline_precision'] = result['baseline_hits'] / n
    result['alternative_precision'] = result['alternative_hits'] / n
    result['difference'] = (result['alternative_hits'] - result['baseline_hits']) / n
    rng = random.Random(SEED)
    draws = []
    for _ in range(BOOTSTRAPS):
        sample = rng.choices(groups, k=len(groups))
        draws.append(sum(g[2] - g[1] for g in sample) / sum(g[0] for g in sample))
    draws.sort()
    result['bootstrap95'] = [draws[int(BOOTSTRAPS * .025)], draws[int(BOOTSTRAPS * .975) - 1]]
    return result


def git(repo, *args):
    return subprocess.run(['git', '-C', repo, *args], check=True, capture_output=True,
                          text=True, errors='strict').stdout


def history(repo, revision):
    head = set(git(repo, 'ls-tree', '-r', '--name-only', revision).splitlines())
    log = git(repo, 'log', '--no-merges', '--no-renames', '--name-only', '--format=@@%H', '--reverse', revision)
    commits = [[line for line in block.splitlines()[1:] if line] for block in log.split('@@')[1:]]
    return head, commits


def main(paths):
    output = dict(seed=SEED, bootstrap_replicates=BOOTSTRAPS, projects={})
    for (name, revision), path in zip(HEADS.items(), paths):
        print('scoring ' + name, file=sys.stderr)
        head, commits = history(path, revision)
        cases = score_commits(head, commits)
        midpoint = len(commits) // 2
        output['projects'][name] = dict(head=revision, nonmerge_commits=len(commits),
            skipped_over_50=sum(len(c) > 50 for c in commits),
            older=summarize([c for c in cases if c['commit_index'] < midpoint]),
            newer=summarize([c for c in cases if c['commit_index'] >= midpoint]),
            all=summarize(cases))
    print(json.dumps(output, indent=2, sort_keys=True))


if __name__ == '__main__':
    if len(sys.argv) != 4:
        raise SystemExit('usage: partner.py FOOTPRINT_REPO WICKET_REPO MICROFORGE_REPO')
    main(sys.argv[1:])
