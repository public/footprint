#!/usr/bin/env python3
"""Out-of-sample precision of fp plan's partners, by share band.

For each commit C (oldest first) and each code file F it changed, the partners F had from the
commits before C (code files changed with F in >= 2 of them, top 5 by count: history.rs)
are scored on whether C also changed them. Share = together / F's changes before C.
Usage: backtest.py REPO_DIR [--csv]   (REPO_DIR a git dir, bare or not)
Approximations: renames aren't followed; only files present at HEAD count; bots not dropped.
"""
import subprocess, sys, re, collections

CODE = {"rs","py","js","ts","tsx","jsx","go","java","c","h","cc","cpp","mjs","cjs","rb","kt","swift","sh"}
MAX_FILES = 50
def is_test(p):
    return bool(re.search(r"(^|/)(tests?|__tests__|spec)/|(^|/)test_|_test\.|\.test\.|\.spec\.|/tests?\.", p))
def code(p):
    return p.rsplit(".",1)[-1] in CODE
def git(repo,*a):
    return subprocess.run(["git","-C",repo,*a],capture_output=True,text=True,errors="replace",check=True).stdout

def main(repo):
    head = set(git(repo,"ls-tree","-r","--name-only","HEAD").split("\n"))
    log = git(repo,"log","--no-merges","--no-renames","--name-only","--format=@@%H","--reverse")
    commits=[]
    for blk in log.split("@@")[1:]:
        lines=blk.split("\n"); files=[l for l in lines[1:] if l]
        commits.append(files)
    changes=collections.Counter(); tog=collections.defaultdict(collections.Counter)
    cases=[]  # (share, together, changes, rank, hit)
    for ci,files in enumerate(commits):
        if len(files)>MAX_FILES: continue
        S=sorted({f for f in files if f in head and code(f) or f in head and is_test(f)})
        cs=set(S)
        for f in S:
            if is_test(f) or not code(f): continue
            n=changes[f]
            if n:
                cand=[(p,t) for p,t in tog[f].items() if t>=2 and not is_test(p) and code(p)]
                cand.sort(key=lambda x:(-x[1],x[0]))
                for rank,(p,t) in enumerate(cand[:5]):
                    cases.append((t/n,t,n,rank,p in cs,ci))
        # update (fp counts a file's own changes over all its files incl. tests)
        for f in S: changes[f]+=1
        for i,a in enumerate(S):
            for b in S[i+1:]:
                tog[a][b]+=1; tog[b][a]+=1
    return cases

BANDS=[0,.1,.2,.3,.4,.5,.6,.7,.8,.9,1.01]
def table(cases,label):
    print(f"## {label}: {len(cases)} cases, overall precision {sum(c[4] for c in cases)/max(1,len(cases)):.2f}")
    for lo,hi in zip(BANDS,BANDS[1:]):
        b=[c for c in cases if lo<=c[0]<hi]
        if b: print(f"  share {lo:.0%}-{min(hi,1):.0%}: n={len(b):5d} hit={sum(c[4] for c in b)/len(b):.2f}")
    for cut in (.3,.4,.5,.6,.7):
        b=[c for c in cases if c[0]>=cut]
        if b: print(f"  share>={cut:.0%}: n={len(b):5d} hit={sum(c[4] for c in b)/len(b):.2f}")

def gate(c): return [x for x in c if x[2]>=8 and x[1]>=4 and x[3]<3]
def recall(c,cut):
    g=gate(c); hits=[x for x in g if x[4]]
    kept=[x for x in g if x[0]>=cut]
    return (len(hits),sum(1 for x in hits if x[0]>=cut),len(g),len(kept),sum(x[4] for x in kept)/max(1,len(kept)))
def report(name,c,total):
    older=[x for x in c if x[5]<total//2]; newer=[x for x in c if x[5]>=total//2]
    for lbl,part in (("older half",older),("newer half",newer),("all",c)):
        g=gate(part)
        if not g: print(f"{name} {lbl}: no cases"); continue
        r=recall(part,.7)
        print(f"{name} {lbl}: gate n={len(g)} precision={sum(x[4] for x in g)/len(g):.2f}; >=70%: n={r[3]} precision={r[4]:.2f}; touched partners shown: {r[1]}/{r[0]} = {r[1]/max(1,r[0]):.2f}")
if __name__=="__main__":
    allc=[]
    for repo in sys.argv[1:]:
        c=main(repo); total=max([x[5] for x in c],default=0)+1
        table(gate(c),repo+" [gate: changes>=8, together>=4, top 3]")
        report(repo,c,total)
        # shift so pooled halves line up per repo
        allc+=[x[:5]+(x[5]*1000//total,) for x in c]
    if len(sys.argv)>2:
        table(gate(allc),"ALL")
        report("ALL",allc,1000)
    if len(sys.argv)>2:
        for lbl,part in (("older half",[x for x in allc if x[5]<500]),("newer half",[x for x in allc if x[5]>=500])):
            table(gate(part),"ALL "+lbl)
