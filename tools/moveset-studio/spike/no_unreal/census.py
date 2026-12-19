"""census of AnimSequence codecs and per-track formats: census.py CLIP.json [...] (uatool tojson output)"""
import sys,json,base64,collections,re
import os; sys.path.insert(0,os.path.dirname(os.path.abspath(__file__))); import animtail
agg=collections.Counter(); codecs=collections.Counter(); kefs=collections.Counter(); rest=collections.Counter(); misc=collections.Counter()
for f in sys.argv[1:]:
    j=json.load(open(f))
    cls={-k-1:i['ObjectName'] for k,i in enumerate(j['Imports'])}
    exs=[e for e in j['Exports'] if cls.get(e['ClassIndex'])=='AnimSequence']
    if not exs: misc['not-seq']+=1; continue
    b=base64.b64decode(exs[0]['Extras'])
    try: r=animtail.parse(b)
    except Exception as ex: print('FAIL',f,ex); continue
    codecs[r['codec']]+=1; kefs[r['kef']]+=1; rest[r['rest']]+=1
    misc['scaletracks' if r['nscaleoff'] else 'noscale']+=1
    misc['curvebytes>0' if r['curvebytes'] else 'nocurves']+=1
    misc['guid '+r['guid']]+=1
    for k,v in r['fmts'].items(): agg[k]+=v
print(codecs, kefs, rest, misc, sep='\n'); print(sorted(agg.items()))
