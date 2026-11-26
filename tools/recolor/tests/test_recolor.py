"""Tests on synthetic data only. Run: python3 -m unittest discover -s tests (from tools/recolor)."""
import os
import random
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
TOOL = os.path.dirname(HERE)
sys.path.insert(0, TOOL)

import aj_recolor  # noqa: E402
import bcn  # noqa: E402
import pngio  # noqa: E402
import recolor_ops  # noqa: E402
import ue_texture  # noqa: E402

MAGICK = shutil.which("magick")


def synth(w, h):
    """Left half dark grey 'cloth' with shading, top-right red 'shoe', bottom-right skin tone, alpha ramp."""
    px = bytearray(w * h * 4)
    for y in range(h):
        for x in range(w):
            i = (y * w + x) * 4
            if x < w // 2:
                g = 30 + (y * 20) // h
                c = (g, g, g + 4)
            elif y < h // 2:
                c = (200 - (x * 20) // w, 30, 28)
            else:
                c = (235, 190, 160)
            px[i:i + 4] = bytes(c + (255 - (x * 40) // w,))
    return px


def gradient(w, h):
    px = bytearray(w * h * 4)
    for y in range(h):
        for x in range(w):
            px[(y * w + x) * 4:(y * w + x) * 4 + 4] = bytes((40 + x * 8, 90 + y * 5, 200 - x * 6, 255))
    return px


def rd(path):
    with open(path, "rb") as f:
        return f.read()


def max_err(a, b, channels=4):
    return max(abs(a[i] - b[i]) for i in range(len(a)) if i % 4 < channels)


def mean_err(a, b):
    return sum(abs(a[i] - b[i]) for i in range(len(a))) / len(a)


def fake_texture(fmt, w, h, n_bulk, pf, n_mips=None):
    """A .uexp/.ubulk pair laid out like AJ's cooked textures, filled with encoded synthetic pixels."""
    nm = n_mips or max(w, h).bit_length()   # full chain down to 1x1 by default
    mips, cur, cw, ch = [], synth(w, h), w, h
    for k in range(nm):
        mw, mh = max(1, w >> k), max(1, h >> k)
        while (cw, ch) != (mw, mh):
            cur, cw, ch = bcn.downscale(cur, cw, ch)
        mips.append(bcn.encode(fmt, cur, cw, ch, "builtin"))
    s = pf.encode() + b"\0"
    ue = bytearray(b"\x11" * 40)                       # stand-in for the export's tagged properties
    ue += struct.pack("<iiI", w, h, 1) + struct.pack("<i", len(s)) + s + struct.pack("<ii", 0, nm)
    ub = bytearray()
    for k, d in enumerate(mips):
        mw, mh = max(1, w >> k), max(1, h >> k)
        ue += struct.pack("<i", k)
        if k < n_bulk:
            ub += d
        else:
            ue += d
        ue += struct.pack("<iii", mw, mh, 1)
    ue += b"\0\0\0\0" + b"\xc1\x83\x2a\x9e"            # bIsVirtual + package tag
    return bytes(ue), bytes(ub), nm


class Codecs(unittest.TestCase):
    def test_round_trip_builtin(self):
        w, h = 32, 16
        src = synth(w, h)
        for fmt, tol in (("dxt1", 16), ("dxt5", 16), ("bc7", 12)):
            dec = bcn.decode(fmt, bcn.encode(fmt, src, w, h, "builtin"), w, h)
            ch = 3 if fmt == "dxt1" else 4  # BC1 has no alpha here
            self.assertLessEqual(max_err(src, dec, ch), tol, fmt)
            self.assertLess(mean_err(src[:], dec) if ch == 4 else 0, 4, fmt)

    def test_odd_size_bc7(self):
        w, h = 6, 10   # not a multiple of 4: edge pixels repeat
        src = gradient(w, h)
        data = bcn.encode("bc7", src, w, h)
        self.assertEqual(len(data), bcn.mip_size("bc7", w, h))
        self.assertLessEqual(max_err(src, bcn.decode("bc7", data, w, h)), 12)

    def test_bgra8(self):
        src = synth(8, 8)
        self.assertEqual(bcn.decode("bgra8", bcn.encode("bgra8", src, 8, 8), 8, 8), src)

    @unittest.skipUnless(MAGICK, "magick not installed")
    def test_round_trip_magick(self):
        w, h = 32, 32
        src = synth(w, h)
        for fmt in ("dxt1", "dxt5"):
            dec = bcn.decode(fmt, bcn.encode(fmt, src, w, h, "magick"), w, h)
            self.assertLessEqual(max_err(src, dec, 3), 16, fmt)

    @unittest.skipUnless(MAGICK, "magick not installed")
    def test_bc7_all_modes_match_magick(self):
        """Random blocks in every BC7 mode, decoded here and by ImageMagick, must agree exactly."""
        rnd = random.Random(7)
        w, h = 128, 128
        blocks = bytearray()
        for i in range((w // 4) * (h // 4)):
            mode = i % 8
            v = (rnd.getrandbits(128) >> (mode + 1) << (mode + 1)) | (1 << mode)
            blocks += v.to_bytes(16, "little")
        with tempfile.TemporaryDirectory() as tmp:
            dds, raw = os.path.join(tmp, "r.dds"), os.path.join(tmp, "r.rgba")
            open(dds, "wb").write(bcn.dds_bytes("bc7", blocks, w, h))
            subprocess.run([MAGICK, dds, "-depth", "8", "rgba:" + raw], check=True, capture_output=True)
            ref = open(raw, "rb").read()
        self.assertEqual(bytes(bcn.decode("bc7", blocks, w, h)), ref)


class Png(unittest.TestCase):
    def test_png_round_trip(self):
        src = synth(9, 7)
        with tempfile.TemporaryDirectory() as tmp:
            p = os.path.join(tmp, "a.png")
            pngio.write_png(p, src, 9, 7)
            got, w, h = pngio.read_png(p)
        self.assertEqual((w, h), (9, 7))
        self.assertEqual(got, src)

    @unittest.skipUnless(MAGICK, "magick not installed")
    def test_png_filters_from_magick(self):
        """magick writes PNGs with adaptive filters; make sure the reader undoes all of them."""
        src = synth(33, 17)
        with tempfile.TemporaryDirectory() as tmp:
            raw, p = os.path.join(tmp, "a.rgba"), os.path.join(tmp, "a.png")
            open(raw, "wb").write(bytes(src))
            subprocess.run([MAGICK, "-size", "33x17", "-depth", "8", "rgba:" + raw, "-define", "png:compression-filter=5",
                            "PNG32:" + p], check=True, capture_output=True)
            got, _, _ = pngio.read_png(p)
        self.assertEqual(got, src)


class Ops(unittest.TestCase):
    def test_hue_shift_red_region_only(self):
        w, h = 16, 16
        src = synth(w, h)
        spec = {"ops": [{"op": "hue", "degrees": 240, "mask": {"hue": [340, 20], "sat": [0.5, 1]}}]}
        out = recolor_ops.recolor(src, w, h, spec)
        for y in range(h):
            for x in range(w):
                i = (y * w + x) * 4
                if x >= w // 2 and y < h // 2:      # the red shoe became blue
                    self.assertGreater(out[i + 2], 150)
                    self.assertLess(out[i], 60)
                else:
                    self.assertEqual(out[i:i + 4], src[i:i + 4])

    def test_tint_keeps_shading(self):
        w, h = 16, 16
        src = synth(w, h)
        spec = {"ops": [{"op": "tint", "color": [40, 60, 150], "mask": {"val": [0, 0.25], "rect": [0, 0, 0.5, 1]}}]}
        out = recolor_ops.recolor(src, w, h, spec)
        top, bot = out[0:4], out[((h - 1) * w) * 4:((h - 1) * w) * 4 + 4]
        self.assertGreater(top[2], top[0])          # blue now
        self.assertLess(top[2], bot[2])              # darker at the top, as the source was
        self.assertEqual(out[(w - 1) * 4:(w - 1) * 4 + 4], src[(w - 1) * 4:(w - 1) * 4 + 4])

    def test_map_and_feather(self):
        w, h = 16, 16
        src = synth(w, h)
        spec = {"ops": [{"op": "map", "from": [235, 190, 160], "to": [120, 80, 60], "tolerance": 20, "feather": 1}]}
        out = recolor_ops.recolor(src, w, h, spec)
        i = ((h - 2) * w + w - 2) * 4
        self.assertLess(out[i], 160)
        self.assertEqual(out[0:4], src[0:4])

    def test_mask_image(self):
        w, h = 8, 8
        src = synth(w, h)
        m = bytearray(w * h * 4)
        for i in range(0, w * h * 4, 4):
            v = 255 if (i // 4) % w < 4 else 0
            m[i:i + 4] = bytes((v, v, v, 255))
        with tempfile.TemporaryDirectory() as tmp:
            pngio.write_png(os.path.join(tmp, "m.png"), m, w, h)
            spec = {"ops": [{"op": "hue", "degrees": 0, "value": 0, "mask": {"image": "m.png"}}]}
            out = recolor_ops.recolor(src, w, h, spec, tmp)
        self.assertEqual(out[0:3], b"\0\0\0")
        self.assertEqual(out[(w - 1) * 4:(w - 1) * 4 + 4], src[(w - 1) * 4:(w - 1) * 4 + 4])


class Texture(unittest.TestCase):
    def run_cli(self, *args):
        aj_recolor.main([str(a) for a in args])

    def test_layout_and_recolor(self):
        w, h = 64, 32
        ue, ub, nm = fake_texture("dxt5", w, h, 2, "PF_DXT5")
        with tempfile.TemporaryDirectory() as tmp:
            base = os.path.join(tmp, "in", "T_test_001_body_D")
            os.makedirs(os.path.dirname(base))
            open(base + ".uexp", "wb").write(ue)
            open(base + ".ubulk", "wb").write(ub)
            open(base + ".uasset", "wb").write(b"\0\0/Game/Test/T_test_001_body_D\0T_test_001_body_D\0")
            fmt, pfs, mips = ue_texture.layout(ue, len(ub))
            self.assertEqual((fmt, len(mips)), ("dxt5", nm))
            self.assertEqual([m.where for m in mips], ["ubulk"] * 2 + ["uexp"] * (nm - 2))
            spec = os.path.join(tmp, "spec.json")
            open(spec, "w").write('{"ops": [{"op": "hue", "degrees": 240, "mask": {"hue": [340, 20], "sat": [0.5, 1]}}]}')
            out = os.path.join(tmp, "out")
            self.run_cli("recolor", base, "--spec", spec, "--out", out, "--rename", "_001_=_002_",
                         "--encoder", "builtin", "--preview", os.path.join(tmp, "p.png"))
            nb = os.path.join(out, "T_test_002_body_D")
            ue2, ub2 = rd(nb + ".uexp"), rd(nb + ".ubulk")
            ua2 = rd(nb + ".uasset")
            self.assertIn(b"/Game/Test/T_test_002_body_D", ua2)
            self.assertEqual((len(ue2), len(ub2)), (len(ue), len(ub)))
            # Every byte outside the mip data is unchanged.
            inline = set()
            for m in mips:
                if m.where == "uexp":
                    inline.update(range(m.offset, m.offset + m.size))
            self.assertTrue(all(ue[i] == ue2[i] for i in range(len(ue)) if i not in inline))
            _, _, mips2 = ue_texture.layout(ue2, len(ub2))
            top = bcn.decode("dxt5", ue_texture.read_mip(mips2[0], ue2, ub2), w, h)
            src = synth(w, h)
            i = (4 * w + w - 8) * 4                    # inside the red area
            self.assertGreater(top[i + 2], 150)
            self.assertLess(top[i], 70)
            j = (4 * w + 4) * 4                        # grey cloth: unchanged within BC3 error
            self.assertLessEqual(max(abs(top[j + c] - src[j + c]) for c in range(4)), 12)
            small = bcn.decode("dxt5", ue_texture.read_mip(mips2[-2], ue2, ub2), mips2[-2].w, mips2[-2].h)
            self.assertEqual(len(small), mips2[-2].w * mips2[-2].h * 4)

    def test_bc7_replace_and_export(self):
        w, h = 20, 20                                  # one inline BC7 mip, like AJ's UI thumbnails
        ue, ub, _ = fake_texture("bc7", w, h, 0, "PF_BC7", n_mips=1)
        with tempfile.TemporaryDirectory() as tmp:
            base = os.path.join(tmp, "T_ui_thumb")
            open(base + ".uexp", "wb").write(ue)
            open(base + ".uasset", "wb").write(b"T_ui_thumb\0")
            img = os.path.join(tmp, "new.png")
            src = synth(40, 40)
            pngio.write_png(img, src, 40, 40)
            out = os.path.join(tmp, "out")
            self.run_cli("replace", base, "--image", img, "--fit", "--out", out)
            self.run_cli("export", os.path.join(out, "T_ui_thumb.uexp"), os.path.join(tmp, "e.png"))
            got, gw, gh = pngio.read_png(os.path.join(tmp, "e.png"))
            self.assertEqual((gw, gh), (w, h))
            self.assertEqual(len(rd(os.path.join(out, "T_ui_thumb.uexp"))), len(ue))

    def test_bad_inputs(self):
        ue, ub, _ = fake_texture("dxt1", 16, 16, 1, "PF_DXT1")
        with self.assertRaises(ue_texture.TextureError):
            ue_texture.layout(ue, len(ub) + 16)          # .ubulk size does not match
        with self.assertRaises(ue_texture.TextureError):
            ue_texture.layout(ue, len(ub), fmt="dxt5")   # wrong format: trailers do not line up
        with self.assertRaises(SystemExit):
            aj_recolor.parse_renames(["_001=_0002"])


if __name__ == "__main__":
    unittest.main()
