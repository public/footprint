#!/usr/bin/env python3
"""Predict a run's failure from its first k steps, by the locked plan beside this file.

    early_warning.py STEP_LABELS_DIR OUTPUT.json

Needs numpy and scikit-learn (the `research-wheels` package, unpacked at RESEARCH_WHEELS).
It prints and writes only aggregates, never a run's row. No model is called.
"""
import collections
import json
import os
import sys

if os.environ.get("RESEARCH_WHEELS"):
    sys.path.insert(0, os.environ["RESEARCH_WHEELS"])

import numpy as np
from sklearn.linear_model import LogisticRegression

KS = (10, 20, 40)
MODELS = ("majority", "config", "counts", "config+counts", "trace", "candidate")
BASELINES = ("majority", "config", "counts", "config+counts")
THOUGHTS = ("plan", "guess", "check", "recap")
SEED = 619
DRAWS = 10_000


def read_jsonl(path):
    with open(path) as f:
        return [json.loads(line) for line in f]


def load(directory):
    """Runs with a true or false outcome, each with its steps in order, and how many had none."""
    steps = collections.defaultdict(list)
    for step in read_jsonl(os.path.join(directory, "labels.jsonl")):
        steps[step["run"]].append(step)
    runs, dropped, seen = [], 0, set()
    for row in read_jsonl(os.path.join(directory, "runs.jsonl")):
        if row["run"] in seen:
            raise ValueError("a run is listed twice")
        seen.add(row["run"])
        if not isinstance(row["resolved"], bool):
            dropped += 1
            continue
        if not steps[row["run"]]:
            raise ValueError("a run has no steps")
        runs.append({
            "task": row["task"],
            "config": row["config"],
            "model": row["model"],
            "failed": not row["resolved"],
            "steps": sorted(steps[row["run"]], key=lambda s: s["n"]),
        })
    return runs, dropped


def features(run, k, kind):
    """Named values known after step k. `kind` is a model's name; nothing after k is read."""
    values = collections.Counter()
    if kind in ("config", "config+counts", "candidate"):
        values["start:config=" + run["config"]] = 1
        values["start:model=" + run["model"]] = 1
    for step in run["steps"][:k]:
        if kind in ("counts", "config+counts", "trace", "candidate"):
            values["step:role=" + step["role"]] += 1
        if kind in ("trace", "candidate"):
            if step["result"] != "ok":
                values["step:result=" + step["result"]] += 1
            if step["target"] != "none":
                values["step:target=" + step["target"]] += 1
            if step["test_file"]:
                values["step:test_file"] += 1
            if step["role"] == "thought" and step.get("llm_label") in THOUGHTS:
                values["step:thought=" + step["llm_label"]] += 1
    return values


def predict(train, test, k, kind):
    """Each test run's probability of failure, fitted on the training runs alone."""
    share = float(np.mean([r["failed"] for r in train]))
    if kind == "majority" or share in (0.0, 1.0):
        return np.full(len(test), share)
    train_values = [features(r, k, kind) for r in train]
    test_values = [features(r, k, kind) for r in test]
    names = sorted({name for values in train_values for name in values})
    x = np.array([[v[n] for n in names] for v in train_values], dtype=float)
    z = np.array([[v[n] for n in names] for v in test_values], dtype=float)
    counted = np.array([n.startswith("step:") for n in names])
    mean = np.where(counted, x.mean(axis=0), 0.0)
    scale = np.where(counted, x.std(axis=0), 1.0)
    scale[scale == 0] = 1.0
    model = LogisticRegression(C=1.0, max_iter=10_000)
    model.fit((x - mean) / scale, [r["failed"] for r in train])
    return model.predict_proba((z - mean) / scale)[:, 1]


def out_of_task(runs, k, kind):
    """Each run's probability from a model fitted without its task, in the order of `runs`."""
    p = np.zeros(len(runs))
    for task in sorted({r["task"] for r in runs}):
        inside = [i for i, r in enumerate(runs) if r["task"] == task]
        train = [r for r in runs if r["task"] != task]
        p[inside] = predict(train, [runs[i] for i in inside], k, kind)
    return p


def threshold(p, failed, precision=0.80, least=10):
    """The lowest threshold with that precision over at least `least` warned runs, or None."""
    for t in np.unique(p):
        warned = p >= t
        if warned.sum() >= least and failed[warned].mean() >= precision:
            return float(t)
    return None


def warnings(runs, k, kind, p):
    """Who is warned about, each fold's threshold chosen on its training tasks alone."""
    warned = np.zeros(len(runs), dtype=bool)
    silent = 0
    for task in sorted({r["task"] for r in runs}):
        train = [r for r in runs if r["task"] != task]
        t = threshold(out_of_task(train, k, kind), np.array([r["failed"] for r in train]))
        if t is None:
            silent += 1
            continue
        for i, run in enumerate(runs):
            if run["task"] == task:
                warned[i] = p[i] >= t
    return warned, silent


def precision_recall(warned, failed):
    hits = int((warned & failed).sum())
    return {
        "warned": int(warned.sum()),
        "correct": hits,
        "precision": hits / int(warned.sum()) if warned.any() else None,
        "recall": hits / int(failed.sum()) if failed.any() else None,
    }


def auc(p, failed, groups=None):
    """ROC AUC over pairs of a failed and a passed run, within a group when given."""
    wins, pairs = 0.0, 0
    groups = np.zeros(len(p)) if groups is None else np.asarray(groups)
    for g in np.unique(groups):
        bad = p[(groups == g) & failed]
        good = p[(groups == g) & ~failed]
        d = bad[:, None] - good[None, :]
        wins += float((d > 0).sum()) + 0.5 * float((d == 0).sum())
        pairs += d.size
    return (wins / pairs if pairs else None), pairs


def calibration(p, failed):
    bins, ece = [], 0.0
    index = np.minimum((p * 5).astype(int), 4)
    for b in range(5):
        inside = index == b
        n = int(inside.sum())
        if n:
            predicted, observed = float(p[inside].mean()), float(failed[inside].mean())
            ece += n / len(p) * abs(predicted - observed)
        else:
            predicted = observed = None
        bins.append({"from": b / 5, "runs": n, "predicted": predicted, "observed": observed})
    return bins, ece


def interval(difference, tasks, level, draws=DRAWS, seed=SEED):
    """Percentile interval of the per-run mean difference, resampling whole tasks."""
    tasks = np.asarray(tasks)
    names = np.unique(tasks)
    sums = np.array([difference[tasks == t].sum() for t in names])
    sizes = np.array([(tasks == t).sum() for t in names])
    pick = np.random.default_rng(seed).integers(0, len(names), (draws, len(names)))
    means = sums[pick].sum(axis=1) / sizes[pick].sum(axis=1)
    tail = (1 - level) / 2
    return [float(np.quantile(means, tail)), float(np.quantile(means, 1 - tail))]


def useful(warning, share):
    return (warning["precision"] is not None and warning["precision"] >= 0.80
            and warning["precision"] >= share + 0.10 and warning["recall"] >= 0.20)


def evaluate(runs, k):
    alive = [r for r in runs if len(r["steps"]) > k]
    gone = [r for r in runs if len(r["steps"]) <= k]
    failed = np.array([r["failed"] for r in alive])
    tasks = [r["task"] for r in alive]
    share = float(failed.mean())
    out = {
        "runs": len(alive),
        "tasks": len(set(tasks)),
        "failure_share": share,
        "left_out": len(gone),
        "left_out_failed": sum(r["failed"] for r in gone),
        "models": {},
    }
    errors = {}
    for kind in MODELS:
        p = out_of_task(alive, k, kind)
        errors[kind] = (p - failed) ** 2
        clipped = np.clip(p, 1e-12, 1 - 1e-12)
        within, pairs = auc(p, failed, tasks)
        bins, ece = calibration(p, failed)
        warned, silent = warnings(alive, k, kind, p)
        out["models"][kind] = {
            "brier": float(errors[kind].mean()),
            "log_loss": float(-np.where(failed, np.log(clipped), np.log(1 - clipped)).mean()),
            "auc": auc(p, failed)[0],
            "auc_within_task": within,
            "within_task_pairs": pairs,
            "ece": ece,
            "calibration": bins,
            "at_half": precision_recall(p >= 0.5, failed),
            "warning": {**precision_recall(warned, failed), "silent_folds": silent},
        }
    lower = all(out["models"]["candidate"]["brier"] < out["models"][b]["brier"] for b in BASELINES)
    gain = interval(errors["config"] - errors["candidate"], tasks, 1 - 0.05 / len(KS))
    out["brier_gain_over_config"] = float((errors["config"] - errors["candidate"]).mean())
    out["brier_gain_interval"] = gain
    out["rule"] = {
        "lower_brier_than_every_baseline": bool(lower),
        "interval_above_zero": gain[0] > 0,
        "gain_at_least_0_01": out["brier_gain_over_config"] >= 0.01,
        "warnings_useful": bool(useful(out["models"]["candidate"]["warning"], share)),
    }
    out["rule"]["go_on"] = all(out["rule"].values())
    return out


def main(argv):
    if len(argv) != 3:
        raise SystemExit(__doc__)
    runs, dropped = load(argv[1])
    report = {
        "runs": len(runs),
        "dropped_without_outcome": dropped,
        "failed": sum(r["failed"] for r in runs),
        "tasks": len({r["task"] for r in runs}),
        "configs": len({r["config"] for r in runs}),
        "k": {str(k): evaluate(runs, k) for k in KS},
    }
    report["go_on"] = any(v["rule"]["go_on"] for v in report["k"].values())
    with open(argv[2], "x") as f:
        json.dump(report, f, indent=1)
    print(json.dumps(report, indent=1))


if __name__ == "__main__":
    main(sys.argv)
