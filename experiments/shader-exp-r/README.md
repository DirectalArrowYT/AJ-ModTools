# Experiment R: sprite cooked with base-pass velocity

2026-12-03, instance 18. Experiment N's sprite (black in game) cooked again with `r.VelocityOutputPass=1`, to see
whether the stock compiler then gives AJ's sprite permutation (AJ's sprite VS outputs a `PARTICLE_VELOCITY`
interpolant and its PS writes `SV_Target5`; see [shader-exp-t](../shader-exp-t/README.md)).

- Pak: `zzz_ShaderExpR_P`, cooked by the shader partner on the Windows box.
- Material: `M_ShaderTest_R_SpriteVel`, unlit sprite with literal (4,0,4) emissive. System: `PS_ShaderTest_R`.
- Spawned in front of the camera 20 s into a battle (`run_r.sh R`, same flow as T).

## Static check (DXBC signatures)

| Shader | Outputs |
|---|---|
| AJ sprite VS | TEXCOORD10, TEXCOORD11, **PARTICLE_VELOCITY0**, TEXCOORD9, SV_POSITION |
| AJ sprite PS | SV_Target0-3, **SV_Target5** |
| R VS | ..., **VELOCITY_PREV_POS0** (no PARTICLE_VELOCITY) |
| R PS | SV_Target0-**4** |

R's permutation is the stock velocity permutation, not AJ's. AJ's hero3 engine has its own sprite velocity path and
GBuffer target layout.

## Result

**Black, same as N.** No crash. The velocity CVar doesn't fix it.

![pre / spawned / spawned / hidden](r.jpg)

The next step is the AJ-layout cook (an editor plugin that rewrites View, InstancedView and TranslucentBasePass to AJ's
exact uniform-buffer layouts; see research/custom-engine-shaders.md).
