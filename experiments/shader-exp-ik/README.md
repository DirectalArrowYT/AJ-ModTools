# Experiments I–K: masked mesh vs masked and opaque Cascade sprites

2026-12-03. Stock UE 5.4.0 cooks (`shader_exp_ik.py`), all in one battle launch. Emitter state was read through `uecall`.

| Test | What | Result |
|---|---|---|
| I | **masked** unlit cube | **Draws**: magenta, with the stripes cut out ([shot](i-masked-cube.jpg)) |
| J | Cascade emitter, **masked** unlit sprite (size 200, burst 50 + 20/s, 5 s life) | No crash. **Not drawn**, even where K drew ([shot](j-masked-sprite-not-drawn.jpg)) |
| K | same emitter, **opaque** unlit sprite | **Draws**, as large **black** squares, not magenta ([shot](k-opaque-sprite.jpg)). Probably stalls rendering (see notes). |

Notes:
- Both emitters were active and visible, at the expected world position.
  - `GetNumActiveParticles`: K had 55 just after the burst, then both settled at 5. Something caps or LODs Cascade
    spawning here, well below the configured 20/s × 5 s.
- K's black colour means the emissive came out 0. `ParticleColor` most likely reads as 0 (colour over life or the
  sprite vertex factory's colour stream); the stripe pattern doesn't show either.
- With K on screen, the presented frame stopped updating for about 34 s (the battle timer jumped 246 → 210 between
  shots). The game thread kept answering calls throughout, and the frame resumed once K was hidden. No GPU-timeout line
  was logged. Treat this as likely, not confirmed.
- So masked works on meshes (I) but not on Cascade sprites (J), and opaque sprites draw but wrongly (K). The Cascade
  sprite path itself (the sprite vertex factory and its buffers) looks off in AJ for stock-compiled shaders, beyond the
  translucent-pass crash.

## Overall so far (A–K)

- **Works from a stock 5.4 editor:** static-mesh materials that are opaque or masked, unlit or default lit, textured or not.
- **Crashes:** alpha-translucent materials on meshes or sprites, in any TranslucencyPass (`AJGAME.exe+0x2a7a9d8`).
- **Not drawn:** additive meshes; masked Cascade sprites.
- **Drawn wrong:** opaque Cascade sprites (black, possible render stall).
