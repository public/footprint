# Record of what was run for note 37 (docs/research/37-advice-on-copies.md): fixed paths of the box it ran in; does not run as it is.
import json,re,sys,collections
sys.path.insert(0,'/workspace/tools'); import pairs
def verd():
    v={}
    for r in('footprint','microforge','wicket'):
        for l in open(f'/workspace/notes/verdicts-rules-{r}.txt'):
            t=l.split(None,2)
            if len(t)>=2 and t[1] in 'RWU': v[t[0]]=t[1]
    v['fr21']=v['fr40']='W'
    v.update({l.split()[0]:l.split()[1] for l in open('/workspace/notes/r2-fr.txt') if l.strip()})
    return v
def old(r):
    pre={'footprint':'fr','microforge':'mr','wicket':'wr'}[r]
    out={}
    for b in open(f'/workspace/notes/old-{r}.txt').read().split('\n## ')[1:]:
        L=b.split('\n'); m=re.match(r'(\d+)\. group (\d+): (\d+) functions, (\d+) places, (\d+) projects',L[0])
        pl=[];
        for i,l in enumerate(L):
            m2=re.match(r'  - (\S+?):(\d+)-(\d+) (.*)',l)
            if m2: pl.append((m2[1],int(m2[2]),m2[4].strip(),L[i+1].strip() if i+1<len(L) else ''))
        out[pre+m[1]]=dict(fn=int(m[3]),places=int(m[4]),proj=int(m[5]),shown=pl)
    return out
