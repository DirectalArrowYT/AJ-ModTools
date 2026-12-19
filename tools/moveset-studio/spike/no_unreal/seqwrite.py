"""PoC: write a cooked AJ AnimSequence without UE. Clone a vanilla PerTrack clip (UAssetAPI JSON), replace its
compressed tracks with ours (PerTrackCompression, every key Float96NoW), save under a new package path.
  seqwrite.py DONOR.json IN.ueanim SKELETON.json /Game/new/path OUT.json [--fps 60]
"""
import os,sys,json,base64,struct,math
sys.path.insert(0,os.path.join(os.path.dirname(os.path.abspath(__file__)),'../../../anim')); import uefmt
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__))); import animtail

def fstring(s): b=s.encode()+b'\0'; return struct.pack('<i',len(b))+b

def track_block(keys, is_rot):
    """keys: list of tuples; Float96NoW, mask 7, uniform keys (1 key when constant)"""
    if is_rot:
        keys=[(q if q[3]>=0 else tuple(-c for c in q)) for q in keys]
        keys=[tuple(c/math.sqrt(sum(x*x for x in q)) for c in q) for q in keys]
        keys=[q[:3] for q in keys]
    if all(max(abs(a-b) for a,b in zip(k,keys[0]))<1e-7 for k in keys): keys=keys[:1]
    out=struct.pack('<I',(1<<28)|(7<<24)|len(keys))
    for k in keys: out+=struct.pack('<3f',*k)
    return out

def main(donor, ueanim, skel, newpath, out, fps=60.0):
    j=json.load(open(donor)); a=uefmt.read_ueanim(ueanim); s=uefmt.read_skeleton_json(skel)
    cls={-k-1:i['ObjectName'] for k,i in enumerate(j['Imports'])}
    ex=[e for e in j['Exports'] if cls.get(e['ClassIndex'])=='AnimSequence'][0]
    old=base64.b64decode(ex['Extras']); r=animtail.parse(old)
    assert r['codec'].startswith('AnimCompress_PerTrackCompression'), 'donor must be a PerTrack clip'
    # the PoC keeps the source's frames and takes them as 60 fps (true for clips exported from the game). A 30 fps
    # Blender clip has to be resampled to 60 first: cooked AJ clips are all TargetFrameRate 60
    n=a['frames']
    idx={nm:i for i,nm in enumerate(s['names'])}
    tracks=[]
    for t in a['tracks']:
        bi=idx.get(t['name'])
        if bi is None or not (t['pos'] or t['rot'] or t['scl']): continue
        P=[uefmt.sample(t['pos'],f,False) or tuple(s['pos'][bi]) for f in range(n)]
        R=[uefmt.sample(t['rot'],f,True) or tuple(s['rot'][bi]) for f in range(n)]
        S=[uefmt.sample(t['scl'],f,False) or (1.0,1.0,1.0) for f in range(n)]
        rest_p=tuple(s['pos'][bi]); rest_r=tuple(s['rot'][bi])
        moving = bi==0 or any(max(abs(x-y) for x,y in zip(p,rest_p))>1e-4 for p in P) or \
                 any(abs(uefmt.qdot(q,rest_r))<1-1e-7 for q in R) or any(max(abs(c-1) for c in sc)>1e-6 for sc in S)
        if moving: tracks.append((bi,P,R,S))
    tracks.sort()
    has_scale=any(any(max(abs(c-1) for c in sc)>1e-6 for sc in S) for _,_,_,S in tracks)
    data=b''; toffs=[]; soffs=[]
    for bi,P,R,S in tracks:
        toffs.append(len(data)); data+=track_block(P,False)
        toffs.append(len(data)); data+=track_block(R,True)
        if has_scale: soffs.append(len(data)); data+=track_block(S,False)
    stream=struct.pack('<%di'%len(toffs),*toffs)+struct.pack('<%di'%len(soffs),*soffs)+data
    rawsize=len(tracks)*n*(12+16+(12 if has_scale else 0))
    b=old[:16]+struct.pack('<BB',*r['strip'])+struct.pack('<ii',1,rawsize)
    b+=struct.pack('<i',len(tracks))+b''.join(struct.pack('<i',t[0]) for t in tracks)
    b+=struct.pack('<i',0)                       # no curve names
    b+=struct.pack('<ii',len(stream),0)+stream    # byte stream, not bulk
    b+=fstring(r['codec'])+fstring(r['curvecodec'])+struct.pack('<i',0)
    b+=struct.pack('<i',n)+bytes([2,6,6,6])
    b+=struct.pack('<iiii',len(data),len(toffs),len(soffs),1 if has_scale else 2)
    b+=bytes.fromhex(r['rest'])
    ex['Extras']=base64.b64encode(b).decode()
    for p in ex['Data']:
        if p['Name']=='SequenceLength': p['Value']=(n-1)/fps
    ex['Data']=[p for p in ex['Data'] if p['Name']!='Notifies']   # notify objects stay as unused exports in this PoC
    # new package path (as zen.rs new_montage does)
    oldpkg=j['FolderName']; j['FolderName']=newpath
    for nm in (newpath, newpath.rsplit('_',1)[0] if newpath.rsplit('_',1)[-1].isdigit() else newpath):
        if nm not in j['NameMap']: j['NameMap'].append(nm)
    j['NamesReferencedFromExportDataCount']=len(j['NameMap'])
    json.dump(j,open(out,'w'))
    print('tracks',len(tracks),'frames',n,'scale',has_scale,'stream',len(stream),'extras',len(old),'->',len(b))
if __name__=='__main__': main(*sys.argv[1:6], **({'fps':float(sys.argv[7])} if len(sys.argv)>7 and sys.argv[6]=='--fps' else {}))
