#!/usr/bin/env python3
"""Make a loop (or a hold) from the last frame of a clip, for a custom pose's Loop montage.

UR emotes are one-shots. An AJ custom pose needs a Loop montage after the Start one, so this holds the clip's last
frame and adds a small breathing cycle: the chest rises, the shoulders lift a little, the head counters so the face
stays steady, and the waist sways. The loop starts and ends on the exact end pose.

  make_loop.py IN.ueanim OUT.ueanim --skeleton SK_pl00_001_Skeleton.json [--seconds 2.4] [--amount 1.0] [--fps 30]
  make_loop.py IN.ueanim OUT.ueanim --hold        (a 2-frame clip of the last pose, no breathing; no skeleton needed)

Bones without a track in IN use the skeleton's rest. Needs the AJ bone names waist, chest, neck, head, L/R_collar,
L/R_leg.
"""
import argparse
import math
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import uefmt  # noqa: E402
from uefmt import qmul, qinv, qnorm, qrot, axis_angle  # noqa: E402


def last(keys, frame):
    k = [v for f, v in keys if f <= frame]
    return tuple(k[-1] if k else keys[0][1])


def hold(A):
    lf = A['frames'] - 1
    for t in A['tracks']:
        for k in ('pos', 'rot', 'scl'):
            if t[k]:
                v = last(t[k], lf)
                t[k] = [(0, v), (1, v)]
    A['frames'] = 2
    return A


def breathe(A, S, seconds=2.4, amount=1.0, fps=30.0):
    sn, sp = S['names'], S['parents']
    T = {t['name'].lower(): t for t in A['tracks']}
    lf = A['frames'] - 1
    loc_r, loc_p, loc_s = [], [], []
    for i, n in enumerate(sn):
        t = T.get(n.lower())
        loc_r.append(qnorm(last(t['rot'], lf)) if t and t['rot'] else tuple(S['rot'][i]))
        loc_p.append(last(t['pos'], lf) if t and t['pos'] else tuple(S['pos'][i]))
        loc_s.append(last(t['scl'], lf) if t and t['scl'] else (1.0, 1.0, 1.0))
    wr, wp = [None] * len(sn), [None] * len(sn)
    for i, p in enumerate(sp):
        if p < 0:
            wr[i], wp[i] = loc_r[i], loc_p[i]
        else:
            wr[i] = qnorm(qmul(wr[p], loc_r[i]))
            wp[i] = tuple(a + b for a, b in zip(wp[p], qrot(wr[p], loc_p[i])))
    ix = {n.lower(): i for i, n in enumerate(sn)}
    need = ['waist', 'chest', 'neck', 'head', 'l_collar', 'r_collar', 'l_leg', 'r_leg']
    miss = [n for n in need if n not in ix]
    if miss:
        raise SystemExit('skeleton lacks %s' % miss)
    up = (0.0, 0.0, 1.0)
    lat = tuple(a - b for a, b in zip(wp[ix['l_leg']], wp[ix['r_leg']]))
    lat = (lat[0], lat[1], 0.0)   # the character's left, horizontal
    fwd = (up[1] * lat[2] - up[2] * lat[1], up[2] * lat[0] - up[0] * lat[2], up[0] * lat[1] - up[1] * lat[0])
    # (bone, axis, degrees at amount 1, phase offset in cycles)
    B = [('waist', lat, 0.5, 0.0), ('chest', lat, -1.4, 0.05), ('neck', lat, 0.7, 0.1), ('head', lat, 0.6, 0.12),
         ('l_collar', fwd, 1.6, 0.08), ('r_collar', fwd, -1.6, 0.08), ('waist', up, 0.8, 0.25)]
    N = max(2, int(round(seconds * fps)))
    rot = {i: [] for i in range(len(sn))}
    for f in range(N + 1):
        ph = f / N
        extra = {}
        for n, ax, deg, off in B:
            q = axis_angle(ax, amount * deg * (math.sin(2 * math.pi * (ph - off)) - math.sin(-2 * math.pi * off)) / 2)
            extra[ix[n]] = qmul(q, extra.get(ix[n], (0.0, 0.0, 0.0, 1.0)))
        w = [None] * len(sn)
        lr = list(loc_r)
        for i, p in enumerate(sp):
            wi = loc_r[i] if p < 0 else qnorm(qmul(w[p], loc_r[i]))
            if i in extra:
                wi = qnorm(qmul(extra[i], wi))
                lr[i] = wi if p < 0 else qnorm(qmul(qinv(w[p]), wi))
            w[i] = wi
        for i in range(len(sn)):
            if i in extra or f in (0, N):
                rot[i].append((f, lr[i]))
    # the importer holds a key until the next one, so bones without breathing get the same key at 0 and N
    tracks = [{'name': n, 'pos': [(0, loc_p[i])], 'rot': rot[i], 'scl': [(0, loc_s[i])]} for i, n in enumerate(sn)]
    return uefmt.new_anim(A['name'], N + 1, fps, tracks, A.get('path', ''))


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('input')
    ap.add_argument('output')
    ap.add_argument('--skeleton', help='property JSON of SK_pl00_001_Skeleton (needed unless --hold)')
    ap.add_argument('--hold', action='store_true', help='write a 2-frame hold of the last pose instead')
    ap.add_argument('--seconds', type=float, default=2.4, help='loop length (default 2.4)')
    ap.add_argument('--amount', type=float, default=1.0, help='breathing strength (default 1.0)')
    ap.add_argument('--fps', type=float, default=30.0)
    ap.add_argument('--objpath', help='UE asset path of the output')
    a = ap.parse_args()
    A = uefmt.read_ueanim(a.input)
    if a.hold:
        R = hold(A)
    else:
        if not a.skeleton:
            ap.error('--skeleton is needed (or use --hold)')
        S = uefmt.read_skeleton(a.skeleton)
        R = breathe(A, S, a.seconds, a.amount, a.fps)
    if a.objpath:
        R['name'], R['path'] = uefmt.objpath_fields(a.objpath)
    else:
        R['name'], R['path'] = os.path.splitext(os.path.basename(a.output))[0], ''
    uefmt.write_ueanim(a.output, R)
    print('%s: %d frames at %.1f fps (%.2f s)' % (os.path.basename(a.output), R['frames'], R['fps'],
                                                   (R['frames'] - 1) / R['fps']))


if __name__ == '__main__':
    main()
