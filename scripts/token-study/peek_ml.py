import sys, json, glob, pyarrow.parquet as pq
f = sorted(glob.glob(sys.argv[1]+'/multilingual*'))[0]
t = pq.read_table(f, columns=['trajectory']).slice(0,1)
tr = json.loads(t.column(0)[0].as_py())
print({k:(v if not isinstance(v,(list,dict)) else type(v).__name__) for k,v in tr.items()})
print(json.dumps(tr.get('repository'))[:500])
p = tr['events'][0]; print(json.dumps({k:v for k,v in p.items() if k!='messages'})[:800])
s = json.dumps(tr)
import re; print(set(re.findall(r'"(base_commit|commit|sha)"\s*:\s*"([0-9a-f]{7,40})"', s)))
