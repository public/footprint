"""Statistical helpers for preregistered motif confirmation."""
from collections import defaultdict
import hashlib
import math
import warnings

import numpy as np
from statsmodels.discrete.conditional_models import ConditionalLogit
from statsmodels.stats.contingency_tables import StratifiedTable


def bh(pvalues):
    """Benjamini-Hochberg adjusted p-values, in the input order."""
    if any(not math.isfinite(p) or not 0 <= p <= 1 for p in pvalues):
        raise ValueError('p-values must be finite and between zero and one')
    result = [0.0] * len(pvalues)
    previous = 1.0
    for rank, index in reversed(list(enumerate(sorted(range(len(pvalues)), key=pvalues.__getitem__), 1))):
        previous = min(previous, pvalues[index] * len(pvalues) / rank)
        result[index] = previous
    return result


def _tables(rows, keys):
    groups = defaultdict(list)
    for row in rows:
        groups[tuple(row[k] for k in keys)].append(row)
    tables = []
    for group in groups.values():
        if {row['motif'] for row in group} != {0, 1} or {row['passed'] for row in group} != {0, 1}:
            continue
        table = np.zeros((2, 2), dtype=int)
        for row in group:
            table[1 - row['motif'], 1 - row['passed']] += 1
        tables.append(table)
    return tables


def mantel_haenszel(rows, keys):
    tables = _tables(rows, keys)
    if not tables:
        return {'status': 'unestimable', 'informative_strata': 0}
    with warnings.catch_warnings():
        warnings.simplefilter('ignore', RuntimeWarning)
        model = StratifiedTable(tables, shift_zeros=False)
        odds = float(model.oddsratio_pooled)
        interval = tuple(float(x) for x in model.oddsratio_pooled_confint())
        pvalue = float(model.test_null_odds().pvalue)
    if not all(map(math.isfinite, (odds, *interval, pvalue))):
        return {'status': 'unestimable', 'informative_strata': len(tables)}
    return {'status': 'ok', 'informative_strata': len(tables), 'odds_ratio': odds,
            'interval': interval, 'pvalue': pvalue}


def conditional_logit(rows):
    tables = _tables(rows, ('task',))
    missing = {'status': 'unestimable', 'informative_strata': len(tables), 'runs': len(rows)}
    if not tables or len(rows) < 4 or any('length' not in r for r in rows):
        return missing
    groups = defaultdict(list)
    for row in rows:
        groups[row['task']].append(row)
    eligible = [g for g in groups.values() if {r['passed'] for r in g} == {0, 1}]
    sample = [r for group in eligible for r in group]
    lengths = np.asarray([r['length'] for r in sample], dtype=float)
    scale = lengths.std()
    if not scale or not math.isfinite(scale):
        return missing
    z = (lengths - lengths.mean()) / scale
    x = np.column_stack(([r['motif'] for r in sample], z, z * z))
    if np.linalg.matrix_rank(x) < 3:
        return missing
    try:
        with warnings.catch_warnings(record=True) as observed:
            warnings.simplefilter('always')
            model = ConditionalLogit(np.asarray([r['passed'] for r in sample]), x,
                                     groups=np.asarray([r['task'] for r in sample]))
            fit = model.fit(disp=False, maxiter=500)
        if any('converg' in str(w.message).lower() or 'hessian' in str(w.message).lower() for w in observed):
            return missing
        # ConditionalResults discards the optimizer's status; require a small
        # per-observation score and report that this is a proxy, not its flag.
        score_per_run = float(np.linalg.norm(model.score(fit.params), ord=np.inf) / len(sample))
        if not math.isfinite(score_per_run) or score_per_run > 1e-5:
            return missing
        beta = float(fit.params[0])
        low, high = (float(v) for v in fit.conf_int()[0])
        pvalue = float(fit.pvalues[0])
        odds, interval = math.exp(beta), (math.exp(low), math.exp(high))
        if not all(map(math.isfinite, (odds, *interval, pvalue))):
            return missing
    except (ValueError, np.linalg.LinAlgError, OverflowError, ZeroDivisionError):
        return missing
    return {'status': 'ok', 'informative_strata': len(tables), 'runs': len(sample),
            'odds_ratio': odds, 'interval': interval, 'pvalue': pvalue,
            'convergence': 'score proxy only; optimizer flag unavailable', 'score_per_run': score_per_run}


def passing_cost(rows, field, repeats=1000):
    groups = defaultdict(lambda: {0: [], 1: []})
    for row in rows:
        value = row.get(field)
        if row['passed'] == 1 and value is not None and math.isfinite(value):
            groups[row['task']][row['motif']].append(float(value))
    eligible = [g for g in groups.values() if g[0] and g[1]]
    if not eligible:
        return {'status': 'unestimable', 'tasks': 0, 'passing_runs': 0}
    differences = np.asarray([np.mean(g[1]) - np.mean(g[0]) for g in eligible])
    rng = np.random.default_rng(619)
    samples = np.asarray([rng.choice(differences, size=len(differences), replace=True).mean()
                          for _ in range(repeats)])
    interval = tuple(float(v) for v in np.quantile(samples, [0.025, 0.975]))
    return {'status': 'ok', 'tasks': len(eligible),
            'passing_runs': sum(len(g[0]) + len(g[1]) for g in eligible),
            'difference': float(differences.mean()), 'interval': interval, 'bootstrap_repeats': repeats}


def _fold(value, kind):
    digest = hashlib.sha256(f'fp-6v1.9/{kind}/{value}'.encode()).digest()
    return int.from_bytes(digest[:8], 'big') % 3


def fold(rows, task_fold, config_fold):
    if task_fold not in range(3) or config_fold not in range(3):
        raise ValueError('fold out of range')
    train, test = [], []
    for i, row in enumerate(rows):
        task_test = _fold(row['task'], 'task') == task_fold
        config_test = _fold(row['config'], 'config') == config_fold
        if task_test and config_test:
            test.append(i)
        elif not task_test and not config_test:
            train.append(i)
    return train, test
