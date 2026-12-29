"""Outcome-blind sequence extraction for the preregistered motif study."""
import hashlib
import math
from pathlib import PurePosixPath
import re
import shlex


def _path(value):
    if not isinstance(value, str) or not value or value.startswith('/'):
        return None
    if re.search(r'[$*?\[\]{}\\`~]', value) or any(p == '..' for p in value.split('/')):
        return None
    if not re.fullmatch(r'[A-Za-z0-9_./+-]+', value):
        return None
    path = str(PurePosixPath(value))
    if path == '.' or not re.search(r'\.[A-Za-z][A-Za-z0-9]{0,9}$', path):
        return None
    return path


def extract_paths(step):
    """Return conservative literal paths and omission counts; never run a command."""
    counts = {'rejected_explicit': 0, 'rejected_shell_candidate': 0, 'malformed_command': 0}
    found = set()
    if step.get('kind') != 'call':
        return found, counts
    args = step.get('args') or {}
    if not isinstance(args, dict):
        return found, counts
    explicit = args.get('path')
    if explicit:
        path = _path(explicit)
        if path is None:
            counts['rejected_explicit'] += 1
        else:
            found.add(path)
    command = args.get('command')
    if isinstance(command, str):
        try:
            tokens = shlex.split(command)
        except ValueError:
            counts['malformed_command'] += 1
            tokens = []
        for token in tokens:
            if not (re.search(r'\.[A-Za-z][A-Za-z0-9]{0,9}$', token) or '$' in token):
                continue
            path = _path(token)
            if path is None:
                counts['rejected_shell_candidate'] += 1
            else:
                found.add(path)
    return found, counts


def paths(step):
    return extract_paths(step)[0]


def windows(sequence):
    """Presence of each fixed order-free pattern in a complete 10-step window."""
    result = set()
    for i in range(len(sequence) - 9):
        window = sequence[i:i + 10]
        if sum(role == 'search' for role, _, _ in window) >= 3 and not any(role == 'read' for role, _, _ in window):
            result.add('search_no_read')
        if sum(role in ('edit', 'write') and status == 'not_applied' for role, _, status in window) >= 2:
            result.add('failed_edits')
        if sum(role in ('test', 'build') and status == 'failed' for role, _, status in window) >= 2:
            result.add('failed_checks')
    return result


def holdout(tasks):
    values = sorted(set(tasks), key=lambda s: (hashlib.sha256(('fp-6v1.9/holdout/' + s).encode()).digest(), s))
    return values[:math.ceil(len(values) * 0.25)]


def contains(sequence, pattern, max_gap):
    if not pattern:
        return True
    if max_gap < 0:
        raise ValueError('negative gap')
    positions = {i for i, x in enumerate(sequence) if x == pattern[0]}
    for label in pattern[1:]:
        positions = {j for i in positions for j in range(i + 1, min(len(sequence), i + max_gap + 2)) if sequence[j] == label}
        if not positions:
            return False
    return bool(positions)


def mine(sequences, minimum_tasks, max_gap=4, max_length=5, retain=True, checkpoint=None):
    """Projected gapped subsequences; support is distinct task IDs, not runs."""
    if minimum_tasks < 1 or max_gap < 0 or max_length < 1:
        raise ValueError('invalid mining bounds')
    sequences = [(task, tuple(seq)) for task, seq in sequences]
    found = {}

    def extend(prefix, projections):
        candidates = {}
        for index, positions in projections.items():
            sequence = sequences[index][1]
            for pos in positions:
                end = len(sequence) if pos == -1 else min(len(sequence), pos + max_gap + 2)
                for next_pos in range(pos + 1, end):
                    candidates.setdefault(sequence[next_pos], {}).setdefault(index, set()).add(next_pos)
        for label, matches in sorted(candidates.items()):
            support = len({sequences[i][0] for i in matches})
            if support < minimum_tasks:
                continue
            pattern = prefix + (label,)
            if len(pattern) >= 2:
                if retain:
                    found[pattern] = support
                if checkpoint:
                    checkpoint(pattern, support)
            if len(pattern) < max_length:
                extend(pattern, matches)

    extend((), {i: {-1} for i in range(len(sequences))})
    return found
