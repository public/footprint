# Record of what was run for note 37 (docs/research/37-advice-on-copies.md): fixed paths of the box it ran in; does not run as it is.
import json,sys
src,key,lo,hi=sys.argv[1],sys.argv[2],int(sys.argv[3]),int(sys.argv[4]); L=int(sys.argv[5]) if len(sys.argv)>5 else 22
d=json.load(open(f'/workspace/notes/{src}.json'))
rows=d[key] if src=='draw-fresh' else d[key]['sel']
base='/workspace/' if src=='draw-fresh' else f'/workspace/outside/{key}/repo/'
fn={}
import glob
jd=json.load(open(f'/workspace/out/json/{"" if src=="draw-fresh" else "o-"}{key}.json'))
for f in jd['files']:
    for x in f['functions']: fn[(f['path'],x['name'],x['start_line'])]=x['end_line']
for n,x in enumerate(rows[lo-1:hi],lo):
    print(f"=== {key[0]}{n} sim={x['sim']} tokens={x['tokens']} run={x['run']}")
    for k in(x['a'],x['b']):
        p,name,s=k; e=fn[(p,name,s)]
        ls=open(base+p,errors='replace').read().split('\n')[s-1:e]
        print(f"--- {p}:{s}-{e} {name}"); print('\n'.join(l[:140] for l in ls[:L]))
        if len(ls)>L: print(f'   ... ({len(ls)} lines)')
