"""Does symbol-level reach predict what agents read better than file-level reach?

For each SWE-Gym instance of one repository: export the base commit, take the reference
patch's changed (old-side) lines, find the functions they fall in (targets), resolve every
name used in the targets with jedi (1 hop out: the definitions they use; 2 hops: what those
functions use in turn), find callers of
the targets (grep, then jedi to confirm), and get fp's file-level lists (fp show). Then for
every run of the instance, place the lines it read (ranged, non-grep reads before its first
edit to a file that existed, and ranged reads anywhere in the run of files it never edited)
against those sets, and compare referenced with unreferenced functions in the files it read.

jedi and parso are imported from lib/ beside this script (their wheels unzipped there);
trees are exported to ~/.cache/tmp/fpsym and removed after each instance.

Writes one JSON line per run (paths, spans and counts only; no source text).

python3 -I symreach.py --db swe.db --clone CLONE --gold gold.jsonl --fp FP --out OUT [--offset K] [--max N]
"""
import argparse
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "lib"))
import jedi  # noqa: E402
import parso  # noqa: E402

TMP = os.path.expanduser("~/.cache/tmp/fpsym")


def patch_lines(patch):
    """Old-side changed lines per file (as fp mine context's patch_lines)."""
    out, f, line, removed = {}, None, 0, False
    for l in patch.splitlines():
        if l.startswith("--- a/"):
            f = l[6:].strip()
        elif l.startswith("--- "):
            f = None
        elif l.startswith("+++ "):
            pass
        elif l.startswith("@@ -"):
            line = int(l[4:].split()[0].split(",")[0] or 0)
            removed = False
        elif f is not None:
            if l.startswith("-"):
                out.setdefault(f, set()).add(line)
                removed = True
                line += 1
            elif l.startswith("+"):
                if not removed:
                    out.setdefault(f, set()).add(max(line, 1))
            elif l.startswith(" "):
                removed = False
                line += 1
    return out


def units(tree):
    """Functions and methods not nested in a function: (start, end, node)."""
    res = []

    def walk(n):
        for c in getattr(n, "children", []):
            if c.type == "funcdef" or (c.type == "async_stmt" and c.children[1].type == "funcdef"):
                fd = c if c.type == "funcdef" else c.children[1]
                node = c.parent if c.parent.type == "decorated" else c
                e = node.end_pos
                end = e[0] - (1 if e[1] == 0 and e[0] > node.start_pos[0] else 0)
                res.append((node.start_pos[0], end, fd))
            elif c.type in ("classdef", "decorated", "suite", "async_stmt", "if_stmt", "try_stmt"):
                walk(c)
            elif c.type in ("simple_stmt",):
                pass
    walk(tree)
    return res


def top_stmt(tree, line):
    """The top-level statement holding `line`, for changes outside any function."""
    for c in tree.children:
        if c.start_pos[0] <= line <= c.end_pos[0] - (1 if c.end_pos[1] == 0 else 0):
            if c.type == "classdef":
                # A class body line outside methods: its own statement in the class suite.
                suite = c.children[-1]
                for s in getattr(suite, "children", []):
                    if s.start_pos[0] <= line <= s.end_pos[0]:
                        return s
                return c
            return c
    return None


def leaves(node):
    l = node.get_first_leaf()
    last = node.get_last_leaf()
    while l is not None:
        yield l
        if l is last:
            break
        l = l.get_next_leaf()


def span_of(d):
    s, e = d.get_definition_start_position(), d.get_definition_end_position()
    if not s or not e:
        return None
    end = e[0] - (1 if e[1] == 0 and e[0] > s[0] else 0)
    return (s[0], end)


def in_root(d, root):
    p = d.module_path
    return p is not None and str(p).startswith(root + os.sep) and str(p).endswith(".py")


def rel(p, root):
    return os.path.relpath(str(p), root)


def analyse_instance(root, changed, fp):
    proj = jedi.Project(root, smart_sys_path=False, load_unsafe_extensions=False)
    scripts = {}

    def script(path):
        if path not in scripts:
            scripts[path] = jedi.Script(path=os.path.join(root, path), project=proj)
        return scripts[path]

    targets = []  # (path, start, end, name or None)
    refs = []  # per resolved reference: dict
    stats = {"names": 0, "plain": 0, "attr": 0, "plain_inproj": 0, "attr_inproj": 0,
             "plain_ext": 0, "attr_ext": 0, "plain_none": 0, "attr_none": 0,
             "plain_local": 0, "attr_local": 0}
    for path, lines in changed.items():
        full = os.path.join(root, path)
        if not path.endswith(".py") or not os.path.exists(full):
            continue
        try:
            s = script(path)
        except Exception:
            continue
        tree = s._module_node
        us = units(tree)
        tnodes = {}
        for ln in sorted(lines):
            inner = None
            for (a, b, fd) in us:
                if a <= ln <= b and (inner is None or a >= inner[0]):
                    inner = (a, b, fd)
            if inner:
                tnodes[(inner[0], inner[1])] = (inner[2], inner[2].name.value)
            else:
                st = top_stmt(tree, ln)
                if st is not None:
                    tnodes[(st.start_pos[0], st.end_pos[0])] = (st, None)
        for (a, b), (node, name) in tnodes.items():
            targets.append((path, a, b, name))
            for leaf in leaves(node):
                if leaf.type != "name" or leaf.is_definition():
                    continue
                if node.type == "funcdef" and leaf is node.name:
                    continue
                prev = leaf.get_previous_leaf()
                kind = "attr" if prev is not None and prev.value == "." else "plain"
                stats["names"] += 1
                stats[kind] += 1
                try:
                    ds = s.goto(leaf.start_pos[0], leaf.start_pos[1], follow_imports=True)
                except Exception:
                    ds = []
                got_in, got_ext, got_local = False, False, False
                for d in ds:
                    if d.type == "param":
                        got_local = True
                        continue
                    if d.type == "module":
                        got_ext = got_ext or not in_root(d, root)
                        continue
                    if not in_root(d, root):
                        got_ext = True
                        continue
                    sp = span_of(d)
                    if not sp:
                        continue
                    dp = rel(d.module_path, root)
                    if dp == path and a <= sp[0] and sp[1] <= b:
                        got_local = True  # a local of the target
                        continue
                    got_in = True
                    refs.append({"path": dp, "start": sp[0], "end": sp[1], "type": d.type,
                                 "via": kind})
                if got_in:
                    stats[kind + "_inproj"] += 1
                elif got_local:
                    stats[kind + "_local"] += 1
                elif got_ext:
                    stats[kind + "_ext"] += 1
                else:
                    stats[kind + "_none"] += 1

    # Two hops: the definitions that the referenced functions use.
    refs2 = []
    seen = set()
    hop2 = 0
    for r in list(refs):
        if r["type"] != "function" or (r["path"], r["start"]) in seen or hop2 >= 80:
            continue
        seen.add((r["path"], r["start"]))
        try:
            s2 = script(r["path"])
            node = None
            for (x, y, fd) in units(s2._module_node):
                if y == r["end"] and x <= r["start"]:
                    node = fd
            if node is None:
                continue
        except Exception:
            continue
        hop2 += 1
        for leaf in leaves(node):
            if leaf.type != "name" or leaf.is_definition() or leaf is node.name:
                continue
            try:
                ds = s2.goto(leaf.start_pos[0], leaf.start_pos[1], follow_imports=True)
            except Exception:
                ds = []
            for d in ds:
                if d.type in ("module", "param") or not in_root(d, root):
                    continue
                sp = span_of(d)
                if not sp:
                    continue
                dp = rel(d.module_path, root)
                if dp == r["path"] and r["start"] <= sp[0] and sp[1] <= r["end"]:
                    continue
                refs2.append({"path": dp, "start": sp[0], "end": sp[1], "type": d.type})

    # Callers of named targets: grep the name, confirm with jedi.
    callers = []
    caller_stats = {"names": 0, "hits": 0, "confirmed": 0, "capped": 0}
    tset = {(p, a) for (p, a, b, n) in targets}
    for (path, a, b, name) in targets:
        if not name or name.startswith("__"):
            continue
        caller_stats["names"] += 1
        try:
            out = subprocess.run(["grep", "-rnw", "--include=*.py", name, "."], cwd=root,
                                 capture_output=True, text=True, timeout=60).stdout
        except Exception:
            continue
        hits = out.splitlines()
        if len(hits) > 150:
            caller_stats["capped"] += 1
            hits = hits[:150]
        for h in hits:
            m = re.match(r"\./(.*?):(\d+):(.*)", h)
            if not m:
                continue
            hp, hl, text = m.group(1), int(m.group(2)), m.group(3)
            if hp == path and a <= hl <= b:
                continue
            caller_stats["hits"] += 1
            for mm in re.finditer(r"\b%s\b" % re.escape(name), text):
                try:
                    ds = script(hp).goto(hl, mm.start(), follow_imports=True)
                except Exception:
                    ds = []
                if any(in_root(d, root) and rel(d.module_path, root) == path and d.line
                       and a <= d.line <= b for d in ds):
                    caller_stats["confirmed"] += 1
                    try:
                        us2 = units(script(hp)._module_node)
                    except Exception:
                        us2 = []
                    inner = None
                    for (x, y, fd) in us2:
                        if x <= hl <= y and (inner is None or x >= inner[0]):
                            inner = (x, y)
                    callers.append({"path": hp, "start": inner[0] if inner else hl,
                                    "end": inner[1] if inner else hl})
                    break

    # fp's file-level lists.
    direct, reach2, dependents = set(), set(), set()
    for path in changed:
        if not path.endswith(".py") or not os.path.exists(os.path.join(root, path)):
            continue
        try:
            js = json.loads(subprocess.run(
                [fp, "show", path, "--root", ".", "--json", "--no-history", "--no-agents"],
                cwd=root, capture_output=True, text=True, timeout=300).stdout)
        except Exception:
            continue
        direct |= {d["path"] for d in js.get("dependencies", [])}
        reach2 |= {d["path"] for d in js.get("reach", [])}
        dependents |= {d["path"] for d in js.get("dependents", [])}

    # Definition units of every file that matters (for the within-file control).
    return targets, refs, refs2, stats, callers, caller_stats, direct, reach2, dependents, scripts


def file_len(root, p, cache={}):
    k = (root, p)
    if k not in cache:
        try:
            with open(os.path.join(root, p), "rb") as f:
                cache[k] = f.read().count(b"\n") + 1
        except OSError:
            cache[k] = 0
    return cache[k]


def spans_to_lines(spans):
    out = {}
    for (p, a, b) in spans:
        out.setdefault(p, set()).update(range(a, b + 1))
    return out


def count(lines_by_file):
    return sum(len(v) for v in lines_by_file.values())


def inter(read, cover):
    return sum(len(v & cover.get(p, set())) for p, v in read.items())


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--db", required=True)
    ap.add_argument("--clone", required=True)
    ap.add_argument("--gold", required=True)
    ap.add_argument("--fp", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--max", type=int, default=0)
    ap.add_argument("--offset", type=int, default=0, help="skip this many instances (by id)")
    args = ap.parse_args()

    gold = {}
    with open(args.gold) as f:
        for l in f:
            r = json.loads(l)
            gold[r["instance_id"]] = r["patch"]
    clone = os.path.abspath(args.clone)
    con = sqlite3.connect(f"file:{args.db}?mode=ro", uri=True)
    rows = con.execute(
        """WITH s AS (SELECT DISTINCT session, repo FROM events WHERE kind='session'),
        t AS (SELECT session, commit_sha FROM events WHERE kind='task' AND commit_sha IS NOT NULL)
        SELECT e.session, t.commit_sha, e.kind, e.path, e.start_line, e.end_line, e.via
        FROM events e JOIN s USING (session) JOIN t USING (session)
        WHERE s.repo = ? AND e.kind IN ('read','search','edit') ORDER BY e.session, e.id""",
        (clone,)).fetchall()
    sessions = {}
    for (sess, commit, kind, path, a, b, via) in rows:
        inst = sess.split(":")[0]
        sessions.setdefault(inst, {}).setdefault(sess, {"commit": commit, "steps": []})["steps"].append(
            (kind, path, a, b, via))
    insts = sorted(i for i in sessions if i in gold)
    insts = insts[args.offset:]
    if args.max:
        insts = insts[: args.max]
    os.makedirs(TMP, exist_ok=True)
    out = open(args.out, "w")
    for n, inst in enumerate(insts):
        t0 = time.time()
        commit = next(iter(sessions[inst].values()))["commit"]
        root = os.path.join(TMP, commit)
        shutil.rmtree(root, ignore_errors=True)
        os.makedirs(root)
        subprocess.run(f"git -C {clone} archive {commit} | tar -x -C {root}", shell=True,
                       check=True)
        changed = patch_lines(gold[inst])
        try:
            (targets, refs, refs2, stats, callers, cstats, direct, reach2, dependents,
             scripts) = analyse_instance(root, changed, args.fp)
        except Exception as e:  # noqa: BLE001
            print(inst, "failed", e, file=sys.stderr)
            shutil.rmtree(root, ignore_errors=True)
            continue
        t_index = time.time() - t0
        changed_files = {p for p in changed if os.path.exists(os.path.join(root, p))}
        target_lines = spans_to_lines([(p, a, b) for (p, a, b, _) in targets])
        y1 = spans_to_lines([(r["path"], r["start"], r["end"]) for r in refs])
        y1_noclass = spans_to_lines([(r["path"], r["start"], r["end"]) for r in refs
                                     if r["type"] != "class"])
        y1_plain = spans_to_lines([(r["path"], r["start"], r["end"]) for r in refs
                                   if r["via"] == "plain"])
        y1_attr = spans_to_lines([(r["path"], r["start"], r["end"]) for r in refs
                                  if r["via"] == "attr"])
        ycall = spans_to_lines([(c["path"], c["start"], c["end"]) for c in callers])
        y2 = spans_to_lines([(r["path"], r["start"], r["end"]) for r in refs + refs2])
        y2nc = spans_to_lines([(r["path"], r["start"], r["end"]) for r in refs + refs2
                               if r["type"] != "class"])
        for d in (y1, y1_noclass, y1_plain, y1_attr, ycall, y2, y2nc):
            for p in list(d):
                d[p] -= target_lines.get(p, set())

        def whole(files):
            return {p: set(range(1, file_len(root, p) + 1)) - target_lines.get(p, set())
                    for p in files if file_len(root, p)}
        f1 = whole(changed_files | direct)
        f2 = whole(changed_files | direct | reach2 | dependents)
        # Within-file control: function units in files holding a referenced definition.
        unit_cache = {}

        def file_units(p):
            if p not in unit_cache:
                try:
                    if p in scripts:
                        tr = scripts[p]._module_node
                    else:
                        with open(os.path.join(root, p), encoding="utf-8", errors="replace") as f:
                            tr = parso.parse(f.read())
                    unit_cache[p] = [(a, b) for (a, b, _) in units(tr)]
                except Exception:
                    unit_cache[p] = []
            return unit_cache[p]
        ref_ends = {(r["path"], r["end"]) for r in refs if r["type"] == "function"}

        for sess, sd in sessions[inst].items():
            read_r, whole_files, files_read = {}, set(), set()
            n_reads = 0
            for (kind, path, a, b, via) in sd["steps"]:
                if kind == "edit":
                    if path and os.path.exists(os.path.join(root, path)):
                        break
                    continue
                if kind != "read" or not path or not path.endswith(".py"):
                    continue
                if not os.path.exists(os.path.join(root, path)):
                    continue
                if via in ("grep", "egrep", "fgrep", "rg", "ag", "ack", "git grep"):
                    continue
                n_reads += 1
                files_read.add(path)
                if a and b and a > 0 and b >= a:
                    read_r.setdefault(path, set()).update(range(a, b + 1))
                else:
                    whole_files.add(path)
            for p in list(read_r):
                read_r[p] -= target_lines.get(p, set())
            edited_any = {path for (kind, path, a, b, via) in sd["steps"] if kind == "edit" and path}
            run_r = {}
            for (kind, path, a, b, via) in sd["steps"]:
                if kind != "read" or not path or not path.endswith(".py") or path in edited_any:
                    continue
                if path in changed_files or not os.path.exists(os.path.join(root, path)):
                    continue
                if via in ("grep", "egrep", "fgrep", "rg", "ag", "ack", "git grep"):
                    continue
                if a and b and a > 0 and b >= a:
                    run_r.setdefault(path, set()).update(range(a, b + 1))
            in_changed = {p: v for p, v in read_r.items() if p in changed_files}
            in_other = {p: v for p, v in read_r.items() if p not in changed_files}

            # Within-file control: function units, referenced vs not, in files the run read.
            ctl = {"ref_units": 0, "ref_read": 0, "unref_units": 0, "unref_read": 0,
                   "ref_units_far": 0, "ref_read_far": 0, "unref_units_far": 0,
                   "unref_read_far": 0}
            for p in read_r:
                tl = target_lines.get(p, set())
                for (a, b) in file_units(p):
                    if tl and (a <= min(tl) <= b or a <= max(tl) <= b):
                        continue  # a target itself
                    isref = (p, b) in ref_ends
                    wasread = bool(read_r[p] & set(range(a, b + 1)))
                    far = (not tl) or min(abs(a - x) for x in (min(tl), max(tl))) > 100
                    k = "ref" if isref else "unref"
                    ctl[k + "_units"] += 1
                    ctl[k + "_read"] += wasread
                    if far:
                        ctl[k + "_units_far"] += 1
                        ctl[k + "_read_far"] += wasread
            # File-level recall over all reads (whole-file reads included).
            other_files_read = files_read - changed_files
            sym_files = (set(y1) | set(ycall)) - changed_files
            rec = {
                "instance": inst, "session": sess, "reads": n_reads,
                "index_seconds": round(t_index, 1),
                "targets": len(targets), "target_lines": count(target_lines),
                "refs": len(refs), "ref_types": {}, "stats": stats, "callers": len(callers),
                "caller_stats": cstats,
                "read_lines": count(read_r), "read_changed": count(in_changed),
                "read_other": count(in_other), "whole_file_reads": len(whole_files),
                # coverage of read lines (ranged), changed files and other files
                "chg_in_y1": inter(in_changed, y1), "chg_in_y1_noclass": inter(in_changed, y1_noclass),
                "chg_in_y1_plain": inter(in_changed, y1_plain), "chg_in_y1_attr": inter(in_changed, y1_attr),
                "chg_in_ycall": inter(in_changed, ycall),
                "oth_in_y1": inter(in_other, y1), "oth_in_y1_noclass": inter(in_other, y1_noclass),
                "oth_in_y1_plain": inter(in_other, y1_plain), "oth_in_y1_attr": inter(in_other, y1_attr),
                "oth_in_ycall": inter(in_other, ycall),
                "oth_in_y1c": inter(in_other, {p: y1.get(p, set()) | ycall.get(p, set()) for p in set(y1) | set(ycall)}),
                "oth_in_y2": inter(in_other, y2), "oth_in_y2nc": inter(in_other, y2nc),
                "size_y2_oth": sum(len(v) for p, v in y2.items() if p not in changed_files),
                "size_y2nc_oth": sum(len(v) for p, v in y2nc.items() if p not in changed_files),
                "run_other": count(run_r), "run_in_y1": inter(run_r, y1), "run_in_y2": inter(run_r, y2),
                "run_in_ycall": inter(run_r, ycall),
                "run_in_y2c": inter(run_r, {p: y2.get(p, set()) | ycall.get(p, set()) for p in set(y2) | set(ycall)}),
                "run_in_f1": inter(run_r, f1), "run_in_f2": inter(run_r, f2),
                "refs2": len(refs2),
                "oth_in_f1": inter(in_other, f1), "oth_in_f2": inter(in_other, f2),
                # sizes of the sets (lines, excluding targets)
                "size_y1_chg": sum(len(v) for p, v in y1.items() if p in changed_files),
                "size_y1_oth": sum(len(v) for p, v in y1.items() if p not in changed_files),
                "size_y1nc_oth": sum(len(v) for p, v in y1_noclass.items() if p not in changed_files),
                "size_ycall_oth": sum(len(v) for p, v in ycall.items() if p not in changed_files),
                "size_chg": sum(len(v) for p, v in f1.items() if p in changed_files),
                "size_f1_oth": sum(len(v) for p, v in f1.items() if p not in changed_files),
                "size_f2_oth": sum(len(v) for p, v in f2.items() if p not in changed_files),
                # file-level: other files read, and which lists hold them
                "files_other_read": len(other_files_read),
                "files_other_in_sym": len(other_files_read & sym_files),
                "files_other_in_y1": len(other_files_read & (set(y1) - changed_files)),
                "files_other_in_y2c": len(other_files_read & ((set(y2) | set(ycall)) - changed_files)),
                "n_y2c_files": len((set(y2) | set(ycall)) - changed_files),
                "files_other_in_f1": len(other_files_read & direct),
                "files_other_in_f2": len(other_files_read & (direct | reach2 | dependents)),
                "n_sym_files": len(sym_files), "n_y1_files": len(set(y1) - changed_files),
                "n_f1_files": len(direct - changed_files),
                "n_f2_files": len((direct | reach2 | dependents) - changed_files),
                "control": ctl,
            }
            for r in refs:
                rec["ref_types"][r["type"]] = rec["ref_types"].get(r["type"], 0) + 1
            out.write(json.dumps(rec) + "\n")
        out.flush()
        print(f"{n + 1}/{len(insts)} {inst} {time.time() - t0:.1f}s refs={len(refs)} "
              f"callers={len(callers)}", file=sys.stderr)
        shutil.rmtree(root, ignore_errors=True)


if __name__ == "__main__":
    main()
