import sys, glob, pyarrow.parquet as pq
need = set()
for f in glob.glob(sys.argv[1]+'/*.parquet'):
    need |= set(pq.read_table(f, columns=['instance_id']).column(0).to_pylist())
print('need', len(need))
print(pq.read_schema(glob.glob(sys.argv[2]+'/*.parquet')[0]).names)
have = {}
for f in sorted(glob.glob(sys.argv[2]+'/*.parquet')):
    ids = set(pq.read_table(f, columns=['instance_id']).column(0).to_pylist())
    print(f.split('/')[-1], len(ids), len(ids & need))
    for i in ids: have.setdefault(i, f)
miss = need - set(have); print('missing', len(miss), sorted(miss)[:10])
