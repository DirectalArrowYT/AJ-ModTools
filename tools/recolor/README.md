# recolor: recolour a cooked AJ texture without the editor

`aj_recolor.py` changes the pixels of a cooked Texture2D from *MY HERO ACADEMIA: All's Justice* (UE 5.4) and
writes a replacement you can pack. Format, size and mip layout stay the same. So there are no header changes, no
cook and no new shaders.

This is how we made extra costume colours for a fighter whose material instances have no tint parameter: the
colour is in the texture, so we recoloured the texture and cloned the material instances to point at it (see
`research/costumes-and-materials.md`, sections 3 and 5).

Pure Python 3 (3.8 or newer). No numpy, no PIL. ImageMagick (`magick`) is optional: it gives better DXT1/DXT5
encoding and reads image formats other than PNG.

## What it does

- Reads the legacy form of a texture: `.uasset` + `.uexp` (+ `.ubulk`). Get it with
  [retoc](https://github.com/trumank/retoc) `to-legacy`.
- Reads size, pixel format and mip count from the `.uexp`. Finds each mip: inline in the `.uexp`, or in the
  `.ubulk`.
- Decodes the top mip, recolours it from a spec (or takes pixels from your image), rebuilds every mip, encodes them
  and writes them back at the same offsets.
- Optionally renames the asset (equal-length names only, patched in the `.uasset`).

Supported pixel formats: `PF_DXT1` (BC1), `PF_DXT5` (BC3), `PF_BC7`, `PF_B8G8R8A8`.

## Usage

```
python3 aj_recolor.py info    TEX
python3 aj_recolor.py export  TEX out.png [--mip N]
python3 aj_recolor.py recolor TEX --spec spec.json --out DIR [--rename OLD=NEW ...] [--preview p.png]
python3 aj_recolor.py replace TEX --image new.png --out DIR [--fit] [--rename OLD=NEW ...]
python3 aj_recolor.py image   in.png out.png --spec spec.json
```

`TEX` is the texture path with or without extension. `--out` must not be the input folder.

- `info`: format, size and where each mip is stored.
- `export`: decode one mip to `.png` (or `.rgba`, or anything `magick` writes). Use it to paint a mask.
- `recolor`: apply a spec. `--preview` also writes the new top mip as an image.
- `replace`: use your own image as the new top mip (e.g. a card thumbnail). `--fit` resizes it.
- `image`: recolour a plain image. Handy to tune a spec on an FModel PNG export before touching the asset.
- `--encoder builtin|magick|auto`: DXT1/DXT5 encoder. `auto` uses `magick` when it is installed.
- `--size`, `--format`, `--mips` override what the header says. You should not need them.

## Recolour spec

```json
{"ops": [
  {"op": "tint", "color": [38, 62, 150], "feather": 1.2,
   "mask": {"val": [0, 0.2], "sat": [0, 0.35], "rect": [0, 0, 0.82, 1]}},
  {"op": "hue", "degrees": 200,
   "mask": {"hue": [330, 20], "sat": [0.45, 1], "val": [0.15, 1]}},
  {"op": "map", "from": [235, 200, 40], "to": [200, 200, 210], "tolerance": 40}
]}
```

Ops run in order. Every mask is measured on the original pixels. Alpha never changes.

| Op | What it does |
|---|---|
| `tint` | Paints the masked area `color` but keeps its shading: each pixel's brightness is divided by the area's median brightness (capped by `max_shade`, default 1.8). This suits AJ's flat toon fills with ink lines. |
| `hue` | Turns the hue by `degrees`, then multiplies saturation by `saturation` and value by `value` (both default 1). |
| `map` | Pixels within `tolerance` (RGB distance) of `from` take the hue of `to`. Saturation and brightness scale by to/from. The edge fades over `softness` (default tolerance / 4). |

Mask keys (all optional; every key given must match):

| Key | Meaning |
|---|---|
| `hue: [a, b]` | hue in degrees; `[330, 20]` wraps through red. Grey pixels never match. |
| `sat: [min, max]` | saturation 0..1 |
| `val: [min, max]` | HSV value 0..1 (the brightest channel) |
| `alpha: [min, max]` | alpha 0..255 |
| `rect: [x0, y0, x1, y1]` | part of the texture, as fractions of width and height |
| `image: "mask.png"` | white = full effect, black = none. Path is relative to the spec file. |
| `invert: true` | flip the mask |

`feather` (on the op, in pixels) softens the mask edge.

## Example

Make colour 2 of a costume from colour 1:

```
retoc to-legacy ...   # your own export of .../PlNN_001/Tex/T_plNN_001_body_D
python3 aj_recolor.py export T_plNN_001_body_D body.png
python3 aj_recolor.py image body.png test.png --spec blue.json        # tune the spec on the PNG
python3 aj_recolor.py recolor T_plNN_001_body_D --spec blue.json --out legacy/.../PlNN_002/Tex \
        --rename _001_=_002_ --rename PlNN_001=PlNN_002
retoc to-zen --version UE5_4 legacy zzz_MyColours_P.utoc
```

The new texture only shows up if a material instance points at it. For a `_CV` colour slot, every colour folder
needs its own copy of each `_CV` material instance (see `research/costumes-and-materials.md`). Our way was to clone
the cooked material instances of colour 1 and patch the folder and texture names in them (equal lengths). This
tool only does the texture part. The same `--rename` byte patch works on a material instance's `.uasset`, but check
the result in FModel.

## Tested

All on synthetic data made by the tests (no game files are in this repo):

- BC1, BC3 and BC7 encode then decode: max error per channel 16 (BC1/BC3) and 12 (BC7) on a test image.
- The BC7 decoder against ImageMagick's on 1024 random blocks covering all eight modes: identical output.
- The BC1/BC3 path through `magick` (when installed).
- A fake texture laid out like AJ's (header, 2 mips in `.ubulk`, the rest inline): `recolor` keeps every byte
  outside the mip data, keeps file sizes, applies the rename, and the red area turns blue while the rest stays.
- A one-mip BC7 texture (like AJ's 200x200 card thumbnails) with `replace --fit`, then `export`.
- Wrong format or a `.ubulk` of the wrong size stops with an error.
- PNG read/write, including the PNG filters ImageMagick writes.

Run them with `python3 -m unittest discover -s tests` from this folder.

We also ran it locally on one real 2048x2048 DXT5 costume texture. The whole recolour took about 15 s with
`magick` (23 s with the built-in encoder). The layout matched what we had found by hand: mips 0-4 in `.ubulk`,
5-11 inline. We have not yet checked this tool's output in game. The method (same format and layout, new pixels) is
the one we tested in game.

## Limits

- The BC7 encoder uses mode 6 only. Fine for UI art and soft images. Hard edges inside a 4x4 block (three colours or
  more) lose detail. It is slow on big textures: about 2.5 s for 512x512, so roughly 40 s for 2048x2048.
- The built-in DXT1/DXT5 encoder is simple. Install ImageMagick for better quality.
- Mips are rebuilt from the new top mip with a 2x2 box filter, not copied from the original mip chain.
- Not supported: cube maps, texture arrays, volume textures, `.uptnl` optional mips, a `.ubulk` with padding,
  normal maps and other non-colour formats (BC4, BC5, BC6H).
- `--rename` only patches equal-length strings. For other names use UAssetGUI.
- Masks are measured on the original colours. Tune them on an exported PNG first (`image`), since every texture is
  painted differently.
- Big textures need memory: about 2 GB of RAM for 2048x2048.
