"""Tests for uemodel_sections.py on a small synthetic .uemodel (no game files).

  python3 -m unittest discover -s tests
"""
import io
import os
import re
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..'))
import uemodel_sections as U  # noqa: E402


def fake_uemodel(mats, lods=2):
    mat_payload = U.pack_materials(mats)
    verts = U.w_i(3) + b'\0' * 36
    lod_list = []
    for li in range(lods):
        lod_list.append(U.w_s(f'LOD{li}') + U.pack_attrs([('VERTICES', verts), ('MATERIALS', mat_payload)]))
    lods_payload = U.w_i(lods) + b''.join(lod_list)
    head = b'UEFORMAT' + U.w_s('UEMODEL') + bytes([10]) + U.w_s('SK_test') + U.w_s('/Game/Test/SK_test') + bytes([0])
    return head + U.pack_attrs([('LODS', lods_payload), ('SKELETON', b'\0\0\0\0')])


def lod_materials(path):
    _, top = U.read_file(path)
    out = []
    for name, p in top:
        if name != 'LODS':
            continue
        n, q = U.rd_i(p, 0)
        for _ in range(n):
            _, q = U.rd_s(p, q)
            la, q = U.read_attrs(p, q)
            out.append([m for an, ap in la if an == 'MATERIALS' for m in U.read_materials(ap)])
    return out


class T(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.TemporaryDirectory()
        self.src = os.path.join(self.d.name, 'in.uemodel')
        self.dst = os.path.join(self.d.name, 'out.uemodel')
        mats = [('body', '/Game/M/body', 0, 10), ('cape', '/Game/M/cape', 30, 5), ('head', '/Game/M/head', 45, 7)]
        open(self.src, 'wb').write(fake_uemodel(mats))

    def tearDown(self):
        self.d.cleanup()

    def test_drop_and_rename(self):
        sys.stdout = io.StringIO()
        try:
            U.main(['edit', self.src, self.dst, '--drop', '^cape$', '--names', 'MII_A_body_CV,MII_A_head'])
        finally:
            sys.stdout = sys.__stdout__
        for lod in lod_materials(self.dst):
            self.assertEqual([m[0] for m in lod], ['MII_A_body_CV', 'MII_A_head'])
            self.assertEqual([(m[2], m[3]) for m in lod], [(0, 10), (45, 7)])
        # everything else is unchanged
        _, a = U.read_file(self.src)
        _, b = U.read_file(self.dst)
        self.assertEqual(dict(a)['SKELETON'], dict(b)['SKELETON'])

    def test_name_count_mismatch(self):
        sys.stdout = io.StringIO()
        try:
            with self.assertRaises(SystemExit):
                U.main(['edit', self.src, self.dst, '--names', 'only_one'])
        finally:
            sys.stdout = sys.__stdout__

    def test_list(self):
        buf = io.StringIO()
        _, top = U.read_file(self.src)
        U.process(top, re.compile('cape'), None, buf)
        lines = buf.getvalue().splitlines()
        self.assertEqual(len(lines), 3)
        self.assertTrue(lines[1].endswith('DROP'))

    def test_compressed_refused(self):
        b = bytearray(open(self.src, 'rb').read())
        head = b'UEFORMAT' + U.w_s('UEMODEL') + bytes([10]) + U.w_s('SK_test') + U.w_s('/Game/Test/SK_test')
        b[len(head)] = 1
        open(self.src, 'wb').write(bytes(b))
        with self.assertRaises(SystemExit):
            U.read_file(self.src)


if __name__ == '__main__':
    unittest.main()
