# usage: python3 -I count.py  -- checks that verdicts.txt covers each draw once and counts, with Wilson 95% intervals.
import math, collections
def wilson(k, n, z=1.96):
    p = k / n; d = 1 + z * z / n
    c = (p + z * z / (2 * n)) / d
    h = z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n)) / d
    return c - h, c + h
v = {}
for line in open("verdicts.txt"):
    if line.startswith("#"): continue
    item, verdict, cause, place = [x.strip() for x in line.split("|", 3)]
    v[item] = (verdict, cause)
tot = [0, 0]
causes = collections.Counter()
for proj in ("glances", "mkdocs"):
    items = [l.rstrip("\n") for l in open(proj + ".draw.txt")]
    assert all(i in v for i in items), [i for i in items if i not in v]
    right = sum(v[i][0] == "right" for i in items)
    for i in items:
        if v[i][0] == "wrong": causes[(proj, v[i][1])] += 1
    lo, hi = wilson(right, len(items))
    print(f"{proj}: drawn {len(items)} right {right} ({100*right/len(items):.1f}%, 95% {100*lo:.0f}-{100*hi:.0f}%)")
    tot[0] += right; tot[1] += len(items)
lo, hi = wilson(*tot)
print(f"together: drawn {tot[1]} right {tot[0]} ({100*tot[0]/tot[1]:.1f}%, 95% {100*lo:.0f}-{100*hi:.0f}%)")
assert len(v) == tot[1]
for (p, c), n in sorted(causes.items()): print(n, p, c)
