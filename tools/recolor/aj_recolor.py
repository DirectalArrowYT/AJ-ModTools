#!/usr/bin/env python3
"""Recolour a cooked AJ (UE 5.4) Texture2D in place, without the editor.

Input is the legacy form of the texture (.uasset + .uexp [+ .ubulk]), e.g. from `retoc to-legacy`.
Output is the same three files with new pixels. Format, size and mip layout stay the same, so no header
changes, no cook and no new shaders. Put them back at the same game path and pack with `retoc to-zen`.

  aj_recolor.py info    TEX
  aj_recolor.py export  TEX out.png [--mip N]
  aj_recolor.py recolor TEX --spec spec.json --out DIR [--rename OLD=NEW ...] [--preview p.png]
  aj_recolor.py replace TEX --image new.png --out DIR [--fit] [--rename OLD=NEW ...]
  aj_recolor.py image   in.png out.png --spec spec.json

TEX is the texture path with or without extension (T_x_body_D, T_x_body_D.uasset or T_x_body_D.uexp).
"""
import argparse
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import bcn  # noqa: E402
import pngio  # noqa: E402
import recolor_ops  # noqa: E402
import ue_texture  # noqa: E402


def log(msg):
    print(msg, file=sys.stderr)


def tex_paths(tex):
    base = tex
    for ext in (".uasset", ".uexp", ".ubulk"):
        if base.endswith(ext):
            base = base[:-len(ext)]
    p = {e: base + "." + e for e in ("uasset", "uexp", "ubulk")}
    if not os.path.exists(p["uexp"]):
        sys.exit("not found: %s" % p["uexp"])
    return base, p


def load(tex, args):
    base, p = tex_paths(tex)
    uexp = open(p["uexp"], "rb").read()
    ubulk = open(p["ubulk"], "rb").read() if os.path.exists(p["ubulk"]) else b""
    size = None
    if getattr(args, "size", None):
        size = tuple(int(x) for x in args.size.lower().split("x"))
    try:
        fmt, pfs, mips = ue_texture.layout(uexp, len(ubulk), size=size, fmt=getattr(args, "format", None),
                                           mips=getattr(args, "mips", None))
    except ue_texture.TextureError as e:
        sys.exit("error: %s" % e)
    return base, p, uexp, ubulk, fmt, pfs, mips


def build_chain(rgba, w, h, fmt, mips, encoder):
    datas = []
    cur, cw, ch = rgba, w, h
    for m in mips:
        while (cw, ch) != (m.w, m.h):
            cur, cw, ch = bcn.downscale(cur, cw, ch)
        datas.append(bcn.encode(fmt, cur, cw, ch, encoder))
    return datas


def parse_renames(items):
    out = []
    for r in items or []:
        if "=" not in r:
            sys.exit("--rename needs OLD=NEW")
        a, b = r.split("=", 1)
        if len(a) != len(b):
            sys.exit("--rename %s: OLD and NEW must have the same length to patch bytes in place. "
                     "For other names use UAssetGUI (or another UAssetAPI tool) on the .uasset." % r)
        out.append((a.encode(), b.encode()))
    return out


def write_out(base, p, uexp, ubulk, out_dir, renames):
    os.makedirs(out_dir, exist_ok=True)
    name = os.path.basename(base)
    for a, b in renames:
        name = name.replace(a.decode(), b.decode())
    written = []
    if os.path.exists(p["uasset"]):
        ua = open(p["uasset"], "rb").read()
        for a, b in renames:
            if a not in ua:
                log("warning: %s not found in the .uasset" % a.decode())
            ua = ua.replace(a, b)
        written.append((os.path.join(out_dir, name + ".uasset"), ua))
    else:
        log("warning: no .uasset next to the .uexp; copy it yourself")
    written.append((os.path.join(out_dir, name + ".uexp"), uexp))
    if ubulk:
        written.append((os.path.join(out_dir, name + ".ubulk"), ubulk))
    for path, data in written:
        if os.path.abspath(path) in (os.path.abspath(x) for x in p.values()):
            sys.exit("refusing to overwrite the input %s; pick another --out" % path)
    for path, data in written:
        open(path, "wb").write(data)
        print(path)


def cmd_info(args):
    base, p, uexp, ubulk, fmt, pfs, mips = load(args.tex, args)
    print("%s  %s  %dx%d  %d mips" % (os.path.basename(base), pfs, mips[0].w, mips[0].h, len(mips)))
    for m in mips:
        print("  ", m)


def cmd_export(args):
    base, p, uexp, ubulk, fmt, pfs, mips = load(args.tex, args)
    m = mips[args.mip]
    rgba = bcn.decode(fmt, ue_texture.read_mip(m, uexp, ubulk), m.w, m.h)
    pngio.write_image(args.out, rgba, m.w, m.h)
    print(args.out)


def cmd_recolor(args, replace=False):
    base, p, uexp, ubulk, fmt, pfs, mips = load(args.tex, args)
    renames = parse_renames(args.rename)
    top = mips[0]
    if replace:
        rgba, w, h = pngio.read_image(args.image)
        if (w, h) != (top.w, top.h):
            if not args.fit:
                sys.exit("image is %dx%d, texture is %dx%d (add --fit to resize)" % (w, h, top.w, top.h))
            rgba = pngio.resize(rgba, w, h, top.w, top.h)
    else:
        log("decoding %s %dx%d" % (fmt, top.w, top.h))
        rgba = bcn.decode(fmt, ue_texture.read_mip(top, uexp, ubulk), top.w, top.h)
        spec = recolor_ops.load_spec(args.spec)
        rgba = recolor_ops.recolor(rgba, top.w, top.h, spec, os.path.dirname(os.path.abspath(args.spec)), log)
    if args.preview:
        pngio.write_image(args.preview, rgba, top.w, top.h)
        log("preview: %s" % args.preview)
    log("encoding %d mips" % len(mips))
    datas = build_chain(rgba, top.w, top.h, fmt, mips, args.encoder)
    ue, ub = ue_texture.write_mips(mips, datas, uexp, ubulk)
    write_out(base, p, ue, ub, args.out, renames)


def cmd_image(args):
    rgba, w, h = pngio.read_image(args.inp, tuple(int(x) for x in args.size.split("x")) if args.size else None)
    spec = recolor_ops.load_spec(args.spec)
    out = recolor_ops.recolor(rgba, w, h, spec, os.path.dirname(os.path.abspath(args.spec)), log)
    pngio.write_image(args.out, out, w, h)
    print(args.out)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)

    def tex_args(s):
        s.add_argument("tex", help="texture path (.uasset/.uexp/.ubulk or no extension)")
        s.add_argument("--size", help="override the size read from the header, WxH")
        s.add_argument("--format", help="override the pixel format: dxt1, dxt5, bc7, bgra8")
        s.add_argument("--mips", type=int, help="override the mip count")

    s = sub.add_parser("info", help="show format, size and where each mip is stored")
    tex_args(s)
    s = sub.add_parser("export", help="decode one mip to an image (.png, .rgba, or anything magick writes)")
    tex_args(s)
    s.add_argument("out")
    s.add_argument("--mip", type=int, default=0)
    for name in ("recolor", "replace"):
        s = sub.add_parser(name, help="recolour from a spec" if name == "recolor" else "use pixels from an image")
        tex_args(s)
        if name == "recolor":
            s.add_argument("--spec", required=True, help="recolour spec JSON")
        else:
            s.add_argument("--image", required=True, help="new top-mip image")
            s.add_argument("--fit", action="store_true", help="resize the image to the texture size")
        s.add_argument("--out", required=True, help="output folder (not the input folder)")
        s.add_argument("--rename", action="append", help="OLD=NEW equal-length name patch, repeatable")
        s.add_argument("--preview", help="also write the new top mip to this image")
        s.add_argument("--encoder", default="auto", choices=("auto", "magick", "builtin"),
                       help="BC1/BC3 encoder (BC7 always uses the built-in mode-6 encoder)")
    s = sub.add_parser("image", help="recolour an image file only (no texture)")
    s.add_argument("inp")
    s.add_argument("out")
    s.add_argument("--spec", required=True)
    s.add_argument("--size", help="WxH, for raw .rgba input")
    args = ap.parse_args(argv)
    if args.cmd == "info":
        cmd_info(args)
    elif args.cmd == "export":
        cmd_export(args)
    elif args.cmd == "recolor":
        cmd_recolor(args)
    elif args.cmd == "replace":
        cmd_recolor(args, replace=True)
    else:
        cmd_image(args)


if __name__ == "__main__":
    main()
