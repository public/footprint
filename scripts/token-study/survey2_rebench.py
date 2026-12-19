"""Second survey: turns counters, tool input keys, content_bytes_original coverage, junie steps."""
import sys, json, glob, collections, statistics, pyarrow.parquet as pq
files = sorted(glob.glob(sys.argv[1] + '/*.parquet'))
calls = collections.defaultdict(list)   # cfg -> (model_calls, steps, tool_calls, num_turns, n_tool_call_events, n_assistant_events)
tin = collections.defaultdict(collections.Counter)
cbo = collections.Counter()
junie = []
inmag = collections.defaultdict(list)
for f in files:
    for b in pq.ParquetFile(f).iter_batches(batch_size=200, columns=['agent_config_id','scaffold','trajectory']):
        d = b.to_pydict()
        for cfg, sc, trs in zip(d['agent_config_id'], d['scaffold'], d['trajectory']):
            tr = json.loads(trs); u = tr['usage']; t = u['tokens']
            nt = sum(e.get('num_turns') or 0 for e in tr['events'] if e['type']=='attempt_end') or None
            ntc = sum(1 for e in tr['events'] if e['type']=='tool_call')
            na = sum(1 for e in tr['events'] if e['type'] in ('assistant_message','final_message'))
            calls[cfg].append((u.get('model_calls'), u.get('steps'), u.get('tool_calls'), nt, ntc, na))
            if sc == 'claude-code' and t.get('input') is not None:
                inmag[cfg].append((t['input'], t.get('cache_creation'), t.get('cached_input'), t.get('output'), u.get('cost_usd')))
            for e in tr['events']:
                if e['type']=='tool_call':
                    inp = e.get('input')
                    keys = tuple(sorted(inp.keys())) if isinstance(inp, dict) else type(inp).__name__
                    tin[sc][(e['tool'], keys)] += 1
                if e['type']=='tool_result':
                    c = e.get('content')
                    cbo[(sc, 'cbo' if e.get('content_bytes_original') is not None else 'none', type(c).__name__, bool(e.get('truncated')), e.get('content_format'), e.get('omitted_reason'))] += 1
                if e['type']=='agent_step' and len(junie) < 6:
                    junie.append({k:(str(v)[:200]) for k,v in e.items()})
for cfg, v in sorted(calls.items()):
    def med(i):
        xs=[x[i] for x in v if x[i] is not None]; return (statistics.median(xs) if xs else None, len(xs))
    print(cfg, 'model_calls',med(0),'steps',med(1),'tool_calls',med(2),'num_turns',med(3),'tc_events',med(4),'asst',med(5))
for sc, c in tin.items():
    print('==', sc); [print('  ', n, k) for k, n in c.most_common(25)]
for k, n in sorted(cbo.items(), key=lambda x:-x[1])[:40]: print(n, k)
for j in junie: print(j)
for cfg, v in inmag.items():
    print(cfg, 'median input', statistics.median(x[0] for x in v), 'median cw', statistics.median(x[1] or 0 for x in v), 'median cr', statistics.median(x[2] for x in v))
