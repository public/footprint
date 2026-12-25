# Record of what was run for note 37 (docs/research/37-advice-on-copies.md): fixed paths of the box it ran in; does not run as it is.
import json,re,sys,math
sys.path.insert(0,'/workspace/tools'); import rules
V=rules.verd()
def wil(k,n,z=1.96):
    if n==0: return (0,0)
    p=k/n; d=1+z*z/n; c=p+z*z/(2*n); h=z*math.sqrt(p*(1-p)/n+z*z/(4*n*n)); return ((c-h)/d,(c+h)/d)
R=[]
for r,base in(('footprint','/workspace/base/'),('microforge','/workspace/repos/'),('wicket','/workspace/repos/')):
    nodes={}; fun={}
    for l in open(f'out/nodes-{r}.txt'):
        t=l.split()
        if t[0]=='NODES': nodes[t[1]]=int(t[2]); fun[t[1]]=int(t[3])
    d=json.load(open(f'out/json/{r}.json')); at={}
    for f in d['files']:
        for rp in f.get('repeats',[]): at[(f['path'],rp['function'],rp['line'])]=rp['pattern']
    o=rules.old(r)
    for k,g in o.items():
        votes={}
        for p,line,fn,txt in g['shown']:
            p2=(p.replace(base,'') if r=='footprint' else p.replace(base,''))
            key=(p2 if r!='footprint' else 'footprint/'+p2,fn,line)
            if key in at: votes[at[key]]=votes.get(at[key],0)+1
        pat=max(votes,key=votes.get) if votes else None
        txt=' '.join(x[3] for x in g['shown'][:3])
        lit=bool(re.search(r'"[^"]*"|\'.\'|\b\d+(\.\d+)?\b|\btrue\b|\bfalse\b|\bNone\b|\bnull\b|Some\(&\'',txt))
        files={x[0] for x in g['shown']}
        R.append(dict(id=k,repo=r,v=V[k]=='R',nodes=nodes.get(pat) if pat else None,fn=g['fn'],places=g['places'],lit=lit,samefile=len(files)==1,proj=g['proj']))
print(len(R),sum(x['nodes'] is None for x in R),'unmatched')
print('R',sum(x['v'] for x in R))
import collections
def show(name,sel):
    k=[x for x in R if sel(x)]; kr=sum(x['v'] for x in k)
    lo,hi=wil(kr,len(k)); per=[]
    for r in('wicket','microforge','footprint'):
        S=[x for x in R if x['repo']==r]; kk=[x for x in S if sel(x)]
        per.append(f"{r[:4]} {sum(x['v'] for x in kk)}/{len(kk)-sum(x['v'] for x in kk)}/{sum(x['v'] for x in S if not sel(x))}")
    print(f"{name:34} kept R{kr} W{len(k)-kr} lostR{sum(x['v'] for x in R if not sel(x))} prec {kr/max(1,len(k)):.2f} [{lo:.2f},{hi:.2f}] | "+' | '.join(per))
for n in(6,8,10,12,15,20,30): show(f'nodes>={n}',lambda x,n=n:(x['nodes'] or 0)>=n)
show('literal',lambda x:x['lit']); show('no literal',lambda x:not x['lit'])
for n in(8,10,12,15): 
    show(f'nodes>={n} & no literal',lambda x,n=n:(x['nodes'] or 0)>=n and not x['lit'])
    show(f'nodes>={n} & literal',lambda x,n=n:(x['nodes'] or 0)>=n and x['lit'])
show('functions>=3',lambda x:x['fn']>=3); show('functions==2',lambda x:x['fn']==2)
show('functions>=3 & nodes>=10',lambda x:x['fn']>=3 and (x['nodes'] or 0)>=10)
show('same file all',lambda x:x['samefile']); show('projects==0',lambda x:x['proj']==0)
print(sorted(set(x['nodes'] for x in R if x['nodes'])) )
json.dump(R,open('notes/rules-props.json','w'))

print('---- survivors')
import pairs
whole={}
outside={}
for r in('wicket','microforge','footprint'):
    nodes={}
    for l in open(f'out/nodes-{r}.txt'):
        t=l.split()
        if t[0]=='NODES': nodes[t[1]]=int(t[2])
    d=json.load(open(f'out/json/{r}.json')); pl={}
    for f in d['files']:
        if pairs.excl(f['path'],r): continue
        for rp in f.get('repeats',[]): pl.setdefault(rp['pattern'],set()).add((f['path'],rp['function'],rp['line']))
    whole[r]=[(nodes[p],len(s)) for p,s in pl.items() if len(s)>=2 and p in nodes]
    # old groups: survivors via pattern
    o=rules.old(r)
    at={}
    for f in d['files']:
        for rp in f.get('repeats',[]): at[(f['path'],rp['function'],rp['line'])]=rp['pattern']
    for k,g in o.items():
        votes={}
        for p,line,fn,txt in g['shown']:
            p2=p.replace('/workspace/base/','').replace('/workspace/repos/','')
            key=('footprint/'+p2 if r=='footprint' else p2,fn,line)
            if key in at: votes[at[key]]=votes.get(at[key],0)+1
        if votes: outside[k]=len(pl.get(max(votes,key=votes.get),()))
        else: outside[k]=sum(1 for x in g['shown'] if not pairs.excl(x[0].replace('/workspace/base/','').replace('/workspace/repos/',''),r))
fall=[x['id'] for x in R if outside[x['id']]<2]
print('fall away',len(fall),{r:sum(1 for i in fall if i.startswith(p)) for r,p in(('wicket','wr'),('microforge','mr'),('footprint','fr'))})
R=[x for x in R if outside[x['id']]>=2]
print(len(R),'survive; R',sum(x['v'] for x in R))
for n in(10,12,15,20): 
    show(f'nodes>={n}',lambda x,n=n:(x['nodes'] or 0)>=n)
    print('   whole-repo groups left:',{r:(sum(1 for a,b in whole[r] if a>=n),len(whole[r])) for r in whole})
show('nodes>=10 & no literal',lambda x:(x['nodes'] or 0)>=10 and not x['lit'])
show('nodes>=15 & no literal',lambda x:(x['nodes'] or 0)>=15 and not x['lit'])
show('all survivors',lambda x:True)
