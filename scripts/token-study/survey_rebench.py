"""Survey key sets and usage-total identities per agent_config in the rebench parquet files (read-only)."""
import sys, json, glob, collections, pyarrow.parquet as pq
files = sorted(glob.glob(sys.argv[1] + '/*.parquet'))
evkeys = collections.defaultdict(collections.Counter)
usagekeys = collections.defaultdict(collections.Counter)
ident = collections.defaultdict(collections.Counter)
rows = collections.Counter()
nulls = collections.defaultdict(collections.Counter)
examples = {}
def nz(x): return x or 0
for f in files:
    pf = pq.ParquetFile(f)
    for b in pf.iter_batches(batch_size=200, columns=['agent_config_id','scaffold','trajectory']):
        d = b.to_pydict()
        for cfg, sc, trs in zip(d['agent_config_id'], d['scaffold'], d['trajectory']):
            tr = json.loads(trs); rows[cfg]+=1
            u = tr['usage']; t = u.get('tokens') or {}
            for k in u: usagekeys[sc][k]+=1
            for k in t: usagekeys[sc]['tokens.'+k]+=1
            for k in ('input','cached_input','cache_creation','output','total','cost_usd','wall','model_calls'):
                v = t.get(k) if k in t else u.get(k if k!='wall' else 'wall_time_seconds')
                if v is None: nulls[cfg][k]+=1
            i,c,w,o,tot = nz(t.get('input')),nz(t.get('cached_input')),nz(t.get('cache_creation')),nz(t.get('output')),nz(t.get('total'))
            tag = []
            if tot == i+o: tag.append('tot=i+o')
            if tot == i+c+w+o: tag.append('tot=i+c+w+o')
            if tot == i+c+o: tag.append('tot=i+c+o')
            if tot == i+w+o: tag.append('tot=i+w+o')
            tag.append('c<=i' if c<=i else 'c>i')
            ident[cfg][' '.join(tag)]+=1
            for e in tr['events']:
                for k in e: evkeys[sc][(e['type'],k)]+=1
                if sc not in examples and any(k in e for k in ('usage','tokens','model_call')):
                    examples[sc]=json.dumps(e)[:500]
for sc in evkeys:
    print('==', sc); print(' usage keys', dict(usagekeys[sc]))
    print(' ev keys', sorted(set(f'{a}.{b}' for a,b in evkeys[sc])))
print(examples)
for cfg in sorted(rows): print(rows[cfg], cfg, dict(ident[cfg]), dict(nulls[cfg]))
