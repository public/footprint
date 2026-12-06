"""Cycles inside each crate, with and without its crate root: python3 -I scc.py OVERVIEW.json CRATE...

OVERVIEW.json is `fp --json --no-history --no-agents` of the repository; crates are under crates/<name>/src.
"""
import json, sys, collections
d = json.load(open(sys.argv[1]))
paths = [f['path'] for f in d['files']]
gf = d['graph']['files']
deps = {i: set(x if isinstance(x, int) else paths.index(x['path'] if isinstance(x, dict) else x) for x in g['dependencies']) for i, g in enumerate(gf)}
def sccs(nodes, deps):
    idx, low, st, on, out, c = {}, {}, [], set(), [], [0]
    sys.setrecursionlimit(100000)
    def sc(v):
        idx[v] = low[v] = c[0]; c[0] += 1; st.append(v); on.add(v)
        for w in deps[v]:
            if w not in nodes: continue
            if w not in idx: sc(w); low[v] = min(low[v], low[w])
            elif w in on: low[v] = min(low[v], idx[w])
        if low[v] == idx[v]:
            comp = []
            while True:
                w = st.pop(); on.discard(w); comp.append(w)
                if w == v: break
            if len(comp) > 1: out.append(comp)
    for v in nodes:
        if v not in idx: sc(v)
    return out
for crate in sys.argv[2:]:
    nodes = {i for i, p in enumerate(paths) if p.startswith(f'crates/{crate}/src/')}
    roots = {i for i in nodes if paths[i].endswith(('src/lib.rs', 'src/main.rs'))}
    a = sorted(map(len, sccs(nodes, deps)), reverse=True)
    b = sorted(map(len, sccs(nodes - roots, deps)), reverse=True)
    into_root = sum(1 for i in nodes if deps[i] & roots)
    print(crate, 'files', len(nodes), 'cycles', a[:4], 'without crate root', b[:4], 'files importing root', into_root)
