"""overlay.py on small made-up DB JSON (no game data)."""
import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / 'devloop'))
import overlay as O  # noqa: E402

ATTACKS = {k: [] for k in ('Melee_Ground_1', 'Melee_Ground_2', 'Melee_Air_1', 'ExMelee_Air_1',
                           'Unique2_Ground_1', 'Unique2_Ground_2', 'UniqueCharge2_Ground_1')}


class Overlay(unittest.TestCase):
    def test_guess_keys(self):
        g = lambda n: O.guess_keys(n, ATTACKS)  # noqa: E731
        self.assertEqual(g('AM_at002_Attack1_2'), ['Melee_Ground_2'])
        self.assertEqual(g('AM_at010_Attack1Air_1'), ['Melee_Air_1'])
        self.assertEqual(g('AM_at020_ExAttack1Air_1'), ['ExMelee_Air_1'])
        self.assertEqual(g('AM_sa010_AttackUnique2_0'), ['Unique2_Ground_1', 'Unique2_Ground_2'])
        self.assertEqual(g('AM_sa011_AttackUnique2Charge_0'), ['UniqueCharge2_Ground_1'])
        self.assertEqual(g('AM_xx000_Idle'), [])
        self.assertEqual(g('AM_at000_AttackParkour_0'), [])

    def test_attacks_and_build(self):
        with tempfile.TemporaryDirectory() as t:
            db = Path(t)
            (db / 'Attack' / 'Melee').mkdir(parents=True)
            (db / 'Projectile').mkdir()
            ap = {'Melee_Ground_1': {'コリジョン': [{'ソケット': 'R_hand', '形状': '球', '半径': '30',
                                                  '相対座標': {'X': '1', 'Y': '2', 'Z': '3'}}]},
                  'NotAnAttack': {'x': 1}}
            (db / 'Attack' / 'Melee' / 'AttackParam.json').write_text('﻿' + json.dumps(ap), encoding='utf-8')
            (db / 'CharacterParam.json').write_text(json.dumps({'CapsuleSize': {'Radius': 38, 'HalfHeight': 88}}))
            (db / 'Projectile' / 'PrjA.json').write_text(json.dumps(
                {'パラメータ': {'寿命': '0.5', 'スケール': {'開始性能': '1', '最終性能': '4'}}}))
            mj = db / 'AM_at001_Attack1_1.json'
            mj.write_text(json.dumps([{'Type': 'ANS_AttackMelee'}]))
            out = O.build('Pl99', db, [('AM_at001_Attack1_1', mj)])
        self.assertEqual(out['capsule'], {'radius': 38.0, 'half_height': 88.0})
        self.assertEqual(out['attacks'], {'Melee_Ground_1': [
            {'socket': 'R_hand', 'shape': 'sphere', 'radius': 30.0, 'offset': [1.0, 2.0, 3.0], 'damage': ''}]})
        self.assertEqual(out['montages'], {'AM_at001_Attack1_1': ['Melee_Ground_1']})
        self.assertEqual(out['projectiles']['PrjA']['lifetime'], 0.5)
        self.assertEqual(out['projectiles']['PrjA']['scale_end'], 4.0)


if __name__ == '__main__':
    unittest.main()
