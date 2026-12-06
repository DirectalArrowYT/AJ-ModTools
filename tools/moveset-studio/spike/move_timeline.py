#!/usr/bin/env python3
"""Phase 0 spike: print one AJ move's whole timeline from the game files.

Joins the four layers of a move (see research/commands-and-attacks.md):
  Lua   ActionAttack<Name>.lua     which DB step (InitializeActionAttack) and which anim id (PlayAnimation)
  table DA_AnimTable_PlNN          anim id -> AM_ montage
  AM_   montage notifies           when things happen (hit windows, cancels, projectiles, effects, speed)
  DB    Attack/<Name>/*.json       hitboxes per step, and what each hit does

usage: move_timeline.py Pl02 Melee [--fmcli PATH] [--game aj] [--work DIR] [--memmax 6G] [--force]
fmcli is FModel's headless CLI (FModel.Cli). Exports are cached in --work; nothing is written to the game.
Times are montage seconds; frames are game frames at 60 fps after ANS_AnimSpeed (speeds with no value
in the asset use the class default, which we do not know yet: marked '?', counted as 1.0).
"""
import argparse, glob, json, os, re, shutil, subprocess, sys
from pathlib import Path

FPS = 60.0
C = 'HeroGame/Content'


def fmcli(a, *args):
    cmd = [a.fmcli, a.game, *args]
    if a.memmax and shutil.which('systemd-run'):
        cmd = ['systemd-run', '--user', '--scope', '-q', '-p', 'MemoryMax=' + a.memmax] + cmd
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.returncode: sys.exit('fmcli failed: ' + ' '.join(args) + '\n' + r.stderr[-800:])


def load_json_any(path):
    """fmcli may write several packages' exports into one file (same asset in several paks): last wins."""
    s = Path(path).read_text(encoding='utf-8-sig'); dec = json.JSONDecoder(); i = 0; out = []
    while i < len(s):
        while i < len(s) and s[i].isspace(): i += 1
        if i >= len(s): break
        try: o, i = dec.raw_decode(s, i)
        except json.JSONDecodeError:
            break   # fmcli writes every copy to one path without truncating: a longer copy's tail is left behind
        out.append(o)
    return out


def export(a, kind, pattern, sub):
    d = Path(a.work) / sub
    if a.force or not any(d.rglob('*')) if d.exists() else True:
        fmcli(a, kind, pattern, '-o', str(d))
    return d


def lua_plan(text):
    """Per Lua function, in order: ('step', n) for InitializeActionAttack(n), ('anim', key) for anim ids."""
    funcs = {}; cur = None
    for line in text.splitlines():
        code = line.split('--', 1)[0]
        m = re.match(r'\s*function\s+([\w.:]+)\s*\(', code)
        if m: cur = m.group(1); funcs[cur] = []; continue
        if cur is None: continue
        for m in re.finditer(r'InitializeActionAttack\(\s*(\d+)\s*\)', code): funcs[cur].append(('step', int(m.group(1))))
        for m in re.finditer(r'"E\w+AnimationId::(\w+)"', code): funcs[cur].append(('anim', m.group(1)))
        for m in re.finditer(r'\b(Attack\.\w+Cancel\w*|Projectile\.\w+|Sleep)\s*\(([^)]*)\)', code):
            if m.group(1) != 'Sleep': funcs[cur].append(('call', m.group(1) + '(' + m.group(2).strip() + ')'))
    return {k: v for k, v in funcs.items() if v}


def short(props):
    s = json.dumps(props, ensure_ascii=False, separators=(',', ':'))
    s = re.sub(r'"(UseCustomAttackCommand|CancelPattern)":"[\w:]*None"', '', s)
    return s if len(s) < 140 else s[:137] + '...'


def montage(path):
    exports = [e for o in load_json_any(path) for e in (o if isinstance(o, list) else [o])]
    am = [e for e in exports if e.get('Type') == 'AnimMontage'][-1]['Properties']
    objs = {e['Name']: e.get('Properties', {}) for e in exports if e.get('Type') != 'AnimMontage'}
    notes = []
    for n in am.get('Notifies', []):
        ref = n.get('NotifyStateClass') or n.get('Notify') or {}
        m = re.search(r":(\w+)'", ref.get('ObjectName', '')) if ref else None
        notes.append((float(n['LinkValue']), float(n.get('Duration', 0.0)), n['NotifyName'],
                      objs.get(m.group(1), {}) if m else {}))
    notes.sort(key=lambda x: (x[0], x[2]))
    # time -> game frame through ANS_AnimSpeed windows
    speeds = [(t, t + d, p.get('Speed')) for t, d, nm, p in notes if nm == 'ANS_AnimSpeed']
    def frame(t):
        real = 0.0; x = 0.0
        edges = sorted({0.0, t} | {e for s in speeds for e in s[:2] if e < t})
        for lo, hi in zip(edges, edges[1:]):
            mid = (lo + hi) / 2; sp = 1.0
            for s0, s1, v in speeds:
                if s0 <= mid < s1 and v: sp = float(v)
            real += (hi - lo) / sp
        return real * FPS + 1   # one-based game frames
    unknown = any(v is None for _, _, v in speeds)
    secs = [(s['SectionName'], float(s['LinkValue']), s.get('NextSectionName')) for s in am.get('CompositeSections', [])]
    return float(am['SequenceLength']), secs, notes, frame, unknown


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('fighter'); ap.add_argument('attack')
    ap.add_argument('--fmcli', default=os.environ.get('FMCLI', 'fmcli')); ap.add_argument('--game', default='aj')
    ap.add_argument('--work', default=None); ap.add_argument('--memmax', default='6G'); ap.add_argument('--force', action='store_true')
    a = ap.parse_args(); pl, atk = a.fighter, a.attack
    a.work = a.work or os.path.join(os.environ.get('TMPDIR_MS', '.'), 'ms_cache', pl)

    db = export(a, 'raw', f'{C}/DB/Character/Player/{pl}/Attack/{atk}/*', f'db_{atk}')
    lua = export(a, 'raw', f'{C}/Script/Character/Player/{pl}/Battle/Action/Attack/ActionAttack{atk}.lua', f'lua_{atk}')
    tab = export(a, 'json', f'{C}/Character/Common/AnimTable/DA_AnimTable_{pl}.uasset', 'table')

    table = {}
    for o in load_json_any(next(tab.rglob('*.json'))):
        for e in (o if isinstance(o, list) else [o]):
            for row in e.get('Properties', {}).get('Data', []):
                table[row['Key']] = row['Value']['AssetPathName'].split('.')[0]
    def dbf(name):
        f = list(db.rglob(name)); return json.loads(f[0].read_text(encoding='utf-8-sig')) if f else {}
    hit, dmg = dbf('AttackParam.json'), dbf('DamageParam.json')

    lf = list(lua.rglob('*.lua'))
    plan = lua_plan(lf[0].read_text(encoding='utf-8', errors='replace')) if lf else {}
    print(f'# {pl} {atk}\n\n## Lua: steps and anims per function')
    keys = []
    for fn, ev in plan.items():
        print(f'  {fn}: ' + ', '.join(f'step {v}' if k == 'step' else (v if k == 'anim' else v) for k, v in ev))
        keys += [v for k, v in ev if k == 'anim' and v not in keys]

    print('\n## Montages')
    for key in keys:
        path = table.get(key)
        if not path: print(f'\n### {key}: not in DA_AnimTable_{pl}'); continue
        am_dir = export(a, 'json', C + path.replace('/Game', '', 1) + '.uasset', 'am_' + key)
        L, secs, notes, frame, unk = montage(next(am_dir.rglob('*.json')))
        print(f'\n### {key} -> {path.rsplit("/", 1)[1]}  length {L:.3f}s = {frame(L) - 1:.0f} frames'
              + ('  (some ANS_AnimSpeed values unknown)' if unk else ''))
        print('  sections: ' + ', '.join(f'{n}@{t:.3f}->{nx}' for n, t, nx in secs))
        for t, d, nm, p in notes:
            fr = f'f{frame(t):5.1f}' + (f'-{frame(t + d):5.1f}' if d else '       ')
            print(f'  {t:6.3f}s {("+%.3f" % d) if d else "      "}  {fr}  {nm:34} {short(p) if p else ""}')

    print('\n## AttackParam steps (step i = <Attack>_Ground_<i+1>)')
    for step, v in hit.items():
        for c in v.get('コリジョン', []):
            o = c.get('相対座標', {})
            print(f'  {step:24} {c.get("ソケット"):12} {c.get("形状")} r={c.get("半径"):>4} '
                  f'off=({o.get("X")},{o.get("Y")},{o.get("Z")})  dmg row {c.get("ダメージ設定")}')
    print('\n## DamageParam rows')
    for row, v in dmg.items():
        if not isinstance(v, dict): continue
        b = v.get('Group_Basic', {}); hs = v.get('Group_HitSlow', {})
        print(f'  {row:28} dmg {b.get("DamageValue"):>4} {b.get("DamageType"):16} power {b.get("DamagePower")} '
              f'+{b.get("AdditionalFrame")}f  hitstop {hs.get("HitSlowSecAttack")}s  guardbreak {b.get("GuardBreakValue")}')


if __name__ == '__main__':
    main()
