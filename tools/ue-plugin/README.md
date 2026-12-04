# UrFxAJLayout: cook custom shaders that work in All's Justice

All's Justice runs a modified UE 5.4.4 ("hero3"). Its engine adds members to three uniform buffers that every
material shader reads:

| Struct | Stock 5.4 | AJ | AJ adds |
|---|---|---|---|
| FViewUniformShaderParameters (`View`) | 5728 B | 6304 B | IsCustomPaused, IsSequencerState, DepthOfFieldFocalCutoffDistance, CharacterDirectionalLightParams[17], CharacterDirectionalLightParams2[16], ToonLut + ToonLutSampler (243 members shift) |
| FInstancedViewUniformShaderParameters | 7344 B | 7888 B | the same five non-resource members |
| FTranslucentBasePassUniformParameters | 4048 B | 4064 B | TranslucentControlEnable |

A material cooked by stock UE 5.4 reads these buffers at stock offsets. In AJ that breaks every material except opaque and
masked meshes:
- translucent materials crash the game (AJGAME+0x2a7a9d8);
- additive materials draw nothing;
- Cascade sprites draw black.

With this plugin, the same materials cooked with `-AJLayout` all draw, with no crash. Tested on instance 18 on 2026-12-03:
opaque, opaque sprite, additive, translucent mesh, and translucent sprite (see experiments/shader-exp-aj).

## How it works

The plugin is an editor module loaded at `PreDefault`.

When the editor is started with `-AJLayout`, the module rewrites the `FShaderParametersMetadata` of the three structs:
- the member list, the offsets and the size, taken from AJ's runtime layout dump;
- then it rebuilds each struct's HLSL declaration, resource table and RHI layout.

Shaders compiled afterwards (for example during a cook) use AJ's layouts.

Without `-AJLayout` it does nothing.

UE 5.4 registers these structs lazily (`FShaderParametersMetadataRegistration::CommitAll`) and builds their layouts before
any usable plugin loading phase. So the module rebuilds the layouts instead of patching them before they're built.

## Build

1. Generate the table from the AJ dump:

   ```
   python gen_ajlayout_table.py ../../research/data/aj-ub-layouts.tsv UrFxAJLayout/Source/UrFxAJLayout/Private/AJLayoutTable.inl
   ```

   The input is `research/data/aj-ub-layouts.tsv`. Its columns are: struct, var, struct_size, usecase, member, shader_type,
   base_type (numeric EUniformBufferBaseType), precision, rows, cols, elems, offset, substruct.
2. Copy `UrFxAJLayout/` into your project's `Plugins/` folder and build the editor target.

Built and tested with the stock Epic launcher **UE 5.4** (Windows, Win64 Development editor), with a project set to cook
PCD3D_SM5.

## Use

Cook with the flag and a separate DDC. AJ-layout shaders have different keys, but keeping them apart avoids any mix-up:

```
set UE-LocalDataCachePath=D:\UEBake\DDC_aj
UnrealEditor-Cmd.exe MyProject.uproject -AJLayout -run=cook -targetplatform=Windows -COOKDIR=/Game/MyMod -unattended -nop4 -nosplash
```

- The first `-AJLayout` cook recompiles everything: about 7,700 shaders, roughly 35 minutes on 17 workers.
- Look for this line in the log: `LogAJLayout: Display: AJLayout: patched 3/3 uniform buffer structs`. If it can't patch all
  three structs, the module stops with a Fatal error rather than cook a partial layout.
- **Never render with an `-AJLayout` editor.** The engine's C++ structs stay stock-sized, so only cook or run commandlets with it.
- Pack the cooked output as usual (for example retoc to-zen, UE5_4). Shader code is inline in the cooked material, because
  `bShareMaterialShaderCode=False`.

## Not covered yet

- MSM_ToonShadow (AJ's toon shading model, which uses ToonLut).
- Niagara materials.
- Skeletal-mesh materials.
- `FDeferredLightUniformStruct`, which also differs in AJ but is only read by light passes, not material shaders.
