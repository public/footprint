"""Survey usage identities in mini-swe-agent trajectories (read-only)."""
import sys, json, glob, os, collections
root = sys.argv[1]
for ent in sorted(os.listdir(root)):
    c = collections.Counter(); ex = {}
    for f in sorted(glob.glob(f'{root}/{ent}/*.traj.json')):
        t = json.load(open(f)); ms = t['messages']; ms_ = t['info']['model_stats']
        nusage = 0; costsum = 0.0
        for m in ms:
            ex_ = m.get('extra') or {}
            u = None
            if 'usage' in m and m.get('object') == 'response': u = m['usage']; kind='resp'
            elif isinstance(ex_.get('response'), dict): u = ex_['response'].get('usage'); kind='chat'
            if 'cost' in ex_ and isinstance(ex_['cost'], (int,float)): costsum += ex_['cost']
            if u is None:
                if m.get('role') == 'assistant' or m.get('object')=='response': c['assistant_without_usage'] += 1
                continue
            nusage += 1
            if kind == 'resp':
                i,o = u['input_tokens'], u['output_tokens']; cr = (u.get('input_tokens_details') or {}).get('cached_tokens') or 0
                r = (u.get('output_tokens_details') or {}).get('reasoning_tokens') or 0
                c['resp tot=i+o' if u['total_tokens']==i+o else 'resp tot!=i+o'] += 1
                c['resp r<=o' if r<=o else 'resp r>o'] += 1
                c['resp cr<=i' if cr<=i else 'resp cr>i'] += 1
            else:
                p,o,tt = u.get('prompt_tokens'), u.get('completion_tokens'), u.get('total_tokens')
                ptd = u.get('prompt_tokens_details') or {}; ctd = u.get('completion_tokens_details') or {}
                cr = ptd.get('cached_tokens') or u.get('cache_read_input_tokens') or 0
                cw = u.get('cache_creation_input_tokens') or ptd.get('cache_creation_tokens') or 0
                r = ctd.get('reasoning_tokens') or 0
                if p is None: c['chat p None'] += 1; continue
                c['tot=p+o' if tt==p+o else ('tot=p+o+r' if tt==p+o+r else 'tot other')] += 1
                c['cr+cw<=p' if cr+cw<=p else 'cr+cw>p'] += 1
                c['r<=o' if r<=o else 'r>o'] += 1
                if cw: c['has cw'] += 1
                if tt not in (p+o, p+o+r) and 'tot' not in ex: ex['tot']=json.dumps(u)[:400]
        c['files'] += 1
        c['usage==api_calls' if nusage==ms_['api_calls'] else 'usage!=api_calls'] += 1
        if nusage != ms_['api_calls'] and 'calls' not in ex: ex['calls']=(os.path.basename(f), nusage, ms_['api_calls'])
        ic = ms_['instance_cost']
        c['cost==sum' if abs(costsum-ic) <= 1e-6*max(1,ic) else 'cost!=sum'] += 1
        if ic == 0: c['instance_cost 0'] += 1
        if abs(costsum-ic) > 1e-6*max(1,ic) and 'cost' not in ex: ex['cost']=(os.path.basename(f), costsum, ic)
    print(ent, dict(c), ex)
