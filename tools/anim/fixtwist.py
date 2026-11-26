#!/usr/bin/env python3
"""Spread forearm roll over L/R_elbow, *_wrist_EX and *_hand, so hand-made poses don't candy-wrap the forearm.

  fixtwist.py IN.ueanim OUT.ueanim [--share 0.35] [--start DEG_L,DEG_R] [--no-gauntlet] [--print]

Blender poses often roll the elbow one way and the hand back the other way. The hand ends up right, but
*_wrist_EX (AJ's half-twist helper bone) flips mid-clip and the forearm skin wraps around.

Per frame, the total roll about the forearm axis (elbow twist + hand twist) is unwrapped so it stays continuous,
then split again: elbow = share * total, hand = the rest, wrist_EX = half the hand's twist (AJ's convention).
AC_*_grenade, a rigid part parented to the elbow (Bakugo's gauntlet), turns with the fist as in AJ's own clips
(--no-gauntlet leaves it alone). The hand's orientation is kept exactly, so the pose looks the same.

For an intro and its loop, pass the intro's end roll to the loop with --start L,R (--print shows it) so they meet.
"""
import argparse
import math
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import uefmt  # noqa: E402
from uefmt import qmul, qinv  # noqa: E402


def tx(deg):
    h = math.radians(deg) / 2
    return (math.sin(h), 0.0, 0.0, math.cos(h))


def twist_angle(q):
    x, _, _, w = q
    return math.degrees(2 * math.atan2(x, w)) if abs(x) + abs(w) > 1e-9 else 0.0


def twist_first(q):
    """q = Tx(t) * S -> t (deg), S"""
    t = twist_angle(q)
    return t, qmul(qinv(tx(t)), q)


def twist_last(q):
    """q = S * Tx(t) -> t (deg), S"""
    t = twist_angle(q)
    return t, qmul(q, qinv(tx(t)))


def near(a, ref):
    """a + k * 360 closest to ref"""
    return a + 360.0 * round((ref - a) / 360.0)


def fix(A, share=0.35, start=None, gauntlet=True):
    tr = {t['name']: t for t in A['tracks']}
    used = []
    for si, side in enumerate('LR'):
        E, H, W = (tr.get('%s_%s' % (side, b)) for b in ('elbow', 'hand', 'wrist_EX'))
        G = tr.get('AC_%s_grenade' % side)
        if not (E and H and W and E.get('rot') and H.get('rot')):
            used.append('%s: no elbow/hand/wrist_EX tracks, skipped' % side)
            continue
        n = max(len(E['rot']), len(H['rot']))

        def at(t, i):
            return t['rot'][min(i, len(t['rot']) - 1)]
        er, hr, wr, gr = [], [], [], []
        prev = start[si] if start else None
        for i in range(n):
            fe, qe = at(E, i)
            fh, qh = at(H, i)
            te, Se = twist_last(qe)
            th, Sh = twist_first(qh)
            tot = te + th
            tot = near(tot, prev) if prev is not None else (tot + 180.0) % 360.0 - 180.0
            prev = tot
            if i == 0:
                used.append('%s start %.1f' % (side, tot))
            e_t = share * tot
            h_t = tot - e_t
            er.append((fe, qmul(Se, tx(e_t))))
            hr.append((fh, qmul(tx(h_t), Sh)))
            wr.append((fh, tx(h_t / 2)))
            gr.append((fh, tx(h_t)))
        used.append('%s end %.1f' % (side, prev))
        E['rot'], H['rot'], W['rot'] = er, hr, wr
        if gauntlet and G:
            G['rot'] = gr
    return used


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('input')
    ap.add_argument('output')
    ap.add_argument('--share', type=float, default=0.35, help="elbow's share of the roll (default 0.35)")
    ap.add_argument('--start', help='frame 0 roll branch in degrees, "L,R" (from --print of the clip before)')
    ap.add_argument('--no-gauntlet', action='store_true', help='leave AC_*_grenade alone')
    ap.add_argument('--print', action='store_true', help='print the start and end roll per side')
    a = ap.parse_args()
    A = uefmt.read_ueanim(a.input)
    st = [float(x) for x in a.start.split(',')] if a.start else None
    used = fix(A, a.share, st, not a.no_gauntlet)
    uefmt.write_ueanim(a.output, A)
    if a.print:
        print(' | '.join(used))
    print('wrote', a.output)


if __name__ == '__main__':
    main()
