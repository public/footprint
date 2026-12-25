# Record of what was run for note 37 (docs/research/37-advice-on-copies.md): fixed paths of the box it ran in; does not run as it is.
import json,sys,collections
sys.path.insert(0,'/workspace/tools'); import pairs
s=json.load(open('/workspace/notes/split.json'))
seen=set()
for L in json.load(open('/workspace/notes/draw-reading.json')).values():
    for x in L: seen.add(tuple(x['a'])); seen.add(tuple(x['b']))
out={}
for r in ['wicket','microforge','footprint']:
    d,p=pairs.load(r)
    gid={}
    for i,g in s[r]['groups'].items():
        for m in g: gid[tuple(m)]=int(i)
    fr=set(s[r]['fresh']); pool=[]
    for k,q in p.items():
        a,b=k
        if a not in gid or b not in gid or gid[a] not in fr: continue
        if pairs.excl(a[0],r) or pairs.excl(b[0],r): continue
        if q['run']/q['tokens']<0.8: continue
        if a in seen or b in seen: continue
        pool.append(dict(a=a,b=b,group=gid[a],sim=q['sim'],run=q['run'],tokens=q['tokens'],shared=q['shared']))
    pool.sort(key=lambda x:str((x['a'],x['b'])))
    out[r]=pool
    print(r,'pool',len(pool),'pairs from',len({x['group'] for x in pool}),'groups')
json.dump(out,open('/workspace/notes/pool-fresh.json','w'),indent=0)
