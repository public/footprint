"""Merge runs-rebench.jsonl + runs-mini.jsonl into runs.jsonl and build tasks.jsonl; print counts for the README.

Run:  venv/bin/python -I bin/build_tasks_and_merge.py   (from ~/scratch/fp-tokens)
Inputs (all downloaded data, read as data only):
  data/runs-rebench.jsonl, data/runs-mini.jsonl          (from the converters)
  data/rebench-tasks/*.parquet                           nebius/SWE-rebench-leaderboard (python_spring2026 tasks)
  data/harbor-tasks/<instance_id>.json                   Harbor Hub ibragim-badertdinov/swe-rebench-07-2026 tests/config.json
  data/verified/test.parquet                             princeton-nlp/SWE-bench_Verified
"""
import json, glob, os, collections
import pyarrow.parquet as pq

D = 'data'


def load_parquet_tasks(files, label):
    out = {}
    for f in files:
        for r in pq.read_table(f, columns=['instance_id', 'repo', 'base_commit', 'patch']).to_pylist():
            prev = out.get(r['instance_id'])
            if prev and (prev['base_commit'], prev['patch']) != (r['base_commit'], r['patch']):
                print('WARN differing duplicate task', label, r['instance_id'], os.path.basename(f))
            # later files win; sort order puts test-* (current) after the monthly split
            out[r['instance_id']] = {'instance_id': r['instance_id'], 'repo': r['repo'],
                                     'base_commit': r['base_commit'], 'patch': r['patch'], 'task_source': label}
    return out


def main():
    rebench_tasks = load_parquet_tasks(sorted(glob.glob(f'{D}/rebench-tasks/*.parquet')), 'nebius/SWE-rebench-leaderboard')
    verified = load_parquet_tasks([f'{D}/verified/test.parquet'], 'princeton-nlp/SWE-bench_Verified')
    harbor = {}
    for f in glob.glob(f'{D}/harbor-tasks/*.json'):
        c = json.load(open(f))
        harbor[c['instance_id']] = {'instance_id': c['instance_id'], 'repo': c['repo'], 'base_commit': c['base_commit'],
                                    'patch': c['patch'], 'task_source': 'harbor:ibragim-badertdinov/swe-rebench-07-2026'}

    # Configs whose every cost_usd is exactly 0 were not priced: emit null. Also null cost when usage is absent.
    costs = collections.defaultdict(list)
    for line in open(f'{D}/runs-rebench.jsonl'):
        r = json.loads(line)
        costs[r['agent_config_id']].append(r['cost_usd'])
    unpriced = {k for k, v in costs.items() if v and all(c == 0 for c in v)}

    need = {}
    counts = collections.Counter()
    by = collections.defaultdict(collections.Counter)
    sizes = collections.Counter()
    with open('runs.jsonl', 'w') as out:
        for src in ('runs-rebench.jsonl', 'runs-mini.jsonl'):
            for line in open(f'{D}/{src}'):
                r = json.loads(line)
                if r['source'] == 'swe-rebench':
                    if r['agent_config_id'] in unpriced or (r['input_tokens'] is None and r['cost_usd'] == 0):
                        r['cost_usd'] = None
                    key = (r['source'], r['subset'], r['scaffold'], r['agent_config_id'], r['model'])
                    need[r['instance_id']] = (r['subset'], r['repo'] if 'repo' in r else None)
                else:
                    key = (r['source'], 'swe-bench-verified', 'mini-swe-agent', r['entry'], r['model'])
                    need[r['instance_id']] = ('verified', None)
                c = by[key]
                c['runs'] += 1
                c['resolved'] += bool(r['resolved'])
                c['tasks_' + r['instance_id']] = 1
                c['in_null'] += r['input_tokens'] is None
                c['cost_null'] += r['cost_usd'] is None
                c['turns_null'] += r['turns'] is None
                c['wall_null'] += r['wall_s'] is None
                c['steps'] += len(r['steps'])
                s = json.dumps(r, separators=(',', ':'), ensure_ascii=False)
                out.write(s + '\n')
                counts[r['source']] += 1

    missing = []
    with open('tasks.jsonl', 'w') as out:
        for iid in sorted(need):
            subset = need[iid][0]
            t = (verified if subset == 'verified' else harbor if subset == 'multilingual_2026_07' else rebench_tasks).get(iid)
            if t is None:
                missing.append(iid)
                continue
            out.write(json.dumps(t, ensure_ascii=False) + '\n')
    print('runs', dict(counts), 'tasks', len(need), 'missing tasks', len(missing), missing[:5])
    print('unpriced configs (all cost 0 -> null):', sorted(unpriced))
    print('| source | subset | scaffold | config/entry | model | runs | tasks | resolved | input null | cost null | turns null | wall null | steps |')
    for k in sorted(by):
        c = by[k]
        ntask = sum(1 for x in c if x.startswith('tasks_'))
        print('| ' + ' | '.join(k) + f" | {c['runs']} | {ntask} | {c['resolved']} | {c['in_null']} | {c['cost_null']} | {c['turns_null']} | {c['wall_null']} | {c['steps']} |")


if __name__ == '__main__':
    main()
