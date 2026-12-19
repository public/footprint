import sys, json
t = json.load(open(sys.argv[1]))
print('top', list(t.keys()))
info = t.get('info', {}); print('info', {k:(v if k!='submission' else '..') for k,v in info.items() if k not in ('config',)} )
ms = t.get('messages') or t.get('trajectory') or []
print('nmsg', len(ms))
for m in ms[:4]+ms[-2:]:
    if isinstance(m, dict):
        s = {k:(str(v)[:150]) for k,v in m.items() if k!='extra'}
        ex = m.get('extra') or {}
        print(' msg', json.dumps(s)[:400]); print('   extra keys', list(ex.keys()) if isinstance(ex, dict) else type(ex))
        r = ex.get('response') if isinstance(ex, dict) else None
        if isinstance(r, dict): print('   resp keys', list(r.keys()), json.dumps(r.get('usage'))[:600])
