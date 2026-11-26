#!/usr/bin/env python3
"""Retarget an Ultra Rumble (UR) animation onto AJ's fighter skeleton (SK_pl00_001_Skeleton).

UR and AJ rigs share a T-pose and most bone names (matched without case; UR has a few extra bones such as `spine`).
UR bones have oriented rests, AJ's are identity under the root. So each bone gets UR's world rotation change from
its own rest, applied on top of AJ's rest:
  W_aj(t) = W_ur(t) * inverse(Wrest_ur) * Wrest_aj
AJ bones with no UR match follow their parent at AJ's rest rotation.

Translations: AJ's rest (or the target fighter's lengths, --lengths), except `jointroot` and `COG`, which get UR's
offset from its rest scaled by the jointroot height ratio (hip travel). --root-motion does the same for `root`.

Face: the `face` subtree is left out (a world-delta retarget mangles faces). Bake the fighter's own AJ face clips
on it with bake_face.py. --keep-face retargets it anyway.

Neck guards: `AC_L/R/B_neckguard` (children of the chest) get the neck's rotation change (--neckguard-follow, 1.0),
so a UR emote that twists the chest against the head does not swing a fighter's neck guard over the face.

Input: a UR .psa (FModel export) or .ueanim. Skeletons: property JSON of the Skeleton asset, or a .uemodel mesh.
"""
import argparse
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import uefmt  # noqa: E402
from uefmt import qmul, qinv, qnorm, slerp, sample  # noqa: E402

MOVE = ('jointroot', 'cog')
GUARDS = ('AC_L_neckguard', 'AC_R_neckguard', 'AC_B_neckguard')


def load_anim(path, sequence=None):
    if path.endswith('.psa'):
        return uefmt.psa_to_anim(uefmt.read_psa(path, sequence), os.path.splitext(os.path.basename(path))[0])
    return uefmt.read_ueanim(path)


def retarget(A, U, T, lengths=None, bone_map=None, keep_face=False, root_motion=False, guard_follow=1.0):
    """A: source anim (UR skeleton); U, T: UR and AJ skeletons (uefmt.read_skeleton); lengths: skeleton whose
    translations replace AJ's rest for every bone but root / jointroot / COG; bone_map: {AJ name: UR name}"""
    un, upar, urot, upos = U['names'], U['parents'], U['rot'], U['pos']
    an, apar, arot = T['names'], T['parents'], T['rot']
    apos = list(T['pos'])
    if lengths:
        li = {n.lower(): k for k, n in enumerate(lengths['names'])}
        apos = [tuple(lengths['pos'][li[n.lower()]]) if n.lower() in li and n.lower() not in ('root',) + MOVE
                else apos[k] for k, n in enumerate(an)]
    uidx = {n.lower(): i for i, n in enumerate(un)}
    bm = {k.lower(): v.lower() for k, v in (bone_map or {}).items()}
    src = {i: uidx[bm.get(n.lower(), n.lower())] for i, n in enumerate(an) if bm.get(n.lower(), n.lower()) in uidx}
    face = set() if keep_face else uefmt.subtree(an, apar, 'face')
    guards = [an.index(g) for g in GUARDS if g in an]
    mapped = [i for i in sorted(src) if i not in face and i not in guards]
    if 'jointroot' not in uidx or 'jointroot' not in [n.lower() for n in an]:
        raise SystemExit('both skeletons need a jointroot bone')
    uj = uidx['jointroot']
    aj = [n.lower() for n in an].index('jointroot')
    scale = abs(apos[aj][1]) / abs(upos[uj][1]) if abs(upos[uj][1]) > 1e-6 else 1.0
    neck = [n.lower() for n in an].index('neck') if 'neck' in [n.lower() for n in an] else None
    if neck is None:
        guards = []

    tr = {t['name'].lower(): t for t in A['tracks']}
    uw_rest = uefmt.world_rot(upar, urot)
    aw_rest = uefmt.world_rot(apar, arot)
    N = A['frames']
    out = {i: {'name': an[i], 'pos': [], 'rot': [], 'scl': [(0, (1.0, 1.0, 1.0))]} for i in mapped + guards}
    for g in guards:
        out[g]['pos'] = [(0, apos[g])]
    moved = ('root',) + MOVE if root_motion else MOVE
    for f in range(N):
        ul = []
        for i, n in enumerate(un):
            t = tr.get(n.lower())
            q = sample(t['rot'], f, True) if t else None
            ul.append(qnorm(q) if q else urot[i])
        uw = uefmt.world_rot(upar, ul)
        aw = [None] * len(an)
        for i in range(len(an)):  # parents come before children
            p = apar[i]
            if i in src and i in out and i not in guards:
                u = src[i]
                aw[i] = qnorm(qmul(qmul(uw[u], qinv(uw_rest[u])), aw_rest[i]))
            else:
                aw[i] = tuple(arot[i]) if p < 0 else qnorm(qmul(aw[p], arot[i]))
        if guards:
            dn = qmul(aw[neck], qinv(aw_rest[neck]))
            for g in guards:
                aw[g] = slerp(aw[g], qnorm(qmul(dn, aw_rest[g])), guard_follow)
        for i in mapped + guards:
            p = apar[i]
            loc = aw[i] if p < 0 else qnorm(qmul(qinv(aw[p]), aw[i]))
            keys = out[i]['rot']
            if keys and uefmt.qdot(keys[-1][1], loc) < 0:  # keep the quaternion hemisphere continuous
                loc = tuple(-x for x in loc)
            keys.append((f, loc))
            n = an[i].lower()
            if i in guards:
                continue
            if n in moved and n in uidx:
                t = tr.get(n)
                up = sample(t['pos'], f, False) if t and t['pos'] else upos[uidx[n]]
                d = [(x - y) * scale for x, y in zip(up, upos[uidx[n]])]
                out[i]['pos'].append((f, tuple(a + b for a, b in zip(apos[i], d))))
            elif f == 0:
                out[i]['pos'].append((0, apos[i]))
    tracks = [out[i] for i in mapped + guards]
    if lengths:  # every other bone at the target's rest, so its own lengths show
        tracks += [{'name': an[i], 'pos': [(0, apos[i])], 'rot': [(0, tuple(arot[i]))], 'scl': [(0, (1.0, 1.0, 1.0))]}
                   for i in range(len(an)) if i not in out]
    R = uefmt.new_anim(A['name'], N, A['fps'], tracks)
    return R, len(mapped), scale


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('input', help='UR animation (.psa or .ueanim)')
    ap.add_argument('output', help='.ueanim to write (AJ skeleton)')
    ap.add_argument('--ur-skeleton', required=True,
                    help='UR skeleton: property JSON of the Skeleton asset, or the UR character mesh (.uemodel)')
    ap.add_argument('--aj-skeleton', required=True,
                    help='AJ skeleton: property JSON of SK_pl00_001_Skeleton (or a .uemodel of a fighter mesh)')
    ap.add_argument('--lengths', help="the target fighter's bone lengths: an AJ .psa of that fighter (frame 0 is "
                    "used, e.g. its co000_Idle), its mesh .uemodel or a skeleton JSON. Without it, the shared "
                    "skeleton's lengths are used.")
    ap.add_argument('--objpath', help='UE asset path, e.g. /Game/Character/Player/Pl01/Animation/ur/ur_em000')
    ap.add_argument('--sequence', help='PSA sequence name or index (default: the first)')
    ap.add_argument('--bone-map', help='JSON {"AJ bone": "UR bone"} for bones whose names differ')
    ap.add_argument('--keep-face', action='store_true', help='retarget the face subtree too')
    ap.add_argument('--root-motion', action='store_true', help="carry UR's root translation (scaled)")
    ap.add_argument('--neckguard-follow', type=float, default=1.0,
                    help="share of the neck's rotation the AC_*_neckguard bones follow (0 = ride the chest)")
    a = ap.parse_args()

    A = load_anim(a.input, a.sequence)
    U = uefmt.read_skeleton(a.ur_skeleton)
    T = uefmt.read_skeleton(a.aj_skeleton)
    for S, p in ((U, a.ur_skeleton), (T, a.aj_skeleton)):
        if S['parents'][0] is None:
            ap.error('%s: a .psa has no hierarchy; use a skeleton .json or a .uemodel' % p)
    L = uefmt.read_skeleton(a.lengths) if a.lengths else None
    bm = json.load(open(a.bone_map)) if a.bone_map else None
    R, nm, scale = retarget(A, U, T, L, bm, a.keep_face, a.root_motion, a.neckguard_follow)
    if a.objpath:
        R['name'], R['path'] = uefmt.objpath_fields(a.objpath)
    else:
        R['name'] = os.path.splitext(os.path.basename(a.output))[0]
    uefmt.write_ueanim(a.output, R)
    print('%s: %d frames at %.2f fps, %d bones retargeted, %d tracks, hip scale %.3f' % (
        os.path.basename(a.output), R['frames'], R['fps'], nm, len(R['tracks']), scale))


if __name__ == '__main__':
    main()
