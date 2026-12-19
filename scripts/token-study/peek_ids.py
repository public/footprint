import sys, json, glob, collections, pyarrow.parquet as pq
n = 0
for f in sorted(glob.glob(sys.argv[1] + '/*.parquet')):
    for b in pq.ParquetFile(f).iter_batches(batch_size=200, columns=['scaffold', 'agent_config_id', 'trajectory']):
        for sc, cfg, trs in zip(*b.to_pydict().values()):
            if not sc.startswith('swelike'): continue
            ev = json.loads(trs)['events']
            rid = collections.Counter(e.get('tool_call_id') for e in ev if e['type'] == 'tool_result')
            cid = {e.get('tool_call_id') for e in ev if e['type'] == 'tool_call'}
            dup = [k for k, v in rid.items() if v > 1]
            orphan = [k for k in rid if k not in cid]
            if (dup or orphan) and n < 3:
                n += 1
                print('==', cfg, 'dup', dup[:3], 'orphan', orphan[:3])
                idx = [i for i, e in enumerate(ev) if e.get('tool_call_id') in set(dup[:1] + orphan[:1])]
                for i in range(max(0, idx[0] - 3), min(len(ev), idx[-1] + 3)):
                    e = ev[i]; print('  ', i, e['type'], e.get('tool'), e.get('tool_call_id'), e.get('status'), (str(e.get('content'))[:60] if e['type'] != 'tool_call' else str(e.get('input'))[:60]).replace('\n', ' '))
            if n >= 3: return_ = True
        if n >= 3: break
    if n >= 3: break
