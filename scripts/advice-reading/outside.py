# Record of what was run for note 37 (docs/research/37-advice-on-copies.md): fixed paths of the box it ran in; does not run as it is.
import json,random,collections,sys
sys.path.insert(0,'/workspace/tools'); import pairs
out={}
for r in sys.argv[1:]:
    d,p=pairs.load('o-'+r)
    ks=[k for k in p if not pairs.excl(k[0][0],r) and not pairs.excl(k[1][0],r)]
    par={}
    def f(x):
        par.setdefault(x,x)
        while par[x]!=x: par[x]=par[par[x]]; x=par[x]
        return x
    for a,b in ks: par[f(a)]=f(b)
    pool=[]
    for k in ks:
        q=p[k]
        if q['run']/q['tokens']>=0.8: pool.append(dict(a=k[0],b=k[1],group=str(f(k[0])),sim=q['sim'],run=q['run'],tokens=q['tokens'],shared=q['shared']))
    pool.sort(key=lambda x:str((x['a'],x['b'])))
    L=pool[:]; random.Random(1226).shuffle(L)
    cnt=collections.Counter(); sel=[]
    for x in L:
        if cnt[x['group']]<2 and len(sel)<10: cnt[x['group']]+=1; sel.append(x)
    print(r,'all pairs',len(ks),'groups',len({f(k[0]) for k in ks}),'pool above A',len(pool),'in',len({x['group'] for x in pool}),'groups; drawn',len(sel))
    out[r]=dict(pool=len(pool),sel=sel)
json.dump(out,open('/workspace/notes/draw-outside.json','w'),indent=0)
