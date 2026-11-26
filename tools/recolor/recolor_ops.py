"""Recolour RGBA pixels from a JSON spec (pure Python).

Spec:
  {"ops": [ {"op": "tint", "color": [38, 62, 150], "mask": {...}, "feather": 1.2},
            {"op": "hue",  "degrees": 120, "saturation": 1.0, "value": 1.0, "mask": {...}},
            {"op": "map",  "from": [200, 30, 30], "to": [30, 60, 200], "tolerance": 40, "mask": {...}} ]}

Ops run in order. Every mask is measured on the ORIGINAL pixels, so one op does not change what the next one
selects. Alpha is never changed.

  tint  Paint the masked area one colour but keep its shading: each pixel's brightness is compared with the
        median brightness of the area (capped at `max_shade`, default 1.8). Good for flat-filled toon textures.
  hue   Turn the hue by `degrees`, then scale saturation and value.
  map   Pixels near the `from` colour (RGB distance < `tolerance`, soft over the last `softness` units, default
        a quarter of the tolerance) take the hue of `to`, with saturation and value scaled by to/from.

Mask (all keys optional, all given conditions must hold):
  "hue": [from, to]     degrees 0..360; [330, 20] wraps through red
  "sat": [min, max]     0..1
  "val": [min, max]     0..1 (HSV value = brightest channel)
  "alpha": [min, max]   0..255
  "rect": [x0, y0, x1, y1]   fractions of width/height, x1/y1 exclusive
  "image": "mask.png"   white = full effect, black = none; same size as the texture (path relative to the spec)
  "invert": true        flip the result
"feather" (per op, pixels, default 0) blurs the mask edge.
"""
import json
import os

import pngio


def rgb_to_hsv(r, g, b):
    mx, mn = max(r, g, b), min(r, g, b)
    d = mx - mn
    if d == 0:
        h = 0.0
    elif mx == r:
        h = (60.0 * (g - b) / d) % 360
    elif mx == g:
        h = 60.0 * (b - r) / d + 120
    else:
        h = 60.0 * (r - g) / d + 240
    return h, (d / mx if mx else 0.0), mx / 255.0


def hsv_to_rgb(h, s, v):
    v *= 255.0
    if s <= 0:
        return v, v, v
    h = (h % 360) / 60.0
    i = int(h)
    f = h - i
    p, q, t = v * (1 - s), v * (1 - s * f), v * (1 - s * (1 - f))
    return [(v, t, p), (q, v, p), (p, v, t), (p, q, v), (t, p, v), (v, p, q)][i % 6]


def _in_range(x, r):
    return r[0] <= x <= r[1]


def _hue_in(hh, r):
    a, b = r[0] % 360, r[1] % 360
    return a <= hh <= b if a <= b else (hh >= a or hh <= b)


def _blur(m, w, h, radius):
    """Three box passes per axis: close to a Gaussian with sigma ~ radius."""
    r = max(1, int(round(radius)))
    for _ in range(3):
        for axis in (0, 1):
            n, lines, step = (w, h, 1) if axis == 0 else (h, w, w)
            out = [0.0] * (w * h)
            for li in range(lines):
                base = li * w if axis == 0 else li
                row = [m[base + i * step] for i in range(n)]
                acc = sum(row[min(n - 1, max(0, j))] for j in range(-r, r + 1))
                inv = 1.0 / (2 * r + 1)
                for i in range(n):
                    out[base + i * step] = acc * inv
                    acc += row[min(n - 1, i + r + 1)] - row[max(0, i - r)]
            m = out
    return m


class Image:
    def __init__(self, rgba, w, h):
        self.rgba, self.w, self.h = rgba, w, h
        self.hsv = [rgb_to_hsv(rgba[i], rgba[i + 1], rgba[i + 2]) for i in range(0, w * h * 4, 4)]


def build_mask(img, spec, base_dir="."):
    """List of floats 0..1, one per pixel."""
    w, h = img.w, img.h
    if not spec:
        return [1.0] * (w * h)
    ext = None
    if "image" in spec:
        mpath = spec["image"] if os.path.isabs(spec["image"]) else os.path.join(base_dir, spec["image"])
        mr, mw, mh = pngio.read_image(mpath)
        if (mw, mh) != (w, h):
            mr = pngio.resize(mr, mw, mh, w, h)
        ext = [max(mr[i], mr[i + 1], mr[i + 2]) / 255.0 for i in range(0, w * h * 4, 4)]
    rect = spec.get("rect")
    out = []
    for i, (hh, s, v) in enumerate(img.hsv):
        ok = True
        if "hue" in spec and not (s > 0 and _hue_in(hh, spec["hue"])):
            ok = False
        elif "sat" in spec and not _in_range(s, spec["sat"]):
            ok = False
        elif "val" in spec and not _in_range(v, spec["val"]):
            ok = False
        elif "alpha" in spec and not _in_range(img.rgba[i * 4 + 3], spec["alpha"]):
            ok = False
        elif rect:
            x, y = (i % w) / w, (i // w) / h
            ok = rect[0] <= x < rect[2] and rect[1] <= y < rect[3]
        val = 1.0 if ok else 0.0
        if ext is not None:
            val *= ext[i]
        if spec.get("invert"):
            val = 1.0 - val
        out.append(val)
    return out


def _apply(img, out, op, mask, hard):
    w, h = img.w, img.h
    kind = op["op"]
    if kind == "tint":
        col = op["color"]
        sel = sorted(img.hsv[i][2] for i in range(w * h) if hard[i] >= 0.5)
        if not sel:
            return 0
        ref = max(sel[len(sel) // 2], 1e-3)
        cap = float(op.get("max_shade", 1.8))
        for i in range(w * h):
            k = mask[i]
            if k <= 0:
                continue
            shade = min(cap, img.hsv[i][2] / ref)
            for c in range(3):
                t = min(255.0, col[c] * shade)
                out[i * 4 + c] = out[i * 4 + c] * (1 - k) + t * k
        return len(sel)
    if kind == "hue":
        dg, sm, vm = float(op.get("degrees", 0)), float(op.get("saturation", 1)), float(op.get("value", 1))
        n = 0
        for i in range(w * h):
            k = mask[i]
            if k <= 0:
                continue
            hh, s, v = img.hsv[i]
            r, g, b = hsv_to_rgb(hh + dg, min(1.0, s * sm), min(1.0, v * vm))
            for c, t in enumerate((r, g, b)):
                out[i * 4 + c] = out[i * 4 + c] * (1 - k) + t * k
            n += 1
        return n
    if kind == "map":
        fr, to = op["from"], op["to"]
        tol = float(op.get("tolerance", 30))
        soft = float(op.get("softness", tol / 4))
        fh, fs, fv = rgb_to_hsv(*fr)
        th, ts, tv = rgb_to_hsv(*to)
        n = 0
        for i in range(w * h):
            if mask[i] <= 0:
                continue
            r, g, b = img.rgba[i * 4:i * 4 + 3]
            d = ((r - fr[0]) ** 2 + (g - fr[1]) ** 2 + (b - fr[2]) ** 2) ** 0.5
            if d >= tol:
                continue
            k = mask[i] * (1.0 if d <= tol - soft or soft <= 0 else (tol - d) / soft)
            _, s, v = img.hsv[i]
            ns = min(1.0, s * ts / fs) if fs > 1e-3 else ts
            nv = min(1.0, v * tv / fv) if fv > 1e-3 else tv
            for c, t in enumerate(hsv_to_rgb(th, ns, nv)):
                out[i * 4 + c] = out[i * 4 + c] * (1 - k) + t * k
            n += 1
        return n
    raise ValueError("unknown op %r (tint, hue, map)" % kind)


def load_spec(path):
    spec = json.load(open(path, encoding="utf-8"))
    if isinstance(spec, list):
        spec = {"ops": spec}
    if not spec.get("ops"):
        raise ValueError("%s has no ops" % path)
    return spec


def recolor(rgba, w, h, spec, base_dir=".", log=None):
    """Return new RGBA bytes."""
    img = Image(rgba, w, h)
    out = [float(x) for x in rgba]
    for n, op in enumerate(spec["ops"]):
        hard = build_mask(img, op.get("mask"), base_dir)
        mask = _blur(hard, w, h, float(op["feather"])) if op.get("feather") else hard
        hit = _apply(img, out, op, mask, hard)
        if log:
            log("op %d (%s): %d pixels" % (n, op["op"], hit))
    res = bytearray(len(rgba))
    for i, x in enumerate(out):
        res[i] = min(255, max(0, int(x + 0.5)))
    for i in range(3, len(rgba), 4):
        res[i] = rgba[i]
    return res
