# Diff (b): our stock-compiled sprite shaders vs AJ's own

2026-12-03. Question: Q showed that an MI of AJ's sprite master `M_SolidColor` draws, while our stock-cooked
sprite (N, literal emissive) draws black. Does the bytecode explain it?

Compared: N's `FParticleSpriteVertexFactory` base-pass VS and PS (`M_ShaderTest_N_SpriteLiteral`) against the same
pair in AJ's `/Game/Stage/FluidNinjaLive/Core/Materials/M_SolidColor`. Both store their shaders inline in the asset.
RDEF is stripped, so bindings come from the `dcl_*` lines. Disassembly: `n_vs.asm`, `aj_vs.asm`, `n_ps.asm`,
`aj_ps.asm` (made with [`tools/dxbcdiff`](../../tools/dxbcdiff/README.md)).

## Results, in the order asked

**1. Bindings: same.** Both VSs bind the same cbuffer slots and the same rows of each. Both PSs bind
View, Primitive and Material in the same slots. The packed resource-count header before the DXBC and the
uniform-buffer list after it have the same layout in both; only the layout hash differs, as expected from the
`View` changes.

**2. Input signature: same.** VS inputs are `ATTRIBUTE0`–`4` + `SV_VertexID` in the same registers and masks.

**3. Math.**
- VS: run on 300 random inputs (`vscmp.py`), `SV_POSITION` and `TEXCOORD10` come out **bit-identical**, with and
  without fused multiply-add. So our sprite lands exactly where AJ's does, and a depth-EQUAL mismatch is ruled out.
- PS: three differences.
  - `RenderingReflectionCaptureMask` is read from `cb0[190].w` (ours) instead of `cb0[192].w` (AJ). It is only used
    when the primitive has the holdout flag, and AJ's shader has the same check. Probably harmless.
  - Material UB: ours lerps a literal colour with the selection colour; AJ's lerps two UB vectors. That is just
    how each material's constants are packed.
  - **AJ writes `SV_Target5 = 0`**, ours writes `SV_Target0`–`3` only.
- AJ's VS also outputs a `PARTICLE_VELOCITY` interpolant. Its PS declares it but never reads it.

## Is `SV_Target5` the cause? No

In stock 5.4 (no base-pass velocity), MRT5 is GBufferE (precomputed shadow factors), and unlit materials don't
write it. AJ writes it for unlit as well, so AJ changed what goes in GBufferE. That looked like the answer, but:

| Shader (PS outputs) | Writes Target5? | In game |
|---|---|---|
| AJ opaque mesh `M_st_100_TreeBranch_st702` (44 of 77 PSs) | yes (0–5) | draws |
| AJ `M_st_001_PBRxX_VC_st702` (44 PSs) | yes (0–3, 5) | draws |
| Our masked mesh I, mesh particle O, sprite N/K | no (0–3) | I, O draw; N, K black |
| Our **lit** sprite P (24 PSs) | **yes** (0–3, 5) | **black** |

AJ's meshes write Target5 as well, so it isn't particle-specific. Our meshes don't write it and still draw. P does
write it and is still black. So Target5 doesn't separate working from broken. (`ps_targets.py` makes this table.)

## Where that leaves it

Bindings, inputs and the VS math match, and the PS differences don't explain mesh vs sprite. The cause is
most likely **outside the base-pass bytecode**: either the base-pass draw for our sprite never happens (for example
a PSO that fails to build; K's ~34 s stall fits that), or AJ's renderer uses a sprite shader permutation/pass for AJ
maps that ours doesn't satisfy.

Next tests that would settle it:
1. **Bytecode transplant** (Linux side, no engine work): put AJ's sprite VS+PS bytecode into N's cooked asset in
   place of ours (stored uncompressed, export sizes fixed up). If it draws, the cause is in the bytecode after all.
   If it's still black, the cause is in how the map or material is set up.
2. A D3D12/vkd3d-proton log of K's launch (`VKD3D_DEBUG=warn`) to see if a pipeline fails to compile when the
   sprite comes into view.
3. Cook N with **"Output velocities during base pass"** on, so its signature matches AJ's (`PARTICLE_VELOCITY`,
   velocity target) as closely as stock can.

Until then the advice is unchanged: sprite effects should use MIs of AJ's sprite masters, or mesh emitters.
