#!/usr/bin/env python3
"""Match the omitted copies of note 51 (H1) to comparators, blind to outcomes.

    python3 -I -B scripts/copy-exposures/match.py MANIFEST OUT [--seed N]

MANIFEST is JSON lines, one project each (see README.md). OUT is written only when every project
passes its checks. It reads the exposure files, the history files and each repository's
first-parent commit ids and times: no commit message, diff or outcome.
"""
import argparse
import hashlib
import importlib.util
import json
import math
import os
import pathlib
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
# Loaded by its path: -I leaves this script's directory off the import path.
_spec = importlib.util.spec_from_file_location("check", HERE / "check.py")
check = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(check)
Invalid, need, keys = check.Invalid, check.need, check.keys

HISTORY = "fp-copy-history/1"
MATCHES = "fp-copy-matches/1"
SEED = 20261231
DAY = 86400
PERIOD_DAYS, HORIZON_DAYS, HISTORY_DAYS = 365, 60, 180
DRAWS = 3
BINS = ("0", "1", "2-3", "4+")
RELATIONS = ("same_file", "same_directory", "elsewhere")
ARMS = {"comparators": "none", "untouched": "untouched_group"}
PLACE = check.PLACE
CHANGE_STEPS = ("in_period", "no_code", "root", "failed", "measured", "missed_unknown",
                "removes_copies", "none_omitted", "with_omitted")
ROW_REASONS = ("repeat_within_60_days", "member_tokens_unknown", "member_history_unknown")
ARM_REASONS = ("no_candidate_structural", "candidate_history_unknown", "no_candidate_in_stratum",
               "all_used")


def ident(f):
    return tuple(f[k] for k in PLACE)


def edit_bin(n):
    return BINS[0] if n == 0 else BINS[1] if n == 1 else BINS[2] if n <= 3 else BINS[3]


def relation(path, edited):
    """Where `path` lies relative to the closest of the edited functions' files."""
    if path in edited:
        return RELATIONS[0]
    if os.path.dirname(path) in {os.path.dirname(e) for e in edited}:
        return RELATIONS[1]
    return RELATIONS[2]


def similar_size(n, t):
    # As the extractor filters its candidates.
    return t / math.sqrt(2) <= n <= t * math.sqrt(2)


def records_of(lines, what):
    found = []
    for n, text in enumerate(lines, 1):
        try:
            found.append(json.loads(text))
        except json.JSONDecodeError as e:
            raise Invalid(f"{what} line {n}: not JSON: {e}") from None
        need(isinstance(found[-1], dict), f"{what} line {n}: not an object")
    return found


class History:
    """The pre-index history of parent functions (fp-copy-history/1), checked against the
    exposure file it belongs to and the first-parent chain."""

    def __init__(self, records, changes, position, times, shallow):
        self.times = times
        self.position = position
        self.shallow = shallow
        self.records = {}
        if records is None:
            return
        need(len(records) >= 2, "history: no header and end")
        header, *functions, end = records
        keys(header, ("record", "schema"), "history header")
        need(header["record"] == "header" and header["schema"] == HISTORY, "history: not " + HISTORY)
        keys(end, ("record", "functions"), "history end")
        need(end["record"] == "end" and end["functions"] == len(functions), "history is cut short")
        wanted = set()
        for c in changes:
            e = c["exposure"]
            if e is not None:
                for f in e["omitted"] + (e["candidates"] or []):
                    wanted.add((c["parent"],) + ident(f))
        for n, r in enumerate(functions, 2):
            what = f"history line {n}"
            known = "unknown" not in r
            keys(r, ("record", "parent", "function") + (("from", "born", "edits") if known
                                                        else ("unknown",)), what)
            need(r["record"] == "function", f"{what}: not a function record")
            keys(r["function"], PLACE, f"{what}.function")
            key = (r["parent"],) + ident(r["function"])
            need(key in wanted, f"{what}: no omitted copy or candidate of that snapshot is there")
            need(key not in self.records, f"{what}: repeated function")
            if known:
                self._lineage(r, what)
            else:
                need(isinstance(r["unknown"], str) and r["unknown"], f"{what}: unknown")
            self.records[key] = r

    def _lineage(self, r, what):
        need(isinstance(r["born"], bool), f"{what}: born")
        need(r["from"] in self.position, f"{what}: from is not on the first-parent history")
        first, last = self.position[r["from"]], self.position[r["parent"]]
        need(first <= last, f"{what}: from is after the parent")
        seen = set()
        for e in check.listed(r["edits"], f"{what}.edits"):
            keys(e, ("change", "fix"), f"{what}.edits")
            need(isinstance(e["fix"], bool), f"{what}: fix")
            need(e["change"] in self.position, f"{what}: an edit is not on the history")
            at = self.position[e["change"]]
            need(at <= last, f"{what}: an edit is after the parent: not information from before")
            need(first < at, f"{what}: an edit is at or before `from`")
            need(e["change"] not in seen, f"{what}: repeated edit")
            seen.add(e["change"])

    def of(self, parent, function, time):
        """`((bin, fix), None)` before the change at `time`, or `(None, why)`."""
        r = self.records.get((parent,) + ident(function))
        if r is None:
            return None, "no_record"
        if "unknown" in r:
            return None, "producer_unknown"
        since = time - HISTORY_DAYS * DAY
        start = self.position[r["from"]]
        if r["born"]:
            if self.shallow and start == 0:
                return None, "insufficient_history"
        elif self.times[start] > since:
            return None, "insufficient_history"
        edits = [e for e in r["edits"] if self.times[self.position[e["change"]]] >= since]
        return (edit_bin(len(edits)), any(e["fix"] for e in edits)), None


def stratum(f, where, past):
    return {"language": f["language"], "test": f["test"], "relation": where,
            "tokens": f["tokens"], "edits": None if past is None else past[0],
            "fix": None if past is None else past[1]}


def chosen(seed, project, change, arm, member, pool):
    """Up to three of `pool`, the same for the same seed whatever order it comes in."""
    def draw(f):
        text = json.dumps([seed, project, change, arm, ident(member), ident(f)])
        return hashlib.sha256(text.encode()).digest(), ident(f)
    return sorted(pool, key=draw)[:DRAWS]


def match_project(project, exposures, history_records, chain, shallow, snapshot, seed=SEED):
    """The matched sets and the change attrition of one project.

    `exposures` are the records of an fp-copy-exposures/1 file, `chain` the first-parent
    `(id, time)` of its head, oldest first. The file must hold one row for each of those
    commits within its `since` and `until`, and no other."""
    check.check([json.dumps(r) for r in exposures])
    header, *changes, _ = exposures
    need(header.get("schema") == check.SCHEMA, "not " + check.SCHEMA)
    position = {c: i for i, (c, _) in enumerate(chain)}
    times = [t for _, t in chain]
    need(chain and header["head"] == chain[-1][0], "the chain does not end at the file's head")
    start = snapshot - (PERIOD_DAYS + HORIZON_DAYS) * DAY
    end = snapshot - HORIZON_DAYS * DAY
    need(times[-1] <= snapshot, "the head is later than the snapshot time")
    since, until = header["since"], header["until"]
    need(since is None or since <= start, "the file starts after the period")
    need(until is None or until >= end, "the file ends before the period")
    # A shallow clone's oldest commit may have any number of older ones behind it.
    need(not shallow or times[0] < start, "the clone is shallow and does not reach past the period")
    wanted = {c for c, t in chain
              if (since is None or t >= since) and (until is None or t < until)}
    for c in changes:
        at = position.get(c["change"])
        need(at is not None and times[at] == c["time"], f"{c['change']}: not this history")
        need(c["parent"] == (chain[at - 1][0] if at else None), f"{c['change']}: parent")
        need(c["change"] in wanted, f"{c['change']}: outside the file's since and until")
    # check.check has refused a repeated change.
    missing = wanted - {c["change"] for c in changes}
    if missing:
        first = min(missing, key=position.get)
        raise Invalid(f"{len(missing)} commits of the period have no row, the oldest {first}")
    changes.sort(key=lambda c: position[c["change"]])
    history = History(history_records, changes, position, times, shallow)

    attrition = dict.fromkeys(CHANGE_STEPS, 0)
    sets = []
    kept = {}  # (path, name) of an exposed member: when it was last kept
    used = {arm: set() for arm in ARMS}  # (path, name) drawn in this project
    for c in changes:
        if not start <= c["time"] < end:
            continue
        attrition["in_period"] += 1
        attrition[c["status"]] += 1
        if c["status"] != "measured":
            continue
        e = c["exposure"]
        if e["removal"]["removes_copies"] is True:
            attrition["removes_copies"] += 1
            continue
        if not e["omitted"]:
            attrition["missed_unknown" if e["missed"] is None else "none_omitted"] += 1
            continue
        attrition["with_omitted"] += 1
        for member in sorted(e["omitted"], key=ident):
            edited = sorted({m["function"]["path"] for m in e["members"]
                             for p in m["partners"]
                             if p["state"] == "omitted" and ident(p["function"]) == ident(member)})
            where = relation(member["path"], edited)
            row = {"record": "set", "project": project, "change": c["change"],
                   "parent": c["parent"], "time": c["time"],
                   "member": {k: member[k] for k in PLACE},
                   "removal_unknown": e["removal"]["removes_copies"] is None,
                   "stratum": stratum(member, where, None), "reason": None,
                   "history_unknown": None}
            for arm in ARMS:
                row[arm] = {"reason": None, "pool": None, "drawn": []}
            sets.append(row)
            key = (member["path"], member["name"])
            if key in kept and abs(c["time"] - kept[key]) <= HORIZON_DAYS * DAY:
                row["reason"] = "repeat_within_60_days"
                continue
            kept[key] = c["time"]
            if member["tokens"] is None:
                row["reason"] = "member_tokens_unknown"
                continue
            past, why = history.of(c["parent"], member, c["time"])
            row["stratum"] = stratum(member, where, past)
            row["history_unknown"] = why
            if past is None:
                row["reason"] = "member_history_unknown"
            for arm, standing in ARMS.items():
                structural = [
                    f for f in e["candidates"]
                    if f["clone"] == standing and f["tokens"] is not None
                    and f["language"] == member["language"] and f["test"] == member["test"]
                    and similar_size(f["tokens"], member["tokens"])
                    and relation(f["path"], edited) == where]
                pasts = [(f, history.of(c["parent"], f, c["time"])[0]) for f in structural]
                known = [(f, p) for f, p in pasts if p is not None]
                alike = [(f, p) for f, p in known if past is not None and p == past]
                free = [(f, p) for f, p in alike if (f["path"], f["name"]) not in used[arm]]
                out = row[arm]
                out["pool"] = {"structural": len(structural),
                               "history_unknown": len(structural) - len(known),
                               "in_stratum": None if past is None else len(alike),
                               "unused": None if past is None else len(free)}
                if past is None:
                    if not structural:
                        out["reason"] = "no_candidate_structural"
                    continue
                if not free:
                    # Unknown, and not yet drawn: it might have been in the stratum.
                    unsure = any(p is None and (f["path"], f["name"]) not in used[arm]
                                 for f, p in pasts)
                    out["reason"] = ("no_candidate_structural" if not structural
                                     else "all_used" if alike
                                     else "candidate_history_unknown" if unsure
                                     else "no_candidate_in_stratum" if known
                                     else "all_used")
                    continue
                # One function of a path and name, so that none is drawn twice in one set.
                distinct = {}
                for f, p in free:
                    distinct.setdefault((f["path"], f["name"]), []).append((f, p))
                pool = [chosen(seed, project, c["change"], arm, member, [f for f, _ in same])[0]
                        for same in distinct.values()]
                for f in chosen(seed, project, c["change"], arm, member, pool):
                    used[arm].add((f["path"], f["name"]))
                    out["drawn"].append({**{k: f[k] for k in PLACE},
                                         "stratum": stratum(f, where, past)})
    return sets, attrition


def features(s):
    """The matched variables of one function as numbers."""
    out = {"tokens": s["tokens"], "log_tokens": math.log(s["tokens"]) if s["tokens"] else None,
           "test": float(s["test"]), "fix": float(s["fix"])}
    out["language=" + s["language"]] = 1.0
    for r in RELATIONS:
        out["relation=" + r] = float(s["relation"] == r)
    for b in BINS:
        out["edits=" + b] = float(s["edits"] == b)
    return out


def moments(rows):
    """Weighted mean and variance of each variable of `(features, weight)` rows."""
    names = sorted({n for f, _ in rows for n in f})
    total = sum(w for _, w in rows)
    out = {}
    for n in names:
        mean = sum(f.get(n, 0.0) * w for f, w in rows) / total
        var = sum(w * (f.get(n, 0.0) - mean) ** 2 for f, w in rows) / total
        out[n] = (mean, var)
    return out


def balance(sets, arm):
    """Matched exposed rows against their comparators, each weighted by one over its set."""
    matched = [r for r in sets if r[arm]["drawn"]]
    exposed = [(features(r["stratum"]), 1.0) for r in matched]
    others = [(features(f["stratum"]), 1.0 / len(r[arm]["drawn"]))
              for r in matched for f in r[arm]["drawn"]]
    out = {"matched_sets": len(matched), "drawn": len(others),
           "by_number_drawn": {str(k): sum(len(r[arm]["drawn"]) == k for r in matched)
                               for k in range(1, DRAWS + 1)},
           "variables": {}}
    if not matched:
        return out
    a, b = moments(exposed), moments(others)
    for n in sorted(set(a) | set(b)):
        (ma, va), (mb, vb) = a.get(n, (0.0, 0.0)), b.get(n, (0.0, 0.0))
        spread = math.sqrt((va + vb) / 2)
        smd = 0.0 if math.isclose(ma, mb, abs_tol=1e-9) else None if spread < 1e-9 \
            else round((ma - mb) / spread, 6)
        out["variables"][n] = {"exposed": round(ma, 6), "drawn": round(mb, 6), "smd": smd}
    return out


def summary(sets, attrition):
    exposed = [r for r in sets if r["reason"] != "repeat_within_60_days"]
    rows = {"omitted_members": len(sets), "exposed": len(exposed),
            "changes": len({(r["project"], r["change"]) for r in exposed}),
            "removal_unknown": sum(r["removal_unknown"] for r in exposed)}
    for reason in ROW_REASONS:
        rows[reason] = sum(r["reason"] == reason for r in sets)
    unknown = {}
    for r in exposed:
        if r["history_unknown"]:
            unknown[r["history_unknown"]] = unknown.get(r["history_unknown"], 0) + 1
    arms = {}
    for arm in ARMS:
        eligible = [r for r in sets if r["reason"] is None]
        arms[arm] = {
            "eligible": len(eligible),
            **{reason: sum(r[arm]["reason"] == reason for r in eligible)
               for reason in ARM_REASONS},
            "candidates_history_unknown": sum(r[arm]["pool"]["history_unknown"]
                                              for r in exposed if r[arm]["pool"]),
            "no_structural_candidate_at_all": sum(
                r[arm]["pool"]["structural"] == 0 for r in exposed if r[arm]["pool"]),
            "balance": balance(sets, arm)}
    # Exposed rows left unmatched, by what is known of them, to set beside the matched ones.
    left = [r for r in exposed if not r["comparators"]["drawn"]]
    tokens = [r["stratum"]["tokens"] for r in left if r["stratum"]["tokens"] is not None]
    unmatched = {"rows": len(left),
                 "mean_tokens": round(sum(tokens) / len(tokens), 6) if tokens else None,
                 "edits": {b: sum(r["stratum"]["edits"] == b for r in left) for b in BINS},
                 "edits_unknown": sum(r["stratum"]["edits"] is None for r in left),
                 "fix": sum(r["stratum"]["fix"] is True for r in left)}
    return {"changes": attrition, "rows": rows, "member_history_unknown_by_why": unknown,
            "arms": arms, "unmatched": unmatched}


def first_parent(repo, head):
    """The first-parent `(id, time)` of `head`, oldest first, and whether the clone is shallow."""
    def git(*args):
        done = subprocess.run(["git", "--no-replace-objects", "-C", repo, *args],
                              capture_output=True, text=True)
        need(done.returncode == 0, f"git {args[0]} failed: {done.stderr.strip()}")
        return done.stdout
    out = git("rev-list", "--first-parent", "--reverse", "--no-commit-header", "--format=%H %ct",
              "--end-of-options", head)
    chain = [(c, int(t)) for c, t in (line.split() for line in out.splitlines())]
    return chain, git("rev-parse", "--is-shallow-repository").strip() == "true"


def read(path):
    data = pathlib.Path(path).read_bytes()
    return records_of(data.decode("utf-8").splitlines(), "input"), hashlib.sha256(data).hexdigest()


def run(manifest, seed=SEED):
    """The records of an fp-copy-matches/1 file for the manifest's projects."""
    projects = []
    for p in manifest:
        keys(p, ("project", "repo", "exposures", "history", "snapshot", "head", "since",
                 "until"), "manifest")
        need(isinstance(p["project"], str) and p["project"] and check.is_int(p["snapshot"]),
             "manifest: project or snapshot")
        need(isinstance(p["head"], str) and check.ID.match(p["head"])
             and all(p[k] is None or check.is_int(p[k]) for k in ("since", "until")),
             "manifest: head, since or until")
        projects.append(p)
    names = [p["project"] for p in projects]
    need(projects and len(names) == len(set(names)), "manifest: no project, or one twice")
    inputs, sets, per_project, attrition = [], [], {}, dict.fromkeys(CHANGE_STEPS, 0)
    for p in sorted(projects, key=lambda p: p["project"]):
        exposures, exposures_hash = read(p["exposures"])
        history, history_hash = (None, None) if p["history"] is None else read(p["history"])
        # The file says what it was made at and for: it must be what the manifest asks, or an
        # older head or other bounds would be matched without a word.
        need(exposures, "an empty exposure file")
        for k in ("head", "since", "until"):
            need(k in exposures[0] and exposures[0][k] == p[k],
                 f"{p['project']}: the exposure file's {k} is not the manifest's")
        chain, shallow = first_parent(p["repo"], p["head"])
        found, steps = match_project(p["project"], exposures, history, chain, shallow,
                                     p["snapshot"], seed)
        sets += found
        per_project[p["project"]] = summary(found, steps)
        for step, n in steps.items():
            attrition[step] += n
        inputs.append({"project": p["project"], "snapshot": p["snapshot"],
                       "exposures_sha256": exposures_hash, "history_sha256": history_hash})
    return [{"record": "header", "schema": MATCHES, "seed": seed, "inputs": inputs},
            *sets,
            {"record": "summary", "projects": per_project,
             "pooled": summary(sets, attrition)},
            {"record": "end", "sets": len(sets)}]


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("manifest")
    parser.add_argument("out")
    parser.add_argument("--seed", type=int, default=SEED)
    args = parser.parse_args(argv)
    try:
        found = run(read(args.manifest)[0], args.seed)
    except (ValueError, TypeError, KeyError, OSError) as e:
        print(f"not written: {e}", file=sys.stderr)
        return 1
    out = pathlib.Path(args.out)
    part = out.with_name(out.name + ".part")
    part.write_text("".join(json.dumps(r, sort_keys=True) + "\n" for r in found), encoding="utf-8")
    os.replace(part, out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
