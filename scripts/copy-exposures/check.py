#!/usr/bin/env python3
"""Check an exposure file of scripts/copy-exposures against schema fp-copy-exposures/1.

    python3 -I -B scripts/copy-exposures/check.py FILE

Exits 1 and names the line and the fault. It reads nothing but the file.
"""
import json
import re
import sys

SCHEMA = "fp-copy-exposures/1"
ID = re.compile(r"(?:[0-9a-f]{40}|[0-9a-f]{64})\Z")
STATUSES = ("measured", "no_code", "root", "failed")
PARTNER_STATES = ("omitted", "co_edited", "not_needed", "gone", "unread", "unaligned")
PAIR_STATES = ("member_deleted", "shared_call", "diverged", "ambiguous")
DEAD_STATUSES = ("measured", "unsupported", "parse_error")
STANDINGS = ("none", "untouched_group", "edited_group")
DEAD_KINDS = ("function", "method", "class", "constant", "macro")


class Invalid(ValueError):
    pass


def need(ok, what):
    if not ok:
        raise Invalid(what)


def is_int(v):
    return isinstance(v, int) and not isinstance(v, bool)


def count(v):
    return is_int(v) and v >= 0


def keys(obj, names, what):
    need(isinstance(obj, dict), f"{what}: not an object")
    need(set(obj) == set(names), f"{what}: keys {sorted(obj)}, expected {sorted(names)}")


def listed(v, what):
    need(isinstance(v, list), f"{what}: not a list")
    return v


FUNCTION = ("path", "name", "ordinal", "line", "end_line", "language", "test", "tokens")


def identity(f):
    return (f["path"], f["name"], f["ordinal"], f["line"])


def function(f, what, extra=()):
    keys(f, FUNCTION + extra, what)
    need(isinstance(f["path"], str) and f["path"] and not f["path"].startswith("/"), f"{what}: path")
    need(isinstance(f["name"], str) and isinstance(f["language"], str), f"{what}: name")
    need(count(f["ordinal"]) and count(f["line"]) and count(f["end_line"]), f"{what}: place")
    need(1 <= f["line"] <= f["end_line"], f"{what}: lines")
    need(isinstance(f["test"], bool), f"{what}: test")
    need(f["tokens"] is None or count(f["tokens"]), f"{what}: tokens")


def functions(v, what):
    for f in listed(v, what):
        function(f, what)
    ids = [identity(f) for f in v]
    need(len(ids) == len(set(ids)), f"{what}: repeated function")
    return set(ids)


def exposure(e, what):
    keys(e, ("members", "omitted", "co_edited", "missed", "removal", "dead_at_parent", "candidates",
             "unknown"), what)
    by_state = {state: set() for state in PARTNER_STATES}
    for member in listed(e["members"], f"{what}.members"):
        keys(member, ("function", "partners"), f"{what}.members")
        function(member["function"], f"{what}.members.function")
        need(listed(member["partners"], f"{what}.partners"), f"{what}: a member without partners")
        for p in member["partners"]:
            keys(p, ("function", "state", "edited", "run", "tokens"), f"{what}.partners")
            function(p["function"], f"{what}.partners.function")
            need(p["state"] in PARTNER_STATES, f"{what}: partner state {p['state']!r}")
            need(isinstance(p["edited"], bool), f"{what}: edited")
            need(count(p["run"]) and count(p["tokens"]), f"{what}: run")
            by_state[p["state"]].add(identity(p["function"]))
    omitted = functions(e["omitted"], f"{what}.omitted")
    co_edited = functions(e["co_edited"], f"{what}.co_edited")
    need(omitted == by_state["omitted"], f"{what}: omitted differs from the members'")
    need(co_edited == by_state["co_edited"], f"{what}: co_edited differs from the members'")
    unknown = listed(e["unknown"], f"{what}.unknown")
    need(all(isinstance(u, str) for u in unknown), f"{what}: unknown")
    missed = e["missed"]
    need(missed is None or isinstance(missed, bool), f"{what}: missed")
    need((missed is True) == bool(omitted), f"{what}: missed is true exactly with an omitted copy")
    need(missed is not None or unknown, f"{what}: missed is null without a reason")

    removal = e["removal"]
    keys(removal, ("removes_copies", "pairs"), f"{what}.removal")
    states = []
    for p in listed(removal["pairs"], f"{what}.pairs"):
        keys(p, ("a", "b", "state", "callee"), f"{what}.pairs")
        function(p["a"], f"{what}.pairs.a")
        function(p["b"], f"{what}.pairs.b")
        need(p["state"] in PAIR_STATES, f"{what}: pair state {p['state']!r}")
        need((p["callee"] is not None) == (p["state"] == "shared_call"), f"{what}: callee")
        states.append(p["state"])
    removes = removal["removes_copies"]
    need(removes is None or isinstance(removes, bool), f"{what}: removes_copies")
    removed = any(s in ("member_deleted", "shared_call") for s in states)
    need((removes is True) == removed, f"{what}: removes_copies differs from the pairs")
    need(removes is not False or "ambiguous" not in states, f"{what}: false with an unknown pair")
    need(removes is not None or "removal" in unknown, f"{what}: removes_copies null without a reason")

    dead = e["dead_at_parent"]
    keys(dead, ("incomplete", "files"), f"{what}.dead")
    need(isinstance(dead["incomplete"], bool), f"{what}: incomplete")
    for f in listed(dead["files"], f"{what}.dead.files"):
        keys(f, ("path", "status", "definitions"), f"{what}.dead.files")
        need(f["status"] in DEAD_STATUSES, f"{what}: dead status {f['status']!r}")
        need((f["definitions"] is None) == (f["status"] != "measured"), f"{what}: definitions")
        for d in f["definitions"] or []:
            keys(d, ("path", "name", "line", "kind", "confidence", "allowed"), f"{what}.definitions")
            need(d["path"] == f["path"] and isinstance(d["name"], str), f"{what}: definition")
            need(count(d["line"]) and isinstance(d["allowed"], bool), f"{what}: definition")
            need(d["confidence"] in ("high", "medium", "low"), f"{what}: confidence")
            need(d["kind"] in DEAD_KINDS, f"{what}: kind {d['kind']!r}")

    candidates = e["candidates"]
    need((candidates is None) == (not omitted), f"{what}: candidates come with omitted copies only")
    for c in candidates or []:
        function(c, f"{what}.candidates", ("clone",))
        need(c["clone"] in STANDINGS, f"{what}: clone standing {c['clone']!r}")


def change(r, what):
    measures = ("copies_missed", "literal_cases_unread", "edited_any_clone_group",
                "clone_groups_edited")
    keys(r, ("record", "change", "parent", "time", "merge", "status", "exposure") + measures, what)
    need(isinstance(r["change"], str) and ID.match(r["change"]), f"{what}: change id")
    parent = r["parent"]
    need(parent is None or (isinstance(parent, str) and ID.match(parent)), f"{what}: parent id")
    need(is_int(r["time"]) and isinstance(r["merge"], bool), f"{what}: time or merge")
    need(r["status"] in STATUSES, f"{what}: status {r['status']!r}")
    need((r["status"] == "root") == (parent is None), f"{what}: root and parent disagree")
    measured = r["status"] == "measured"
    for name in measures + ("exposure",):
        need((r[name] is not None) == measured, f"{what}: {name} is null exactly when not measured")
    if not measured:
        return
    need(count(r["copies_missed"]) and count(r["literal_cases_unread"]), f"{what}: counts")
    need(count(r["clone_groups_edited"]), f"{what}: counts")
    need(isinstance(r["edited_any_clone_group"], bool), f"{what}: edited_any_clone_group")
    exposure(r["exposure"], f"{what}.exposure")
    need(r["copies_missed"] == len(r["exposure"]["omitted"]),
         f"{what}: copies_missed differs from the omitted copies")


def check(lines):
    """Raise `Invalid` unless `lines` (the file's lines) are one whole exposure file."""
    records = []
    for n, text in enumerate(lines, 1):
        try:
            records.append(json.loads(text))
        except json.JSONDecodeError as e:
            raise Invalid(f"line {n}: not JSON: {e}") from None
        need(isinstance(records[-1], dict), f"line {n}: not an object")
    need(len(records) >= 2, "no header and end")
    header, *changes, end = records
    keys(header, ("record", "schema", "fp_version", "head", "since", "until", "shallow"), "line 1")
    need(header["record"] == "header" and header["schema"] == SCHEMA, "line 1: not " + SCHEMA)
    need(isinstance(header["head"], str) and ID.match(header["head"]), "line 1: head")
    need(all(header[k] is None or is_int(header[k]) for k in ("since", "until")), "line 1: period")
    need(isinstance(header["shallow"], bool), "line 1: shallow")
    seen = set()
    for n, r in enumerate(changes, 2):
        need(r.get("record") == "change", f"line {n}: not a change record")
        change(r, f"line {n}")
        need(r["change"] not in seen, f"line {n}: repeated change")
        seen.add(r["change"])
    keys(end, ("record", "changes"), "last line")
    need(end["record"] == "end" and end["changes"] == len(changes), "the file is cut short")


def main(argv):
    if len(argv) != 1:
        print(__doc__, file=sys.stderr)
        return 2
    try:
        with open(argv[0], encoding="utf-8") as f:
            check(f)
    except (Invalid, OSError) as e:
        print(f"{argv[0]}: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
