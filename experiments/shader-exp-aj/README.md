# Experiment AJ: cooks against AJ's own uniform-buffer layouts

2026-12-03, instance 18 (game build 25569308).

## Setup

The shader partner's stock UE 5.4 editor loads the plugin module **UrFxAJLayout** (`-AJLayout`). At PreDefault it rewrites the `FShaderParametersMetadata` of **View**, **InstancedView** and **TranslucentBasePass** to AJ's exact layouts, taken from `aj-ub-layouts.tsv` (members, offsets, rows/cols/elems):

| Buffer | Members | Size |
|---|---|---|
| View | 343 | 6304 B |
| InstancedView | 236 | 7888 B |
| TranslucentBasePass | 31 | 4064 B |

It then re-inits the declarations, so the generated `View.ush` etc. match AJ's hero3 engine. No engine source build is involved.

The five earlier tests were cooked again this way (separate DDC, 7,695 shaders, 0 errors). Each was spawned in front of the camera, one launch per key (`run_aj.sh`): shots are pre / +3 s / +6 s.

## Results

| Key | Test | Stock cook | AJ-layout cook |
|---|---|---|---|
| A | opaque unlit cube (control) | magenta | **magenta** (no regression) |
| N | opaque literal sprite | black | **magenta particles** |
| G | additive cube | nothing drawn | **draws, additive** |
| B | translucent cube | crash | **draws, translucent, no crash** |
| E | translucent sprite | crash | **draws, no crash** |

![rows: A, N, G, B, E](aj-all.jpg)

B's first run had the spawn probe time out, so nothing was spawned (the frames are darker/tinted, cause unknown). The rerun shown spawned it normally.

## Conclusion

**The uniform-buffer layout was the cause.** Stock 5.4 lays out View / InstancedView / TranslucentBasePass differently from AJ's hero3 engine. Shaders read the wrong members (black sprites, invisible additive) or the wrong resources (translucent crashes). With the layouts patched in the editor, our own compiled shaders draw correctly in every tested domain: opaque, sprite, additive and translucent. Custom shaders are possible without a UE source build.

Not covered yet: lit materials (ToonShadow shading model / MSM_ToonShadow), textures and parameters through MIs on these masters, Niagara, and skeletal-mesh vertex factories.
