"""parse the native tail (UAssetAPI Extras) of a cooked AJ AnimSequence; per-track format census"""
import struct,sys,json,base64,collections
def rd(b,o,f): v=struct.unpack_from(f,b,o); return (v[0] if len(v)==1 else v), o+struct.calcsize(f)
def fstr(b,o):
    n,o=rd(b,o,'<i')
    if n<0: s=b[o:o-2*n].decode('utf-16-le'); return s.rstrip('\0'), o-2*n
    return b[o:o+n].rstrip(b'\0').decode(), o+n
def parse(b):
    r={}; o=0
    r['guid']=b[0:16].hex(); o=16
    r['strip'],o=rd(b,o,'<BB')
    r['bCompressed'],o=rd(b,o,'<i')
    r['rawsize'],o=rd(b,o,'<i')
    n,o=rd(b,o,'<i'); r['t2s']=list(struct.unpack_from('<%di'%n,b,o)); o+=4*n
    n,o=rd(b,o,'<i'); r['ncurvenames']=n
    assert n==0, 'curve names present'
    nb,o=rd(b,o,'<i'); bulk,o=rd(b,o,'<i'); r['bulk']=bulk
    stream=b[o:o+nb]; o+=nb
    r['codec'],o=fstr(b,o); r['curvecodec'],o=fstr(b,o)
    nc,o=rd(b,o,'<i'); r['curvebytes']=nc; o+=nc
    if 'ACL' in r['codec']:
        r['acl_tail']=b[o:].hex(); r['fmts']={}; r['kef']=None; r['rest']=''; r['nscaleoff']=-1; return r
    r['frames'],o=rd(b,o,'<i')
    r['kef'],o=rd(b,o,'<BBBB')
    r['nbs'],o=rd(b,o,'<i'); r['ntrackoff'],o=rd(b,o,'<i'); r['nscaleoff'],o=rd(b,o,'<i'); r['stripsize'],o=rd(b,o,'<i')
    r['rest']=b[o:].hex(); r['streamlen']=nb
    # views: TrackOffsets, ScaleOffsets, ByteStream laid out back to back
    s=0
    to=list(struct.unpack_from('<%di'%r['ntrackoff'],stream,s)); s+=4*r['ntrackoff']
    so=list(struct.unpack_from('<%di'%r['nscaleoff'],stream,s)); s+=4*r['nscaleoff']
    data=stream[s:s+r['nbs']]; r['viewend']=s+r['nbs']
    fmts=collections.Counter()
    def hdr(off,kind):
        if off==-1: fmts[kind+':default']+=1; return
        p=struct.unpack_from('<I',data,off)[0]
        fmts['%s:fmt%d mask%x keys%s'%(kind,p>>28,(p>>24)&15,'1' if (p&0xffffff)==1 else ('N' if (p&0xffffff)==r['frames'] else 'var'))]+=1
    if r['kef'][0]!=2: r['fmts']={}; return r
    for t in range(len(r['t2s'])):
        hdr(to[2*t],'T'); hdr(to[2*t+1],'R')
        if so: hdr(so[t],'S')
    r['fmts']=dict(fmts)
    return r
if __name__=='__main__':
    for f in sys.argv[1:]:
        j=json.load(open(f))
        ex=[e for e in j['Exports'] if any(i['ObjectName']=='AnimSequence' and i['ClassName']=='Class' for k,i in enumerate(j['Imports']) if -k-1==e['ClassIndex'])][0]
        b=base64.b64decode(ex['Extras'])
        r=parse(b)
        print(f.split('/')[-1], {k:v for k,v in r.items() if k not in('t2s',)}, 'tracks',len(r['t2s']), 'extras',len(b))
