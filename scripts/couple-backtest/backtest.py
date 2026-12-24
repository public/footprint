#!/usr/bin/env python3
"""Backtest `fp couple` on footprint's own history (research note 28).

For each branch A that merged while another branch B was in progress (B's first commit is
older than A's merge, and B merged after A), score A and B at the commit before A merged,
as a merge queue holding both would have, and compare with what happens when both are tried
on that commit. Only pairs where B's real patch applies on A's base are scored: the two merge
with a textual conflict (`conflict`) or cleanly (`clean`). The others are counted, not scored:
`needs_a` (B's patch applies on A's head but not on its base) and `needs_other` (on neither:
B needs some other change merged between the two bases).

    backtest.py --repo CLONE --fp target/release/fp --audit audit.json [--out pairs.json]

CLONE is a clone of the forge's footprint repository with `refs/mf/*` fetched (the audit's
merge events name the commits); audit.json is GET /api/repos/footprint/audit. Nothing in
CLONE changes: the work is in a bare copy and temporary worktrees under a temporary directory.
Reads only; python 3 standard library.
"""
import argparse
import datetime
import json
import math
import os
import subprocess
import sys
import tempfile


def git(repo, *args, check=True, env=None, input=None):
    r = subprocess.run(
        ["git", "-C", repo, *args],
        capture_output=True,
        text=True,
        env={**os.environ, **(env or {})},
        input=input,
    )
    if check and r.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)}: {r.stderr.strip()}")
    return r


def branches(repo, audit):
    """Each merged branch: its ref, the commit before it merged, its head, when it merged and
    when its first commit was authored."""
    out = []
    for line in audit["lines"]:
        if line["event"] != "merge" or not line.get("previous_main"):
            continue
        prev, sha = line["previous_main"], line["sha"]
        dates = git(repo, "log", "--format=%aI", f"{prev}..{sha}").stdout.split()
        if not dates:
            continue
        out.append(
            {
                "ref": line["ref"].removeprefix("refs/heads/"),
                "prev": prev,
                "sha": sha,
                "merged": datetime.datetime.fromisoformat(line["at"].replace("Z", "+00:00")),
                "started": min(datetime.datetime.fromisoformat(d) for d in dates),
            }
        )
    return out


def concurrent(branches):
    """(A, B): A merged while B was in progress, and B merged after A."""
    return [
        (a, b)
        for b in branches
        for a in branches
        if a["merged"] < b["merged"] and b["started"] < a["merged"]
    ]


def applies_at(bare, tree_of, b, tmp, name):
    """B's patch applied to `tree_of`'s tree in a scratch index: the new tree's id, or None."""
    patch = git(bare, "diff", "--binary", b["prev"], b["sha"]).stdout
    env = {"GIT_INDEX_FILE": os.path.join(tmp, name)}
    git(bare, "read-tree", tree_of, env=env)
    done = git(bare, "apply", "--cached", "--whitespace=nowarn", check=False, env=env, input=patch)
    if done.returncode != 0:
        return None
    return git(bare, "write-tree", env=env).stdout.strip()


def replay(bare, base, a, b, tmp):
    """B's real patch as a commit on `base` (A's base), or why there is none: `needs_a` when
    it applies on A's head but not on `base`, `needs_other` when it applies on neither (it
    needs another change that merged between A's base and B's)."""
    tree = applies_at(bare, base, b, tmp, "index-base")
    if tree is None:
        return None, "needs_a" if applies_at(bare, a["sha"], b, tmp, "index-a") else "needs_other"
    commit = git(
        bare,
        "-c", "user.name=bt", "-c", "user.email=bt@example.com",
        "commit-tree", tree, "-p", base, "-m", b["ref"],
    ).stdout.strip()
    return commit, "applies"


def conflicts(bare, x, y):
    r = git(bare, "merge-tree", "--write-tree", "--no-messages", x, y, check=False)
    return r.returncode == 1


def auc(scores, labels):
    """Probability that a random positive outscores a random negative (ties count half);
    None without both."""
    pos = [s for s, l in zip(scores, labels) if l]
    neg = [s for s, l in zip(scores, labels) if not l]
    if not pos or not neg:
        return None
    wins = sum((p > n) + 0.5 * (p == n) for p in pos for n in neg)
    return wins / (len(pos) * len(neg))


def interval(scores, labels, draws=1000):
    """A 95% bootstrap interval for `auc`: pairs resampled with replacement (seeded, so a
    rerun gives the same one). `None` without both outcomes."""
    import random

    rng = random.Random(0)
    n = len(scores)
    values = []
    for _ in range(draws):
        pick = [rng.randrange(n) for _ in range(n)]
        v = auc([scores[i] for i in pick], [labels[i] for i in pick])
        if v is not None:
            values.append(v)
    if len(values) < draws // 2:
        return None
    values.sort()
    return [values[int(0.025 * len(values))], values[int(0.975 * len(values)) - 1]]


def combine(strengths):
    """`1 - prod(1 - s)`, as fp's couple combines its signals."""
    return 1.0 - math.prod(1.0 - s for s in strengths)


def round_score(x):
    """Round a score to two decimals, as fp does (half away from zero; scores are positive)."""
    return math.floor(x * 100.0 + 0.5) / 100.0


def co_change_variants(rows):
    """co_change as reported today, with a minimum share of 0.5 or 0.7, and off, on the same
    pairs. Share is derived from the strength fp reports (`strength / 0.8`; fp rounds strengths
    to two decimals), and every variant combines the reported strengths the same way.
    `conflict_combined` is rounded once, as fp prints its scores; `conflict_rank` uses the
    unrounded combination, because at fp's two decimals ties at 1.00 are rounding, not rank."""
    labels = [r["outcome"] == "conflict" for r in rows]
    out = {}
    for name, cut in (("today", None), ("share>=0.5", 0.5), ("share>=0.7", 0.7), ("off", "off")):
        raw_scores, scores, fired = [], [], []
        for r in rows:
            strengths = []
            cc = False
            for kind, strength in r["signals"].items():
                if kind == "co_change":
                    if cut == "off":
                        continue
                    share = strength / 0.8
                    if cut is not None and share < cut:
                        continue
                    cc = True
                strengths.append(strength)
            raw = combine(strengths)
            raw_scores.append(raw)
            scores.append(round_score(raw))
            fired.append(cc)
        out[name] = {
            "fired_on_clean": sum(1 for f, l in zip(fired, labels) if f and not l),
            "fired_on_conflict": sum(1 for f, l in zip(fired, labels) if f and l),
            "conflict_combined": next((s for s, l in zip(scores, labels) if l), None),
            "conflict_rank": auc(raw_scores, labels),
        }
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--repo", required=True)
    ap.add_argument("--fp", required=True)
    ap.add_argument("--audit", required=True)
    ap.add_argument("--out")
    args = ap.parse_args()
    fp = os.path.abspath(args.fp)
    audit = json.load(open(args.audit))
    all_branches = branches(args.repo, audit)
    pairs = concurrent(all_branches)
    by_base = {}
    for a, b in pairs:
        by_base.setdefault(a["prev"], (a, []))[1].append(b)
    rows = []
    unscored = {"needs_a": 0, "needs_other": 0}
    with tempfile.TemporaryDirectory() as tmp:
        bare = os.path.join(tmp, "bare.git")
        subprocess.run(["git", "clone", "-q", "--bare", args.repo, bare], check=True)
        # The merged commits may only be named by refs/mf/*.
        git(bare, "fetch", "-q", args.repo, "+refs/mf/*:refs/mf/*", check=False)
        wt = os.path.join(tmp, "wt")
        git(bare, "worktree", "add", "-q", "--detach", wt, next(iter(by_base)))
        for n, (base, (a, bs)) in enumerate(by_base.items(), 1):
            sys.stderr.write(f"\r{n}/{len(by_base)}")
            git(wt, "checkout", "-q", "--detach", base)
            names = [f"bt/a/{a['sha'][:12]}"]
            git(bare, "update-ref", f"refs/{names[0]}", a["sha"])
            replayed = []
            for b in bs:
                c, why = replay(bare, base, a, b, tmp)
                if c is None:
                    unscored[why] += 1
                    continue
                name = f"bt/b/{base[:12]}/{b['sha'][:12]}"
                git(bare, "update-ref", f"refs/{name}", c)
                names.append(name)
                replayed.append((b, c, name))
            if not replayed:
                continue
            out = subprocess.run(
                [fp, "couple", "--json", "--no-agents", "--queue", "--root", wt, "--base", base,
                 *[f"refs/{n}" for n in names]],
                capture_output=True, text=True, cwd=wt,
            )
            if out.returncode != 0:
                sys.stderr.write(f"\nfp couple failed at {base[:12]}: {out.stderr.strip()}\n")
                continue
            result = json.loads(out.stdout)
            scored = {(p["a"], p["b"]): p for p in result["pairs"]}
            for b, c, name in replayed:
                p = scored[(f"refs/{names[0]}", f"refs/{name}")]
                outcome = "conflict" if conflicts(bare, f"refs/{names[0]}", c) else "clean"
                rows.append(
                    {
                        "a": a["ref"],
                        "b": b["ref"],
                        "base": base,
                        "score": p["score"],
                        "signals": {s["kind"]: s["strength"] for s in p["signals"]},
                        "outcome": outcome,
                    }
                )
        sys.stderr.write("\n")
        git(bare, "worktree", "remove", "--force", wt, check=False)
    kinds = ["shared_files", "tree", "co_change", "imports", "symbols"]

    def rate(label):
        """Per signal and combined: its AUC for `label`, and how often it fired in pairs
        with and without the label."""
        labels = [label(r) for r in rows]
        by = {
            "combined": [r["score"] for r in rows],
            **{k: [r["signals"].get(k, 0.0) for r in rows] for k in kinds},
            "combined_without_shared_files": [
                1 - math.prod(1 - v for k, v in r["signals"].items() if k != "shared_files")
                for r in rows
            ],
        }
        return {
            "positives": sum(labels),
            "auc": {k: auc(v, labels) for k, v in by.items()},
            "auc_95": {k: interval(v, labels) for k, v in by.items()},
            "fired_in_positives": {
                k: sum(1 for r, l in zip(rows, labels) if l and k in r["signals"]) for k in kinds
            },
            "fired_in_negatives": {
                k: sum(1 for r, l in zip(rows, labels) if not l and k in r["signals"]) for k in kinds
            },
        }

    summary = {
        "branches": len(all_branches),
        "concurrent_pairs": len(pairs),
        "scored_pairs": len(rows),
        "outcomes": {o: sum(1 for r in rows if r["outcome"] == o) for o in ("clean", "conflict")},
        "not_scored": unscored,
        "fired": {k: sum(1 for r in rows if k in r["signals"]) for k in kinds},
        "conflict": rate(lambda r: r["outcome"] == "conflict"),
        "co_change_cutoffs": co_change_variants(rows),
    }
    print(json.dumps(summary, indent=2))
    if args.out:
        json.dump({"summary": summary, "pairs": rows}, open(args.out, "w"), indent=1)


if __name__ == "__main__":
    main()
