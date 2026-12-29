#!/usr/bin/env python3
"""Score fixed window-intent rules against blind manual labels.

Usage: python3 -I stretch_score.py STEP_LABELS_DIR SAMPLE_JSON MANUAL_TSV OUT_JSON
No run outcomes are read. OUT_JSON must not exist.
"""
from collections import Counter, defaultdict
import json
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).parent))
from stretches import candidate, modal, phase_labels, windows

LABELS=('locate','reproduce','fix','circling')


def metrics(truth, predicted):
    if len(truth)!=len(predicted):
        raise ValueError('different lengths')
    matrix={a:{b:0 for b in LABELS} for a in LABELS}
    uncertain=0
    for actual, guess in zip(truth,predicted):
        if guess not in LABELS:
            raise ValueError('unknown prediction')
        if actual=='uncertain':
            uncertain+=1
        elif actual in LABELS:
            matrix[actual][guess]+=1
        else:
            raise ValueError('unknown manual label')
    total=sum(sum(row.values()) for row in matrix.values())
    correct=sum(matrix[label][label] for label in LABELS)
    by_label={}
    for label in LABELS:
        support=sum(matrix[label].values())
        predicted_count=sum(matrix[a][label] for a in LABELS)
        hits=matrix[label][label]
        by_label[label]={'support':support,'predicted':predicted_count,
                         'precision':hits/predicted_count if predicted_count else None,
                         'recall':hits/support if support else None}
    return {'scored':total,'uncertain':uncertain,'correct':correct,
            'accuracy':correct/total if total else None,'labels':by_label,'confusion':matrix}


def classify(steps, labels):
    keyed={}
    for label in labels:
        key=(label['run'],label['n'])
        if key in keyed:
            raise ValueError('duplicate label')
        keyed[key]=(label['role'],label['result'])
    by_run=defaultdict(list)
    for window in windows(steps):
        by_run[window['run']].append(window)
    result={};used=set()
    for run, run_windows in by_run.items():
        flattened=[step for window in run_windows for step in window['steps']]
        run_labels=[]
        for step in flattened:
            key=(run,step['n'])
            if key not in keyed:
                raise ValueError('missing step label')
            used.add(key);run_labels.append(keyed[key])
        phases=phase_labels(run_labels)
        offset=0
        for window in run_windows:
            size=len(window['steps']);run_slice=run_labels[offset:offset+size]
            result[(run,window['start'])]={'baseline':modal(phases[offset:offset+size]),
                                           'candidate':candidate(run_slice),'steps':size}
            offset+=size
    if used!=set(keyed):
        raise ValueError('label without step')
    return result


def require_win(report):
    baseline = report['baseline']['accuracy']
    candidate_accuracy = report['candidate']['accuracy']
    if baseline is None or candidate_accuracy is None or candidate_accuracy <= baseline:
        raise ValueError('candidate did not beat baseline')


def all_rows(steps, labels):
    predictions = classify(steps, labels)
    return [{'run':run, 'start':start, **predictions[(run,start)]}
            for run,start in sorted(predictions)]


def records(path):
    with path.open() as stream:
        return [json.loads(line) for line in stream if line.strip()]


def main(source,sample_path,manual_path,output):
    sample=json.loads(sample_path.read_text())
    manual={}
    for line in manual_path.read_text().splitlines():
        index,label=line.split()
        index=int(index)
        if index in manual:
            raise ValueError('duplicate manual label')
        manual[index]=label
    if set(manual)!=set(range(1,len(sample)+1)):
        raise ValueError('manual sample incomplete')
    predictions=classify(records(source/'steps.jsonl'),records(source/'labels.jsonl'))
    rows=[]
    for i,row in enumerate(sample,1):
        key=(row['run'],row['start'])
        if key not in predictions:
            raise ValueError('sample window missing')
        rows.append({'index':i,'truth':manual[i],**predictions[key]})
    truth=[r['truth'] for r in rows]
    baseline=metrics(truth,[r['baseline'] for r in rows])
    proposed=metrics(truth,[r['candidate'] for r in rows])
    result={'baseline':baseline,'candidate':proposed,'candidate_beats_baseline':
            bool(proposed['accuracy'] is not None and baseline['accuracy'] is not None
                 and proposed['accuracy']>baseline['accuracy']), 'sample':rows}
    with output.open('x') as out:
        json.dump(result,out,indent=2);out.write('\n')
    print('Wrote blind comparison')

if __name__=='__main__':
    if len(sys.argv)!=5:
        raise SystemExit(__doc__)
    main(*(Path(arg) for arg in sys.argv[1:]))
