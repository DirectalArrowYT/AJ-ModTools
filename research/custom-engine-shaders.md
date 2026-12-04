# AJ's custom engine and new shader code

Status: research, 2026-12-03. **A stock-compiled unlit opaque material now draws in game**
([experiments/shader-exp-a](../experiments/shader-exp-a/README.md)). See "Which stock shaders work" below.

## Summary

AJ runs a modified Unreal Engine 5.4.4 (built from a branch named `hero3_branch`). It renders with D3D12 at feature
level SM5, so its shader format is `PCD3D_SM5`, and the shipped bytecode is FXC DXBC.

Material instances that only set parameters work with a stock editor. **New shader code compiled with a stock
editor does not.** Stock-compiled particle masters were tested on 2026-12-01. In a shared shader library, the game
reported them missing and drew the default material. Inline, the game crashed in a PSO background worker.

The reason: every material shader binds the `View` uniform buffer, and AJ's `View` has **7 members stock doesn't**.
That shifts the offsets of everything after them, and the layout hash no longer matches. Translucent materials also
bind `TranslucentBasePass`, which has one extra member at its end.

## What changed (from an in-game dump)

`tools/shaderdump` is a read-only asi. It dumped every `FShaderParametersMetadata` in the running game (382 structs,
11,492 members) to [`data/aj-ub-layouts.tsv`](data/aj-ub-layouts.tsv). The members below were checked against Epic's
`5.4.4-release` source.

Base types: 2 int32, 3 uint32, 4 float, 5 texture, 8 sampler. `cols`/`elems` are vector width and array count.

### `FViewUniformShaderParameters` (size 6304 bytes)

| New member | Type | Offset | Comes right after (stock) |
|---|---|---|---|
| `IsCustomPaused` | uint32 | 2452 | `WorldIsPaused` |
| `IsSequencerState` | uint32 | 2456 | `IsCustomPaused` |
| `DepthOfFieldFocalCutoffDistance` | float | 2628 | `DepthOfFieldFocalRegion` |
| `CharacterDirectionalLightParams` | uint4[17] | 4880 | `EnvironmentComponentsFlags` |
| `CharacterDirectionalLightParams2` | float4[16] | 5152 | `CharacterDirectionalLightParams` |
| `ToonLut` | Texture2D | 5792 | `PreIntegratedBRDFSampler` |
| `ToonLutSampler` | sampler | 5800 | `ToonLut` |

`FInstancedViewUniformShaderParameters` has the same scalar additions.

### Other changed stock structs

- `FTranslucentBasePassUniformParameters`: `TranslucentControlEnable` (float, offset 4048), added as its last member.
- `FDeferredLightUniformStruct`: character/other light intensities, shadow colour bias, backlight threshold,
  `CL_LightNum` / `CL_LightIndexes` / `CL_FaceLightDirection`. Used only by global lighting shaders.
- `FTonemapParameters`: `CharacterColorGradingLUT`, `TranslucentControl*`.
- `FSkyDiffuseLightingParameters`: `SkyColorBlend`, `SkyColorIntensity`.
- `FOpaqueBasePassUniformParameters` and the Primitive data are stock.

### New passes, shading model and shader types

- Shading model `MSM_ToonShadow`.
- New mesh passes with their own uniform buffers: `OutlinePass`, `OutlineMaskDistortionPass`, `OutlineBloomMask`,
  `OffsetShadowDepth`, `CharacterTranslucencyMask`, `TranslucentControlPass`.
- Their mesh-material shader types should be in AJ character materials' shader maps:
  - `FOutlineMeshVS/PS`, `FOutlineMaskDistortionMeshVS/PS`, `FOutlineBloomMaskVS/PS`
  - `FTranslucentControlVS/PS`, `FTranslucentOutlineControlVS/PS`
  - `TOffsetShadowDepthVS<false/true>`, `FOffsetShadowDepthPS`
- About 25 global `.usf` files stock 5.4.4 doesn't have: `Outline*`, `PostProcessOutline*`, `OffsetShadow*`,
  `FillShadow/*`, `TranslucentControl*`, `PostProcessCharacterMask`, `PostProcessFog`,
  `MergeOutline/TranslucencyMaterialFlags`.

## Which stock shaders work

Diffing the stock 5.4.0 dump (`data/stock540-ub-layouts.tsv`) against AJ gives `data/ub-diff.md`
(`tools/ubdiff/ubdiff.py`). Of the 160 uniform buffers stock registers:

- 155 are identical.
- 4 differ: `View`, `InstancedView`, `TranslucentBasePass` (appended only), `DeferredLight`.
- `Scene` wasn't found by the dump.

The shipping game does not reject the layout-hash mismatch. A shader breaks only if it **reads** something that moved:

- `View` scalars from offset 2452 on (`CameraCut`, directional/atmosphere light, fog, sky...). Everything before that,
  including the matrices, `GameTime` and `PreExposure`, is unchanged. Per-member offsets: `data/view-member-offsets.tsv`.
- `View` resources from `SkyIrradianceEnvironmentMap` on (bound by index, shifted by 2 by `ToonLut`).
  `MaterialTexture*Sampler`, `Shared*Sampler`, the noise textures and `PreIntegratedBRDF` are unchanged.

Experiment A confirmed it for unlit opaque: it draws, MI parameters work, and the time-based panning works.
Experiments B–E ([experiments/shader-exp-be](../experiments/shader-exp-be/README.md)):

- Textured unlit and **default lit** opaque also draw.
- **Translucent materials (mesh or Cascade sprite) crash** the game in a worker thread (`AJGAME.exe+0x2a7a9d8`). The
  likely cause is AJ's extra translucent passes, not `View`.
- F–H ([experiments/shader-exp-fh](../experiments/shader-exp-fh/README.md)): alpha translucency crashes in every
  TranslucencyPass tried. Additive doesn't crash but isn't drawn. A masked Cascade sprite didn't crash, but nothing was
  visible (unclear why).
- I–K ([experiments/shader-exp-ik](../experiments/shader-exp-ik/README.md)): a masked mesh draws. A masked Cascade
  sprite isn't drawn, and an opaque one draws black (and probably stalls rendering). So for now, effects that need
  particles should reuse AJ's own particle materials through MIs.
- L–M ([experiments/shader-exp-lm](../experiments/shader-exp-lm/README.md)): opaque sprites stay black even with a
  constant emissive that reads neither `ParticleColor` nor UVs. They write depth, so only the colour is lost. The
  cause is the Cascade sprite vertex factory path in AJ, not the material graph.
- N ([experiments/shader-exp-n](../experiments/shader-exp-n/README.md)): a hard-coded literal colour (no parameters,
  no MI) is black too, so the material parameter buffer isn't the cause either. The colour output is lost on the
  sprite path itself.
- O ([experiments/shader-exp-o](../experiments/shader-exp-o/README.md)): the same literal colour on a Cascade **mesh**
  emitter draws magenta. Only the sprite vertex factory is broken. Mesh emitters (e.g. a camera-facing plane) are a
  working route for opaque/masked particle effects today.

### Why Cascade sprites draw black (shader-map dump, 2026-12-03)

`tools/shaderdump` now also dumps the vertex factory and shader type tables, and can scan the heap for frozen mesh
shader maps (which shader types each loaded material holds per vertex factory):
[`aj-vertexfactories.tsv`](data/aj-vertexfactories.tsv), [`aj-shadertypes.tsv`](data/aj-shadertypes.tsv),
[`aj-meshmaps-battle.tsv`](data/aj-meshmaps-battle.tsv) (a battle), and
[`aj-meshmaps-battle-plus-expN.tsv`](data/aj-meshmaps-battle-plus-expN.tsv) (the same after spawning N).

- No AJ-only base-pass or sprite shader types exist. The 56 AJ-only types ([list](data/aj-only-shadertypes.txt)) are
  outline, translucent-control, character-mask and post-process ones. The vertex factory list matches stock apart from
  water.
- The **stock-cooked N** sprite map holds `TBasePassVSFNoLightMapPolicy` + `TBasePassPSFNoLightMapPolicy` only.
- **AJ's own** `FParticleSpriteVertexFactory` maps almost all also hold `TBasePassPSFNoLightMapPolicySkylight`
  (e.g. 9 maps with exactly VS + PS + PS-Skylight).
- Stock 5.4 only compiles the Skylight PS for lit materials. AJ's renderer most likely asks for the Skylight PS on the
  sprite path. With it missing, the sprite gets no base-pass draw: depth from the default depth shader, colour stays
  cleared, so it's black. Mesh particles (O) and static meshes (A) evidently don't take that route.
- **Ruled out by P** ([experiments/shader-exp-p](../experiments/shader-exp-p/README.md)): a default-lit sprite whose
  map has exactly AJ's 12-type set, Skylight PS included, still draws black. The `SpriteVF` UB is identical too. The
  remaining suspect is the sprite base-pass VS reading a `View` member that moved (e.g. `GPUSceneViewId`,
  `StereoPassIndex`), which would misplace our colour draw while AJ's own depth shaders still place depth correctly.
- **Q** ([experiments/shader-exp-q](../experiments/shader-exp-q/README.md)): the same emitter with an MI of AJ's own
  sprite master `M_SolidColor` (`Color` = magenta) **draws magenta**. The emitter and sprite vertex data are fine, and
  AJ-compiled sprite shaders draw them. Only our stock-compiled sprite shader code fails. The partner checked the
  `View` members the sprite VS reads and none moved, so the next step is a bytecode diff against AJ's own sprite
  shaders. Until then, sprite effects should use MIs of AJ's sprite masters (or mesh emitters).
- **Diff (b)** ([experiments/shader-diff-b](../experiments/shader-diff-b/README.md)): our sprite VS/PS against
  `M_SolidColor`'s. Bindings and VS inputs match, and the VS position math is bit-identical. AJ's PS also writes
  `SV_Target5 = 0` and its VS has an unused `PARTICLE_VELOCITY` interpolant. Target5 isn't the cause, though: AJ's
  meshes write it too, our working meshes don't, and our black lit sprite P does. The cause is probably outside the
  base-pass bytecode (a pipeline that fails to build, or a pass/permutation choice). Next: a bytecode transplant test.
- **T** ([experiments/shader-exp-t](../experiments/shader-exp-t/README.md)): with `M_SolidColor`'s VS + PS (emissive
  patched to a literal) swapped into N's cook, the sprite **draws magenta**. The same repack with our own shaders stays
  black. So the cause is in our compiled sprite VS/PS bytes after all, not in the map, emitter or material. Mixing
  one of ours with one of AJ's crashes (mismatched interpolants), so VS vs PS is still open.

## What that means for modders

1. **Unlit / translucent materials:** simple ones may already work from a stock editor (see above). Materials that read
   moved members need a 5.4.4 source build with the `View` additions above (and `TranslucentControlEnable` for
   translucent), so the compiled layout matches.
2. **Lit / toon materials** also need `MSM_ToonShadow` and the toon lighting code in the base pass. Those have to be
   rebuilt from AJ's own DXBC (disassembly), because their source isn't shipped.
3. A material without the outline/offset-shadow shader types is expected to simply not draw in those passes (no outline).
   This is unconfirmed.

## Dump tool

`tools/shaderdump`. Build:

```
cargo build --release --target x86_64-pc-windows-gnu
```

Copy `ajshaderdump.dll` as `ajshaderdump.asi` next to `AJGAME.exe` (any ASI loader). About 40 s after start it
writes `ajshaderdump_ub.tsv`, `ajshaderdump_vf.tsv`, `ajshaderdump_shadertypes.tsv` and a log next to the exe.
Creating an empty `ajshaderdump.go` there later scans the heap for frozen mesh shader maps (about 2 s) and writes
`ajshaderdump_meshmaps_<n>.tsv`: per vertex factory, each distinct set of shader types and how many maps hold it.
Scan before and after loading an asset to tell its maps apart. It only reads memory. Remove it afterwards.

## Working route: cook against AJ's layouts (2026-12-03)

The [UrFxAJLayout](../tools/ue-plugin/README.md) editor plugin (`-AJLayout`) patches View, InstancedView and TranslucentBasePass to AJ's
layouts before cooking. With it, stock-5.4 cooks of opaque, sprite, additive and translucent materials all draw in game
([shader-exp-aj](../experiments/shader-exp-aj/README.md)). No engine source build is needed.
