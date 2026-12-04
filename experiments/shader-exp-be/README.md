# Experiments B–E: translucent, textured, lit, Cascade particles

2026-12-03. Each test is a cube or emitter cooked with stock UE 5.4.0 (`shader_exp_be.py`). As in A, every material defaults to
green and its MI sets magenta. The tests ran on a Deluxe test copy, spawned in a live battle
(`../shader-exp-a/spawn_cube.py`, `spawn_emitter.py`).

| Test | Material | Result |
|---|---|---|
| A | unlit opaque, panning stripes | **draws**, magenta, animates |
| B | unlit **translucent**, opacity 0.6 | **crash** about 2 s after spawn |
| C | unlit opaque, Texture2D via the shared wrap sampler | **draws**, magenta checker ([shot](c-textured.jpg)) |
| D | **default lit** opaque, roughness 0.4 | **draws**, lit and shaded by AJ's lighting ([shot](d-lit.jpg)) |
| E | Cascade sprite emitter, translucent unlit sprite material | **crash**, same place as B |

## Opaque works

Opaque materials (unlit or default lit, textured or not) cooked with a stock editor draw correctly:

- D works because the base pass only writes the GBuffer. AJ's own deferred-lighting shaders then light it.
- Nothing extra is needed for props, stage pieces or simple accessories with new shaders.

## Translucent crashes

B and E crash identically. A Foreground Worker thread reads a null pointer + 0xe0 at `AJGAME.exe+0x2a7a9d8`, and the
call stack matches too: `+0x2a837e4`, `+0x2a97055`, `+0x2a8ee6c`, `+0x2c0783e`. The 2026-12-01 particle crash looked the same.

At the crash ([crash-site.asm](crash-site.asm)):

- The code loops over a list of 32-bit codes and indexes a table with `(code >> 8) & 0xffff`.
- It stores a double at `+0x58` of each entry.
- The table pointer (`[obj+0x10]`) is null.

Translucent shaders don't read the moved `View` data any more than opaque ones do, so the layout is unlikely to be the
cause. The likely cause is that AJ's extra translucent passes (`TranslucentControlPass`, `CharacterTranslucencyMask`, and
`TranslucentBasePass.TranslucentControlEnable`) expect per-material data or shader types that a stock cook doesn't produce.
Pinning down which one is the next step: break on that address, or find the function that owns it.

## Next

- A Niagara sprite with an **opaque** (masked) material, to see whether particles themselves are fine.
- Identify the translucent crash. The fix is then either a small engine patch in a 5.4.4 build (add the missing passes or
  shader types) or a material setting that skips AJ's translucent passes.
