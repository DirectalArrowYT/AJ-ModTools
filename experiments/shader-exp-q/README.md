# Experiment Q: our Cascade emitter with AJ's own sprite material

2026-12-03. Stock UE 5.4.0 cook (`shader_exp_q.py`). Same opaque Cascade sprite emitter as N/P (size 200, burst 50 +
20/s). The material is AJ's own opaque unlit sprite master `/Game/Stage/FluidNinjaLive/Core/Materials/M_SolidColor`
(vector parameter `Color`). The editor uses a local stub with the same path and parameter. The stub isn't packed, so in
game the emitter binds AJ's cooked material and **AJ-compiled** sprite shaders.

| Test | Material | Result |
|---|---|---|
| Q1 | `M_SolidColor` directly | **Black** ([shot](q1-aj-master-default-black.jpg)). Most likely AJ's default `Color` is black (our stub's green default isn't shipped). |
| Q2 | `MI_ShaderTest_Q2`: MI of `M_SolidColor`, `Color` = (4, 0, 4) | **Draws magenta** ([shot](q2-mi-aj-master-magenta.jpg)) |

[Montage](q-montage.jpg): Q1 row on top, Q2 row below.

So our emitter, the sprite vertex factory data and the MI parameter path all work. Sprites only break when **our
stock-compiled** shaders draw them (L, M, N, P). The bug is in the stock 5.4.0 sprite base-pass shader code itself,
not in the cooked emitter or the material graph.

**Modder route today:** for sprite effects, make an MI of one of AJ's own sprite masters (e.g. `M_SolidColor` with
`Color`), or use a mesh emitter ([O](../shader-exp-o/README.md)). Don't ship new sprite master materials.

Next: diff our sprite VS/PS bytecode against AJ's for the same shader type + vertex factory.
