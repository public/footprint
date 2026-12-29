"""Locked multiplicity and held-out gates for motif associations."""
from motif_stats import bh, conditional_logit, mantel_haenszel, passing_cost


def select_motif(rows, index):
    return [{**row, 'motif': row['motifs'][index]} for row in rows]


def summarize(rows, index):
    selected = select_motif(rows, index)
    configurations = sorted({r['config'] for r in selected})
    by_config = {}
    for config in configurations:
        subset = [r for r in selected if r['config'] == config]
        check = mantel_haenszel(subset, ('task',))
        if check['informative_strata'] >= 2:
            by_config[config] = conditional_logit(subset)
        else:
            by_config[config] = {'status':'unestimable', 'informative_strata':check['informative_strata']}
    return {'task_mh': mantel_haenszel(selected, ('task',)),
            'task_config_mh': mantel_haenszel(selected, ('task','config')),
            'within_config': by_config,
            'passing_turns': passing_cost(selected, 'turns'),
            'passing_tokens': passing_cost(selected, 'tokens')}


def external(prior, external_rows):
    if len(prior) != len(external_rows):
        raise ValueError('candidate families differ')
    indexes = [i for i, item in enumerate(prior) if item['heldout_confirmed']]
    estimates = [conditional_logit(external_rows[i]) for i in indexes]
    adjusted = bh([r['pvalue'] if r['status'] == 'ok' else 1.0 for r in estimates])
    results = [{'estimate':None, 'cross_confirmed':False} for _ in prior]
    for index, estimate, q in zip(indexes, estimates, adjusted):
        estimate['qvalue'] = q
        results[index]['estimate'] = estimate
        if estimate['status'] == 'ok':
            direction = (estimate['odds_ratio'] - 1) * (prior[index]['discovery']['odds_ratio'] - 1)
            results[index]['cross_confirmed'] = q <= .05 and estimate['informative_strata'] >= 2 and direction > 0
    return results


def confirm(discovery_rows, heldout_rows, checkpoint=None):
    if len(discovery_rows) != len(heldout_rows):
        raise ValueError('candidate families differ')
    fitted = []
    for index, rows in enumerate(discovery_rows):
        estimate = conditional_logit(rows)
        fitted.append(estimate)
        if checkpoint:
            checkpoint('discovery', index, estimate)
    qvalues = bh([r['pvalue'] if r['status'] == 'ok' else 1.0 for r in fitted])
    results = []
    for estimate, q in zip(fitted, qvalues):
        estimate['qvalue'] = q
        advanced = estimate['status'] == 'ok' and q <= 0.05 and estimate['informative_strata'] >= 4
        results.append({'discovery': estimate, 'advanced': advanced,
                        'heldout': None, 'heldout_confirmed': False})
    indexes = [i for i, result in enumerate(results) if result['advanced']]
    estimates = []
    for i in indexes:
        estimate = conditional_logit(heldout_rows[i])
        estimates.append(estimate)
        if checkpoint:
            checkpoint('heldout', i, estimate)
    adjusted = bh([r['pvalue'] if r['status'] == 'ok' else 1.0 for r in estimates])
    for index, estimate, q in zip(indexes, estimates, adjusted):
        estimate['qvalue'] = q
        result = results[index]
        result['heldout'] = estimate
        if estimate['status'] == 'ok':
            discovery_direction = result['discovery']['odds_ratio'] - 1
            heldout_direction = estimate['odds_ratio'] - 1
            result['heldout_confirmed'] = (q <= 0.05 and estimate['informative_strata'] >= 2
                                           and discovery_direction * heldout_direction > 0)
    return results
