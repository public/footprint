# fp-iwa, counted after the reading: of the pairs read at cut A, how many have both ends in test
# code, and how many of those were right. Test code: fp calls the file or the function a test, or
# the file lies under a directory named testing (pytest's suite) or ci (wicket's browser and
# acceptance tests), which fp doesn't call tests. The path rule was set on seeing the pairs.
# Usage: python3 -I iwa_count.py CLONES FP   (run at the repository's root; CLONES holds one
# directory per project at the commit its pairs were drawn from, named as in ROWS)
import json, subprocess, sys

clones, fp = sys.argv[1], sys.argv[2]
R = "docs/research/37-reading/"


def verdicts(path):
    return {l.split()[0]: l.split()[1] == "R" for l in open(R + path) if l.strip()}


def load(path):
    return json.load(open(R + path))


fresh, outside = load("draw-fresh.json"), load("draw-outside.json")
ours, mine = verdicts("fresh/ours.txt"), verdicts("iwa/verdicts.txt")
ROWS = []  # project, [(pair, right)]
for name, letter in (("wicket", "w"), ("microforge", "m"), ("footprint", "f")):
    ROWS.append((name, [(x, ours[f"{letter}{i}"]) for i, x in enumerate(fresh[name], 1)]))
for name, letter, pairs in (
    ("helix", "h", outside["helix"]["sel"]),
    ("streamlink", "s", load("draw-outside-streamlink.json")["streamlink"]["sel"]),
    ("mitmproxy", "m", outside["mitmproxy"]["sel"]),
):
    v = verdicts(f"fresh/{name}.txt")
    ROWS.append((name, [(x, v[f"{letter}{i}"]) for i, x in enumerate(pairs, 1)]))
for name, letter in (("axum", "r"), ("pytest", "p")):
    ROWS.append(
        (name, [(x, mine[f"{letter}{i}"]) for i, x in enumerate(load(f"iwa/draw-{name}.json")["drawn"], 1)])
    )

total = [0, 0, 0, 0]
by_fp, left_out = [0], set()
print(f"{'project':12} {'both ends test: right':>22} {'the rest: right':>16}")
for name, pairs in ROWS:
    r = subprocess.run(
        [fp, "--json", "--no-agents", "--no-history", "."],
        cwd=f"{clones}/{name}", capture_output=True, check=True,
    )
    test = {}
    for f in json.loads(r.stdout)["files"]:
        for g in f["functions"]:
            test[(f["path"], g["name"], g["start_line"])] = f["is_test"] or g["is_test"]
    n = [0, 0, 0, 0]  # test right, test pairs, rest right, rest pairs
    for x, right in pairs:
        ends = []
        for path, fn, line in (x["a"], x["b"]):
            if isinstance(fn, int):  # fp-iwa's draws give (path, line, name)
                fn, line = line, fn
            path = path.removeprefix(name + "/") if name in ("wicket", "microforge", "footprint") else path
            if (path, fn, line) not in test:
                # A generated file, which fp leaves out since fp-4ml: counted as not a test.
                assert "test" not in path, path
                left_out.add((name, str(x["a"]), str(x["b"])))
            ends.append(test.get((path, fn, line), False))
        by_fp[0] += all(ends)
        for i, e in enumerate((x["a"], x["b"])):
            dirs = e[0].removeprefix(name + "/").split("/")[:-1]
            ends[i] = ends[i] or "testing" in dirs or "ci" in dirs
        k = 0 if all(ends) else 2
        n[k] += right
        n[k + 1] += 1
    total = [a + b for a, b in zip(total, n)]
    print(f"{name:12} {f'{n[0]} of {n[1]}':>22} {f'{n[2]} of {n[3]}':>16}")
print(f"{'all':12} {f'{total[0]} of {total[1]}':>22} {f'{total[2]} of {total[3]}':>16}")
print(f"pairs whose two ends fp itself calls tests: {by_fp[0]}")
print(f"pairs with an end in a generated file fp now leaves out: {len(left_out)}")
