"""Fit the training-stage hit rules from AJBot recordings (DESIGN.md 9d, phase 2).

    python3 fit.py obs/Pl02.json <mscache>/Pl02/db tables/rules.json

Reads the observations (reduce.py) and the fighter's DamageParam (to name which row each hit was) and writes a
numbers-only table the sim reads. Nothing from the game files is copied except the DB row names used as keys.
Every rule records its error against the recordings; anything the recordings don't cover is listed under
"unmeasured" instead of being guessed.
"""
import json, math, statistics, struct, sys
from pathlib import Path
import hits as H

# which move each scenario recorded, and the dummy's state
SCEN = {
    'reach': ('Melee', 'ground'), 'chain': ('Melee', 'ground'), 'chain_guard': ('Melee', 'guard'),
    'ub_guard': ('Unguardable', 'guard'), 'q1': ('Unique1', 'ground'), 'q2': ('Unique2', 'ground'),
    'air': ('Melee', 'air'), 'tech': ('Melee', 'tech'),
}
REACT = {'AlwaysWeak': 'DamageWeak', 'Weak': 'DamageWeak', 'Strong': 'DamageStrong', 'StrongBound': 'DamageStrongBound',
         'Straight': 'DamageStraight'}
UNID = 0.5   # cm of damage: a hit further than this from every row is left unidentified
F32 = lambda x: struct.unpack('f', struct.pack('f', x))[0]


def frames_timer(sec):
    """frames a hit-slow timer of `sec` stays on: on while t > 0, t -= 1/60 each frame, in f32"""
    t, dt, n = F32(sec), F32(1 / 60), 0
    while t > 0 and n < 999:
        n += 1
        t = F32(t - dt)
    return n


def dp_rows(db, pl, move):
    p = Path(db) / f'HeroGame/Content/DB/Character/Player/{pl}/Attack/{move}/DamageParam.json'
    d = json.loads(p.read_text(encoding='utf-8-sig'))
    out = {}
    for k, v in d.items():
        b, h = v['Group_Basic'], v['Group_HitSlow']
        out[k] = {'value': float(b['DamageValue']), 'combo': float(b['ComboPower']), 'guard_rate': float(b['GuardMitigationRate']),
                  'unguardable': b['Unguardable'] == '1', 'type': b['DamageType'], 'hits': int(v['連続ヒット']['ヒット回数']),
                  'hs': [float(h['HitSlowSecAttack']), float(h['HitSlowSecDamage']), float(h['HitSlowSecAttackAtGuard']), float(h['HitSlowSecDamageAtGuard'])]}
    return out


def main(obs_path, db, out_path):
    O = json.loads(Path(obs_path).read_text())
    pl = O['fighter']
    rows = {m: dp_rows(db, pl, m) for m in {s[0] for s in SCEN.values()}}
    # max health: first hits are unscaled
    hp_est = []
    allhits = []
    # held-out recordings (label ends in ' ho') are for --sim-check only
    O['obs'] = [o for o in O['obs'] if not o['label'].endswith(' ho')]
    # the phase-4 frame-advantage runs ('adv', and 'lag' for the jump's input lag) end in jumps that cut the
    # reactions short: --sim-check reads them for the free frames, the fit doesn't
    O['obs'] = [o for o in O['obs'] if o['label'].split()[0] not in ('adv', 'lag')]
    for o in O['obs']:
        sc = o['label'].split()[0]
        move, state = SCEN[sc]
        hs = H.hits(o)
        for h in hs:
            h['move'], h['state'], h['label'] = move, state, o['label']
        allhits.append((o, hs))
    # name each hit's row by damage, walking combo scaling 1 - k*S; fit k on the way (grid search)
    def assign(k, hp, kg=None):
        err, named = 0.0, []
        for o, hs in allhits:
            S, prev = 0.0, None
            for h in hs:
                R = rows[h['move']]
                best = None
                for name, r in R.items():
                    guard = h['guard'] and not r['unguardable']
                    kk = kg if guard and kg is not None else k
                    pred = r['value'] * max(0.0, 1 - kk * S) * (r['guard_rate'] if guard else 1)
                    e = abs(pred - h['dmg'] * 250 / hp)
                    score = e
                    # the reaction names the DamageType (a guard shows Guard instead)
                    if not guard and h['react'] and REACT.get(r['type']) not in (None, h['react']):
                        score += 5
                    # a single-hit row can't land twice in a row
                    if name == prev and r['hits'] == 1:
                        score += 5
                    if best is None or score < best[0]:
                        best = (score, name, pred, e)
                err += best[3] ** 2
                named.append((h, best[1], best[2]))
                S += R[best[1]]['combo']
                prev = best[1]
        return err, named
    _, first = assign(0.0, 250.0)
    hp = statistics.median(250 * rows[h['move']][row]['value'] / h['dmg'] for h, row, p in first
                           if h['k'] == 0 and not h['guard'] and abs(p - h['dmg']) < 0.1 * p)
    hp = round(hp, 2)
    best = None
    for k1000 in range(0, 101):
        e, _ = assign(k1000 / 2000, hp)
        if best is None or e < best[0]:
            best = (e, k1000 / 2000)
    k = best[1]
    best = None
    for k1000 in range(0, 101):
        e, _ = assign(k, hp, k1000 / 2000)
        if best is None or e < best[0]:
            best = (e, k1000 / 2000)
    kg = best[1]
    _, named = assign(k, hp, kg)
    unid = [(h, row, p) for h, row, p in named if abs(p - h['dmg'] * 250 / hp) > UNID]
    named = [x for x in named if x not in unid]
    dmg_err = [abs(p - h['dmg'] * 250 / hp) for h, _, p in named]
    # hit stop: dummy and attacker frames vs the timer rule
    hs_d, hs_a = [], []
    for h, row, _ in named:
        r = rows[h['move']][row]
        g = h['guard'] and not r['unguardable']
        sd, sa = (r['hs'][3], r['hs'][2]) if g else (r['hs'][1], r['hs'][0])
        if h['dhs_at'] == 0:
            hs_d.append((h['dhs'], frames_timer(sd), row, h['label']))
        if h['ahs_at'] == 1:
            hs_a.append((h['ahs'], frames_timer(sa) - 1, row, h['label']))
    # push gap: the capsule gap at the first contact of a grounded jab
    gaps = [h['gap'] for h, row, _ in named if h['k'] == 0 and h['state'] in ('ground', 'guard') and h['move'] == 'Melee']
    # reactions: per (move, row, state) the measured curves
    react = {}
    bounds = O.get('bounds')
    byl = {o['label']: o for o in O['obs']}

    def walled(h, margin=3.0):
        """the dummy's center reaches a stage wall during this reaction (its curve is clipped there)"""
        o = byl[h['label']]
        if not bounds or 'origin' not in o:
            return False
        (ox, oy, _), (ux, uy) = o['origin'], o['dir']
        for f in o['frames'][h['f']:h['f'] + h['frames'] + 1]:
            a, l = f['d'][0], f['d'][1]
            x, y = ox + a * ux - l * uy, oy + a * uy + l * ux
            if x < bounds[0] + margin or x > bounds[1] - margin or y < bounds[2] + margin or y > bounds[3] - margin:
                return True
        return False

    for h, row, _ in named:
        key = f"{h['move']}/{row}/{h['state']}"
        react.setdefault(key, []).append({
            'label': h['label'], 'k': h['k'], 'act': h['react'], 'frames': h['frames'], 'cut': h['cut'], 'z0': round(h['z0'], 2),
            'curve': h['curve'], 'wall': walled(h),
        })
    # tech: the dummy's recover (DamageDownRecover) after the last hit, mashing jump vs not
    tech = {}
    for o, hs in allhits:
        if not hs:
            continue
        fr, last = o['frames'], hs[-1]['f']
        rec = next((i - last for i in range(last, len(fr)) if fr[i]['da'] == 'DamageDownRecover'), None)
        idle = next((i - last for i in range(last + 1, len(fr)) if fr[i]['da'] == 'Idle'), None)
        tech[o['label']] = {'recover_after': rec, 'idle_after': idle}
    whiffs = [o['label'] for o, hs in allhits if not hs]
    # the air dummy: its jump (z per frame, jump pressed with the attacker's first press) and its acts
    air = next(o for o, _ in allhits if o['label'] == 'air lead 0')
    air_jump = {'z': [round(f['d'][2], 2) for f in air['frames']], 'act': [f['da'] for f in air['frames']]}
    measured_rows = {f"{m}/{r}" for m, r in ((h['move'], row) for h, row, _ in named)}
    all_rows = {f'{m}/{r}' for m, R in rows.items() for r in R}
    out = {
        'build': O['build'], 'fighter': pl, 'dummy': O['dummy'],
        'hp': hp,
        'combo': {'rule': 'scale = 1 - k * (sum of ComboPower of earlier hits in the string); a guarded string uses k_guard', 'k': k, 'k_guard': kg,
                  'err_max': round(max(dmg_err), 3), 'err_mean': round(statistics.mean(dmg_err), 3), 'n': len(dmg_err)},
        'chip': {'rule': 'blocked damage = DamageValue * GuardMitigationRate * combo scale; Unguardable rows ignore guard'},
        'hitstop': {
            'rule_dummy': 'frames = count of frames a HitSlowSecDamage(+AtGuard) timer stays above 0, -1/60 per frame (f32)',
            'rule_attacker': 'same with HitSlowSecAttack(+AtGuard), starting one frame after the hit, one frame shorter',
            'dummy': [{'got': g, 'rule': p, 'row': r, 'label': l} for g, p, r, l in hs_d],
            'attacker': [{'got': g, 'rule': p, 'row': r, 'label': l} for g, p, r, l in hs_a],
        },
        'push_gap': {'cm': round(statistics.median(gaps), 2), 'n': len(gaps), 'min': min(gaps), 'max': max(gaps)},
        'reactions': react,
        'tech': tech,
        'whiffs': whiffs,
        'air_jump': air_jump,
        'stage': {'name': O.get('stage'), 'bounds': bounds, 'rule': 'fighter centers stay inside these world x/y bounds (measured by walking into each side)'},
        'hits': [{'label': h['label'], 'k': h['k'], 'f': h['f'], 'row': f"{h['move']}/{row}", 'dmg': round(h['dmg'] * 250 / hp, 3), 'pred': round(p, 3)} for h, row, p in named],
        'unidentified': [{'label': h['label'], 'k': h['k'], 'dmg': round(h['dmg'] * 250 / hp, 3), 'dhs': h['dhs'], 'react': h['react']} for h, _, _ in unid],
        'unmeasured': sorted(all_rows - measured_rows),
    }
    Path(out_path).parent.mkdir(parents=True, exist_ok=True)
    Path(out_path).write_text(json.dumps(out, ensure_ascii=False, separators=(',', ':')))
    d_ok = sum(g == p for g, p, *_ in hs_d)
    a_ok = sum(g == p for g, p, *_ in hs_a)
    print(f'hp {hp}  combo k {k} guard {kg}  dmg err max {max(dmg_err):.3f} mean {statistics.mean(dmg_err):.3f} over {len(dmg_err)} hits')
    print(f'hitstop dummy {d_ok}/{len(hs_d)} exact, attacker {a_ok}/{len(hs_a)} exact')
    for g, p, r, l in hs_d + hs_a:
        if g != p:
            print('  miss', l, r, 'got', g, 'rule', p)
    print('push gap', out['push_gap'])
    print('tech', tech)
    print('whiffs', whiffs)
    print('unidentified', out['unidentified'])
    print('unmeasured rows', len(out['unmeasured']), 'of', len(all_rows))


if __name__ == '__main__':
    main(*sys.argv[1:4])
