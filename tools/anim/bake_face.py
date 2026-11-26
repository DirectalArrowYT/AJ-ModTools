#!/usr/bin/env python3
"""Bake an AJ fighter's own face clips into the face bones of a body animation, on a timeline.

Made for retargeted UR emotes: UR's face timeline (ur_face_timeline.py) says which face plays when, and the
fighter's own AJ face clips (its Animation/fa folder, exported as .ueanim) supply the poses. Works for any AJ
body clip with a hand-written --spec too.

  bake_face.py IN.ueanim OUT.ueanim --skeleton SK_pl00_001_Skeleton.json --fa-dir DIR
               (--timeline T.json --key em000_EmotionAct000 | --spec SPEC) [--base fa000_FaceIdle]

Face ids map to clips by name: UR's `FaceAct002` -> the fighter's `faNNN_FaceAct002`. A missing id falls back to the
next lower FaceAct number (FaceAct005 -> FaceAct004 -> ...), or DmgWeak <-> DmgStrong, Attack <-> AttackPre.
Otherwise that notify keeps the base face. The last face holds to the end of the clip (--no-hold to stop at its
notify's end). Outside the notifies the base clip plays, looped.

SPEC (instead of a timeline): "base=CLIP;CLIP@START+DURATION/BLENDIN/BLENDOUT;..." in seconds; DURATION "end" holds
to the end. Example: "base=fa000_FaceIdle;fa007_FaceAct002@0.0+0.93/0.1/0.1".
"""
import argparse
import glob
import json
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import uefmt  # noqa: E402
from uefmt import qnorm, slerp, lerp, sample  # noqa: E402

FALLBACK = {'FaceDmgWeak': ['FaceDmgStrong'], 'FaceDmgStrong': ['FaceDmgWeak'],
            'FaceAttackPre': ['FaceAttack'], 'FaceAttack': ['FaceAttackPre']}


def resolve(face_id, clips):
    """UR face id -> clip stem, or None. clips: {suffix after the first '_': stem}"""
    if face_id in clips:
        return clips[face_id]
    m = re.fullmatch(r'FaceAct(\d+)', face_id)
    alts = ['FaceAct%03d' % k for k in range(int(m.group(1)) - 1, 0, -1)] if m else FALLBACK.get(face_id, [])
    return next((clips[x] for x in alts if x in clips), None)


def spec_from_timeline(entry, clips, base, hold=True):
    notes = []
    for fid, st, du, bi, bo in entry.get('faces', []):
        c = resolve(fid, clips)
        if c:
            notes.append([c, float(st), float(du), float(bi), float(bo)])
    if notes and hold:
        notes[-1][2] = None
    return base, notes


def parse_spec(spec):
    base = None
    notes = []
    for item in filter(None, spec.split(';')):
        if item.startswith('base='):
            base = item[5:]
            continue
        name, rest = item.split('@')
        st, rest = rest.split('+')
        dur, bi, bo = rest.split('/')
        notes.append([name, float(st), None if dur == 'end' else float(dur), float(bi), float(bo)])
    return base, notes


def bake(E, face_bones, fa_dir, base, notes):
    cache = {}

    def clip(name):
        if name not in cache:
            A = uefmt.read_ueanim(os.path.join(fa_dir, name + '.ueanim'))
            cache[name] = (A, {t['name']: t for t in A['tracks']})
        return cache[name]

    def pose(name, t, loop):
        A, T = clip(name)
        n = A['frames']
        L = (n - 1) / A['fps'] if n > 1 else 0
        if loop and L > 0:
            t = t % L
        f = min(max(t, 0), L) * A['fps']
        return {b: (qnorm(sample(T[b]['rot'], f, True)), sample(T[b]['pos'], f, False))
                for b in face_bones if b in T and T[b]['rot'] and T[b]['pos']}

    N = E['frames']
    fps = E['fps']
    end = (N - 1) / fps
    new = {b: {'name': b, 'pos': [], 'rot': [], 'scl': [(0, (1.0, 1.0, 1.0))]} for b in face_bones}
    for f in range(N):
        t = f / fps
        cur = pose(base, t, True) if base else None
        for name, st, dur, bi, bo in notes:
            en = end + 1 if dur is None else st + dur
            if st <= t <= en:
                w = min(1.0, (t - st) / bi if bi > 0 else 1.0, (en - t) / bo if (bo > 0 and dur is not None) else 1.0)
                p = pose(name, t - st, False)
                if cur is None or w >= 1:
                    cur = p
                else:
                    cur = {b: (slerp(cur[b][0], p[b][0], w), lerp(cur[b][1], p[b][1], w)) if b in cur else p[b]
                           for b in p}
        if cur is None:
            continue
        for b, (q, pp) in cur.items():
            new[b]['rot'].append((f, q))
            new[b]['pos'].append((f, pp))
    new = {b: v for b, v in new.items() if v['rot']}
    E['tracks'] = [t for t in E['tracks'] if t['name'] not in new] + list(new.values())
    return len(new)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('input', help='body animation (.ueanim, AJ skeleton)')
    ap.add_argument('output', help='.ueanim to write (may be the same file)')
    ap.add_argument('--skeleton', required=True, help='property JSON of SK_pl00_001_Skeleton (for the face bones)')
    ap.add_argument('--fa-dir', required=True, help="folder with the fighter's face clips (fa*.ueanim)")
    ap.add_argument('--timeline', help='ur_face_timeline.py output')
    ap.add_argument('--key', help='timeline entry (sequence stem; default: the input file stem)')
    ap.add_argument('--spec', help='hand-written timeline (see above), instead of --timeline')
    ap.add_argument('--base', help='base face clip stem (default: the clip ending in _FaceIdle)')
    ap.add_argument('--no-hold', action='store_true', help="don't hold the last face to the end")
    a = ap.parse_args()
    if bool(a.timeline) == bool(a.spec):
        ap.error('give --timeline or --spec')

    S = uefmt.read_skeleton(a.skeleton)
    face = [S['names'][k] for k in sorted(uefmt.subtree(S['names'], S['parents'], 'face'))
            if S['names'][k].lower() != 'face']
    if not face:
        raise SystemExit('no face bones under "face" in %s' % a.skeleton)
    clips = {}
    for p in glob.glob(os.path.join(a.fa_dir, '*.ueanim')):
        st = os.path.splitext(os.path.basename(p))[0]
        if '_' in st:
            clips[st.split('_', 1)[1]] = st
    base = a.base or clips.get('FaceIdle')
    if a.spec:
        b, notes = parse_spec(a.spec)
        base = b or base
    else:
        key = a.key or os.path.splitext(os.path.basename(a.input))[0]
        T = json.load(open(a.timeline))
        if key not in T:
            raise SystemExit('%s: no entry %r' % (a.timeline, key))
        base, notes = spec_from_timeline(T[key], clips, base, not a.no_hold)
    E = uefmt.read_ueanim(a.input)
    n = bake(E, face, a.fa_dir, base, notes)
    uefmt.write_ueanim(a.output, E)
    print('%s: %d face bones, base %s, %d faces: %s' % (
        os.path.basename(a.output), n, base, len(notes), ', '.join('%s@%.2f' % (c, s) for c, s, *_ in notes)))


if __name__ == '__main__':
    main()
