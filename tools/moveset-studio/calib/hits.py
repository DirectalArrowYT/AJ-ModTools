"""Per-hit measurements from reduce.py observations (shared by fit.py)."""
import math

HP = 250.0   # Pl02 max health: a 5-damage first hit reads 0.01996 of the bar


def run_len(fr, i, key, lo=-2, hi=3):
    """Length of the run of key==1 that starts within [i+lo, i+hi]."""
    for s in range(max(0, i + lo), min(len(fr), i + hi + 1)):
        if fr[s][key]:
            n = 0
            while s + n < len(fr) and fr[s + n][key]:
                n += 1
            return n, s - i
    return 0, None


def frozen(fr, i, who='a', eps=0.05):
    """Frames after the hit the attacker (or dummy) does not move at all."""
    n = 0
    for s in range(i + 1, min(len(fr), i + 40)):
        p, q = fr[s - 1][who], fr[s][who]
        if math.dist(p, q) < eps:
            n += 1
        elif n:
            break
    return n


def hits(o):
    fr = o['frames']
    out = []
    hs = o['hits']
    for k, h in enumerate(hs):
        i = h['f']
        nxt = hs[k + 1]['f'] if k + 1 < len(hs) else len(fr)
        react = next((fr[s]['da'] for s in range(i, nxt) if fr[s]['da'] not in ('Damage', None)), None)
        # the reaction lasts until the dummy is back to Idle / guard idle, or the next hit lands
        end = nxt
        for s in range(i + 1, nxt):
            if fr[s]['da'] in ('Idle', 'Guard') and fr[s - 1]['da'] not in ('Idle', 'Guard', None):
                end = s
                break
        cut = end == nxt and k + 1 < len(hs)
        d0, a0 = fr[i - 1]['d'], fr[i - 1]['a']
        ax = (d0[0] - a0[0], d0[1] - a0[1])
        L = math.hypot(*ax) or 1.0
        ux, uy = ax[0] / L, ax[1] / L
        curve = []
        for s in range(i, min(end, i + 150)):
            p = fr[s]['d']
            dx, dy = p[0] - d0[0], p[1] - d0[1]
            curve.append([round(dx * ux + dy * uy, 2), round(-dx * uy + dy * ux, 2), round(p[2], 2)])
        dhs, dhs_at = run_len(fr, i, 'dhs')
        ahs, ahs_at = run_len(fr, i, 'ahs')
        out.append({
            'k': k, 'f': i, 'dmg': round(h['dhp'] * HP, 3), 'react': react,
            'frames': end - i, 'cut': cut, 'dhs': dhs, 'dhs_at': dhs_at, 'ahs': ahs, 'ahs_at': ahs_at,
            'afrozen': frozen(fr, i, 'a'), 'ground': fr[i - 1]['dg'], 'z0': d0[2],
            'guard': fr[i]['da'] in ('Guard', 'AirGuard') or fr[min(i + 1, len(fr) - 1)]['da'] in ('Guard', 'AirGuard'),
            'gap': round(L, 2), 'curve': curve,
        })
    return out
