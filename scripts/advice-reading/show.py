# Record of what was run for note 37 (docs/research/37-advice-on-copies.md): fixed paths of the box it ran in; does not run as it is.
import json,sys
d=json.load(open('/workspace/notes/draw-reading.json'))
r=sys.argv[1]; lo,hi=int(sys.argv[2]),int(sys.argv[3]); L=int(sys.argv[4]) if len(sys.argv)>4 else 28
def code(path,s,e):
    ls=open('/workspace/'+path,errors='replace').read().split('\n')[s-1:e]
    t=[l[:150] for l in ls[:L]]
    if len(ls)>L: t.append(f'   ... ({len(ls)} lines)')
    return '\n'.join(t)
for x in d[r][lo-1:hi]:
    print(f"=== {x['id']} sim={x['sim']} tokens(shorter)={x['tokens']} run={x['run']} {x['rel']}")
    for k,e in((x['a'],x['a_end']),(x['b'],x['b_end'])):
        print(f"--- {k[0]}:{k[2]}-{e} {k[1]}"); print(code(k[0],k[2],e))
