#!/usr/bin/env python3
"""List, rename or drop the material sections of a UEFormat .uemodel (uncompressed only).

  uemodel_sections.py list IN.uemodel
  uemodel_sections.py edit IN.uemodel OUT.uemodel [--drop REGEX] [--names a,b,c]

--drop   removes every section whose material name matches REGEX (Python re.search). Its faces go away.
         Its vertices stay in the file, unused.
--names  renames the kept sections, in order. These become the mesh's material slot names in the editor.

Why: AJ picks a costume colour's materials by slot name (see ../../research/costumes-and-materials.md), so the
slots of a new body mesh must carry the names the game looks for. Do this before the editor import.

Python 3.8+, standard library only. Export with zstd/gzip compression off; compressed files are refused.
"""
import argparse
import re
import struct
import sys


def rd_i(b, o):
    return struct.unpack_from('<i', b, o)[0], o + 4


def rd_s(b, o):
    n, o = rd_i(b, o)
    return b[o:o + n].decode('utf-8', 'replace'), o + n


def w_i(v):
    return struct.pack('<i', v)


def w_s(s):
    e = s.encode()
    return w_i(len(e)) + e


def read_attrs(b, o):
    """count, then (name, size, payload) per attribute"""
    n, o = rd_i(b, o)
    out = []
    for _ in range(n):
        name, o = rd_s(b, o)
        size, o = rd_i(b, o)
        out.append((name, b[o:o + size]))
        o += size
    return out, o


def pack_attrs(lst):
    return w_i(len(lst)) + b''.join(w_s(n) + w_i(len(p)) + p for n, p in lst)


def read_materials(p):
    """MATERIALS payload: count, then (name, path, first index, face count)"""
    n, o = rd_i(p, 0)
    out = []
    for _ in range(n):
        name, o = rd_s(p, o)
        path, o = rd_s(p, o)
        first, o = rd_i(p, o)
        faces, o = rd_i(p, o)
        out.append((name, path, first, faces))
    return out


def pack_materials(mats):
    return w_i(len(mats)) + b''.join(w_s(a) + w_s(c) + w_i(d) + w_i(e) for a, c, d, e in mats)


def read_file(path):
    with open(path, 'rb') as f:
        b = f.read()
    if b[:8] != b'UEFORMAT':
        sys.exit(f'{path}: not a UEFormat file')
    o = 8
    _ident, o = rd_s(b, o)
    o += 1                       # version byte
    _obj, o = rd_s(b, o)         # object name
    _opath, o = rd_s(b, o)       # object path (newer versions)
    if b[o] != 0:
        sys.exit(f'{path}: compressed .uemodel is not supported; export it uncompressed')
    o += 1
    head = b[:o]
    top, _ = read_attrs(b, o)
    return head, top


def process(top, drop, names, out):
    """Walk LODS -> each LOD -> MATERIALS. Prints LOD0's table. Returns the new top-level attribute list."""
    newtop = []
    for name, p in top:
        if name == 'LODS':
            n, q = rd_i(p, 0)
            lods = []
            for li in range(n):
                lname, q = rd_s(p, q)
                la, q = read_attrs(p, q)
                nl = []
                for an, ap in la:
                    if an == 'MATERIALS':
                        mats = read_materials(ap)
                        keep = []
                        for i, m in enumerate(mats):
                            gone = bool(drop and drop.search(m[0]))
                            if li == 0:
                                out.write('%2d %-50s faces %7d%s\n' % (i, m[0], m[3], '  DROP' if gone else ''))
                            if not gone:
                                keep.append(m)
                        if names:
                            if len(names) != len(keep):
                                sys.exit(f'LOD {li}: {len(keep)} sections kept, {len(names)} names given')
                            keep = [(nm,) + k[1:] for nm, k in zip(names, keep)]
                        ap = pack_materials(keep)
                    nl.append((an, ap))
                lods.append(w_s(lname) + pack_attrs(nl))
            p = w_i(n) + b''.join(lods)
        newtop.append((name, p))
    return newtop


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    sub = ap.add_subparsers(dest='cmd', required=True)
    a = sub.add_parser('list')
    a.add_argument('src')
    e = sub.add_parser('edit')
    e.add_argument('src')
    e.add_argument('dst')
    e.add_argument('--drop', help='regex of material names to remove')
    e.add_argument('--names', help='comma list of new names for the kept sections, in order')
    args = ap.parse_args(argv)

    head, top = read_file(args.src)
    if args.cmd == 'list':
        process(top, None, None, sys.stdout)
        return
    drop = re.compile(args.drop) if args.drop else None
    names = args.names.split(',') if args.names else None
    newtop = process(top, drop, names, sys.stdout)
    with open(args.dst, 'wb') as f:
        f.write(head + pack_attrs(newtop))
    print('wrote', args.dst)


if __name__ == '__main__':
    main()
