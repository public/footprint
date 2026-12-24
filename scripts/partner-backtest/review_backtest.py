#!/usr/bin/env python3
"""fp review's question: a change left out a partner of a file it changed; was the partner
changed soon after (in the next W commits)?

For each commit C (oldest first, merges and commits of over 50 files skipped, as fp does) and each
code file F it changed that had >= 8 earlier changes, F's partners are computed from the commits
before C only (history.rs: code files, >= 2 together, top 5 by count; then plan::partners_of's gate:
>= 4 together), share = together / F's changes. A partner that C did not change is *left out*; a
partner of several changed files counts once, at its highest share. Outcome: the partner changes in
the next W commits (commits after C; cases within W of the end are dropped). Controls, same length:
  before  the partner changed in the W commits before C
  rate    the share of all earlier W-commit windows (start positions before C-W) holding a change
          of the partner: how busy the file was, before C
Usage: review_backtest.py [-w W] REPO_GIT_DIR...   Windows: W (default 10, fixed before the run),
and 3 and 30 as checks.

Both controls above lean (second run, below): "before" favours the partner, which was chosen because
it changed with the file, often lately; "rate" averages all earlier history, so it lags when a file
heats up or cools down. The second run fixes these, with its rule written before its results:
  1 LOCAL     the partner's change in the W commits after C, against the same for commits within 100
              either side of C that touch neither F (the file with the partner's top share) nor the
              partner, whose W-windows don't overlap C's: the file and the period held fixed.
  2 ISSUE     the partner is changed by a LATER commit carrying an issue id C carries (fp-, wk-, mf-,
              ma-: prefixes found in at least a quarter of a repository's commits). Control: a code
              file that is not C's, not a partner (>= 2 together) of C's files and not changed by an
              earlier commit of the issue, nearest to the partner in how often it changed before C.
              A partner already changed by an EARLIER commit of the issue is a false alarm and is
              left out of the outcome (its share is reported). Not windowed; checked with W=10.
Excess = hit - control, averaged; 95% interval by resampling whole commits (1,000 times).
Rule (fixed before the results): keep the finding only from the lowest share (cumulative) at which the
excess is >= +0.10 with its interval above zero, pooled and in wicket and microforge, on outcome 1
or on outcome 2 (outcome 1 where outcome 2 has under 100 left-out partners at >= 50%); else it goes
behind --all.
Approximations as backtest.py: renames not followed, only files at HEAD, bots not dropped.
"""
import bisect, collections, sys
sys.path.insert(0, __import__("os").path.dirname(__file__))
from backtest import code, is_test, git, MAX_FILES

def cases_of(repo):
    head = set(git(repo, "ls-tree", "-r", "--name-only", "HEAD").split("\n"))
    log = git(repo, "log", "--no-merges", "--no-renames", "--name-only", "--format=@@%H", "--reverse")
    commits = []
    for blk in log.split("@@")[1:]:
        files = [l for l in blk.split("\n")[1:] if l]
        if len(files) <= MAX_FILES:
            commits.append(sorted({f for f in files if f in head and (code(f) or is_test(f))}))
    at = collections.defaultdict(list)  # file -> positions of the commits that changed it
    for i, S in enumerate(commits):
        for f in S:
            at[f].append(i)
    changes = collections.Counter()
    tog = collections.defaultdict(collections.Counter)
    out = []  # (position, share, together, partner)
    for i, S in enumerate(commits):
        cs = set(S)
        best = {}
        for f in S:
            n = changes[f]
            if is_test(f) or not code(f) or n < 8:
                continue
            cand = sorted(((p, t) for p, t in tog[f].items() if t >= 2 and not is_test(p) and code(p)),
                          key=lambda x: (-x[1], x[0]))[:5]
            for p, t in cand:
                if t >= 4 and p not in cs:
                    best[p] = max(best.get(p, 0), t / n)
        for p, share in best.items():
            out.append((i, share, p))
        for f in S:
            changes[f] += 1
        for k, a in enumerate(S):
            for b in S[k + 1:]:
                tog[a][b] += 1
                tog[b][a] += 1
    return len(commits), at, out

def busy(pos, i, w):
    """Share of the window starts j < i-w whose next w commits (j, j+w] hold a change in pos."""
    starts = i - w
    if starts <= 0:
        return None
    covered, end = 0, -1
    for c in pos:
        if c >= i - 0:
            break
        lo, hi = max(c - w, 0), min(c - 1, starts - 1)  # starts j with c in (j, j+w]
        if hi < lo:
            continue
        lo = max(lo, end + 1)
        if hi >= lo:
            covered += hi - lo + 1
            end = hi
    return covered / starts

def score(repo, w):
    n, at, cases = cases_of(repo)
    rows = []
    for i, share, p in cases:
        if i + w >= n or i - w < 0:
            continue
        pos = at[p]
        k = bisect.bisect_right(pos, i)
        after = k < len(pos) and pos[k] <= i + w
        j = bisect.bisect_left(pos, i - w)
        before = j < len(pos) and pos[j] < i
        rate = busy(pos, i, w)
        if rate is None:
            continue
        rows.append((share, after, before, rate, i / n))
    return rows


import random, re

def parse(repo):
    head = set(git(repo, "ls-tree", "-r", "--name-only", "HEAD").split("\n"))
    log = git(repo, "log", "--no-merges", "--no-renames", "--name-only", "--format=@@@%H%x01%B%x02", "--reverse")
    commits, msgs = [], []
    for blk in log.split("@@@")[1:]:
        _, rest = blk.split("\x01", 1)
        msg, files = rest.split("\x02", 1)
        files = [l for l in files.split("\n") if l]
        if len(files) <= MAX_FILES:
            commits.append(sorted({f for f in files if f in head and (code(f) or is_test(f))}))
            msgs.append(msg)
    return head, commits, msgs

def issue_ids(msgs):
    pat = re.compile(r"\b([a-z]{2,5})-([a-z0-9]{3,5}(?:\.[0-9]+)*)\b")
    found = [{(m.group(1), m.group(2)) for m in pat.finditer(t)} for t in msgs]
    per = collections.Counter(pre for fs in found for pre in {a for a, _ in fs})
    keep = {pre for pre, n in per.items() if n >= len(msgs) / 4}
    return [{a + "-" + b for a, b in fs if a in keep} for fs in found], keep

def records(repo, w):
    """One record per left-out partner with an outcome-1 window: (commit, share, hit1, ctl1,
    hit2, ctl2, earlier2, hit2_w, later_any), the outcome-2 fields None without an issue id."""
    head, commits, msgs = parse(repo)
    n = len(commits)
    ids, _ = issue_ids(msgs)
    csets = [set(c) for c in commits]
    at = collections.defaultdict(list)
    for i, S in enumerate(commits):
        for f in S:
            at[f].append(i)
    by_issue = collections.defaultdict(list)
    for i, fs in enumerate(ids):
        for x in fs:
            by_issue[x].append(i)
    allcode = sorted(f for f in head if code(f) and not is_test(f))
    changes = collections.Counter()
    tog = collections.defaultdict(collections.Counter)
    out = []
    def changed_in(p, lo, hi):  # p changes in positions (lo, hi]
        pos = at[p]
        k = bisect.bisect_right(pos, lo)
        return k < len(pos) and pos[k] <= hi
    for i, S in enumerate(commits):
        cs = csets[i]
        best = {}
        for f in S:
            c = changes[f]
            if is_test(f) or not code(f) or c < 8:
                continue
            cand = sorted(((p, t) for p, t in tog[f].items() if t >= 2 and not is_test(p) and code(p)),
                          key=lambda x: (-x[1], x[0]))[:5]
            for p, t in cand:
                if t >= 4 and p not in cs and t / c > best.get(p, (0, ""))[0]:
                    best[p] = (t / c, f)
        if best and i + w < n:
            excluded = set(S)
            for f in S:
                excluded.update(q for q, t in tog[f].items() if t >= 2)
            issue_pos = sorted({d for x in ids[i] for d in by_issue[x]})
            cands = None
            for p, (share, f) in best.items():
                hit1 = changed_in(p, i, i + w)
                ctl = [changed_in(p, j, j + w) for j in range(max(0, i - 100), min(n - w - 1, i + 100) + 1)
                       if abs(j - i) >= w and f not in csets[j] and p not in csets[j]]
                if not ctl:
                    continue
                ctl1 = sum(ctl) / len(ctl)
                hit2 = ctl2 = earlier = hit2w = later_any = None
                if ids[i]:
                    later = [d for d in issue_pos if d > i]
                    prior = [d for d in issue_pos if d < i]
                    earlier = any(p in csets[d] for d in prior)
                    hit2 = any(p in csets[d] for d in later)
                    hit2w = any(p in csets[d] for d in later if d <= i + w)
                    later_any = bool(later)
                    if cands is None:
                        cands = [q for q in allcode if q not in excluded]
                    # control: nearest in how often it changed, not changed by an earlier commit of the issue
                    cp = changes[p]
                    q = None
                    for x in sorted(cands, key=lambda x: (abs(changes[x] - cp), x)):
                        if not any(x in csets[d] for d in prior):
                            q = x
                            break
                    if q is not None:
                        ctl2 = (any(q in csets[d] for d in later), any(q in csets[d] for d in later if d <= i + w))
                out.append((i, share, hit1, ctl1, hit2, ctl2, earlier, hit2w, later_any))
        for f in S:
            changes[f] += 1
        for k, a in enumerate(S):
            for b in S[k + 1:]:
                tog[a][b] += 1
                tog[b][a] += 1
    return n, out

BANDS = [0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.01]

def show(rows, label):
    print(f"## {label}: {len(rows)} left-out partners")
    def line(name, part):
        if part:
            a = sum(r[1] for r in part) / len(part)
            b = sum(r[2] for r in part) / len(part)
            c = sum(r[3] for r in part) / len(part)
            print(f"  {name}: n={len(part):6d} soon after {a:.2f}  window before {b:.2f}  busy rate {c:.2f}  after-before {a - b:+.2f}  after-rate {a - c:+.2f}")
    for lo, hi in zip(BANDS, BANDS[1:]):
        line(f"share {lo:.0%}-{min(hi, 1):.0%}", [r for r in rows if lo <= r[0] < hi])
    for cut in (0.4, 0.5, 0.6, 0.7):
        line(f"share>={cut:.0%}", [r for r in rows if r[0] >= cut])

def first(repos, w):
    """The first run (controls 'before' and 'rate'), W and 3, 30 as checks; --first."""
    for ww in (w, 3, 30):
        pooled = []
        for repo in repos:
            rows = score(repo, ww)
            if ww == w:
                show(rows, f"{repo} W={ww}")
            pooled += rows
        show(pooled, f"ALL W={ww}")
        if ww == w:
            show([r for r in pooled if r[4] < 0.5], f"ALL W={ww} older half")
            show([r for r in pooled if r[4] >= 0.5], f"ALL W={ww} newer half")

CUTS = [0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9]

def excess(rec, outcome):
    """(commit, share, hit, control) per usable case for outcome 1 or 2 (2: not a false alarm)."""
    if outcome == 1:
        return [(r[0], r[1], float(r[2]), r[3]) for r in rec]
    return [(r[0], r[1], float(r[4]), float(r[5][0])) for r in rec
            if r[4] is not None and r[5] is not None and not r[6]]

def interval(per_repo, cut, reps=1000, seed=7):
    """Mean excess (hit - control) at share >= cut over the cases of per_repo (a list of
    (all commit positions, cases)), with the 95% interval from resampling whole commits."""
    parts = []
    for npos, cases in per_repo:
        agg = collections.defaultdict(lambda: [0.0, 0, 0.0, 0.0])
        for c, share, hit, ctl in cases:
            if share >= cut:
                a = agg[c]
                a[0] += hit - ctl; a[1] += 1; a[2] += hit; a[3] += ctl
        parts.append(list(agg.values()))
    tot = [sum(a[k] for ps in parts for a in ps) for k in range(4)]
    if not tot[1]:
        return None
    rng = random.Random(seed)
    # resample over each repository's commits that have a case at this cut, as a cluster bootstrap
    vals = []
    for _ in range(reps):
        s = m = 0
        for ps in parts:
            if ps:
                for a in rng.choices(ps, k=len(ps)):
                    s += a[0]; m += a[1]
        vals.append(s / m if m else 0.0)
    vals.sort()
    return (tot[1], tot[2] / tot[1], tot[3] / tot[1], tot[0] / tot[1], vals[int(reps * .025)], vals[int(reps * .975)])

def table(label, per_repo):
    print(f"### {label}")
    for cut in CUTS:
        r = interval(per_repo, cut)
        if r:
            print(f"  share>={cut:.0%}: n={r[0]:6d} hit {r[1]:.2f} control {r[2]:.2f} excess {r[3]:+.2f} [{r[4]:+.2f}, {r[5]:+.2f}]")

def bands(label, cases):
    print(f"### {label} by band")
    for lo, hi in zip([.3, .4, .5, .6, .7, .8, .9], [.4, .5, .6, .7, .8, .9, 1.01]):
        part = [c for c in cases if lo <= c[1] < hi]
        if part:
            h = sum(c[2] for c in part) / len(part); k = sum(c[3] for c in part) / len(part)
            print(f"  {lo:.0%}-{min(hi, 1):.0%}: n={len(part):6d} hit {h:.2f} control {k:.2f} excess {h - k:+.2f}")

def repo_name(path):
    """A clone's short name: its basename, without `.git` for a bare clone or a `.git` dir."""
    path = path.rstrip("/")
    if path.endswith("/.git"):
        path = path[:-len("/.git")]
    elif path == ".git":
        return "."
    base = path.rsplit("/", 1)[-1]
    return base.removesuffix(".git")

def main2(repos, w):
    data = {}
    for r in repos:
        n, rec = records(r, w)
        data[r] = (n, rec)
    names = {r: repo_name(r) for r in repos}
    verdict = {}
    for outcome in (1, 2):
        cases = {r: excess(data[r][1], outcome) for r in repos}
        print(f"\n## OUTCOME {outcome}, W={w}")
        for r in repos:
            if cases[r]:
                table(f"{names[r]}", [(data[r][0], cases[r])])
        allr = [(data[r][0], cases[r]) for r in repos]
        table("ALL", allr)
        pooled = [c for r in repos for c in cases[r]]
        bands("ALL", pooled)
        # halves: by position in each repository
        for lbl, keep in (("older half", lambda r, c: c[0] < data[r][0] / 2), ("newer half", lambda r, c: c[0] >= data[r][0] / 2)):
            table(f"ALL, {lbl}", [(data[r][0], [c for c in cases[r] if keep(r, c)]) for r in repos])
        verdict[outcome] = cases
    allrec = [x for r in repos for x in data[r][1]]
    with_issue = [x for x in allrec if x[4] is not None]
    print(f"\n## OUTCOME 2 detail: {len(allrec)} left-out partners, {len(with_issue)} on a commit with an issue id")
    for r in repos:
        rec = [x for x in data[r][1] if x[4] is not None and x[1] >= .5]
        if rec:
            print(f"  {names[r]}: at >=50%: {len(rec)} with an id; changed by an earlier commit of the issue (false alarm) {sum(x[6] for x in rec)/len(rec):.2f}; a later commit of the issue exists {sum(bool(x[8]) for x in rec)/len(rec):.2f}; changed by a later one within {w}: {sum(bool(x[7]) for x in rec)/len(rec):.2f}")
    return data, names

def rule(data, names, repos, w):
    """Apply the rule fixed above."""
    def cases(r, o):
        return excess(data[r][1], o)
    need = [("ALL", repos)] + [(names[r], [r]) for r in repos if names[r] in ("wicket", "microforge")]
    result = {}
    for outcome in (1, 2):
        for cut in CUTS:
            ok = True
            for label, rs in need:
                use = outcome
                if outcome == 2 and len([c for r in rs for c in cases(r, 2) if c[1] >= .5]) < 100 and label != "ALL":
                    use = 1
                per = [(data[r][0], cases(r, use)) for r in rs]
                res = interval(per, cut)
                if res is None or res[3] < 0.10 or res[4] <= 0:
                    ok = False
                    break
            if ok:
                result[outcome] = cut
                break
    print("\n## RULE: lowest share passing (excess >= +0.10, interval above 0; pooled, wicket, microforge):", result or "none passes")

if __name__ == "__main__":
    args = sys.argv[1:]
    w = 10
    if args[:1] == ["-w"]:
        w, args = int(args[1]), args[2:]
    if args[:1] == ["--first"]:
        first(args[1:], w)
        raise SystemExit(0)
    data, names = main2(args, w)
    rule(data, names, args, w)
    for ww in (3, 30):
        pooled = {}
        for r in args:
            n, rec = records(r, ww)
            pooled[r] = (n, rec)
        print(f"\n## CHECK W={ww}")
        table("outcome 1, ALL", [(pooled[r][0], excess(pooled[r][1], 1)) for r in args])
        table("outcome 2 (windowed hit), ALL", [(pooled[r][0], [(x[0], x[1], float(x[7]), float(x[5][1])) for x in pooled[r][1] if x[4] is not None and x[5] is not None and not x[6]]) for r in args])
        rule(pooled, names, args, ww)
