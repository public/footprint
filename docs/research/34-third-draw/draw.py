# usage: python3 -I draw.py items.txt  -- the draw of the plan: high+medium items sorted by (path, name);
# all of them if 20 or fewer, else random.Random(78).sample(.., 20). Prints the drawn lines in
# sorted order.
import random, sys
rows = []
for line in open(sys.argv[1]):
    line = line.rstrip("\n")
    path, ln, name, kind, conf = line.split(":")[:5]
    if conf in ("high", "medium"):
        rows.append((path, name, line))
rows.sort()
if len(rows) > 20:
    rows = random.Random(78).sample(rows, 20)
    rows.sort()
for r in rows:
    print(r[2])
