"""Image files without PIL.

PNG (8-bit, not interlaced) is read and written here with zlib. Raw `.rgba` files need the size given.
Any other format (TGA, JPG, DDS...) goes through ImageMagick (`magick`) when it is installed.
"""
import os
import shutil
import struct
import subprocess
import tempfile
import zlib


def _paeth(a, b, c):
    p = a + b - c
    pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    return b if pb <= pc else c


def read_png(path):
    """Return (rgba bytearray, w, h). Supports 8-bit grey, grey+alpha, RGB, RGBA and palette images."""
    data = open(path, "rb").read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("%s is not a PNG" % path)
    pos, idat, plte, trns = 8, bytearray(), None, None
    w = h = depth = ctype = interlace = None
    while pos < len(data):
        n, typ = struct.unpack_from(">I4s", data, pos)
        body = data[pos + 8:pos + 8 + n]
        pos += 12 + n
        if typ == b"IHDR":
            w, h, depth, ctype, _, _, interlace = struct.unpack(">IIBBBBB", body)
        elif typ == b"PLTE":
            plte = body
        elif typ == b"tRNS":
            trns = body
        elif typ == b"IDAT":
            idat += body
        elif typ == b"IEND":
            break
    if depth != 8 or interlace:
        raise ValueError("only 8-bit, non-interlaced PNG is read directly")
    ch = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[ctype]
    raw = zlib.decompress(bytes(idat))
    stride = w * ch
    prev = bytearray(stride)
    out = bytearray(w * h * 4)
    p = 0
    for y in range(h):
        f = raw[p]
        line = bytearray(raw[p + 1:p + 1 + stride])
        p += 1 + stride
        for i in range(stride):
            a = line[i - ch] if i >= ch else 0
            b = prev[i]
            if f == 1:
                line[i] = (line[i] + a) & 255
            elif f == 2:
                line[i] = (line[i] + b) & 255
            elif f == 3:
                line[i] = (line[i] + ((a + b) >> 1)) & 255
            elif f == 4:
                c = prev[i - ch] if i >= ch else 0
                line[i] = (line[i] + _paeth(a, b, c)) & 255
        prev = line
        o = y * w * 4
        for x in range(w):
            s = line[x * ch:x * ch + ch]
            if ctype == 6:
                px = s
            elif ctype == 2:
                px = bytes(s) + b"\xff"
            elif ctype == 0:
                px = bytes((s[0], s[0], s[0], 255))
            elif ctype == 4:
                px = bytes((s[0], s[0], s[0], s[1]))
            else:
                k = s[0]
                al = trns[k] if trns is not None and k < len(trns) else 255
                px = bytes(plte[k * 3:k * 3 + 3]) + bytes((al,))
            out[o + x * 4:o + x * 4 + 4] = px
    return out, w, h


def write_png(path, rgba, w, h):
    rows = bytearray()
    for y in range(h):
        rows += b"\0" + rgba[y * w * 4:(y + 1) * w * 4]

    def chunk(t, b):
        return struct.pack(">I", len(b)) + t + b + struct.pack(">I", zlib.crc32(t + b) & 0xFFFFFFFF)
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(bytes(rows), 6)) + chunk(b"IEND", b""))


def read_image(path, size=None):
    """Any image -> (rgba, w, h). size=(w, h) is needed for raw .rgba files."""
    ext = os.path.splitext(path)[1].lower()
    if ext == ".rgba":
        if not size:
            raise ValueError("a raw .rgba file needs --size WxH")
        b = bytearray(open(path, "rb").read())
        if len(b) != size[0] * size[1] * 4:
            raise ValueError("%s is %d bytes, expected %d for %dx%d" % (path, len(b), size[0] * size[1] * 4, *size))
        return b, size[0], size[1]
    if ext == ".png":
        try:
            return read_png(path)
        except ValueError:
            pass  # 16-bit or interlaced: let magick convert it
    exe = shutil.which("magick")
    if not exe:
        raise RuntimeError("reading %s needs ImageMagick (magick) on PATH, or save it as an 8-bit PNG" % path)
    with tempfile.TemporaryDirectory() as tmp:
        out = os.path.join(tmp, "x.png")
        subprocess.run([exe, path + "[0]", "-depth", "8", "-colorspace", "sRGB", "PNG32:" + out],
                       check=True, capture_output=True)
        return read_png(out)


def write_image(path, rgba, w, h):
    ext = os.path.splitext(path)[1].lower()
    if ext == ".rgba":
        open(path, "wb").write(bytes(rgba))
    elif ext == ".png":
        write_png(path, rgba, w, h)
    else:
        exe = shutil.which("magick")
        if not exe:
            raise RuntimeError("writing %s needs ImageMagick (magick); use .png or .rgba" % path)
        with tempfile.TemporaryDirectory() as tmp:
            p = os.path.join(tmp, "x.png")
            write_png(p, rgba, w, h)
            subprocess.run([exe, p, path], check=True, capture_output=True)


def resize(rgba, w, h, nw, nh):
    """Resize with magick (Lanczos), or nearest neighbour without it."""
    exe = shutil.which("magick")
    if exe:
        with tempfile.TemporaryDirectory() as tmp:
            a, b = os.path.join(tmp, "a.rgba"), os.path.join(tmp, "b.rgba")
            open(a, "wb").write(bytes(rgba))
            subprocess.run([exe, "-size", "%dx%d" % (w, h), "-depth", "8", "rgba:" + a, "-filter", "Lanczos",
                            "-resize", "%dx%d!" % (nw, nh), "-depth", "8", "rgba:" + b], check=True, capture_output=True)
            return bytearray(open(b, "rb").read())
    out = bytearray(nw * nh * 4)
    for y in range(nh):
        sy = min(h - 1, y * h // nh)
        for x in range(nw):
            sx = min(w - 1, x * w // nw)
            out[(y * nw + x) * 4:(y * nw + x) * 4 + 4] = rgba[(sy * w + sx) * 4:(sy * w + sx) * 4 + 4]
    return out
