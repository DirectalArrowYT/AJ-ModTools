# Experiments F–H: masked sprite, additive, other translucency passes

2026-12-03. Stock UE 5.4.0 cooks (`shader_exp_fh.py`), tested one game launch each (`run_tests.sh`), then rechecked by hand.

| Test | Material | Result |
|---|---|---|
| F | Cascade sprite (same as E), **masked** unlit material | No crash (ran 10+ s). **Nothing visible**, even after a manual `Activate` + `SetVisibility`. |
| G | **additive** unlit cube | No crash. **Nothing drawn** at the spot where opaque C showed clearly ([shot](g-additive-not-drawn.jpg)). |
| H1 | translucent, `MTP_BEFORE_DOF` | **Crash** at `AJGAME.exe+0x2a7a9d8` (same as B/E) |
| H2 | translucent, `MTP_AFTER_MOTION_BLUR` | **Crash** at `AJGAME.exe+0x2a7a9d8` |

Notes:
- **Alpha translucency** crashes in every pass tried (default/after DOF, before DOF, after motion blur), so the pass
  choice doesn't avoid it.
- **Additive** gets past the crash but doesn't show. The game may skip it or draw it to a target that isn't composited.
- **F:** masked materials render in the opaque base pass, so the missing sprites are more likely an emitter or placement
  problem than a shader one. It needs a clearer control: emit at a fighter's location, or a masked **mesh** cube.
- One G launch logged D3D12 "GPU timeout" warnings about 8 s after spawn. A clean rerun didn't (frames kept advancing),
  so treat it as unconfirmed.
- UE4SS Lua returns are unreliable on this build: `IsActive`/`IsVisible` read false and `FVector`s read zero. Read state
  through `uecall` instead.
