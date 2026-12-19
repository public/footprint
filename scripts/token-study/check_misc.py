"""Small cross-checks: model labels of a config, task repo vs trajectory repo."""
import json, glob, collections, pyarrow.parquet as pq
lab = collections.Counter(); repo = {}
for f in glob.glob('data/rebench/*.parquet'):
    t = pq.read_table(f, columns=['agent_config_id', 'model', 'canonical_model', 'company', 'instance_id', 'repo']).to_pylist()
    for r in t:
        if r['agent_config_id'] in ('swelike-py/glm-52', 'swelike-py/glm-52-fix', 'swelike-py/mimo-v2.5-pro'):
            lab[(r['agent_config_id'], r['model'], r['canonical_model'], r['company'])] += 1
        repo[r['instance_id']] = r['repo']
print(lab)
bad = 0
for l in open('tasks.jsonl'):
    t = json.loads(l)
    if t['instance_id'] in repo and repo[t['instance_id']] != t['repo']: bad += 1; print('repo mismatch', t['instance_id'], t['repo'], repo[t['instance_id']])
    if not t['patch'] or not t['base_commit']: print('empty', t['instance_id'])
print('repo mismatches', bad)
ms = set()
for l in open('runs.jsonl'):
    r = json.loads(l); ms.add((r['source'], r['model']))
print(len(ms), sorted(m for s, m in ms if s == 'swe-rebench'))
