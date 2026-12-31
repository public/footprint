#!/usr/bin/env python3
"""The exposure-only view of a `fp calibrate --dump` file (note 51, freeze step 2).

    python3 -I -B scripts/copy-exposures/blind.py DUMP OUT

A dump row also says whether the change was fixed later. OUT holds only what is listed here,
built anew field by field; anything the list does not know stops the run. A refusal names the
line and the field, never a value. OUT is written only if every row passes.
"""
import json
import math
import os
import pathlib
import re
import sys

ID = re.compile(r"(?:[0-9a-f]{40}|[0-9a-f]{64})\Z")

# Row fields that are outcomes, or follow from them: dropped, never read.
OUTCOMES = ("fixed_later", "fixed_ever", "observed", "clone_history")
# The size covariates of note 51, out of the row's `values`; the other measures are dropped.
SIZES = ("patch_lines", "patch_files", "code_files_changed", "modules_spanned", "dirs_spanned",
         "hunks")


class Refused(ValueError):
    pass


def number(v):
    if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v):
        raise Refused("not a number")
    return v


def count(v):
    if isinstance(v, bool) or not isinstance(v, int) or v < 0:
        raise Refused("not a count")
    return v


def flag(v):
    if not isinstance(v, bool):
        raise Refused("not a flag")
    return v


def text(v):
    if not isinstance(v, str):
        raise Refused("not text")
    return v


def one_of(*allowed):
    def check(v):
        if v not in allowed:
            raise Refused("not one of its values")
        return v
    return check


def nullable(inner):
    return lambda v: None if v is None else shaped(v, inner)


def shaped(v, shape):
    """`v` rebuilt as `shape`: a dict of fields, a one-element list, or a check of a leaf."""
    if isinstance(shape, dict):
        if not isinstance(v, dict) or set(v) != set(shape):
            raise Refused("not the known fields")
        out = {}
        for key, inner in shape.items():
            try:
                out[key] = shaped(v[key], inner)
            except Refused as e:
                raise Refused(f"{key}: {e}") from None
        return out
    if isinstance(shape, list):
        if not isinstance(v, list):
            raise Refused("not a list")
        return [shaped(item, shape[0]) for item in v]
    return shape(v)


PLACE = {"path": text, "function": text, "line": count}
SITE = {"path": text, "name": text, "line": count}
REPEAT = {"path": text, "function": text, "line": count, "end_line": count, "pattern": text}
DEFINITION = {"path": text, "name": text, "line": count,
              "kind": one_of("function", "method", "class", "constant", "macro"),
              "confidence": one_of("high", "medium", "low", None)}
DEAD = {"added": count, "added_low": count, "orphaned": count, "orphaned_low": count,
        "became_test_only": count, "added_defs": [DEFINITION], "orphaned_defs": [DEFINITION],
        "became_test_only_defs": [DEFINITION]}
MEASURES = {
    "clones_added": count, "clone_pairs_added": count,
    "pairs_added": [{"new": SITE, "like": SITE, "similarity": number, "run": count,
                     "tokens": count}],
    "edited_any_clone_group": flag, "clone_groups_edited": count,
    "clone_groups_with_member_left_out": count, "copies_missed": count,
    "copies_left_out": [PLACE], "literal_cases_unread": count, "repeats_added": count,
    "repeat_places_added": [REPEAT], "repeats_missed": count,
    "repeat_places_left_out": [REPEAT], "dead": nullable(DEAD),
}


def view(row):
    """The allowed part of one dump row."""
    if not isinstance(row, dict):
        raise Refused("not an object")
    known = ("change", "time", "values", "change_measures")
    if not set(row) <= set(known + OUTCOMES) or not set(known) <= set(row):
        # An unknown field could be an outcome under another name.
        raise Refused("not the known row fields")
    if not isinstance(row["change"], str) or not ID.match(row["change"]):
        raise Refused("change: not a full commit id")
    if not isinstance(row["values"], dict):
        raise Refused("values: not an object")
    try:
        values = row["values"]
        # One the dump lacks is null, not left out.
        sizes = {k: number(values[k]) if k in values else None for k in SIZES}
        return {"change": row["change"], "time": count(row["time"]), "values": sizes,
                "change_measures": shaped(row["change_measures"], nullable(MEASURES))}
    except Refused as e:
        raise Refused(f"values or change_measures: {e}") from None


def blind(dump, out, history=None):
    """Write the view of `dump` to `out`; with `history`, every change must be in it."""
    out = pathlib.Path(out)
    if out.exists():
        # A refusal would leave an earlier view looking current.
        raise Refused("OUT exists already")
    rows, seen = [], set()
    with open(dump, "rb") as f:
        for n, line in enumerate(f, 1):
            try:
                row = view(json.loads(line))
            except Refused as e:
                raise Refused(f"dump line {n}: {e}") from None
            except ValueError:
                # The parser's own message quotes the line.
                raise Refused(f"dump line {n}: not JSON") from None
            if row["change"] in seen:
                raise Refused(f"dump line {n}: a change twice")
            seen.add(row["change"])
            if history is not None and row["change"] not in history:
                raise Refused(f"dump line {n}: a change that is not on the pinned history")
            rows.append(row)
    part = out.with_name(out.name + ".part")
    part.write_text("".join(json.dumps(r, sort_keys=True) + "\n" for r in rows), encoding="utf-8")
    os.replace(part, out)
    return len(rows)


def main(argv=None):
    args = sys.argv[1:] if argv is None else argv
    if len(args) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    try:
        blind(args[0], args[1])
    except (Refused, OSError) as e:
        print(f"not written: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
