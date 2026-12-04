# Experiments L–M: what makes opaque Cascade sprites black

2026-12-03. Stock UE 5.4.0 cooks (`shader_exp_lm.py`), both in one battle launch. Same opaque unlit Cascade sprite
emitter as K, with different emissive inputs. Spawned 400 units in front of the camera (`../shader-exp-be/spawn_emitter.py`).

| Test | Emissive | Result |
|---|---|---|
| L | constant `TestColor * Gain` (MI sets magenta), no `ParticleColor` | **Black** squares ([shot](l-colour-sprite-black.jpg)) |
| M | panned stripes from `TexCoord0` × colour | **Black**, flat, no stripes ([shot](m-uv-sprite-black.jpg)) |

[Montage](lm-montage.jpg): rows L and M; columns: two shots with the emitter on, then hidden.

Notes:
- L doesn't read `ParticleColor` or UVs at all, and is still black. So the colour stream isn't the cause.
  The emissive (or the material's parameters) never reaches the sprite's pixel output.
- On meshes the same constant/MI setup draws magenta (A, C, I). The difference is the Cascade sprite vertex factory
  and the uniform buffers it binds, not the material graph.
- The sprites do occlude the fighters and write depth, so geometry and the depth pass are fine. Only the colour is lost.
- No render stall this time (frames kept updating), unlike K. K's stall stays unconfirmed.

## Overall so far (A–M)

- **Works from a stock 5.4 editor:** static-mesh materials that are opaque or masked, unlit or default lit, textured or not.
- **Crashes:** alpha-translucent materials on meshes or sprites, in any TranslucencyPass (`AJGAME.exe+0x2a7a9d8`).
- **Not drawn:** additive meshes; masked Cascade sprites.
- **Drawn black:** opaque Cascade sprites, whatever the emissive input. Effects that need particles should reuse AJ's
  own particle materials through MIs for now.
