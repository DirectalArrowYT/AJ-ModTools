# Experiment T: bytecode transplant into the black sprite

2026-12-03, instance 18. Does swapping AJ's own sprite shader bytecode into our stock-cooked material make the Cascade
sprite draw? This separates "our compiled bytes are wrong" from "the material/map/emitter setup is wrong"
(see [shader-diff-b](../shader-diff-b/README.md)).

## Setup

`transplant.py <vsps|ps|vs|none> <outdir>`:

- Base: experiment N's cook (`M_ShaderTest_N_SpriteLiteral` + `PS_ShaderTest_N`, opaque unlit literal-colour sprite).
  It draws black in game.
- Donor: AJ's `M_SolidColor` (FluidNinjaLive), the sprite master that drew magenta through an MI in Q. Its
  `FParticleSpriteVertexFactory` base-pass VS and PS are matched to ours by DXBC bytes.
- AJ's PS takes its emissive from the Material UB (lerp of two vectors). Its first three instructions are replaced with
  `mov r0.xyz, l(4,0,4,0)` + nops, so it doesn't depend on our material's UB contents. The DXBC checksum isn't
  recomputed (vkd3d-proton doesn't check it).
- Replaced entries are stored uncompressed (length == uncompressed size). The .uasset export `SerialSize` and
  `BulkDataStartOffset` are shifted by the size change.
- Packed with `retoc to-zen --version UE5_4` (HeroGame/Content/ModTest layout), installed as its own pak,
  then spawned with `spawn_fx.py` in front of the camera (`run_t.sh`, 20 s after the battle starts).

## Results

| Test | VS | PS | Result |
|---|---|---|---|
| T0 | ours | ours | **black** (same as N: the repack itself changes nothing) |
| T1 | AJ | AJ (patched literal) | **magenta, drawn correctly** |
| T2 | ours | AJ | game crashed at spawn |
| T3 | AJ | ours | game crashed at spawn |

![T1 top (before / spawned / hidden), T0 bottom](t1-t0.jpg)

- **The cause is in our compiled sprite VS/PS bytes.** With AJ's bytes, the same cook, map, emitter and material draw
  correctly. With our own bytes repacked the same way, it stays black.
- Mixing one of ours with one of AJ's crashes the game (the VS outputs and PS inputs don't line up: AJ's VS has the extra
  `PARTICLE_VELOCITY` interpolant), so this test can't say whether it is the VS or the PS.
- Diff (b) found the VS position math bit-identical and the bindings the same. So the next places to look are
  the PS-side differences and the VS output/PS input signature (`PARTICLE_VELOCITY`, the extra `SV_Target5` write).
  The partner's experiment R (a cook with `r.VelocityOutputPass=1`, which gives the stock compiler AJ's velocity
  permutation) tests that directly.

## Practical use

A transplant is a working route on its own: a material that only needs a different colour/texture can borrow AJ's
compiled sprite shaders and set the values through its own Material UB. Limits: the material's UB layout has to match the
donor's, and the donor's resource bindings have to fit. MIs of AJ's sprite masters (Q) are still the simpler route.
