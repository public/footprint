"""Check tool_call_id uniqueness and classify unmatched calls/results in the rebench trajectories."""
import sys, json, glob, collections, pyarrow.parquet as pq
c = collections.Counter(); unm = collections.Counter()
for f in sorted(glob.glob(sys.argv[1] + '/*.parquet')):
    for b in pq.ParquetFile(f).iter_batches(batch_size=200, columns=['scaffold', 'trajectory']):
        for sc, trs in zip(*b.to_pydict().values()):
            ev = json.loads(trs)['events']
            calls = [e for e in ev if e['type'] == 'tool_call']
            ress = [e for e in ev if e['type'] == 'tool_result']
            cid = collections.Counter(e.get('tool_call_id') for e in calls)
            rid = collections.Counter(e.get('tool_call_id') for e in ress)
            if any(v > 1 for v in cid.values()): c[(sc, 'dup_call_id_runs')] += 1
            if any(v > 1 for v in rid.values()): c[(sc, 'dup_result_id_runs')] += 1
            c[(sc, 'results_without_call')] += sum(1 for k in rid if k not in cid)
            for i, e in enumerate(calls):
                if e.get('tool_call_id') not in rid:
                    unm[(sc, e.get('tool'), 'last' if i == len(calls) - 1 else 'not_last')] += 1
for k, v in sorted(c.items()): print(k, v)
for k, v in unm.most_common(25): print(v, k)
