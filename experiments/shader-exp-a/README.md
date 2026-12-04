# Experiment A: a stock-compiled unlit material in AJ

2026-12-03. **Result: it draws, and its material-instance parameters work.**

![cube in battle](result.jpg)

## What was built

The material was made on the laptop with stock UE 5.4.0 (`shader_exp_a.py`, run in the editor) and cooked for Windows (`PCD3D_SM5`):

- `/Game/ModTest/Shader/M_ShaderTest_Unlit`: unlit opaque, with stripes panned by time. Default colour green.
- `MI_ShaderTest`: sets the colour to magenta.
- `SM_ShaderTest`: a cube that uses the MI.

Packed as `zzz_ShaderExpA_P.{utoc,ucas,pak}` with a copied `.sig`, and installed on a Deluxe test copy under
`HeroGame/DeluxeEdition/Paks` (ajdeluxe links that folder into `Content/Paks/~deluxe_mods` at launch and empties anything
else there).

## How it was shown

There's no level edit. In a running battle:

1. Load the mesh: `KismetSystemLibrary` MakeSoftObjectPath → Conv_SoftObjPathToSoftObjRef → LoadAsset_Blocking.
2. Spawn a `StaticMeshActor` 450 units in front of the battle camera:
   `GameplayStatics.BeginDeferredActorSpawnFromClass` / `FinishSpawningActor`.
3. Set the actor to Movable and call `SetStaticMesh`.

`spawn_cube.py` does all three through AJBot's `uecall` (native `ProcessEvent`). `probe_parms.py` prints a UFunction's
parameter offsets. UE4SS Lua `SpawnActor` returned nil, and its `FVector` returns read as zeros here.

## Result

- The cube draws **magenta**, so the MI parameters reach the shader.
- The stripes change between screenshots a few seconds apart (`View.GameTime` is read correctly).
- No missing-shader warnings, no crash.

## Why it works, given AJ's different `View`

A stock-compiled shader reads `View` at stock offsets. AJ's first extra member is at byte 2452, so every member
below that is at the same place in both (`research/data/view-member-offsets.tsv`):

- `GameTime` 2404, `PreExposure` 2296, the view/clip matrices, `ViewSizeAndInvSize` and similar are all unchanged.
- The shipping game does not reject the mismatched layout hash.

Textures and samplers inside `View` are bound by their index in the layout. AJ inserts `ToonLut`/`ToonLutSampler` right
after `PreIntegratedBRDFSampler`, so:

- **Same slot (safe):** the first 48 resources. That includes `MaterialTextureBilinear{Wraped,Clamped}Sampler`, every
  `Shared*Sampler`, the Perlin noise textures and `PreIntegratedBRDF`.
- **Shifted by 2 (wrong texture):** `SkyIrradianceEnvironmentMap` and everything after it (sky/hair/water/landscape/VT
  resources).

## Working rule (unlit opaque confirmed; the rest is to test)

A material compiled with a stock editor works in AJ **as long as its shaders only read `View` members below offset 2452
and resources up to `PreIntegratedBRDFSampler`**. Things likely to read past that:

- directional/atmosphere light, height/volumetric fog
- sky light and reflection captures
- lit translucency
- some vertex factories (Niagara sprites: the 2026-12-01 particle crash)

Next tests: translucent unlit, a textured material using shared samplers, a lit default material, a Niagara sprite.
