"""Turn rec.py recordings into numbers-only observations for --sim-check.

    python3 reduce.py out.json rec1.jsonl [rec2.jsonl ...]

One entry per scenario segment (rec.py `mark`): the P1 inputs (frame offsets
from the first press), the start spacing, and per frame from the first press
on: attacker and dummy position in a line frame (origin = attacker at the
press, +along = toward the dummy, z up, cm), both Lua actions, hit-slow flags
and the dummy's health. Plus a per-hit summary.
"""
import json, math, sys

BTN = {0x4000: 'A', 0x8000: 'Q1', 0x2000: 'Q2', 0x1000: 'JUMP', 0x0200: 'GUARD'}


def segments(path):
    seg = None
    for line in open(path):
        r = json.loads(line)
        if 'mark' in r:
            if seg:
                yield seg
            seg = {'label': r['mark'], 'rows': []}
        elif seg is not None:
            seg['rows'].append(r)
    if seg:
        yield seg


def who_moves(rows):
    """Index (0/1) of the actor that moves while P1 walks (tag 'space')."""
    mv = [0.0, 0.0]
    prev = None
    for r in rows:
        if r['tag'] != 'space' or 'p0' not in r:
            continue
        if prev:
            for i in range(2):
                a, b = prev[f'p{i}'], r[f'p{i}']
                mv[i] += math.hypot(a[0] - b[0], a[1] - b[1])
        prev = r
    return 0 if mv[0] >= mv[1] else 1


def reduce(seg):
    rows = [r for r in seg['rows'] if 'p0' in r and 'p1' in r]
    start = next((i for i, r in enumerate(rows) if r['tag'] in ('press', 'mash', 'tech', 'guard', 'jump')), None)
    if start is None:
        return None
    ai = who_moves(rows)
    di = 1 - ai
    # first frame P1 attacks: the first 'press'/'mash'/'tech' row
    p = next(i for i, r in enumerate(rows) if r['tag'] in ('press', 'mash', 'tech'))
    base = rows[p - 1]
    o = base[f'p{ai}']
    t = base[f'p{di}']
    ax = (t[0] - o[0], t[1] - o[1])
    L = math.hypot(*ax) or 1.0
    ux, uy = ax[0] / L, ax[1] / L

    def line(v):
        dx, dy = v[0] - o[0], v[1] - o[1]
        return [round(dx * ux + dy * uy, 2), round(-dx * uy + dy * ux, 2), round(v[2] - o[2], 2)]

    out = {
        'label': seg['label'],
        'gap0': round(L, 2),
        # world frame of the line (the attacker at the press, the unit along-vector): places stage walls
        'origin': [round(v, 2) for v in o[:3]], 'dir': [round(ux, 5), round(uy, 5)],
        'lua_dist0': base.get('s0', {}).get('dist'),
        'pre': [line(rows[i][f'p{di}']) for i in range(start, p)] if start < p else [],
        'frames': [],
    }
    for r in rows[p:]:
        a, d = r.get('s0', {}), r.get('s1', {})
        out['frames'].append({
            'a': line(r[f'p{ai}']), 'd': line(r[f'p{di}']),
            'aa': a.get('act'), 'am': a.get('mont'), 'da': d.get('act'),
            'ahs': int(a.get('hslow', 0) or 0), 'dhs': int(d.get('hslow', 0) or 0),
            'hp': d.get('hp'), 'dg': int(d.get('ground', 1) or 0), 'kb': int(d.get('kb', 0) or 0),
            'gok': int(d.get('ev_gok', 0) or 0), 'gbrk': int(d.get('ev_gbrk', 0) or 0),
            'tag': r['tag'],
        })
    # projectile tracks (rec.py --prj): each run of frames a pooled actor is out, in the line frame; the
    # actor's root scale x rides along (the collision radius scales with it)
    tracks, open_ = [], {}
    for i, r in enumerate(rows[p:]):
        seen = set()
        for q in r.get('prj', []):
            k, cls, v = q[0], q[1], q[3:]
            seen.add(k)
            pt = [i] + line(v[:3]) + [round(v[6], 3)]
            t = open_.get(k)
            if t is None or i - t['pts'][-1][0] > 1 or math.dist(t['pts'][-1][1:4], pt[1:4]) > 400:
                t = {'k': k, 'cls': cls, 'f0': i, 'pts': []}
                open_[k] = t
                tracks.append(t)
            t['pts'].append(pt)
        for k in list(open_):
            if k not in seen:
                del open_[k]
    if tracks:
        out['prj'] = tracks
    # trim the idle tail (both idle)
    fr = out['frames']
    while len(fr) > 1 and fr[-1]['aa'] == 'Idle' and fr[-1]['da'] == 'Idle' and fr[-2]['aa'] == 'Idle' and fr[-2]['da'] == 'Idle':
        fr.pop()
    # hits: frames where the dummy's health drops or it enters a damage/guard action
    hits = []
    prev = None
    for i, f in enumerate(fr):
        # a drop of half the health bar or more is the gym's KO/reset at the end of a long recording, not a hit
        if prev is not None and f['hp'] is not None and prev['hp'] is not None and 0.5 > prev['hp'] - f['hp'] > 1e-6:
            hits.append({'f': i, 'dhp': round(prev['hp'] - f['hp'], 5), 'da': f['da']})
        prev = f
    out['hits'] = hits
    if 'prj' in out:
        out['prj'] = [t for t in out['prj'] if t['f0'] < len(fr)]
    return out


def extend_bounds(b, seg):
    """Grow the world x/y range [xmin, xmax, ymin, ymax] by both fighters' centers in a segment. Over the
    'bounds' walks (P1 walks into each wall) and every other recording, the extremes are where the walls
    stop a fighter's center."""
    for r in seg['rows']:
        for k in ('p0', 'p1'):
            if k in r:
                x, y = r[k][0], r[k][1]
                b[0], b[1], b[2], b[3] = min(b[0], x), max(b[1], x), min(b[2], y), max(b[3], y)
    return b


def main():
    obs = []
    walls = [1e9, -1e9, 1e9, -1e9]
    for p in sys.argv[2:]:
        for seg in segments(p):
            extend_bounds(walls, seg)
            if seg['label'] == 'bounds':
                continue
            r = reduce(seg)
            if r:
                obs.append(r)
                print(r['label'], 'gap', r['gap0'], 'frames', len(r['frames']), 'hits', len(r['hits']))
    walls = [round(v, 1) for v in walls]
    print('stage bounds (x min/max, y min/max)', walls)
    json.dump({'build': 'AJ Steam build 24120091', 'fighter': 'Pl02', 'dummy': 'Pl02', 'stage': 'St809', 'bounds': walls, 'obs': obs},
              open(sys.argv[1], 'w'), separators=(',', ':'))


if __name__ == '__main__':
    main()
