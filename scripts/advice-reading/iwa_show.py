# fp-iwa: one drawn pair, both functions, for reading. No numbers, no group.
# Usage: python3 -I iwa_show.py PROJECT_DIR DRAW.json N
import json, os, sys

SHOWN = 80
project, x = sys.argv[1], json.load(open(sys.argv[2]))["drawn"][int(sys.argv[3]) - 1]
for side, end in (("a", "end_a"), ("b", "end_b")):
    path, start, name = x[side]
    lines = open(os.path.join(project, path), errors="replace").read().split("\n")[start - 1 : x[end]]
    print(f"--- {path}:{start}-{x[end]} {name}")
    print("\n".join(line[:160] for line in lines[:SHOWN]))
    if len(lines) > SHOWN:
        print(f"   ... ({len(lines)} lines)")
