"""compare two .ueanim clips frame by frame: local and world (FK) error"""
import os,sys,math
sys.path.insert(0,os.path.join(os.path.dirname(os.path.abspath(__file__)),'../../../anim')); import uefmt
a=uefmt.read_ueanim(sys.argv[1]); b=uefmt.read_ueanim(sys.argv[2]); s=uefmt.read_skeleton_json(sys.argv[3])
print('frames',a['frames'],b['frames'],'tracks',len(a['tracks']),len(b['tracks']))
def pose(an,bi,f):
    t=an['tracks'][bi]
    p=uefmt.sample(t['pos'],f,False) or tuple(s['pos'][bi]); r=uefmt.sample(t['rot'],f,True) or tuple(s['rot'][bi])
    sc=uefmt.sample(t['scl'],f,False) or (1,1,1)
    return p,uefmt.qnorm(r),sc
mp=mr=ms=0; wp=0; worst=None
n=len(s['names']); par=s['parents']
for f in range(min(a['frames'],b['frames'])):
    Wa={};Wb={}
    for bi in range(n):
        pa,ra,sa=pose(a,bi,f); pb,rb,sb=pose(b,bi,f)
        dp=max(abs(x-y) for x,y in zip(pa,pb)); dr=uefmt.qangle(ra,rb); ds=max(abs(x-y) for x,y in zip(sa,sb))
        if dp>mp: mp=dp
        if dr>mr: mr=dr; worst=(f,s['names'][bi])
        ms=max(ms,ds)
        for W,(p,r) in ((Wa,(pa,ra)),(Wb,(pb,rb))):
            pi=par[bi]
            if pi<0: W[bi]=(p,r)
            else:
                PP,PR=W[pi]; W[bi]=(tuple(x+y for x,y in zip(PP,uefmt.qrot(PR,p))), uefmt.qmul(PR,r))
        wp=max(wp,math.dist(Wa[bi][0],Wb[bi][0]))
print('max local pos diff %.6f cm, max rot diff %.5f deg (at %s), max scale diff %.2e, max world (FK, no scale) pos diff %.5f cm'%(mp,mr,worst,ms,wp))
