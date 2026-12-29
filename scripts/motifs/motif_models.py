"""Adapters for the preregistered external HMM and boosting estimators."""
import copy

import numpy as np
from hmmlearn.hmm import CategoricalHMM
from sklearn.ensemble import GradientBoostingClassifier
from sklearn.inspection import permutation_importance
from sklearn.metrics import roc_auc_score

from motif_stats import fold


def fit_hmm(sequences):
    sequences = [tuple(s) for s in sequences if s]
    if not sequences:
        raise ValueError('no nonempty sequences')
    vocabulary = {label: i for i, label in enumerate(sorted({x for s in sequences for x in s}))}
    values = np.asarray([vocabulary[x] for seq in sequences for x in seq], dtype=int).reshape(-1, 1)
    model = CategoricalHMM(n_components=3, n_features=len(vocabulary) + 1,
                           n_iter=100, tol=0.01, random_state=619)
    model.fit(values, lengths=[len(s) for s in sequences])
    history = [float(x) for x in model.monitor_.history]
    converged = len(history) >= 2 and abs(history[-1] - history[-2]) < model.tol
    info = {'states': 3, 'iterations': model.monitor_.iter, 'log_likelihoods': history,
            'converged_by_tolerance': converged, 'iteration_limit': model.n_iter}
    return model, vocabulary, info


def dump_hmm(model, vocabulary):
    return {'vocabulary': sorted(vocabulary.items(), key=lambda pair: pair[1]),
            'startprob': model.startprob_.tolist(), 'transmat': model.transmat_.tolist(),
            'emissionprob': model.emissionprob_.tolist()}


def load_hmm(data):
    vocabulary = {(tuple(label) if isinstance(label, list) else label): int(index)
                  for label, index in data['vocabulary']}
    if sorted(vocabulary.values()) != list(range(len(vocabulary))):
        raise ValueError('invalid HMM vocabulary')
    model = CategoricalHMM(n_components=3, n_features=len(vocabulary) + 1, init_params='')
    model.startprob_ = np.asarray(data['startprob'])
    model.transmat_ = np.asarray(data['transmat'])
    model.emissionprob_ = np.asarray(data['emissionprob'])
    return model, vocabulary


def decoder_for_unknown(model, unknown):
    """Use equal tiny unknown emissions for decoding, without changing the frozen fit."""
    decoder = copy.copy(model)
    emissions = model.emissionprob_.copy()
    emissions[:, unknown] = 1e-12
    decoder.emissionprob_ = emissions / emissions.sum(axis=1, keepdims=True)
    return decoder


def hmm_features(model, vocabulary, sequence):
    if not sequence:
        raise ValueError('empty sequence')
    unknown = len(vocabulary)
    values = np.asarray([vocabulary.get(x, unknown) for x in sequence], dtype=int).reshape(-1, 1)
    decoder = decoder_for_unknown(model, unknown) if np.any(values == unknown) else model
    states = decoder.predict(values)
    result = {f'occupancy:{i}': int(np.count_nonzero(states == i) * 2 >= len(states)) for i in range(3)}
    transitions = set(zip(states[:-1], states[1:]))
    result.update({f'transition:{i}:{j}': int((i, j) in transitions) for i in range(3) for j in range(3)})
    return result


def nested_cv(metadata, sequences, file_chains, checkpoint=None):
    """Discover features on each training fold, never from its test fold."""
    from motif_pipeline import discover, feature_rows

    results = []
    def emit(entry):
        results.append(entry)
        if checkpoint:
            checkpoint(entry)
    for task_fold in range(3):
        for config_fold in range(3):
            train_ids, test_ids = fold(metadata, task_fold, config_fold)
            train = [metadata[i] for i in train_ids]
            test = [metadata[i] for i in test_ids]
            entry = {'task_fold': task_fold, 'config_fold': config_fold,
                     'train_runs': len(train), 'test_runs': len(test),
                     'train_tasks': sorted({r['task'] for r in train}),
                     'test_tasks': sorted({r['task'] for r in test}),
                     'train_configs': sorted({r['config'] for r in train}),
                     'test_configs': sorted({r['config'] for r in test})}
            if not train or not test or len({r['resolved'] for r in train}) < 2 or len({r['resolved'] for r in test}) < 2:
                entry['status'] = 'unavailable: empty or single-class fold'
                emit(entry)
                continue
            candidates = discover(train, sequences, file_chains)
            try:
                hmm_model, vocabulary, info = fit_hmm([sequences[r['run']] for r in train])
                hmm_data = dump_hmm(hmm_model, vocabulary)
                if info['converged_by_tolerance']:
                    candidates.extend({'family':'hmm', 'pattern':f'occupancy:{i}'} for i in range(3))
                    candidates.extend({'family':'hmm', 'pattern':f'transition:{i}:{j}'}
                                      for i in range(3) for j in range(3))
                entry['hmm_fit'] = info
            except (ValueError, FloatingPointError) as error:
                hmm_data = None
                entry['hmm_fit'] = {'error': str(error), 'converged_by_tolerance': False}
            train_rows = feature_rows(train, sequences, file_chains, candidates, hmm_data)
            test_rows = feature_rows(test, sequences, file_chains, candidates, hmm_data)
            roles = sorted({role for row in train_rows for role in row['role_counts']})
            names = [f'motif:{i}' for i in range(len(candidates))] + [f'role:{role}' for role in roles] + ['length']
            def matrix(rows):
                return np.asarray([row['motifs'] + [row['role_counts'].get(role, 0) for role in roles]
                                   + [row['length']] for row in rows], dtype=float)
            x_train, x_test = matrix(train_rows), matrix(test_rows)
            y_train = np.asarray([r['passed'] for r in train_rows])
            y_test = np.asarray([r['passed'] for r in test_rows])
            model = GradientBoostingClassifier(random_state=619).fit(x_train, y_train)
            perm = permutation_importance(model, x_test, y_test, scoring='roc_auc', n_repeats=10, random_state=619)
            entry.update({'status':'ok', 'auc':float(roc_auc_score(y_test, model.predict_proba(x_test)[:, 1])),
                          'train_prevalence':float(y_train.mean()), 'test_prevalence':float(y_test.mean()),
                          'candidates':candidates, 'roles':roles,
                          'importance':{name:float(value) for name, value in zip(names, perm.importances_mean)}})
            emit(entry)
    return results


def boost_cv(rows, features):
    if not features:
        raise ValueError('no features')
    x = np.asarray([[row[key] for key in features] for row in rows], dtype=float)
    y = np.asarray([row['passed'] for row in rows], dtype=int)
    if not np.isfinite(x).all():
        raise ValueError('non-finite feature')
    results = []
    for task_fold in range(3):
        for config_fold in range(3):
            train, test = fold(rows, task_fold, config_fold)
            entry = {'task_fold': task_fold, 'config_fold': config_fold,
                     'train_runs': len(train), 'test_runs': len(test)}
            if not train or not test or len(set(y[train])) < 2 or len(set(y[test])) < 2:
                entry['status'] = 'unavailable: empty or single-class fold'
                results.append(entry)
                continue
            model = GradientBoostingClassifier(random_state=619)
            model.fit(x[train], y[train])
            prediction = model.predict_proba(x[test])[:, 1]
            perm = permutation_importance(model, x[test], y[test], scoring='roc_auc',
                                          n_repeats=10, random_state=619)
            entry.update({'status': 'ok', 'auc': float(roc_auc_score(y[test], prediction)),
                          'train_prevalence': float(y[train].mean()), 'test_prevalence': float(y[test].mean()),
                          'importance': {name: float(value) for name, value in zip(features, perm.importances_mean)}})
            results.append(entry)
    return results
