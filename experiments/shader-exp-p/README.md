# Experiment P: default-lit sprite with emissive (Skylight PS test)

2026-12-03. Stock UE 5.4.0 cook (`shader_exp_p.py`). Same opaque Cascade sprite emitter as N. The material is
`M_ShaderTest_P_SpriteLitEmissive`: `MSM_DefaultLit`, base colour literal (0, 0, 0), emissive literal (4, 0, 4), no MI.

Hypothesis from the shader-map dump: stock unlit sprite maps lack `TBasePassPSFNoLightMapPolicySkylight`, which AJ's
own sprite maps have. A lit material makes the stock cook include it.

| Check | Result |
|---|---|
| P's sprite map (heap scan before/after spawning, [before](meshmaps-before.tsv), [after](meshmaps-after-P.tsv)) | 12 base-pass types, **including** `TBasePassPSFNoLightMapPolicySkylight`. Identical to a set AJ's own sprite materials use (count 3 → 4 for both `FParticleSpriteVertexFactory` and `FGPUSpriteVertexFactory`). |
| In game | **Black** squares again ([shot](p-lit-sprite-black.jpg), [montage](p-montage.jpg): on, on, hidden) |

So the **Skylight theory is wrong**: P has exactly the shader types AJ's working sprite materials have and still draws
black. The `SpriteVF` uniform buffer (176 B) is identical too.

What's left is the shader **code**: our base-pass VS for the sprite VF likely reads a `View` member that moved in AJ.
The depth comes from AJ's own default-material depth shaders, so it lands in the right place, while our base-pass draw
ends up somewhere else (or degenerate) and the colour stays cleared. Candidates among the moved members
([view-member-offsets.tsv](../../research/data/view-member-offsets.tsv)): `GPUSceneViewId`, `StereoPassIndex`,
`EnableSkyLight`, `UnlitViewmodeMask`, sky-atmosphere and global-distance-field members. Next: list the `View.` /
`ResolvedView.` members `ParticleSpriteVertexFactory.ush` reads in stock 5.4 and check each against that table.
