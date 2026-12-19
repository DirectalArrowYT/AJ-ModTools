#!/usr/bin/env python3
"""Self-test with tiny synthetic files: python3 test_pakbuild.py"""
import contextlib, io, os, sys, tempfile, unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pakbuild


def put(root, rel, data):
    p = os.path.join(root, *rel.split('/'))
    os.makedirs(os.path.dirname(p), exist_ok=True)
    open(p, 'wb').write(data)


def run(*args):
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        pakbuild.main(list(args))
    return out.getvalue()


class T(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp()
        self.src = os.path.join(self.d, 'src')
        put(self.src, 'HeroGame/Content/DB/Character/Player/Pl01/GaugeParam.json', b'{"a": "1"}')
        put(self.src, 'HeroGame/Content/DB/Character/Player/Pl99/New.json', b'{"b": "2"}\n')
        put(self.src, 'HeroGame/Content/Script/Test/テスト.lua', b'print("hi")\n')
        self.van = os.path.join(self.d, 'dblist.txt')
        open(self.van, 'wb').write(b'A/A.json\r\nCharacter/Player/Pl01/GaugeParam.json\r\nZ/Z.json\r\n')

    def test_roundtrip(self):
        pak = os.path.join(self.d, 'zzz_Test_P.pak')
        o = run('build', self.src, pak, '--dblist', self.van, '--crlf')
        self.assertIn('+ Character/Player/Pl99/New.json', o)
        self.assertTrue(os.path.exists(pak[:-4] + '.sig'))
        info, files = pakbuild.read_pak(pak)
        self.assertEqual(info['problems'], [])
        self.assertEqual(info['mount'], '../../../HeroGame/Content/')
        got = {n: e['data'] for n, e in files}
        self.assertEqual(got['Script/Test/テスト.lua'], b'print("hi")\r\n')
        self.assertEqual(got['DB/dblist.txt'],
                         b'A/A.json\r\nCharacter/Player/Pl01/GaugeParam.json\r\nCharacter/Player/Pl99/New.json\r\n'
                         b'Z/Z.json\r\n')
        self.assertIn('ok:', run('list', pak))

    def test_root_mount(self):
        pak = os.path.join(self.d, 'zzz_Root_P.pak')
        run('build', self.src, pak, '--mount', '../../../', '--no-sig')
        info, files = pakbuild.read_pak(pak)
        self.assertIn('HeroGame/Content/DB/Character/Player/Pl01/GaugeParam.json', [n for n, _ in files])
        self.assertFalse(os.path.exists(pak[:-4] + '.sig'))

    def test_dblist_ship_without_additions(self):
        # a dblist with a line removed (a dropped DB file) and nothing to add still goes in with --dblist-ship
        src = os.path.join(self.d, 'src2')
        put(src, 'HeroGame/Content/DB/Character/Player/Pl01/GaugeParam.json', b'{}')
        base = os.path.join(self.d, 'base.txt')
        open(base, 'wb').write(b'Character/Player/Pl01/GaugeParam.json\r\nZ/Z.json\r\n')
        pak = os.path.join(self.d, 'zzz_Drop_P.pak')
        run('build', src, pak, '--dblist', base, '--no-sig')
        self.assertNotIn('DB/dblist.txt', [n for n, _ in pakbuild.read_pak(pak)[1]])
        run('build', src, pak, '--dblist', base, '--dblist-ship', '--no-sig')
        got = {n: e['data'] for n, e in pakbuild.read_pak(pak)[1]}
        self.assertEqual(got['DB/dblist.txt'], b'Character/Player/Pl01/GaugeParam.json\r\nZ/Z.json\r\n')

    def test_merge_keeps_known(self):
        merged, added = pakbuild.merge_dblist(b'X/a.json\r\nX/b.json\r\n', ['x/A.json', 'X/c.json', 'Y/d.json'])
        self.assertEqual(added, ['X/c.json', 'Y/d.json'])
        self.assertEqual(merged, b'X/a.json\r\nX/b.json\r\nX/c.json\r\nY/d.json\r\n')


if __name__ == '__main__':
    unittest.main()
