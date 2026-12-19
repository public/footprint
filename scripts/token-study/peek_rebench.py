import sys, json, glob, pyarrow.parquet as pq
files = sorted(glob.glob(sys.argv[1] + '/*.parquet'))
print(pq.read_schema(files[0]))
t = pq.read_table(files[0], columns=['scaffold','model','trajectory'])
seen=set()
for i in range(t.num_rows):
    sc=t.column('scaffold')[i].as_py()
    if sc in seen: continue
    seen.add(sc)
    tr=json.loads(t.column('trajectory')[i].as_py())
    print('=====', sc, t.column('model')[i].as_py())
    print('usage', json.dumps(tr['usage'])[:800])
    print('norm', json.dumps(tr.get('normalization'))[:300])
    types={}
    for e in tr['events']:
        types.setdefault(e['type'], e)
    for k,e in types.items():
        s={kk:(vv if not isinstance(vv,str) else vv[:120]) for kk,vv in e.items()}
        print(' ', k, json.dumps(s)[:600])
