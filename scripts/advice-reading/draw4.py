# Record of what was run for note 37 (docs/research/37-advice-on-copies.md): fixed paths of the box it ran in; does not run as it is.
import json,random,collections,sys
P=json.load(open('/workspace/notes/pool-fresh.json'))
quota={'footprint':min(13,len(P['footprint']))}
# fixed fill rule: footprint short -> the rest of its 13 goes half each to wicket and microforge
short=13-quota['footprint']
quota['wicket']=14+(short+1)//2; quota['microforge']=13+short//2
# microforge has only 14 drawable pairs at <=2 per group (22 pairs, 12 groups): its 2 missing go to wicket
quota['wicket']+=quota['microforge']-14; quota['microforge']=14
out={}
for r in ['wicket','microforge','footprint']:
    L=sorted(P[r],key=lambda x:str((x['a'],x['b'])))
    random.Random(1226).shuffle(L)
    cnt=collections.Counter(); sel=[]
    for x in L:
        if cnt[x['group']]<2 and len(sel)<quota[r]: cnt[x['group']]+=1; sel.append(x)
    out[r]=sel; print(r,'quota',quota[r],'drawn',len(sel),'from',len(cnt),'groups')
json.dump(out,open('/workspace/notes/draw-fresh.json','w'),indent=0)
