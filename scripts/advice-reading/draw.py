# Record of what was run for note 37 (docs/research/37-advice-on-copies.md): fixed paths of the box it ran in; does not run as it is.
import json,random,sys,collections
sys.path.insert(0,'/workspace/tools')
import pairs
s=json.load(open('/workspace/notes/split.json'))
out={}
for r in ['wicket','microforge','footprint']:
    d,p=pairs.load(r)
    fn={}
    for f in d['files']:
        for x in f['functions']: fn[(f['path'],x['name'],x['start_line'])]=x
    gid={}
    for i,g in s[r]['groups'].items():
        for m in g: gid[tuple(m)]=int(i)
    rd=set(s[r]['reading'])
    cand=[k for k in p if k[0] in gid and k[1] in gid and gid[k[0]] in rd and not pairs.excl(k[0][0],r) and not pairs.excl(k[1][0],r)]
    cand.sort(key=str)
    random.Random(1225).shuffle(cand)
    cnt=collections.Counter(); sel=[]
    for k in cand:
        g=gid[k[0]]
        if cnt[g]<2: cnt[g]+=1; sel.append(k)
        if len(sel)==40: break
    gsize={i:len(g) for i,g in s[r]['groups'].items()}
    rows=[]
    for n,k in enumerate(sel,1):
        a,b=k; pr=p[k]
        fa,fb=fn[a],fn[b]
        def crate(x):
            q=x.split('/'); 
            return '/'.join(q[:3]) if r=='wicket' and q[1]=='crates' else '/'.join(q[:2])
        rel='same file' if a[0]==b[0] else ('same crate/dir' if crate(a[0])==crate(b[0]) else 'other crate')
        rows.append(dict(id=f'{r[0]}{n}',repo=r,a=a,b=b,a_end=fa['end_line'],b_end=fb['end_line'],sim=pr['sim'],run=pr['run'],tokens=pr['tokens'],shared_lines=pr['shared'],rel=rel,group=gid[a],gsize=gsize[str(gid[a])]))
    out[r]=rows
    print(r,len(cand),'candidates; drawn',len(sel),'from',len(cnt),'groups')
json.dump(out,open('/workspace/notes/draw-reading.json','w'),indent=0)
