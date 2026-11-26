#!/usr/bin/env python3
"""Self-test with tiny synthetic files: python3 test_dbedit.py"""
import contextlib, io, os, sys, tempfile, unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import dbedit

GAUGE = '﻿{\r\n  "Health": {\r\n    "ゲージ最大量": "250",\r\n    "ゲージ初期値": "250"\r\n  }\r\n}\r\n'
DAMAGE = ('{\n\t"地上格闘1": {"Group_Basic": {"DamageValue": "7"}},\n\t"地上格闘2": {"Group_Basic": {"DamageValue": "7"}},\n'
          '\t"地上個性2 フィニッシュ": {"Group_Basic": {"DamageValue": "30"}}\n}\n')
ATTACK = '{"格闘": {"地上": [{"ダメージ": 120, "有効": true}, {"ダメージ": 90, "有効": false}]}}'


def put(root, rel, text):
    p = os.path.join(root, *rel.split('/'))
    os.makedirs(os.path.dirname(p), exist_ok=True)
    open(p, 'w', encoding='utf-8', newline='').write(text)
    return p


class T(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp()
        self.db = os.path.join(self.d, 'van', 'HeroGame', 'Content', 'DB')
        put(self.db, 'Character/Player/Pl01/GaugeParam.json', GAUGE)
        put(self.db, 'Character/Player/Pl01/Attack/Melee/DamageParam.json', DAMAGE)
        put(self.db, 'Character/Player/Pl01/AttackParam.json', ATTACK)
        self.out = os.path.join(self.d, 'out')

    def apply(self, edits, *extra):
        e = put(self.d, 'edits.txt', edits)
        o, err = io.StringIO(), io.StringIO()
        code = 0
        with contextlib.redirect_stdout(o), contextlib.redirect_stderr(err):
            try:
                dbedit.main(['apply', e, '--db', os.path.join(self.d, 'van'), '--out', self.out] + list(extra))
            except SystemExit as x:
                code = x.code
        return code, o.getvalue() + err.getvalue()

    def read(self, rel):
        return open(os.path.join(self.out, 'HeroGame', 'Content', 'DB', *rel.split('/')), 'rb').read()

    def test_apply(self):
        code, o = self.apply('== Fighter One (Pl01)\n'
                             '@ Character/Player/Pl01/GaugeParam.json\n'
                             'Health.{ゲージ最大量,ゲージ初期値}  250 -> 280\n'
                             '@ Character/Player/Pl01/Attack/Melee/DamageParam.json\n'
                             '{地上格闘1,地上格闘2}.Group_Basic.DamageValue  7 -> 8\n'
                             '地上個性2 フィニッシュ.Group_Basic.DamageValue  30 -> 36\n'
                             'Character/Player/Pl01/AttackParam.json  格闘.地上[0].ダメージ  120 -> 100\n'
                             'Character/Player/Pl01/AttackParam.json  格闘.地上[1].有効  false -> true\n')
        self.assertEqual(code, 0, o)
        g = self.read('Character/Player/Pl01/GaugeParam.json')
        self.assertTrue(g.startswith(b'\xef\xbb\xbf{\r\n  "Health"'))
        self.assertIn('"ゲージ初期値": "280"', g.decode('utf-8-sig'))
        d = self.read('Character/Player/Pl01/Attack/Melee/DamageParam.json').decode()
        self.assertIn('\t"地上格闘2": {\n\t\t"Group_Basic": {\n\t\t\t"DamageValue": "8"', d)
        self.assertIn('"DamageValue": "36"', d)
        a = self.read('Character/Player/Pl01/AttackParam.json').decode()
        self.assertIn('"ダメージ": 100,', a)
        self.assertIn('"有効": true', a)
        self.assertIn('地上格闘1.Group_Basic.DamageValue: 7 -> 8', o)

    def test_mismatch_writes_nothing(self):
        code, o = self.apply('Character/Player/Pl01/GaugeParam.json  Health.ゲージ最大量  300 -> 280\n'
                             'Character/Player/Pl01/GaugeParam.json  Health.ゲージ初期値  250 -> 280\n')
        self.assertEqual(code, 1)
        self.assertIn('expected 300, vanilla has "250"', o)
        self.assertFalse(os.path.exists(self.out))

    def test_english_keys(self):
        loc = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '..', 'locale')
        if not os.path.isfile(os.path.join(loc, 'ajlocale.py')):
            self.skipTest('locale not next to this tool')
        code, o = self.apply('Character/Player/Pl01/AttackParam.json  Melee.Ground[0].Damage  120 -> 110\n')
        self.assertEqual(code, 0, o)
        self.assertIn('"ダメージ": 110', self.read('Character/Player/Pl01/AttackParam.json').decode())


if __name__ == '__main__':
    unittest.main()
