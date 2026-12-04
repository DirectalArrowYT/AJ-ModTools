# Experiment O: the same literal colour on a Cascade mesh emitter

2026-12-03. Stock UE 5.4.0 cook (`shader_exp_o.py`). Same emitter as N (5 s life, burst 50 + 20/s, looping), switched
to `TypeDataMesh` with a copy of the engine cube (`SM_ShaderTest_O`, scale 1.5, about 150 units). The material is
`M_ShaderTest_O_MeshPartLiteral`: unlit opaque, `Constant3Vector` (4, 0, 4), used with mesh particles, no MI.

| Test | Emitter | Result |
|---|---|---|
| N | sprite, literal magenta | black ([../shader-exp-n](../shader-exp-n/README.md)) |
| O | **mesh**, literal magenta | **Draws magenta** ([shot](o-mesh-particles-magenta.jpg), [montage](o-montage.jpg): spawn, on, hidden) |

So Cascade particles themselves are fine (spawning, the particle draw path, an opaque base-pass material compiled with a
stock editor). The colour loss is specific to the **sprite vertex factory** (`FParticleSpriteVertexFactory`). Likely
explanation: the base-pass shader for that VF is not found or is a different (AJ-specific) type, while its depth-only
shader works.

**Workaround for modders now:** Cascade **mesh** emitters (e.g. a camera-facing plane mesh) with opaque or masked
materials work from a stock editor.

The last shot shows a faint magenta ghost after hiding: temporal AA / motion blur history, not a draw.
