#!/usr/bin/env python3
"""Write outcome-blind window labels only after the fixed comparison wins.

Usage: python3 -I write_stretches.py STEP_LABELS_DIR REPORT_JSON OUT_JSONL
"""
import hashlib
import json
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).parent))
from stretch_score import all_rows, records, require_win


def main(source, report_path, output):
    report=json.loads(report_path.read_text())
    require_win(report)
    manifest=json.loads((source/'step-labels.manifest.json').read_text())
    for name in ('steps.jsonl','labels.jsonl'):
        digest=hashlib.sha256((source/name).read_bytes()).hexdigest()
        if digest != manifest['files'][name]['sha256']:
            raise ValueError(f'{name} does not match pinned manifest')
    rows=all_rows(records(source/'steps.jsonl'),records(source/'labels.jsonl'))
    with output.open('x') as target:
        for row in rows:
            target.write(json.dumps(row)+'\n')
    print(f'Wrote {len(rows)} labelled windows')

if __name__=='__main__':
    if len(sys.argv)!=4: raise SystemExit(__doc__)
    main(*(Path(arg) for arg in sys.argv[1:]))
