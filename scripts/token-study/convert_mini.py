"""Convert mini-swe-agent SWE-bench Verified trajectories to runs-mini.jsonl.

Run isolated:  python3 -I bin/convert_mini.py ~/scratch/fp-shell/trajs ~/scratch/fp-shell/entries.jsonl data/verified/reports out.jsonl
Reads untrusted JSON as data only; never stores tool output, only byte counts.
"""
import sys, json, os, glob, re, collections

CMD_MAX = 300
BASH_BLOCK = re.compile(r'```bash\s*\n(.*?)\n```', re.S)


def trunc(s):
    return None if s is None else (s if len(s) <= CMD_MAX else s[:CMD_MAX])


def b(s):
    if s is None:
        return 0
    if not isinstance(s, str):
        s = json.dumps(s, separators=(',', ':'), ensure_ascii=False)
    return len(s.encode('utf-8'))


def call_usage(m):
    """Per-call usage of one model response; returns dict or None. Input is inclusive of cache reads/writes."""
    if m.get('object') == 'response' and isinstance(m.get('usage'), dict):  # OpenAI Responses API (GPT-5.2)
        u = m['usage']
        return {'input': u.get('input_tokens'),
                'cache_read': (u.get('input_tokens_details') or {}).get('cached_tokens'),
                'cache_write': None,
                'output': u.get('output_tokens'),  # includes reasoning (total == input + output)
                'reasoning': (u.get('output_tokens_details') or {}).get('reasoning_tokens')}
    r = (m.get('extra') or {}).get('response')
    if not isinstance(r, dict) or not isinstance(r.get('usage'), dict):
        return None
    u = r['usage']
    ptd = u.get('prompt_tokens_details') or {}
    ctd = u.get('completion_tokens_details') or {}
    p, o, tt = u.get('prompt_tokens'), u.get('completion_tokens'), u.get('total_tokens')
    reasoning = ctd.get('reasoning_tokens')
    # Gemini (via litellm) reports completion_tokens WITHOUT reasoning: total == prompt + completion + reasoning.
    # Everyone else here: total == prompt + completion (reasoning inside completion). Normalise output to include it.
    if p is not None and o is not None and tt is not None and reasoning and tt == p + o + reasoning and tt != p + o:
        o = o + reasoning
    cr = ptd.get('cached_tokens')
    if cr is None:
        cr = u.get('cache_read_input_tokens')
    cw = u.get('cache_creation_input_tokens')
    if cw is None:
        cw = ptd.get('cache_creation_tokens')
    return {'input': p, 'cache_read': cr, 'cache_write': cw, 'output': o, 'reasoning': reasoning}


def is_model_call(m):
    return m.get('role') == 'assistant' or m.get('object') == 'response'


def observation_bytes(m):
    if m.get('type') == 'function_call_output':
        return b(m.get('output'))
    if m.get('role') in ('tool', 'user'):
        c = m.get('content')
        if isinstance(c, list):  # content parts
            return sum(b(p.get('text') if isinstance(p, dict) else p) for p in c)
        return b(c)
    return None


def commands(m):
    acts = (m.get('extra') or {}).get('actions')
    if isinstance(acts, list) and acts:
        return [a.get('command') for a in acts if isinstance(a, dict) and isinstance(a.get('command'), str)]
    c = m.get('content')
    if isinstance(c, str):  # mini v1: one ```bash block in the assistant text
        return BASH_BLOCK.findall(c)[:1]
    return []


def convert(path, entry, model, report_dir, stats):
    t = json.load(open(path))
    iid = t.get('instance_id') or os.path.basename(path)[:-len('.traj.json')]
    msgs = t['messages']
    ms = t['info'].get('model_stats') or {}
    steps, cur = [], None
    ts = []
    for m in msgs:
        ex = m.get('extra') if isinstance(m.get('extra'), dict) else {}
        if isinstance(ex.get('timestamp'), (int, float)):
            ts.append(ex['timestamp'])
        if is_model_call(m):
            u = call_usage(m)
            cmds = commands(m)
            cur = {'input_tokens': u and u['input'], 'cache_read_tokens': u and u['cache_read'],
                   'cache_write_tokens': u and u['cache_write'], 'output_tokens': u and u['output'],
                   'reasoning_tokens': u and u['reasoning'],
                   'tool_output_bytes': None, 'command_or_tool': trunc('\n'.join(cmds)) if cmds else None,
                   'tool_name': 'bash' if cmds else None, 'n_commands': len(cmds)}
            steps.append(cur)
        elif cur is not None and m.get('role') != 'exit':
            if m.get('role') == 'user' and (ex.get('interrupt_type') or '') == 'FormatError':
                continue  # harness complaint about a response, not tool output
            if m is msgs[-1] and 'FINAL_OUTPUT' in (cur['command_or_tool'] or ''):
                continue  # v1: the submission diff comes back as a last 'user' message the model never reads
            ob = observation_bytes(m)
            if ob is not None:
                cur['tool_output_bytes'] = (cur['tool_output_bytes'] or 0) + ob
    with_usage = [s for s in steps if s['input_tokens'] is not None]
    S = lambda k: sum(s[k] or 0 for s in with_usage) if with_usage else None
    has = lambda k: any(s[k] is not None for s in with_usage)
    api_calls = ms.get('api_calls')
    cost = ms.get('instance_cost')
    rep = os.path.join(report_dir, entry, iid + '.json')
    resolved = None
    if os.path.exists(rep):
        rj = json.load(open(rep))
        rj = rj.get(iid, rj)  # some reports are keyed by instance id, some are the bare record
        if not isinstance(rj.get('resolved'), bool):
            raise ValueError(f'no resolved flag in {rep}')
        resolved = rj['resolved']
    else:
        stats['no_report'] += 1
    if not with_usage:
        stats['no_usage'] += 1
    if with_usage and api_calls is not None and len(with_usage) != api_calls:
        stats['calls_missing_usage'] += api_calls - len(with_usage)
    return {
        'source': 'mini-swe-agent', 'model': model, 'instance_id': iid, 'run': entry,
        'resolved': resolved, 'turns': api_calls,
        'input_tokens': S('input_tokens'),
        'cache_read_tokens': S('cache_read_tokens') if has('cache_read_tokens') else None,
        'cache_write_tokens': S('cache_write_tokens') if has('cache_write_tokens') else None,
        'output_tokens': S('output_tokens'),
        'cost_usd': cost, 'wall_s': (max(ts) - min(ts)) if len(ts) >= 2 else None,
        'entry': entry, 'exit_status': t['info'].get('exit_status'),
        'reasoning_tokens': S('reasoning_tokens') if has('reasoning_tokens') else None,
        'calls_with_usage': len(with_usage),
        'tool_calls': sum(s['n_commands'] for s in steps),
        'steps': [{k: v for k, v in s.items() if k != 'n_commands'} for s in steps],
    }


def main(trajs, entries_path, report_dir, out_path):
    models = {}
    for line in open(entries_path):
        e = json.loads(line)
        models[e['entry']] = e['model']
    with open(out_path, 'w') as out:
        for entry in sorted(os.listdir(trajs)):
            stats = collections.Counter()
            rows = [convert(p, entry, models.get(entry, entry), report_dir, stats)
                    for p in sorted(glob.glob(os.path.join(trajs, entry, '*.traj.json')))]
            # An entry whose every instance_cost is 0 was not priced (not free): report null.
            if rows and all(r['cost_usd'] == 0 for r in rows):
                stats['cost_unpriced_all_zero'] = len(rows)
                for r in rows:
                    r['cost_usd'] = None
            for r in rows:
                stats['rows'] += 1
                stats['resolved'] += bool(r['resolved'])
                out.write(json.dumps(r, separators=(',', ':'), ensure_ascii=False) + '\n')
            print(entry, dict(stats), file=sys.stderr)


if __name__ == '__main__':
    main(*sys.argv[1:5])
