#!/usr/bin/env -S python3 -I
"""sum.py OUTDIR : median of the per-round ratios (vz0/main and merged/main) with range, per tree, for
CPU (user+sys), peak RSS and wall, against the limits CPU 1.05 and peak 1.08 (note 34). Round 0 (warm-up)
is left out. Also: whether the three JSON outputs of a round are identical apart from the dead and test-only fields."""
import sys, json, statistics, collections
out = sys.argv[1]
t = collections.defaultdict(dict)
for line in open(f"{out}/times.txt"):
    if line.startswith("#"): continue
    f = line.split()
    tree, rnd, name, u, s, rss, wall, code = f[:8]
    if int(rnd) == 0: continue
    t[(tree, int(rnd))][name] = (float(u) + float(s), int(rss), float(wall), code)
limits = {"cpu": 1.05, "rss": 1.08}
for tree in ("wicket", "pip", "mitmproxy"):
    rows = [v for (tr, r), v in sorted(t.items()) if tr == tree and len(v) == 3]
    for which in ("vz0", "merged"):
        for i, name in ((0, "cpu"), (1, "rss"), (2, "wall")):
            q = [v[which][i] / v["main"][i] for v in rows if v["main"][i]]
            if not q: continue
            lim = limits.get(name)
            flag = "" if lim is None else ("  within " if statistics.median(q) <= lim else "  OVER ") + str(lim)
            print(f"{tree:10} {which:7} {name:5} median {statistics.median(q):.4f} range {min(q):.4f}-{max(q):.4f} (n={len(q)}){flag}")
    print(f"{tree:10} exit codes", {x[3] for v in rows for x in v.values()})
def strip(p):
    try: v = json.load(open(p))
    except Exception as e: return f"unreadable: {e}"
    for fl in v.get("files", []):
        for k in [k for k in fl if k.startswith(("dead", "test_only"))]: fl.pop(k)
    for k in [k for k in v if k.startswith(("dead", "test_only"))]: v.pop(k)
    ov = v.get("overall")
    if isinstance(ov, dict):
        for k in [k for k in ov if k.startswith(("dead", "test_only"))]: ov.pop(k)
    return json.dumps(v, sort_keys=True)
for tree in ("wicket", "pip", "mitmproxy"):
    a, b, c = (strip(f"{out}/{tree}.1.{n}.json") for n in ("main", "vz0", "merged"))
    print(f"{tree:10} json equal without dead fields: main=vz0 {a == b}, main=merged {a == c}")
