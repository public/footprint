# Record of what was run for note 37 (docs/research/37-advice-on-copies.md): fixed paths of the box it ran in; does not run as it is.
import json,re,random,collections,sys
sys.path.insert(0,'/workspace/tools')
import pairs
R=['wicket','microforge','footprint']
out=[]; split={}
for r in R:
    d,p=pairs.load(r)
    keep=[k for k in p if not pairs.excl(k[0][0],r) and not pairs.excl(k[1][0],r)]
    par={}
    def f(x):
        while par.setdefault(x,x)!=x: par[x]=par[par[x]]; x=par[x]
        return x
    for a,b in keep: par[f(a)]=f(b)
    comp=collections.defaultdict(set)
    for a,b in keep: comp[f(a)].update([a,b])
    gs=sorted(comp.values(),key=lambda s:sorted(s,key=str)[0][:2])
    ids={i:g for i,g in enumerate(gs)}
    rnd=random.Random(1225); order=list(ids); rnd.shuffle(order)
    h=(len(order)+1)//2
    rd=sorted(order[:h]); fr=sorted(order[h:])
    out.append(f'## {r} clone groups: {len(order)}; reading {len(rd)}, fresh {len(fr)}')
    for tag,l in(('reading',rd),('fresh',fr)):
        out.append(f'{r} {tag}: '+' '.join(f'g{i}[{sorted(ids[i],key=str)[0][0].split("/",1)[1]}#{sorted(ids[i],key=str)[0][1]}]' for i in l))
    split[r]=dict(groups={i:sorted(map(list,g)) for i,g in ids.items()},reading=rd,fresh=fr)
    # rules
    olds=[]
    txt=open(f'/workspace/notes/old-{r}.txt').read()
    for blk in re.split(r'^## ',txt,flags=re.M)[1:]:
        ps=set()
        for m in re.finditer(r'^  - (\S+?):\d+-\d+ (.+)$',blk,re.M):
            ps.add((re.sub(r'^/workspace/(base|repos/\w+)/','',m.group(1)),m.group(2).strip()))
        olds.append(ps)
    g=collections.defaultdict(list)
    for fl in d['files']:
        for q in fl.get('repeats',[]): g[q['rule']].append((fl['path'].split('/',1)[1],q['function'],q['line']))
    rr=[];fr_=[];dead=[]
    for k,v in sorted(g.items()):
        outside={x for x in v if not pairs.excl(r+'/'+x[0],r)}
        if len({(x[0],x[1],x[2]) for x in outside})<2: dead.append(k); continue
        pl={(x[0],x[1]) for x in v}
        (rr if any(len(pl&o)*5>=4*min(len(pl),len(o)) and len(pl&o)>0 for o in olds) else fr_).append(k)
    out.append(f'{r} rule groups with >=2 places outside: {len(rr)+len(fr_)}; matched to note 33 places (reading): {len(rr)}; fresh: {len(fr_)}; dropped (<2 outside): {len(dead)}')
    split[r]['rules_reading']=rr; split[r]['rules_fresh']=fr_
open('/workspace/notes/split.json','w').write(json.dumps(split))
print('\n'.join(l if not ('reading:' in l or 'fresh:' in l) else l[:60] for l in out))
open('/workspace/notes/split-summary.txt','w').write('\n'.join(out)+'\n')
