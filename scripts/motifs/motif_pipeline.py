"""Join cached labels and construct outcome-blind motif features."""
from collections import Counter, defaultdict
import math

from motif_core import contains, extract_paths, mine, windows


def chains(steps, labels):
    by_key = {}
    for label in labels:
        key = (label['run'], label['n'])
        if key in by_key:
            raise ValueError(f'duplicate label: {key}')
        by_key[key] = label
    seen = set()
    runs = defaultdict(list)
    files = defaultdict(lambda: defaultdict(list))
    omitted = Counter()
    for step in sorted(steps, key=lambda s: (s['run'], s['n'])):
        key = (step['run'], step['n'])
        if key in seen or key not in by_key:
            raise ValueError(f'duplicate or unlabelled step: {key}')
        seen.add(key)
        label = by_key[key]
        role = label['role']
        if role == 'thought' and label.get('llm_label'):
            role = label['llm_label']
        token = (role, label['target'], label['result'])
        runs[step['run']].append(token)
        names, counts = extract_paths(step)
        omitted.update(counts)
        for name in names:
            files[step['run']][name].append(token)
    if seen != set(by_key):
        raise ValueError('labels without steps')
    return dict(runs), {k: dict(v) for k, v in files.items()}, dict(omitted)


def select_training(metadata, steps, labels, heldout):
    train = [row for row in metadata if row['task'] not in heldout]
    identifiers = {row['run'] for row in train}
    if len(identifiers) != len(train):
        raise ValueError('duplicate run ID')
    return train, [s for s in steps if s['run'] in identifiers], [l for l in labels if l['run'] in identifiers]


def discover(metadata, sequences, file_chains, checkpoint=None):
    tasks = {row['task'] for row in metadata}
    minimum = max(4, math.ceil(len(tasks) * 0.2))
    by_run = [(row['task'], sequences[row['run']]) for row in metadata]
    by_file = [(row['task'], chain) for row in metadata
               for chain in file_chains.get(row['run'], {}).values()]
    candidates = []
    for family, data in (('run', by_run), ('file', by_file)):
        best = []
        def record(pattern, support):
            best.append((pattern, support))
            if len(best) > 128:
                best[:] = sorted(best, key=lambda item: (-item[1], item[0]))[:64]
            if checkpoint:
                checkpoint(family, pattern, support)
        mine(data, minimum_tasks=minimum, max_gap=4, max_length=5, retain=False, checkpoint=record)
        best = sorted(best, key=lambda item: (-item[1], item[0]))[:64]
        candidates.extend({'family': family, 'pattern': pattern, 'task_support': support}
                          for pattern, support in best)
    candidates.extend({'family': 'window', 'pattern': pattern} for pattern in
                      ('search_no_read', 'failed_edits', 'failed_checks'))
    return candidates


def freeze(metadata, steps, labels, heldout, checkpoint=None):
    from motif_models import dump_hmm, fit_hmm

    metadata, steps, labels = select_training(metadata, steps, labels, heldout)
    sequences, files, omitted = chains(steps, labels)
    if any(row['run'] not in sequences for row in metadata):
        raise ValueError('training run has no labelled steps')
    candidates = discover(metadata, sequences, files, checkpoint=checkpoint)
    try:
        model, vocabulary, info = fit_hmm([sequences[row['run']] for row in metadata])
        hmm = dump_hmm(model, vocabulary)
        hmm['fit'] = info
        if info['converged_by_tolerance']:
            candidates.extend({'family': 'hmm', 'pattern': f'occupancy:{i}'} for i in range(3))
            candidates.extend({'family': 'hmm', 'pattern': f'transition:{i}:{j}'}
                              for i in range(3) for j in range(3))
    except (ValueError, FloatingPointError) as error:
        hmm = {'fit': {'error': str(error), 'converged_by_tolerance': False}}
    return {'training_runs': sorted(row['run'] for row in metadata),
            'training_tasks': sorted({row['task'] for row in metadata}),
            'candidates': candidates, 'hmm': hmm, 'omitted_paths': omitted}


def feature_rows(metadata, sequences, file_chains, candidates, hmm_data):
    if any(candidate['family'] == 'hmm' for candidate in candidates):
        from motif_models import hmm_features, load_hmm
        model, vocabulary = load_hmm(hmm_data)
    rows = []
    for meta in metadata:
        sequence = sequences[meta['run']]
        hmm = hmm_features(model, vocabulary, sequence) if any(c['family'] == 'hmm' for c in candidates) else {}
        motifs = [hmm[c['pattern']] if c['family'] == 'hmm' else
                  present(c, sequence, file_chains.get(meta['run'], {})) for c in candidates]
        outcome = meta['resolved']
        if not isinstance(outcome, bool):
            raise ValueError('resolved is not boolean')
        usage = meta.get('usage') or {}
        tokens = usage.get('tokens') or {}
        rows.append({'run': meta['run'], 'task': meta['task'], 'config': meta['config'],
                     'passed': int(outcome), 'length': len(sequence), 'motifs': motifs,
                     'role_counts': dict(Counter(token[0] for token in sequence)),
                     'turns': usage.get('model_calls'),
                     'tokens': tokens.get('total') if isinstance(tokens, dict) else None})
    return rows


def present(candidate, sequence, file_chains):
    family = candidate['family']
    if family == 'window':
        return int(candidate['pattern'] in windows(sequence))
    pattern = tuple(tuple(x) for x in candidate['pattern'])
    if family == 'run':
        return int(contains(sequence, pattern, max_gap=4))
    if family == 'file':
        return int(any(contains(chain, pattern, max_gap=4) for chain in file_chains.values()))
    raise ValueError(f'unknown candidate family {family}')
