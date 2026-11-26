"""Block-compressed texture codecs in pure Python (no numpy, no PIL).

Pixels are RGBA bytes, row by row (bytearray of w*h*4).

Formats:
  dxt1 / bc1   8 bytes per 4x4 block. Decode and encode.
  dxt5 / bc3  16 bytes per 4x4 block. Decode and encode.
  bc7         16 bytes per 4x4 block. Decode all eight modes. Encode mode 6 only.
  bgra8        4 bytes per pixel, uncompressed (PF_B8G8R8A8).

The built-in BC1/BC3 encoder is a simple principal-axis fit. ImageMagick (`magick`) gives better BC1/BC3 results;
`encode(..., encoder="auto")` uses it when it is on PATH.
"""
import os
import shutil
import struct
import subprocess
import tempfile

BLOCK_BYTES = {"dxt1": 8, "dxt5": 16, "bc7": 16}
ALIASES = {"bc1": "dxt1", "bc3": "dxt5", "pf_dxt1": "dxt1", "pf_dxt5": "dxt5", "pf_bc7": "bc7",
           "pf_b8g8r8a8": "bgra8", "b8g8r8a8": "bgra8"}


def norm_format(fmt):
    f = fmt.lower()
    f = ALIASES.get(f, f)
    if f not in BLOCK_BYTES and f != "bgra8":
        raise ValueError("unsupported pixel format: %s (use dxt1, dxt5, bc7 or bgra8)" % fmt)
    return f


def mip_size(fmt, w, h):
    """Bytes of one mip of w x h pixels."""
    fmt = norm_format(fmt)
    if fmt == "bgra8":
        return w * h * 4
    return max(1, (w + 3) // 4) * max(1, (h + 3) // 4) * BLOCK_BYTES[fmt]


# ---------------------------------------------------------------- helpers

def _blocks(w, h):
    for by in range(0, max(h, 1), 4):
        for bx in range(0, max(w, 1), 4):
            yield bx, by


def _get_block(rgba, w, h, bx, by):
    """16 RGBA tuples of a 4x4 block. Edge pixels repeat for sizes that are not multiples of 4."""
    out = []
    for y in range(4):
        yy = min(by + y, h - 1)
        for x in range(4):
            xx = min(bx + x, w - 1)
            i = (yy * w + xx) * 4
            out.append((rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]))
    return out


def _put_block(out, w, h, bx, by, px):
    for y in range(4):
        yy = by + y
        if yy >= h:
            break
        for x in range(4):
            xx = bx + x
            if xx >= w:
                continue
            i = (yy * w + xx) * 4
            out[i:i + 4] = bytes(px[y * 4 + x])


def _principal_axis(pts, n):
    """Mean and main axis of a list of n-tuples (power iteration on the covariance)."""
    m = [sum(p[c] for p in pts) / len(pts) for c in range(n)]
    cov = [[0.0] * n for _ in range(n)]
    for p in pts:
        d = [p[c] - m[c] for c in range(n)]
        for i in range(n):
            for j in range(i, n):
                cov[i][j] += d[i] * d[j]
    for i in range(n):
        for j in range(i):
            cov[i][j] = cov[j][i]
    v = [1.0] * n
    for _ in range(8):
        nv = [sum(cov[i][j] * v[j] for j in range(n)) for i in range(n)]
        s = max(abs(x) for x in nv)
        if s < 1e-9:
            return m, [1.0] * n
        v = [x / s for x in nv]
    return m, v


# ---------------------------------------------------------------- BC1 / BC3

def _565(v):
    r, g, b = (v >> 11) & 31, (v >> 5) & 63, v & 31
    return ((r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2))


def _to565(c):
    r = min(31, max(0, int(c[0] * 31 / 255 + 0.5)))
    g = min(63, max(0, int(c[1] * 63 / 255 + 0.5)))
    b = min(31, max(0, int(c[2] * 31 / 255 + 0.5)))
    return (r << 11) | (g << 5) | b


def _bc1_palette(c0, c1, four):
    a, b = _565(c0), _565(c1)
    if four:
        return [a + (255,), b + (255,),
                tuple((2 * a[i] + b[i] + 1) // 3 for i in range(3)) + (255,),
                tuple((a[i] + 2 * b[i] + 1) // 3 for i in range(3)) + (255,)]
    return [a + (255,), b + (255,), tuple((a[i] + b[i]) // 2 for i in range(3)) + (255,), (0, 0, 0, 0)]


def _dec_color(blk, force_four):
    c0, c1, bits = struct.unpack("<HHI", blk)
    pal = _bc1_palette(c0, c1, force_four or c0 > c1)
    return [pal[(bits >> (2 * i)) & 3] for i in range(16)]


def _dec_alpha(blk):
    a0, a1 = blk[0], blk[1]
    bits = int.from_bytes(blk[2:8], "little")
    if a0 > a1:
        pal = [a0, a1] + [((7 - i) * a0 + i * a1 + 3) // 7 for i in range(1, 7)]
    else:
        pal = [a0, a1] + [((5 - i) * a0 + i * a1 + 2) // 5 for i in range(1, 5)] + [0, 255]
    return [pal[(bits >> (3 * i)) & 7] for i in range(16)]


def _enc_color(px, four_only):
    pts = [p[:3] for p in px]
    m, ax = _principal_axis(pts, 3)
    t = [sum((p[c] - m[c]) * ax[c] for c in range(3)) for p in pts]
    norm = sum(a * a for a in ax) or 1.0
    lo = [min(255, max(0, m[c] + ax[c] * min(t) / norm)) for c in range(3)]
    hi = [min(255, max(0, m[c] + ax[c] * max(t) / norm)) for c in range(3)]
    c0, c1 = _to565(hi), _to565(lo)
    if c0 < c1:
        c0, c1 = c1, c0
    if c0 == c1:
        return struct.pack("<HHI", c0, c1, 0)
    pal = _bc1_palette(c0, c1, True)
    bits = 0
    for i, p in enumerate(pts):
        best = min(range(4), key=lambda k: sum((p[c] - pal[k][c]) ** 2 for c in range(3)))
        bits |= best << (2 * i)
    return struct.pack("<HHI", c0, c1, bits)


def _enc_alpha(px):
    al = [p[3] for p in px]
    a0, a1 = max(al), min(al)
    if a0 == a1:
        return bytes([a0, a1]) + b"\0" * 6
    pal = [a0, a1] + [((7 - i) * a0 + i * a1 + 3) // 7 for i in range(1, 7)]
    bits = 0
    for i, a in enumerate(al):
        best = min(range(8), key=lambda k: abs(a - pal[k]))
        bits |= best << (3 * i)
    return bytes([a0, a1]) + bits.to_bytes(6, "little")


# ---------------------------------------------------------------- BC7

W2 = [0, 21, 43, 64]
W3 = [0, 9, 18, 27, 37, 46, 55, 64]
W4 = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64]
_WEIGHTS = {2: W2, 3: W3, 4: W4}

# Partition tables from the BC7 spec (one hex digit per pixel, pixel 0 first).
_P2 = """
0011001100110011 0001000100010001 0111011101110111 0001001100110111 0000000100010011 0011011101111111
0001001101111111 0000000100110111 0000000000010011 0011011111111111 0000000101111111 0000000000010111
0001011111111111 0000000011111111 0000111111111111 0000000000001111 0000100011101111 0111000100000000
0000000010001110 0111001100010000 0011000100000000 0000100011001110 0000000010001100 0111001100110001
0011000100010000 0000100010001100 0110011001100110 0011011001101100 0001011111101000 0000111111110000
0111000110001110 0011100110011100 0101010101010101 0000111100001111 0101101001011010 0011001111001100
0011110000111100 0101010110101010 0110100101101001 0101101010100101 0111001111001110 0001001111001000
0011001001001100 0011101111011100 0110100110010110 0011110011000011 0110011010011001 0000011001100000
0100111001000000 0010011100100000 0000001001110010 0000010011100100 0110110010010011 0011011011001001
0110001110011100 0011100111000110 0110110011001001 0110001100111001 0111111010000001 0001100011100111
0000111100110011 0011001111110000 0010001011101110 0100010001110111
"""
_P3 = """
0011001102212222 0001001122112221 0000200122112211 0222002200110111 0000000011221122 0011001100220022
0022002211111111 0011001122112211 0000000011112222 0000111111112222 0000111122222222 0012001200120012
0112011201120112 0122012201220122 0011011211221222 0011200122002220 0001001101121122 0111001120012200
0000112211221122 0022002200221111 0111011102220222 0001000122212221 0000001101220122 0000110022102210
0122012200110000 0012001211222222 0110122112210110 0000011012211221 0022110211020022 0110011020022222
0011012201220011 0000200022112221 0000000211221222 0222002200120011 0011001200220222 0120012001200120
0000111122220000 0120120120120120 0120201212010120 0011220011220011 0011112222000011 0101010122222222
0000000021212121 0022112200221122 0022001100220011 0220122102201221 0101222222220101 0000212121212121
0101010101012222 0222011102220111 0002111200021112 0000211221122112 0222011101110222 0002111211120002
0110011001102222 0000000021122112 0110011022222222 0022001100110022 0022112211220022 0000000000002112
0002000100020001 0222122202221222 0101222222222222 0111201122012220
"""
P2 = [[int(c) for c in s] for s in _P2.split()]
P3 = [[int(c) for c in s] for s in _P3.split()]
A2 = [15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 2, 8, 2, 2, 8, 8, 15, 2, 8, 2, 2, 8, 8, 2, 2,
      15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6, 6, 2, 6, 8, 15, 15, 2, 2, 15, 15, 15, 15, 15, 2, 2, 15]
A3a = [3, 3, 15, 15, 8, 3, 15, 15, 8, 8, 6, 6, 6, 5, 3, 3, 3, 3, 8, 15, 3, 3, 6, 10, 5, 8, 8, 6, 8, 5, 15, 15,
       8, 15, 3, 5, 6, 10, 8, 15, 15, 3, 15, 5, 15, 15, 15, 15, 3, 15, 5, 5, 5, 8, 5, 10, 5, 10, 8, 13, 15, 12, 3, 3]
A3b = [15, 8, 8, 3, 15, 15, 3, 8, 15, 15, 15, 15, 15, 15, 15, 8, 15, 8, 15, 3, 15, 8, 15, 8, 3, 15, 6, 10, 15, 15, 10, 8,
       15, 3, 15, 10, 10, 8, 9, 10, 6, 15, 8, 15, 3, 6, 6, 8, 15, 3, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 3, 15, 15, 8]

# mode: (subsets, partition bits, rotation bits, index-selection bit, color bits, alpha bits,
#        endpoint p-bits, shared p-bits, index bits, secondary index bits)
_MODES = [
    (3, 4, 0, 0, 4, 0, 1, 0, 3, 0),
    (2, 6, 0, 0, 6, 0, 0, 1, 3, 0),
    (3, 6, 0, 0, 5, 0, 0, 0, 2, 0),
    (2, 6, 0, 0, 7, 0, 1, 0, 2, 0),
    (1, 0, 2, 1, 5, 6, 0, 0, 2, 3),
    (1, 0, 2, 0, 7, 8, 0, 0, 2, 2),
    (1, 0, 0, 0, 7, 7, 1, 0, 4, 0),
    (2, 6, 0, 0, 5, 5, 1, 0, 2, 0),
]


class _Bits:
    def __init__(self, data):
        self.v = int.from_bytes(data, "little")
        self.p = 0

    def get(self, n):
        r = (self.v >> self.p) & ((1 << n) - 1)
        self.p += n
        return r


def _unq(v, bits):
    v <<= 8 - bits
    return v | (v >> bits)


def _bc7_block(blk):
    b = _Bits(blk)
    mode = 0
    while mode < 8 and not b.get(1):
        mode += 1
    if mode == 8:
        return [(0, 0, 0, 0)] * 16
    ns, pb, rb, isb, cb, ab, epb, spb, ib, ib2 = _MODES[mode]
    part = b.get(pb)
    rot = b.get(rb)
    isel = b.get(isb)
    ne = ns * 2
    ep = [[0, 0, 0, 255] for _ in range(ne)]
    for c in range(3):
        for e in range(ne):
            ep[e][c] = b.get(cb)
    if ab:
        for e in range(ne):
            ep[e][3] = b.get(ab)
    cbits, abits = cb, ab
    if epb:
        for e in range(ne):
            p = b.get(1)
            for c in range(4 if ab else 3):
                ep[e][c] = (ep[e][c] << 1) | p
        cbits += 1
        abits += 1 if ab else 0
    if spb:
        for s in range(ns):
            p = b.get(1)
            for e in (2 * s, 2 * s + 1):
                for c in range(3):
                    ep[e][c] = (ep[e][c] << 1) | p
        cbits += 1
    for e in range(ne):
        for c in range(3):
            ep[e][c] = _unq(ep[e][c], cbits)
        ep[e][3] = _unq(ep[e][3], abits) if ab else 255
    if ns == 1:
        sub = [0] * 16
        anchors = {0}
    elif ns == 2:
        sub = P2[part]
        anchors = {0, A2[part]}
    else:
        sub = P3[part]
        anchors = {0, A3a[part], A3b[part]}
    idx = []
    for i in range(16):
        n = ib - 1 if (ns == 1 and i == 0) or (ns > 1 and i in anchors) else ib
        idx.append(b.get(n))
    idx2 = []
    if ib2:
        for i in range(16):
            idx2.append(b.get(ib2 - 1 if i == 0 else ib2))
    out = []
    for i in range(16):
        s = sub[i]
        e0, e1 = ep[2 * s], ep[2 * s + 1]
        if ib2:
            ci, ai = (idx2[i], idx[i]) if isel else (idx[i], idx2[i])
            wc = _WEIGHTS[ib2 if isel else ib][ci]
            wa = _WEIGHTS[ib if isel else ib2][ai]
        else:
            wc = wa = _WEIGHTS[ib][idx[i]]
        px = [((64 - wc) * e0[c] + wc * e1[c] + 32) >> 6 for c in range(3)]
        px.append(((64 - wa) * e0[3] + wa * e1[3] + 32) >> 6)
        if rot:
            px[3], px[rot - 1] = px[rot - 1], px[3]
        out.append(tuple(px))
    return out


def _q7p(e):
    """8-bit RGBA endpoint -> (7-bit values, p-bit, expanded 8-bit values); p shared over the four channels."""
    best = None
    for p in (0, 1):
        c = [min(127, max(0, int(round((x - p) / 2)))) for x in e]
        v = [x * 2 + p for x in c]
        err = sum((v[i] - e[i]) ** 2 for i in range(4))
        if best is None or err < best[0]:
            best = (err, c, p, v)
    return best[1], best[2], best[3]


def _bc7_mode6(px):
    pts = [tuple(float(x) for x in p) for p in px]
    m, ax = _principal_axis(pts, 4)
    norm = sum(a * a for a in ax) or 1.0
    t = [sum((p[c] - m[c]) * ax[c] for c in range(4)) / norm for p in pts]
    e0 = [min(255.0, max(0.0, m[c] + ax[c] * min(t))) for c in range(4)]
    e1 = [min(255.0, max(0.0, m[c] + ax[c] * max(t))) for c in range(4)]
    c0, p0, v0 = _q7p(e0)
    c1, p1, v1 = _q7p(e1)
    pal = [[((64 - w) * v0[c] + w * v1[c] + 32) >> 6 for c in range(4)] for w in W4]
    idx = [min(range(16), key=lambda k: sum((p[c] - pal[k][c]) ** 2 for c in range(4))) for p in px]
    if idx[0] >= 8:
        c0, c1, p0, p1 = c1, c0, p1, p0
        idx = [15 - i for i in idx]
    bits, pos = 1 << 6, 7
    for ch in range(4):
        bits |= c0[ch] << pos
        bits |= c1[ch] << (pos + 7)
        pos += 14
    bits |= p0 << pos
    bits |= p1 << (pos + 1)
    pos += 2
    bits |= idx[0] << pos
    pos += 3
    for i in idx[1:]:
        bits |= i << pos
        pos += 4
    return bits.to_bytes(16, "little")


# ---------------------------------------------------------------- public API

def decode(fmt, data, w, h):
    """Decode one mip to RGBA bytes."""
    fmt = norm_format(fmt)
    need = mip_size(fmt, w, h)
    if len(data) < need:
        raise ValueError("mip data too short: %d < %d bytes" % (len(data), need))
    out = bytearray(w * h * 4)
    if fmt == "bgra8":
        for i in range(w * h):
            b, g, r, a = data[i * 4:i * 4 + 4]
            out[i * 4:i * 4 + 4] = bytes((r, g, b, a))
        return out
    bb = BLOCK_BYTES[fmt]
    k = 0
    for bx, by in _blocks(w, h):
        blk = data[k:k + bb]
        k += bb
        if fmt == "dxt1":
            px = _dec_color(blk, False)
        elif fmt == "dxt5":
            col = _dec_color(blk[8:16], True)
            al = _dec_alpha(blk[0:8])
            px = [col[i][:3] + (al[i],) for i in range(16)]
        else:
            px = _bc7_block(blk)
        _put_block(out, w, h, bx, by, px)
    return out


def _magick_encode(fmt, rgba, w, h):
    exe = shutil.which("magick")
    if not exe:
        return None
    # magick's DDS writer needs at least 4x4; pad by edge repeat, the block count is the same.
    pw, ph = max(4, w), max(4, h)
    if (pw, ph) != (w, h):
        src = bytearray(pw * ph * 4)
        for y in range(ph):
            for x in range(pw):
                i = (min(y, h - 1) * w + min(x, w - 1)) * 4
                src[(y * pw + x) * 4:(y * pw + x) * 4 + 4] = rgba[i:i + 4]
        rgba = src
    with tempfile.TemporaryDirectory() as tmp:
        raw, dds = os.path.join(tmp, "m.rgba"), os.path.join(tmp, "m.dds")
        with open(raw, "wb") as f:
            f.write(bytes(rgba))
        subprocess.run([exe, "-size", "%dx%d" % (pw, ph), "-depth", "8", "rgba:" + raw,
                        "-define", "dds:compression=" + fmt, "-define", "dds:mipmaps=0",
                        "-define", "dds:cluster-fit=true", "DDS:" + dds], check=True, capture_output=True)
        b = open(dds, "rb").read()
    four = b[84:88]
    if four != fmt.upper().encode():
        raise RuntimeError("magick wrote %r, expected %s" % (four, fmt))
    body = b[128:]
    need = mip_size(fmt, w, h)
    if len(body) < need:
        raise RuntimeError("magick output too short")
    return body[:need]


def encode(fmt, rgba, w, h, encoder="auto"):
    """Encode RGBA bytes to one mip. encoder: auto | magick | builtin (BC7 is always built in, mode 6)."""
    fmt = norm_format(fmt)
    if fmt == "bgra8":
        out = bytearray(w * h * 4)
        for i in range(w * h):
            r, g, b, a = rgba[i * 4:i * 4 + 4]
            out[i * 4:i * 4 + 4] = bytes((b, g, r, a))
        return bytes(out)
    if fmt in ("dxt1", "dxt5") and encoder in ("auto", "magick"):
        got = _magick_encode(fmt, rgba, w, h)
        if got is not None:
            return got
        if encoder == "magick":
            raise RuntimeError("magick not found on PATH")
    out = bytearray()
    for bx, by in _blocks(w, h):
        px = _get_block(rgba, w, h, bx, by)
        if fmt == "dxt1":
            out += _enc_color(px, False)
        elif fmt == "dxt5":
            out += _enc_alpha(px) + _enc_color(px, True)
        else:
            out += _bc7_mode6(px)
    return bytes(out)


def downscale(rgba, w, h):
    """Half-size mip by 2x2 box filter (UE's default mip filter is close to this)."""
    nw, nh = max(1, w // 2), max(1, h // 2)
    out = bytearray(nw * nh * 4)
    for y in range(nh):
        y0, y1 = min(2 * y, h - 1), min(2 * y + 1, h - 1)
        for x in range(nw):
            x0, x1 = min(2 * x, w - 1), min(2 * x + 1, w - 1)
            o = (y * nw + x) * 4
            a, b = (y0 * w + x0) * 4, (y0 * w + x1) * 4
            c, d = (y1 * w + x0) * 4, (y1 * w + x1) * 4
            for ch in range(4):
                out[o + ch] = (rgba[a + ch] + rgba[b + ch] + rgba[c + ch] + rgba[d + ch] + 2) >> 2
    return out, nw, nh


def dds_bytes(fmt, data, w, h):
    """Wrap one mip in a DDS file (DX10 header for BC7), e.g. to view it in another tool."""
    fmt = norm_format(fmt)
    if fmt == "bgra8":
        pf = struct.pack("<II4sIIIII", 32, 0x41, b"\0\0\0\0", 32, 0xFF0000, 0xFF00, 0xFF, 0xFF000000)
        flags, pitch = 0x100F, w * 4
    else:
        cc = {"dxt1": b"DXT1", "dxt5": b"DXT5", "bc7": b"DX10"}[fmt]
        pf = struct.pack("<II4sIIIII", 32, 0x4, cc, 0, 0, 0, 0, 0)
        flags, pitch = 0x81007, mip_size(fmt, w, h)
    hdr = struct.pack("<4sIIIIIII44s", b"DDS ", 124, flags, h, w, pitch, 0, 1, b"\0" * 44) + pf
    hdr += struct.pack("<IIIII", 0x1000, 0, 0, 0, 0)
    if fmt == "bc7":
        hdr += struct.pack("<IIIII", 98, 3, 0, 1, 0)  # DXGI_FORMAT_BC7_UNORM, TEXTURE2D
    return hdr + bytes(data)
