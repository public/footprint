"""Convert nebius/SWE-rebench-leaderboard-trajectories parquet files to runs-rebench.jsonl.

Run with the venv's python, isolated:  venv/bin/python -I bin/convert_rebench.py data/rebench out.jsonl
Reads untrusted data as data only (json.loads on strings); never stores tool output, only byte counts.
Prints per-config statistics (identity checks, nulls) to stderr.
"""
import sys, json, glob, collections
import pyarrow.parquet as pq

CMD_MAX = 300
# Scaffolds whose tokens.input EXCLUDES cache reads/writes (checked: total == input+cached+cache_creation+output).
EXCLUSIVE = {'claude-code', 'cursor', 'junie'}
# Scaffolds whose tokens.input INCLUDES cache reads (checked: total == input+output, cached_input <= input).
INCLUSIVE = {'swelike', 'swelike-py', 'codex'}
# Short, non-content keys used to describe a non-shell tool call.
DESC_KEYS = ['file_path', 'path', 'file', 'FILE', 'filename', 'targetDirectory', 'pattern', 'globPattern', 'glob',
             'offset', 'limit', 'line_number', 'LINE_NUMBER', 'line', 'line_range', 'LINE_RANGE', 'query', 'url',
             'paths', 'search', 'action']
SHELL_TOOLS = {'Bash', 'shell', 'bash_terminal', 'Monitor'}


def trunc(s):
    if s is None:
        return None
    s = str(s)
    return s if len(s) <= CMD_MAX else s[:CMD_MAX]


def describe(tool, inp):
    if not isinstance(inp, dict):
        return trunc(inp) if isinstance(inp, str) else None
    if tool in SHELL_TOOLS and isinstance(inp.get('command'), str):
        return trunc(inp['command'])
    if isinstance(inp.get('command'), str) and len(inp) == 1:
        # swelike special tools (edit/open/replace/...) take one 'command' string; keep its first line only,
        # since edit bodies follow on later lines.
        return trunc(inp['command'].split('\n', 1)[0])
    parts = []
    for k in DESC_KEYS:
        if k in inp and inp[k] is not None:
            v = inp[k]
            v = json.dumps(v, separators=(',', ':')) if not isinstance(v, str) else v.split('\n', 1)[0]
            parts.append(f'{k}={v}')
    return trunc(' '.join(parts)) if parts else None


def nbytes(ev):
    """Bytes of the tool result as produced (before the dataset's 64 KB truncation when known)."""
    if ev.get('content_bytes_original') is not None:
        return int(ev['content_bytes_original'])
    c = ev.get('content')
    if c is None:
        return 0
    if isinstance(c, str):
        return len(c.encode('utf-8'))
    return len(json.dumps(c, separators=(',', ':'), ensure_ascii=False).encode('utf-8'))


def tokens(sc, t, stats):
    i, c, w, o, tot = (t.get(k) for k in ('input', 'cached_input', 'cache_creation', 'output', 'total'))
    if i is None and o is None:
        stats['usage_all_null'] += 1
        return None, None, None, None
    z = lambda x: x or 0
    if sc in EXCLUSIVE:
        if tot is not None and tot != z(i) + z(c) + z(w) + z(o):
            stats['identity_violation'] += 1
        return z(i) + z(c) + z(w), c, w, o
    if sc in INCLUSIVE:
        if tot is not None and tot != z(i) + z(o):
            stats['identity_violation'] += 1
        if z(c) > z(i):
            stats['cached_gt_input'] += 1
        return i, c, w, o
    raise ValueError(sc)


def turns_of(sc, u, events):
    mc = u.get('model_calls')
    if sc in ('swelike', 'swelike-py'):
        return mc
    if sc == 'claude-code':
        nts = [e.get('num_turns') for e in events if e['type'] == 'attempt_end' and e.get('num_turns') is not None]
        return sum(nts) if nts else None
    if sc == 'cursor':
        return mc if (mc or 0) > 1 else None
    return None  # codex, junie: no per-call count (codex model_calls is 1 or null)


def convert_row(r, stats):
    tr = json.loads(r['trajectory'])
    sc = r['scaffold']
    u = tr.get('usage') or {}
    t = u.get('tokens') or {}
    inp, cr, cw, out = tokens(sc, t, stats)
    events = tr.get('events') or []
    results = {e.get('tool_call_id'): e for e in events if e['type'] == 'tool_result'}
    steps = []
    for e in events:
        if e['type'] == 'tool_call':
            res = results.get(e.get('tool_call_id'))
            steps.append({'input_tokens': None, 'cache_read_tokens': None, 'output_tokens': None,
                          'tool_output_bytes': nbytes(res) if res is not None else None,
                          'command_or_tool': describe(e.get('tool'), e.get('input')),
                          'tool_name': e.get('tool')})
            if res is None:
                stats['tool_call_without_result'] += 1
        elif e['type'] == 'agent_step':  # Junie: name is the action (command / "Opened file"), content a summary
            steps.append({'input_tokens': None, 'cache_read_tokens': None, 'output_tokens': None,
                          'tool_output_bytes': None, 'command_or_tool': trunc(e.get('name')),
                          'tool_name': 'agent_step'})
    cost = u.get('cost_usd')
    if cost == 0:
        stats['cost_zero'] += 1
    if cost is None:
        stats['cost_null'] += 1
    if u.get('wall_time_seconds') is None:
        stats['wall_null'] += 1
    res = r['resolved']
    rec = {
        'source': 'swe-rebench', 'model': r['canonical_model'], 'instance_id': r['instance_id'],
        'run': r['run_index'], 'resolved': None if res is None else bool(res),
        'turns': turns_of(sc, u, events),
        'input_tokens': inp, 'cache_read_tokens': cr, 'cache_write_tokens': cw, 'output_tokens': out,
        'cost_usd': cost, 'wall_s': u.get('wall_time_seconds'),
        # extra fields (not in the common minimum)
        'subset': r['_subset'], 'agent_config_id': r['agent_config_id'], 'scaffold': sc,
        'reasoning_effort': r['reasoning_effort'], 'model_raw': r['model'], 'trajectory_id': r['trajectory_id'],
        'exit_status': r['exit_status'], 'reasoning_tokens': t.get('reasoning'),
        'tool_calls': sum(1 for e in events if e['type'] == 'tool_call'),
        'raw_usage': {'model_calls': u.get('model_calls'), 'steps': u.get('steps'), 'tool_calls': u.get('tool_calls'),
                      'tokens': {k: v for k, v in t.items() if k not in ('note',)}},
        'steps': steps,
    }
    if rec['turns'] is None:
        stats['turns_null'] += 1
    return rec


def main(src, out_path):
    cols = ['trajectory_id', 'instance_id', 'agent_config_id', 'model', 'canonical_model', 'scaffold',
            'reasoning_effort', 'run_index', 'resolved', 'exit_status', 'trajectory']
    per = collections.defaultdict(collections.Counter)
    seen = set()
    with open(out_path, 'w') as out:
        for f in sorted(glob.glob(src + '/*.parquet')):
            subset = f.rsplit('/', 1)[1].rsplit('_', 1)[0]
            for b in pq.ParquetFile(f).iter_batches(batch_size=200, columns=cols):
                for r in b.to_pylist():
                    r['_subset'] = subset
                    st = per[r['agent_config_id']]
                    rec = convert_row(r, st)
                    key = (rec['agent_config_id'], rec['instance_id'], rec['run'])
                    assert key not in seen, key
                    seen.add(key)
                    st['rows'] += 1
                    if rec['resolved']:
                        st['resolved'] += 1
                    out.write(json.dumps(rec, separators=(',', ':'), ensure_ascii=False) + '\n')
    for cfg in sorted(per):
        print(cfg, dict(per[cfg]), file=sys.stderr)


if __name__ == '__main__':
    main(sys.argv[1], sys.argv[2])
