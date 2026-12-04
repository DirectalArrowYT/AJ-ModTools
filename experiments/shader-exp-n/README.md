# Experiment N: hard-coded colour on an opaque Cascade sprite

2026-12-03. Stock UE 5.4.0 cook (`shader_exp_n.py`). Same opaque unlit Cascade sprite emitter as K/L/M, but the
material is used directly (no MI) and its emissive is a `Constant3Vector` (4, 0, 4): no parameters, no UVs, no
particle colour. Spawned 400 units in front of the camera (`../shader-exp-be/spawn_emitter.py`), hidden afterwards
with `../shader-exp-be/hide_component.py`.

| Test | Emissive | Result |
|---|---|---|
| N | literal magenta × 4 | **Black** squares ([shot](n-literal-sprite-black.jpg), [montage](n-montage.jpg): on, on, hidden) |

So the material uniform buffer / preshader parameters are **not** the cause. Even a literal colour never reaches the
sprite's colour output, while depth is still written (the fighters are occluded correctly). The problem is the sprite
path itself: the vertex factory and its bindings, or which pixel shader AJ picks for sprites.

Next: diff the sprite vertex factory's shader parameters (stock 5.4.0 cook vs AJ), then try a Cascade **mesh** emitter
with the same material.
