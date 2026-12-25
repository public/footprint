# fp-iwa (note 37): the advised pairs of one project as `fp plan` names them, and the draw.
# Usage, from anywhere: python3 -I iwa.py PROJECT_DIR FP ADVICE_TOML OUT.json
# Reads the project only; fp is the fp-main package, ADVICE_TOML holds `[copies] advice = true`.
import collections, json, os, random, subprocess, sys

SEED, DRAWN, PER_GROUP = 1227, 10, 2
project, fp, config, out = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]


def run(*args):
    r = subprocess.run([fp, *args], cwd=project, capture_output=True, check=True)
    return json.loads(r.stdout)


quiet = ["--no-agents", "--no-history"]
measured = run("--json", *quiet, "--config", config, ".")
ends, lines = {}, collections.Counter()
for f in measured["files"]:
    lines[f["language"]] += f["sloc"]
    for g in f["functions"]:
        ends[(f["path"], g["start_line"], g["name"])] = g["end_line"]
paths = sorted(f["path"] for f in measured["files"])
planned = run("plan", "--json", *quiet, "--config", config, "--root", ".", "--", *paths)

pairs = []
for p in planned["files"]:
    for mine in p.get("copies", []):
        a = (p["file"], mine["line"], mine["function"])
        for c in mine["copies"]:
            b = (c["path"], c["line"], c["function"])
            x, y = sorted([a, b])
            pairs.append(dict(a=x, b=y, run=c["run"], tokens=c["tokens"]))
pairs.sort(key=lambda x: str((x["a"], x["b"])))
assert len({(x["a"], x["b"]) for x in pairs}) == len(pairs), "a pair twice"

# A group: advised pairs joined where they share a function, or one function encloses another.
parent = {}


def find(x):
    parent.setdefault(x, x)
    while parent[x] != x:
        parent[x] = parent[parent[x]]
        x = parent[x]
    return x


for x in pairs:
    parent[find(x["a"])] = find(x["b"])
nodes = sorted(parent)
for i, m in enumerate(nodes):
    for n in nodes[i + 1 :]:
        if m[0] == n[0]:
            (s, e), (t, u) = (m[1], ends[m]), (n[1], ends[n])
            if (s <= t and u <= e) or (t <= s and e <= u):
                parent[find(m)] = find(n)

left = pairs[:]
random.Random(SEED).shuffle(left)
count, drawn = collections.Counter(), []
for x in left:
    g = find(x["a"])
    if count[g] < PER_GROUP and len(drawn) < DRAWN:
        count[g] += 1
        drawn.append(dict(x, group=list(g), end_a=ends[x["a"]], end_b=ends[x["b"]]))
groups = len({find(x["a"]) for x in pairs})
json.dump(
    dict(lines=dict(lines), files=len(paths), pairs=len(pairs), groups=groups, drawn=drawn),
    open(out, "w"),
    indent=0,
)
print("lines", dict(lines), "files", len(paths))
print("advised pairs", len(pairs), "in", groups, "groups; drawn", len(drawn), "from", len(count))
