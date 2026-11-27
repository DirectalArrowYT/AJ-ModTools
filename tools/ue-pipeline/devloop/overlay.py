"""Gameplay overlay data for the editor preview, built from a fighter's DB JSON (HeroGame/Content/DB/...).

The game keeps hitboxes, the body capsule and projectile settings in plain JSON with Japanese keys. This module
turns them into one small English JSON per fighter that the AJDevTools editor module draws in animation previews:

  {"fighter": "Pl01",
   "capsule": {"radius": 38, "half_height": 88},
   "attacks": {"Melee_Ground_1": [{"socket": "R_hand", "shape": "sphere", "radius": 30, "offset": [0, 0, 0],
                                   "damage": "..."}], ...},
   "montages": {"AM_at001_Attack1_1": ["Melee_Ground_1"], ...},     # one key per ANS_AttackMelee, in time order
   "projectiles": {"PrjUnique1_Ground1": {"lifetime": 0.6, "scale_start": 1.0, "scale_end": 5.0, ...}}}

Which attack entry a montage uses is decided in the game's code, not in data, so "montages" is a guess from the
montage name (AM_at002_Attack1_2 -> Melee_Ground_2, AM_sa031_AttackUnique2Air_1 -> Unique2_Air_*). An
ANS_AttackMelee with a MeleeName set uses that name instead, and so does the editor overlay.
"""
import json
import re
from pathlib import Path

SHAPES = {'球': 'sphere', 'カプセル': 'capsule', '箱': 'box', 'ボックス': 'box'}


def load(p):
    try:
        return json.loads(Path(p).read_text(encoding='utf-8-sig'))
    except (OSError, ValueError):
        return None


def num(x, d=0.0):
    try:
        return float(x)
    except (TypeError, ValueError):
        return d


def vec(v):
    v = v if isinstance(v, dict) else {}
    return [num(v.get('X')), num(v.get('Y')), num(v.get('Z'))]


def attacks_of(d):
    out = {}
    for k, v in (d or {}).items():
        if not isinstance(v, dict) or not isinstance(v.get('コリジョン'), list):
            continue
        out[k] = [{'socket': c.get('ソケット', ''), 'shape': SHAPES.get(c.get('形状', ''), c.get('形状', '')),
                   'radius': num(c.get('半径')), 'offset': vec(c.get('相対座標')), 'damage': c.get('ダメージ設定', '')}
                  for c in v['コリジョン'] if isinstance(c, dict)]
    return out


def projectile_of(d):
    p = (d or {}).get('パラメータ') or {}
    s = p.get('スケール') or {}
    return {'lifetime': num(p.get('寿命')), 'kind': p.get('種別', ''), 'purpose': p.get('仕様用途', ''),
            'scale_start': num(s.get('開始性能'), 1.0), 'scale_end': num(s.get('最終性能'), 1.0),
            'scale_time': num(s.get('開始～最終への到達時間'))}


RX_NAME = re.compile(r'^AM_(?:[a-z]{2}\d{3}_)?(Ex)?Attack(.*)$')


def guess_keys(montage, attacks):
    """attack keys a montage most likely uses, in order (see the module doc)"""
    m = RX_NAME.match(montage)
    if not m:
        return []
    ex, s = m.group(1) or '', m.group(2)
    air = 'Air' in s
    charge = 'Charge' in s
    s = s.replace('Air', '').replace('Charge', '')
    m2 = re.match(r'^([A-Za-z]*?)(\d*)(?:_(\d+))?(?:_.*)?$', s)
    if not m2:
        return []
    word, n, idx = m2.group(1), m2.group(2), m2.group(3)
    if not word and n == '1':
        word, n = 'Melee', ''
    if charge:
        word += 'Charge'
    ga = 'Air' if air else 'Ground'
    for base in (ex + word + n, ex + word):
        keys = sorted(k for k in attacks if k.startswith('%s_%s_' % (base, ga)))
        if not keys:
            keys = sorted(k for k in attacks if k == base or k.startswith(base + '_'))
        if keys:
            one = '%s_%s_%s' % (base, ga, idx)
            return [one] if idx and idx != '0' and one in attacks else keys
    return []


def melee_count(montage_json):
    d = load(montage_json) or []
    return sum(1 for e in d if isinstance(e, dict) and e.get('Type') == 'ANS_AttackMelee')


def build(fighter, db_dir, montages=()):
    """db_dir: the fighter's DB folder (…/DB/Character/Player/PlNN). montages: [(name, montage json path)]"""
    db = Path(db_dir)
    attacks = {}
    for f in sorted(db.glob('Attack/*/AttackParam.json')):
        attacks.update(attacks_of(load(f)))
    cp = ((load(db / 'CharacterParam.json') or {}).get('CapsuleSize')) or {}
    out = {'fighter': fighter,
           'capsule': {'radius': num(cp.get('Radius'), 0), 'half_height': num(cp.get('HalfHeight'), 0)},
           'attacks': attacks, 'montages': {},
           'projectiles': {f.stem: projectile_of(load(f)) for f in sorted(db.glob('Projectile/*.json'))}}
    for name, mj in montages:
        if melee_count(mj):
            keys = guess_keys(name, attacks)
            if keys:
                out['montages'][name] = keys
    return out


if __name__ == '__main__':
    import sys
    print(json.dumps(build(sys.argv[1], sys.argv[2]), indent=1, ensure_ascii=False))
