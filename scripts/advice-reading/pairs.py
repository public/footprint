# Record of what was run for note 37 (docs/research/37-advice-on-copies.md): fixed paths of the box it ran in; does not run as it is.
import json,re,sys,collections
EX=re.compile(r'(^|/)(examples?|benches|bench|fixtures?|testdata|tests?/fixtures?)(/|$)')
def excl(p,repo):
    if EX.search(p): return True
    if repo=='wicket' and re.search(r'(^|/)experiments(/|$)',p): return True
    return False
def load(repo):
    d=json.load(open(f'/workspace/out/json/{repo}.json'))
    pairs={}; fl={}
    for f in d['files']:
        for fn in f['functions']:
            fl[(f['path'],fn['name'],fn.get('start_line'))]=fn
            for c in fn.get('copies',[]):
                a=(f['path'],fn['name'],fn.get('start_line')); b=(c['path'],c['function'],c['line'])
                if a==b: continue
                k=tuple(sorted([a,b],key=str))
                pairs.setdefault(k,dict(a=a,b=b,sim=c['similarity'],run=c['run'],tokens=c['tokens'],shared=c['shared_lines']))
    return d,pairs
if __name__=='__main__':
    for r in ['wicket','microforge','footprint']:
        d,p=load(r)
        keep=[k for k in p if not excl(k[0][0],r) and not excl(k[1][0],r)]
        print(r,len(p),len(keep), d['overall']['clone_groups'],'rule groups',d['overall']['repeat_groups'])
