"""Summarise symreach.py output: python3 -I summarise.py OUT.jsonl [...]"""
import json
import statistics as st
import sys


def pct(a, b):
    return f"{100 * a / b:.0f}%" if b else "-"


for path in sys.argv[1:]:
    rows = [json.loads(l) for l in open(path)]
    insts = {}
    for r in rows:
        insts.setdefault(r["instance"], r)
    ranged = [r for r in rows if r["read_lines"] > 0]
    S = lambda k, rs=ranged: sum(r[k] for r in rs)  # noqa: E731
    print(f"== {path}: {len(insts)} instances, {len(rows)} runs, {len(ranged)} runs with ranged "
          f"reads before the first edit (non-target lines)")
    idx = [r["index_seconds"] for r in insts.values()]
    print(f"  index time per instance (jedi + grep callers + fp show): median {st.median(idx):.1f}s, "
          f"max {max(idx):.1f}s, total {sum(idx):.0f}s")
    # Resolution of names used in targets (per instance).
    agg = {}
    for r in insts.values():
        for k, v in r["stats"].items():
            agg[k] = agg.get(k, 0) + v
    for kind in ("plain", "attr"):
        n = agg[kind]
        print(f"  {kind} names {n}: in project {pct(agg[kind + '_inproj'], n)}, local {pct(agg[kind + '_local'], n)}, "
              f"outside {pct(agg[kind + '_ext'], n)}, unresolved {pct(agg[kind + '_none'], n)}")
    rt = {}
    for r in insts.values():
        for k, v in r["ref_types"].items():
            rt[k] = rt.get(k, 0) + v
    print("  referenced definitions by kind:", rt)
    cs = {}
    for r in insts.values():
        for k, v in r["caller_stats"].items():
            cs[k] = cs.get(k, 0) + v
    print("  callers:", cs)
    rl, rc, ro = S("read_lines"), S("read_changed"), S("read_other")
    print(f"  read lines (ranged, non-target): {rl}; in changed files {pct(rc, rl)}, other files {pct(ro, rl)}")
    print(f"  changed files' non-target read lines in: referenced defs {pct(S('chg_in_y1'), rc)} "
          f"(no classes {pct(S('chg_in_y1_noclass'), rc)}; via plain names {pct(S('chg_in_y1_plain'), rc)}, "
          f"via attributes {pct(S('chg_in_y1_attr'), rc)}), callers {pct(S('chg_in_ycall'), rc)}")
    print(f"     set size: referenced defs in changed files {S('size_y1_chg')} lines vs changed files {S('size_chg')} lines (sum over runs)")
    print(f"  other files' read lines in: Y1 referenced defs {pct(S('oth_in_y1'), ro)} (no classes {pct(S('oth_in_y1_noclass'), ro)}; "
          f"plain {pct(S('oth_in_y1_plain'), ro)}, attr {pct(S('oth_in_y1_attr'), ro)}), callers {pct(S('oth_in_ycall'), ro)}, "
          f"Y1+callers {pct(S('oth_in_y1c'), ro)} | F1 direct deps {pct(S('oth_in_f1'), ro)}, F2 fp list {pct(S('oth_in_f2'), ro)}")
    if "oth_in_y2" in rows[0]:
        print(f"  two hops: other files' read lines in Y2 {pct(S('oth_in_y2'), ro)} (no classes {pct(S('oth_in_y2nc'), ro)})")
        ru = S("run_other")
        print(f"  whole run, files the run never edited (ranged lines {ru}): Y1 {pct(S('run_in_y1'), ru)}, Y2 {pct(S('run_in_y2'), ru)}, "
              f"callers {pct(S('run_in_ycall'), ru)}, Y2+callers {pct(S('run_in_y2c'), ru)} | F1 {pct(S('run_in_f1'), ru)}, F2 {pct(S('run_in_f2'), ru)}")
        fo2 = S("files_other_read", rows)
        print(f"  file level: other files read in Y2+callers files {pct(S('files_other_in_y2c', rows), fo2)}; median n_y2c_files {st.median(r['n_y2c_files'] for r in insts.values())}")
    extra = (("Y2", "oth_in_y2", "size_y2_oth"), ("Y2 no classes", "oth_in_y2nc", "size_y2nc_oth")) if "oth_in_y2" in rows[0] else ()
    for name, cov, size in extra + (("Y1", "oth_in_y1", "size_y1_oth"), ("Y1 no classes", "oth_in_y1_noclass", "size_y1nc_oth"),
                            ("callers", "oth_in_ycall", "size_ycall_oth"),
                            ("F1", "oth_in_f1", "size_f1_oth"), ("F2", "oth_in_f2", "size_f2_oth")):
        sizes = [r[size] for r in insts.values()]
        print(f"     {name:14s} median size per instance {st.median(sizes):7.0f} lines; pooled precision "
              f"(read lines covered / lines listed) {pct(S(cov), S(size))}")
    # Per-run medians (runs with other-file reads).
    oth = [r for r in ranged if r["read_other"] > 0]
    if oth:
        for k in ("oth_in_y1", "oth_in_y1c", "oth_in_f1", "oth_in_f2"):
            print(f"     median per run {k}: {st.median(r[k] / r['read_other'] for r in oth):.0%} (n={len(oth)})")
    # File level, all reads (whole-file included).
    fo = S("files_other_read", rows)
    print(f"  other files read (all reads, file level) {fo}: in symbol files (Y1+callers) {pct(S('files_other_in_sym', rows), fo)}, "
          f"Y1 only {pct(S('files_other_in_y1', rows), fo)}, F1 {pct(S('files_other_in_f1', rows), fo)}, F2 {pct(S('files_other_in_f2', rows), fo)}")
    for k in ("n_sym_files", "n_y1_files", "n_f1_files", "n_f2_files"):
        print(f"     median {k}: {st.median(r[k] for r in insts.values())}")
    # Control.
    c = {}
    for r in ranged:
        for k, v in r["control"].items():
            c[k] = c.get(k, 0) + v
    print(f"  control, function units in files the run read: referenced read {pct(c['ref_read'], c['ref_units'])} of {c['ref_units']}, "
          f"unreferenced {pct(c['unref_read'], c['unref_units'])} of {c['unref_units']}; "
          f"over 100 lines from a target: referenced {pct(c['ref_read_far'], c['ref_units_far'])} of {c['ref_units_far']}, "
          f"unreferenced {pct(c['unref_read_far'], c['unref_units_far'])} of {c['unref_units_far']}")
