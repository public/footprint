# Record of what was run for note 37 (docs/research/37-advice-on-copies.md): fixed paths of the box it ran in; does not run as it is.
import json,re,sys,itertools,collections
sys.path.insert(0,'/workspace/tools')
def rd(p):
    d={}
    for l in open(p):
        t=l.split(None,2)
        if len(t)>=2 and re.match(r'^[a-z]+\d+$',t[0]) and t[1] in('R','W','U'): d[t[0]]=t[1]
    return d
v=rd('notes/verdicts-copies.txt')
for l in open('notes/rechecks.txt'):
    t=l.split()
    if len(t)>=2 and re.match(r'^[a-z]+\d+$',t[0]) and t[1] in('R','W'): v[t[0]]=t[1]
for f in('f','m'): v.update(rd(f'notes/r2-{f}.txt'))
D=json.load(open('notes/draw-reading.json'))
rows=[]
for r,L in D.items():
    for x in L:
        x=dict(x); x['v']=v[x['id']]=='R'; x['same']=x['a'][1].split('.')[-1]==x['b'][1].split('.')[-1]; x['frac']=x['run']/x['tokens']; rows.append(x)
print(len(rows),sum(r['v'] for r in rows))
conds={
 'tokens>=60':lambda x:x['tokens']>=60,'tokens>=80':lambda x:x['tokens']>=80,'tokens>=100':lambda x:x['tokens']>=100,'tokens>=150':lambda x:x['tokens']>=150,
 'sim>=0.99':lambda x:x['sim']>=0.99,'sim=1':lambda x:x['sim']>=1.0,
 'frac>=0.5':lambda x:x['frac']>=.5,'frac>=0.8':lambda x:x['frac']>=.8,'frac>=0.9':lambda x:x['frac']>=.9,
 'run>=40':lambda x:x['run']>=40,'run>=60':lambda x:x['run']>=60,
 'same name':lambda x:x['same'],'diff name':lambda x:not x['same'],
 'same file':lambda x:x['rel']=='same file','not same file':lambda x:x['rel']!='same file',
 'gsize<=2':lambda x:x['gsize']<=2,'gsize>=3':lambda x:x['gsize']>=3,
}
def row(sel):
    out=[]
    for r in('wicket','microforge','footprint'):
        S=[x for x in rows if x['repo']==r]
        k=[x for x in S if sel(x)]
        out.append(f"{sum(x['v'] for x in k)}/{len(k)-sum(x['v'] for x in k)}/{sum(x['v'] for x in S if not sel(x))}")
    k=[x for x in rows if sel(x)]
    kr=sum(x['v'] for x in k)
    out.append(f"ALL R{kr} W{len(k)-kr} prec={kr/max(1,len(k)):.2f} lostR={sum(x['v'] for x in rows if not sel(x))}")
    return ' | '.join(out)
for n,c in conds.items(): print(n,'|',row(c))
best=[]
for a,b in itertools.combinations(list(conds),2):
    c=lambda x,a=a,b=b:conds[a](x) and conds[b](x)
    k=[x for x in rows if c(x)]
    if len(k)>=12:
        kr=sum(x['v'] for x in k); best.append((round(kr/len(k),2),len(k),kr,a,b))
best.sort(reverse=True)
for b in best[:15]: print(b)
