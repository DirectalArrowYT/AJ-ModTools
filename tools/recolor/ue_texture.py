"""Find the mips of a cooked UE 5.4 Texture2D in legacy form (.uasset/.uexp/.ubulk, e.g. `retoc to-legacy` output).

Layout we rely on (seen in AJ textures):
  .uexp holds the platform data: SizeX, SizeY, PackedData, the pixel format as an FString ("PF_DXT5"),
  FirstMipToSerialize, NumMips, then per mip:
      int32 data-resource index, [the mip bytes if stored inline], int32 SizeX, SizeY, SizeZ (=1)
  Mips not stored inline sit in the .ubulk, top mip first, packed one after another.

Nothing here reads the data-resource table in the .uasset. Instead the walk checks that every mip's
(w, h, 1) trailer sits where the layout says. If it does not, it stops with an error instead of guessing.
"""
import struct

import bcn

PF_NAMES = {b"PF_DXT1": "dxt1", b"PF_DXT5": "dxt5", b"PF_BC7": "bc7", b"PF_B8G8R8A8": "bgra8"}


class TextureError(Exception):
    pass


class Mip:
    def __init__(self, level, w, h, where, offset, size):
        self.level, self.w, self.h = level, w, h
        self.where = where      # "uexp" (inline) or "ubulk"
        self.offset = offset    # byte offset inside that file
        self.size = size

    def __repr__(self):
        return "mip %d %dx%d %s @%d (%d bytes)" % (self.level, self.w, self.h, self.where, self.offset, self.size)


def find_header(uexp):
    """Return (width, height, format name, PF string, first mip, mip count, offset of the first mip entry)."""
    pos = 0
    while True:
        i = uexp.find(b"PF_", pos)
        if i < 0:
            raise TextureError("no pixel format string (PF_...) found in the .uexp; is this a Texture2D?")
        pos = i + 1
        if i < 16:
            continue
        n = struct.unpack_from("<i", uexp, i - 4)[0]
        if not 4 <= n <= 64 or uexp[i + n - 1] != 0:
            continue
        pf = bytes(uexp[i:i + n - 1])
        sx, sy, packed = struct.unpack_from("<iiI", uexp, i - 16)
        if not (0 < sx <= 16384 and 0 < sy <= 16384):
            continue
        p = i + n
        if packed & (1 << 31):
            raise TextureError("cube maps are not supported")
        if packed & (1 << 29):
            raise TextureError("textures with a CPU copy are not supported")
        if packed & 0x1FFFFFFF != 1:
            raise TextureError("texture arrays / volume textures are not supported")
        if packed & (1 << 30):
            p += 8  # FOptTexturePlatformData: ExtData, NumMipsInTail
        first, count = struct.unpack_from("<ii", uexp, p)
        if pf not in PF_NAMES:
            raise TextureError("pixel format %s is not supported (dxt1, dxt5, bc7, b8g8r8a8)" % pf.decode())
        return sx, sy, PF_NAMES[pf], pf.decode(), first, count, p + 8


def layout(uexp, ubulk_len, size=None, fmt=None, mips=None):
    """List the mips. size/fmt/mips override what the header says (all three are read from it by default)."""
    w0, h0, f0, pfs, first, count, start = find_header(uexp)
    if size:
        w0, h0 = size
    fmt = bcn.norm_format(fmt or f0)
    if mips is not None:
        count = mips
    if first != 0:
        raise TextureError("FirstMipToSerialize is %d; only 0 is supported" % first)
    out, bulk_off = [], 0
    pos = start
    for k in range(count):
        w, h = max(1, w0 >> k), max(1, h0 >> k)
        sz = bcn.mip_size(fmt, w, h)
        trailer = struct.pack("<iii", w, h, 1)
        if uexp[pos + 4:pos + 16] == trailer:              # stored in the .ubulk
            out.append(Mip(k, w, h, "ubulk", bulk_off, sz))
            bulk_off += sz
            pos += 16
        elif uexp[pos + 4 + sz:pos + 16 + sz] == trailer:  # inline in the .uexp
            out.append(Mip(k, w, h, "uexp", pos + 4, sz))
            pos += 16 + sz
        else:
            raise TextureError("mip %d (%dx%d, %d bytes): trailer not where expected at offset %d. "
                               "Check the size and format." % (k, w, h, sz, pos))
    if bulk_off != ubulk_len:
        raise TextureError("the .ubulk is %d bytes but the bulk mips add up to %d. This texture may keep some mips "
                           "in a .uptnl or use padding; not supported." % (ubulk_len, bulk_off))
    return fmt, pfs, out


def read_mip(m, uexp, ubulk):
    src = uexp if m.where == "uexp" else ubulk
    return bytes(src[m.offset:m.offset + m.size])


def write_mips(mips, datas, uexp, ubulk):
    """Return new (uexp, ubulk) bytes with every mip replaced. Sizes must match, so headers stay valid."""
    ue, ub = bytearray(uexp), bytearray(ubulk)
    for m, d in zip(mips, datas):
        if len(d) != m.size:
            raise TextureError("mip %d: new data is %d bytes, expected %d" % (m.level, len(d), m.size))
        dst = ue if m.where == "uexp" else ub
        dst[m.offset:m.offset + m.size] = d
    return bytes(ue), bytes(ub)
