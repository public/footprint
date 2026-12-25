# Record of what was run for note 37 (docs/research/37-advice-on-copies.md): fixed paths of the box it ran in; does not run as it is.
import sys,json,math
sys.path.insert(0,'/workspace/tools')
exec(open('/workspace/tools/table.py').read().split("print(len(rows)")[0])
import pairs
def wil(k,n,z=1.96):
    if n==0: return (0,0)
    p=k/n; d=1+z*z/n; c=p+z*z/(2*n); h=z*math.sqrt(p*(1-p)/n+z*z/(4*n*n))
    return ((c-h)/d,(c+h)/d)
cuts={
 'run/tokens>=0.8':lambda x:x['run']/x['tokens']>=.8,
 'run/tokens>=0.9':lambda x:x['run']/x['tokens']>=.9,
 'run>=60 & run/tokens>=0.5':lambda x:x['run']>=60 and x['run']/x['tokens']>=.5,
 'sim>=0.99 & run/tokens>=0.8':lambda x:x['sim']>=.99 and x['run']/x['tokens']>=.8,
 'sim=1 & same name':lambda x:x['sim']>=1 and x['same'],
 'sim>=0.99 & run>=60':lambda x:x['sim']>=.99 and x['run']>=60,
 'same name':lambda x:x['same'],
}
W={}
for r in('wicket','microforge','footprint'):
    d,p=pairs.load(r)
    W[r]=[q for k,q in p.items() if not pairs.excl(k[0][0],r) and not pairs.excl(k[1][0],r)]
def same(q): return q['a'][1].split('.')[-1]==q['b'][1].split('.')[-1]
for n,c in cuts.items():
    print('##',n)
    tr=tw=tl=0
    for r in W:
        S=[x for x in rows if x['repo']==r]
        k=[x for x in S if c(x)]
        kr=sum(x['v'] for x in k); lr=sum(x['v'] for x in S if not c(x))
        allc=sum(1 for q in W[r] if c(dict(run=q['run'],tokens=q['tokens'],sim=q['sim'],same=same(q))))
        print(f"  {r}: kept right {kr} wrong {len(k)-kr} lost right {lr}; leaves {allc} of {len(W[r])} pairs")
        tr+=kr;tw+=len(k)-kr;tl+=lr
    lo,hi=wil(tr,tr+tw)
    print(f"  all: kept right {tr} wrong {tw} lost right {tl}; precision {tr/max(1,tr+tw):.2f} (95% {lo:.2f}-{hi:.2f}); share of right kept {tr/(tr+tl):.2f}")
