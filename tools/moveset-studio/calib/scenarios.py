"""Calibration scenarios: P1 (pad 0) attacks, P2 (pad 1) is the dummy.

Every scenario starts by spacing the two fighters with `space()` (closed
loop on the Lua target distance; position writes don't stick in this game)
and ends with both back in Idle. rec.py records every frame.
"""


def idle(row, k):
    return row.get(k, {}).get('act') in ('Idle', None) and row.get(k, {}).get('kb') == 0


def space(r, pads, P, dist, tol=4.0, limit=900):
    """Walk P1 to `dist` cm from P2, always finishing with a forward walk (a
    back-off turns the fighter around), then wait until both are idle."""
    calm = 0
    d = r.step(1, 'space')[-1].get('s0', {}).get('dist', 0)
    if d < dist + 40:
        pads[0].stick(P.DOWN)
        for _ in range(240):
            d = r.step(1, 'space')[-1].get('s0', {}).get('dist', 0)
            if d > dist + 120:
                break
        pads[0].stick(P.NEUTRAL)
        r.step(20, 'space')
    for _ in range(limit):
        row = r.step(1, 'space')[-1]
        d = row.get('s0', {}).get('dist')
        if d is None:
            continue
        e = d - dist
        if e <= tol:
            pads[0].stick(P.NEUTRAL)
            calm = calm + 1 if idle(row, 's0') and idle(row, 's1') else 0
            if calm >= 20:
                return d
        else:
            calm = 0
            m = max(0.3, min(1.0, abs(e) / 150.0))
            pads[0].stick((0.0, m if e > 0 else 0.0))
    pads[0].stick(P.NEUTRAL)
    return None


def wait_idle(r, limit=400, tag='after'):
    calm = 0
    for _ in range(limit):
        row = r.step(1, tag)[-1]
        calm = calm + 1 if idle(row, 's0') and idle(row, 's1') else 0
        if calm >= 30:
            return


def press(r, pad, btns, frames=2, tag='press'):
    pad.hold(*btns)
    r.step(frames, tag)
    pad.release(*btns)


def mash(r, pad, btns, frames, every=6, tag='mash'):
    for i in range(frames):
        if i % every == 0:
            pad.hold(*btns)
        elif i % every == 2:
            pad.release(*btns)
        r.step(1, tag)
    pad.release(*btns)


# ---- scenarios -------------------------------------------------------------

def reach(r, pads, P):
    """Jab 1 at a ladder of spacings: first-hit frame and hit/miss vs distance."""
    for d in (220, 190, 170, 150, 135, 120, 100, 80):
        r.mark(f'reach {d}')
        space(r, pads, P, d)
        press(r, pads[0], (P.NATTACK,))
        wait_idle(r)


def chain(r, pads, P):
    """Mashed ground Melee chain on a standing dummy (all steps, combo scaling)."""
    for d in (110, 150):
        r.mark(f'chain {d}')
        space(r, pads, P, d)
        mash(r, pads[0], (P.NATTACK,), 240)
        wait_idle(r)


def chain_guard(r, pads, P):
    """Same chain on a guarding dummy (block, pushback, guard damage)."""
    r.mark('chain_guard 110')
    space(r, pads, P, 110)
    pads[1].hold(P.GUARD)
    r.step(10, 'guard')
    mash(r, pads[0], (P.NATTACK,), 240)
    pads[1].release(P.GUARD)
    wait_idle(r)


def ub_guard(r, pads, P):
    """Unguardable on a guarding dummy (guard break)."""
    r.mark('ub_guard 130')
    space(r, pads, P, 130)
    pads[1].hold(P.GUARD)
    r.step(10, 'guard')
    press(r, pads[0], (P.GUARD, P.NATTACK), 3)
    r.step(120, 'after')
    pads[1].release(P.GUARD)
    wait_idle(r)


def quirks(r, pads, P):
    """Quirk 1 / Quirk 2 at close and mid range."""
    for name, btn in (('q1', P.QUIRKTEC1), ('q2', P.QUIRKTEC2)):
        for d in (150, 400):
            r.mark(f'{name} {d}')
            space(r, pads, P, d)
            press(r, pads[0], (btn,), 3)
            wait_idle(r, limit=500)


def air(r, pads, P):
    """Dummy jumps as P1 jabs: airborne hit (launch, gravity, landing)."""
    for lead in (0, 6):
        r.mark(f'air lead {lead}')
        space(r, pads, P, 120)
        pads[1].hold(P.JUMP)
        r.step(lead or 1, 'jump')
        pads[0].hold(P.NATTACK)
        r.step(2, 'press')
        pads[0].release(P.NATTACK)
        pads[1].release(P.JUMP)
        wait_idle(r)


def tech_run(r, pads, P, label, d):
    """Chain into knockdown; the dummy mashes jump only while it is being hit
    (a Damage* act), so it never jumps out of a standing state."""
    r.mark(label)
    space(r, pads, P, d)
    hit = False
    for i in range(300):
        pads[0].hold(P.NATTACK) if i % 6 == 0 and i < 200 else None
        if i % 6 == 2:
            pads[0].release(P.NATTACK)
        if hit and i % 4 == 0:
            pads[1].hold(P.JUMP)
        elif i % 4 == 2:
            pads[1].release(P.JUMP)
        row = r.step(1, 'tech')[-1]
        hit = str(row.get('s1', {}).get('act', '')).startswith('Damage')
    pads[0].release(P.NATTACK)
    pads[1].release(P.JUMP)
    wait_idle(r)


def tech(r, pads, P):
    tech_run(r, pads, P, 'tech 110', 110)


def bounds(r, pads, P):
    """P1 walks into each side of the stage: the stage walls (min/max of its position)."""
    r.mark('bounds')
    for st in ((1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)):
        pads[0].stick(st)
        r.step(600, 'bounds')
    pads[0].stick(P.NEUTRAL)
    wait_idle(r)


def holdout(r, pads, P):
    """Spacings the fit never sees (labels end in ' ho'): --sim-check reports them apart."""
    for d in (160, 140, 110):
        r.mark(f'reach {d} ho')
        space(r, pads, P, d)
        press(r, pads[0], (P.NATTACK,))
        wait_idle(r)
    r.mark('chain 130 ho')
    space(r, pads, P, 130)
    mash(r, pads[0], (P.NATTACK,), 240)
    wait_idle(r)
    r.mark('chain_guard 140 ho')
    space(r, pads, P, 140)
    pads[1].hold(P.GUARD)
    r.step(10, 'guard')
    mash(r, pads[0], (P.NATTACK,), 240)
    pads[1].release(P.GUARD)
    wait_idle(r)
    for name, btn, d in (('q1', P.QUIRKTEC1, 200), ('q2', P.QUIRKTEC2, 250)):
        r.mark(f'{name} {d} ho')
        space(r, pads, P, d)
        press(r, pads[0], (btn,), 3)
        wait_idle(r, limit=500)
    tech_run(r, pads, P, 'tech 130 ho', 130)


ALL = ['bounds', 'reach', 'chain', 'chain_guard', 'ub_guard', 'quirks', 'air', 'tech', 'holdout']
REST = ALL[1:]


def prj(r, pads, P):
    """Projectile moves with their flight recorded (rec.py --prj): Quirk 1 / Quirk 2 at new spacings, a
    jab chain (jab 3 throws PrjMelee3_Ground), and held-out spacings."""
    for name, btn, ds in (('q2', P.QUIRKTEC2, (100, 200, 300, 175)), ('q1', P.QUIRKTEC1, (120, 250, 320, 175))):
        for d in ds:
            r.mark(f'{name} {d}' + (' ho' if d == 175 else ''))
            space(r, pads, P, d)
            press(r, pads[0], (btn,), 3)
            wait_idle(r, limit=500)
    r.mark('chain 120')
    space(r, pads, P, 120)
    mash(r, pads[0], (P.NATTACK,), 240)
    wait_idle(r)



# ---- phase 4: frame advantage ------------------------------------------------
# Both fighters act as soon as they can: each mashes jump (pressed every other frame, 1 frame on) and the
# first JumpBegin is its first free frame, less the jump's input lag (the 'lag' runs). The attacker starts
# mashing once its move's hitboxes are done (from the sim: jab f20, Quirk 1 f41, Quirk 2 f45), so a jump
# cancel can't cut the move short; the dummy starts on its first hit or block. A guarding dummy keeps guard
# held while it mashes.

ADV_FROM = {'jab': 20, 'q1': 41, 'q2': 45, 'ub': 30}


BLOCKS = {'jab': 1, 'q1': 1, 'q2': 3}


def adv_run(r, pads, P, label, mv, dist, guard):
    btn = {'jab': (P.NATTACK,), 'q1': (P.QUIRKTEC1,), 'q2': (P.QUIRKTEC2,), 'ub': (P.GUARD, P.NATTACK)}[mv]
    r.mark(label)
    space(r, pads, P, dist)
    if guard:
        pads[1].hold(P.GUARD)
        r.step(10, 'guard')
    pads[0].hold(*btn)
    r.step(3, 'press')
    pads[0].release(*btn)
    hit = False
    done = [False, False]
    left = None
    # a dummy holding guard never jumps: it lets go of guard once it has blocked the move's hits (its health
    # drops by the chip damage each time), then mashes jump like the hit runs
    blocked, hp = 0, None
    for i in range(3, 420):
        for k, go in ((0, i >= ADV_FROM[mv]), (1, hit)):
            if done[k]:
                continue
            if go and i % 2 == 0:
                pads[k].hold(P.JUMP)
            else:
                pads[k].release(P.JUMP)
        row = r.step(1, 'adv')[-1]
        a1 = str(row.get('s1', {}).get('act', ''))
        h1 = row.get('s1', {}).get('hp')
        if guard:
            if hp is not None and h1 is not None and 0.5 > hp - h1 > 1e-6:
                blocked += 1
                if blocked >= BLOCKS[mv]:
                    pads[1].release(P.GUARD)
                    hit = True
            hp = h1
        else:
            hit = hit or a1.startswith('Damage')
        for k in (0, 1):
            if str(row.get(f's{k}', {}).get('act', '')).startswith('Jump'):
                done[k] = True
                pads[k].release(P.JUMP)
        if done[0] and done[1] and left is None:
            left = 30
        if left is not None:
            left -= 1
            if left <= 0:
                break
    pads[0].release(P.JUMP)
    pads[1].release(P.JUMP, P.GUARD)
    wait_idle(r, limit=500)


def adv(r, pads, P):
    """Frame advantage on hit and on block, plus the jump's input lag. Held-out runs end in ' ho'."""
    for k in range(3):
        r.mark(f'lag jump {k}')
        r.step(20, 'idle')
        press(r, pads[0], (P.JUMP,), 1)
        wait_idle(r)
    for mv, d, guard, ho in (('jab', 120, False, False), ('jab', 120, True, False), ('q1', 150, False, False),
                             ('q1', 150, True, False), ('q2', 150, False, False), ('q2', 150, True, False),
                             ('ub', 130, False, False),
                             ('jab', 140, False, True), ('q1', 200, True, True), ('q2', 250, False, True)):
        adv_run(r, pads, P, f"adv {mv} {d} {'block' if guard else 'hit'}" + (' ho' if ho else ''), mv, d, guard)


def adv_block(r, pads, P):
    """The block runs again (the dummy lets go of guard after blocking), plus a held-out jab block."""
    for mv, d, ho in (('jab', 120, False), ('q1', 150, False), ('q2', 150, False), ('jab', 140, True), ('q1', 200, True)):
        adv_run(r, pads, P, f"adv {mv} {d} block" + (' ho' if ho else ''), mv, d, True)


def all(r, pads, P):
    for n in ALL:
        globals()[n](r, pads, P)


def rest(r, pads, P):
    for n in REST:
        globals()[n](r, pads, P)
