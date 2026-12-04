# AJ's custom engine and new shader code

Status: research, 2026-12-03. Nobody has drawn a new material shader in game with this yet.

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

## What that means for modders

1. **Unlit / translucent materials:** a 5.4.4 source build with the `View` additions above (and
   `TranslucentControlEnable` for translucent) should compile shaders whose layout matches. This is the smallest engine
   patch, and the next thing to test.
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
writes `ajshaderdump_ub.tsv` and a log next to the exe. It only reads memory. Remove it afterwards.
