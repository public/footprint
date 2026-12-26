#!/bin/bash
# usage: run.sh FP DIR > items.txt   -- every dead item of a tree: path:line:name:kind:confidence, sorted.
# Run with default settings (no footprint.toml, no roots) from DIR; vendored directories left out.
cd "$2" && "$1" --json --exclude '**/_vendor/**' --exclude '**/vendor/**' --exclude '**/third_party/**' . 2>/dev/null | python3 -I -c "
import json,sys
v=json.load(sys.stdin)
for f in v['files']:
    for d in (f.get('dead') or []):
        print('%s:%s:%s:%s:%s' % (f['path'], d['line'], d['name'], d['kind'], d['confidence']))
" | LC_ALL=C sort
