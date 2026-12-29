"""Outcome-blind fixed intent windows and adapted phase baseline."""
from collections import Counter, defaultdict
import hashlib
import json

ORDER = ('locate', 'fix', 'circling')
CHECKS = {'test', 'build', 'lint'}


def windows(steps):
    groups = defaultdict(list)
    seen = set()
    for step in steps:
        key = (step['run'], step['n'])
        if key in seen:
            raise ValueError('duplicate step')
        seen.add(key)
        groups[step['run']].append(step)
    result = []
    for run, rows in sorted(groups.items()):
        rows.sort(key=lambda r:r['n'])
        for offset in range(0, len(rows), 8):
            result.append({'run':run, 'start':rows[offset]['n'], 'steps':rows[offset:offset+8]})
    return result


def sample(windows, metadata):
    tasks = {}
    for row in metadata:
        if row['run'] in tasks:
            raise ValueError('duplicate run metadata')
        tasks[row['run']] = row['task']
    grouped = defaultdict(list)
    for window in windows:
        task = tasks[window['run']]
        key = f"fp-6v1.13/sample/{task}/{window['run']}/{window['start']}"
        grouped[task].append((hashlib.sha256(key.encode()).hexdigest(), window))
    result = []
    for task in sorted(grouped):
        selected = set()
        for _, window in sorted(grouped[task], key=lambda pair:pair[0]):
            if window['run'] in selected:
                continue
            result.append(window)
            selected.add(window['run'])
            if len(selected) == 2:
                break
    return result


def render(chosen):
    blocks = []
    for i, window in enumerate(chosen, 1):
        visible = []
        for step in window['steps']:
            row = {'kind':step['kind']}
            for key in ('tool','args','text','out'):
                if key in step:
                    value = step[key]
                    if isinstance(value, str):
                        value = value[:200]
                    elif isinstance(value, dict):
                        value = {k:(v[:200] if isinstance(v,str) else v) for k,v in value.items()}
                    row[key] = value
            visible.append(row)
        blocks.append(f"## {i}\n" + json.dumps(visible, ensure_ascii=True, indent=2))
    return '\n\n'.join(blocks)


def phase_labels(labels):
    seen_edit = False
    in_fix = False
    result = []
    for role, status in labels:
        if role in ('edit','write') and status not in ('not_applied','error'):
            seen_edit = True
        elif role in CHECKS:
            if status == 'passed':
                in_fix = False
            elif status == 'failed' and seen_edit:
                in_fix = True
        result.append('locate' if not seen_edit else 'circling' if in_fix else 'fix')
    return result


def modal(values):
    if not values:
        raise ValueError('empty window')
    counts = Counter(values)
    return min(ORDER, key=lambda label:(-counts[label], ORDER.index(label)))


def candidate(labels):
    if sum(role in CHECKS and status == 'failed' for role,status in labels) >= 2:
        return 'circling'
    if any(role in ('edit','write') for role,_ in labels):
        return 'fix'
    if any(role in CHECKS for role,_ in labels):
        return 'reproduce'
    return 'locate'
