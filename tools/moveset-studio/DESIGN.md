# Moveset Studio: design (draft 2, 2026-12-05)

A standalone desktop app for making and editing *MY HERO ACADEMIA: All's Justice* (AJ) movesets without
opening Unreal Editor. Open a fighter, scrub a move, see the model, hitboxes and effects play, change
anything about the move, and export a mod pak. UE only runs in the background, headless, for the few
assets that must be cooked.

Status: phase 1 (read-only viewer) built, see `app/` and section 9b. The name is a placeholder.

## Goals (from the user)

- Work on movesets yourself: "see the effects rendered live, adjust hitboxes, etc."
- The editor does as much as it can, so making movesets feels seamless; only repacking and baking go
  through UE, and you never open UE yourself.
- **Standalone.** No live hook into the running game. Effects render inside the app, as faithfully as we
  can make them.
- **Blender <-> app** for animations: import what you animate, send clips back to Blender to keep working.
- **Lua move scripts** are edited here too. This is the one place to do everything for a move.
- Lives in AJ-ModTools so other modders can use it. No game files ship with it: like the other tools, it
  reads the user's own copy of the game.
- **The app is the main dev tool of the repo.** The whole workflow is the app plus Blender. The other tools
  keep their own source and still run on their own, but they take a backseat: the app wraps them, and their
  features move into it (see "App-first" below).

## App-first: where the other tools go

| Tool | In the app |
|---|---|
| `locale/` | English names next to the Japanese DB keys and Lua comments in every panel |
| `tools/dbedit/` | DB value editing in the properties panel (phase 2), with its vanilla-match check and change list |
| `tools/pakbuild/` | Export: builds the Lua/DB pak and merges `dblist.txt` (phase 2) |
| `tools/anim/` | Blender <-> app animation round trip, Ultra Rumble retarget (phase 5) |
| `tools/ue-pipeline/` | The background headless bake for clips, effects and meshes (phase 5) |
| `tools/itemrows/`, `tools/recolor/` | Later: new-fighter/costume wizard, texture recolor |
| PSK/PSA Blender addon | Stays in Blender; the app hands clips to it and takes them back |
| `tools/asi-kit/` | Stays separate (native game mods, not moveset work) |

## 1. Stack

**Rust, eframe/egui 0.34, wgpu 29, glam, serde.** The workflow idea (an editor you never leave Blender for) is
inspired by Visionary, an SSBU fighter editor, but Visionary is someone else's project: no code is taken from it.
Everything in `app/` is written for this tool, on top of the open-source crates and tools listed below.

| Crate / tool | Use |
|---|---|
| CUE4Parse, through `fmcli` (FModel's headless CLI) | Read the game's paks: meshes (glTF), animations (ueformat), skeletons, DB JSON, Lua, montages, Niagara/Cascade systems, textures. One-time import per fighter, cached |
| `mlua` (Lua 5.x, sandboxed) | Run move scripts in the preview (see 4) |
| UAssetAPI (`uatool`) + `retoc` | Write edited montages back as cooked assets; pack IoStore |
| UnrealPak / `tools/pakbuild` | Pack the loose pak (DB JSON, Lua, dblist) |
| UE 5.4 headless (`tools/ue-pipeline`) | Background bake for new animation clips, new effect systems, new meshes only |

Linux first (the user's platform), Windows kept building.

## 2. Where a move lives, and what needs UE

One attack name (`Unique1`, `Melee`, ...) ties four layers together (see `research/commands-and-attacks.md`):

| Part | Where | Edited in app | Needs a UE cook |
|---|---|---|---|
| Hitboxes per step | `DB/.../Attack/<Name>/AttackParam.json` | yes | no |
| What a hit does | `.../DamageParam.json` | yes | no |
| Movement, tracking, armor per step | `.../ActionAttackParam.json` | yes | no |
| Projectiles, movement, gauges, CPU combos, command list | `Projectile/Prj*.json`, `ActionParam`, `GaugeParam`, `AIComboList`, `CommandList` | yes | no |
| Move logic | `Script/.../ActionAttack<Name>.lua` | yes | no |
| Timing: hit and cancel windows, projectile spawns, counter windows, speed windows (`ANS_AnimSpeed`), sections | `AM_*` montages | yes | **no**: round-tripped through UAssetAPI JSON and retoc. Our mods already ship montages retimed this way |
| New montage for a new move | | yes (cloned from an existing montage, clip reference swapped) | no |
| Effects, sounds, face changes (`AN_PlayEffect`, sound and `ANS_ChangeFace` notifies) | on the `AnimSequence` clips, not the montages | yes: moved or added as montage notifies (montage notifies fire too) | no |
| Animation clips | `AnimSequence` (ACL-compressed) | imported, previewed at once | **yes**, in the background |
| New effect systems | Niagara / Cascade | placing and retiming existing ones: yes. Authoring new ones: later | **yes** for new systems |
| Meshes, materials | | no (out of scope) | yes |

So the only bake on the normal path is "I made a new animation". Everything else exports in seconds.

## 3. Animations: Blender <-> app

- **In:** drop a `.psa` (from the PSK/PSA Blender add-on) or `.ueanim` on a move. `tools/anim/uefmt.py` and
  `psa2ueanim.py` already read and write these; the app gets a Rust port. The clip plays at once in the
  viewport on the fighter's skeleton, with hitboxes and effects, before any cook.
- **Out:** export the fighter's mesh (`.psk`/glTF) and any clip (`.psa`) to open in Blender, including a
  vanilla clip as a starting point.
- **Bake:** new clips queue for a headless UE 5.4 import + `-iterate` cook (the `ue-pipeline` and
  `tools/anim/ue` scripts, `patch_skeleton_guid.py`), locally or on another machine over ssh. The app shows
  the bake state per clip; until it finishes, the exported pak uses the last baked version.
- **Root motion:** applied in the viewport, so reach and travel look right.

## 4. Lua move scripts

Each move is a Lua file with fixed globals (`OnBeginFunction_ActionAttackX`, `Coroutine_ActionAttackX`, ...;
`research/lua.md`). The coroutine yields once per frame (`Sleep(n)`), and calls things like
`Attack.InitializeActionAttack(i)` (pick the DB step) and `Attack.PlayAnimation(id)` (pick the montage).

- **Editor:** a code pane with syntax highlighting, completion for the game's Lua API (from `lua.md`, the
  game's own scripts, and our notes), and the DB/anim ids of the open fighter.
- **Preview runs the script.** The app runs the move's coroutine in a sandboxed Lua VM against a stand-in
  API: `PlayAnimation` drives the viewport, `InitializeActionAttack` picks the hitbox step, `Sleep` advances
  the frame, projectile and cancel calls show on the timeline. Toggles for the inputs scripts branch on
  (held / released, on hit / on whiff, grounded / air, Rising on) let you preview each branch.
  Unknown API calls are logged, not fatal.
- The timeline shows where the script switched steps and montages, so script, montage notifies and DB
  steps line up in one view.

## 5. Effects, rendered in the app

What AJ ships (phase 0 census, all of `Content/Effect`): 8,221 systems, **5,498 Cascade** and 2,723 Niagara.
Niagara emitters run on the CPU (79%) or the GPU:

- **CPU Niagara emitters** carry their compiled spawn/update scripts as VectorVM **bytecode** in the cooked
  asset (`CachedScriptVM.ByteCode`), plus curve and colour-curve data interfaces. A Rust VectorVM interpreter
  runs the game's own particle logic, so spawn rates, velocities, curves and lifetimes match the game.
  This is the faithful path and covers most emitters.
- **GPU Niagara emitters** ship only a compiled compute shader for the PC target. MVP: approximate them from
  their emitter/module properties and curves. Later: read their spawn/update graph parameters more fully,
  or translate the compiled shader (hard).
- **Cascade** is data-driven (modules + distributions). Reimplementing its modules gives close to exact
  results.
- **Renderers:** sprite, ribbon and mesh renderer properties come from the asset (alignment, facing, sub-UV,
  sorting, mesh). **Materials** are UE material shaders; MVP maps each effect material to a small set of
  shader templates (additive / translucent / masked, texture, particle colour, sub-UV, common panner and
  erosion parameters) reading the material instance's real parameters and textures. That is close, not
  exact; the gap is shown per material so we know which ones need a closer template.
- Effects attach to sockets from the clips' `AN_PlayEffect` notifies (template, socket, location/rotation offset), and
  play on the timeline, so scrubbing scrubs the effect (deterministic re-sim from the notify start).

## 6. MVP features

1. **Open a fighter** (vanilla or a mod's clone): one-time import into a cache, mod paks layered over vanilla
   in mount order.
2. **Move list** grouped by input (X, Y, B, stick+Y, ...) with ground/air steps.
3. **Timeline**: notify tracks (hit windows, cancels, projectiles, counter, effects, sections), Lua step and
   montage switches; frames at 60 fps; scrub, play, step, loop a range; drag to retime and resize.
4. **Viewport**: model + animation (with root motion), hitboxes on their socket bones (solid while the hit
   window is open), projectile spawns, a dummy opponent at a set distance, effects.
5. **Edit**: hitboxes (gizmo + fields), damage rows, tracking/armor, notify timing, effect placement, Lua.
   Each value shows its vanilla value; edits are stored as a diff against vanilla.
6. **Animations**: import from / export to Blender, background bake.
7. **Export**: build the mod's loose pak + IoStore pak (+ `.sig`) into an output folder. The app never writes
   into the game's folder by itself.

## 7. Data pipeline

```
import (once per fighter)
  game paks + mod paks ──fmcli (memory-capped)──▶ cache/<Fighter>/ mesh, skeleton, anims, DB json,
                                                   Lua, montages json, effects json + textures

edit (instant)
  cache + project diff ──▶ viewport / timeline / Lua VM preview / effect sim

export (seconds)
  DB + Lua ──pakbuild/UnrealPak──▶ <mod>loose_P.pak
  montages ──uatool fromjson ─ retoc to-zen──▶ <mod>_P.utoc/.ucas

bake (background, only for new clips / effect systems)
  .psa/.ueanim ──UE 5.4 headless import + -iterate cook ─ GUID patch──▶ same pack step
```

## 8. What's hard

- **Niagara VectorVM interpreter.** Defined opcode set, but large; data interfaces (curves, skeletal mesh
  sampling, collision) each need code. Start with the ones AJ uses most (count them across all systems).
- **GPU emitters and materials** won't be exact (see 5).
- **Lua stand-in API.** The game has many native functions; the preview needs enough of them to run real
  move scripts. Grows over time; unknown calls log and continue.
- **Animation bake** still needs UE 5.4 installed somewhere. For other modders that's their own machine.
- **Hitbox details**: confirm shapes other than spheres and the space `相対座標` is in, once, against the game.
- **Unversioned C++ data assets** (some gadget/data assets) need a usmap; montages, DB and effects do not.

## 9. Phase 0 results (2026-12-05)

Scripts in `spike/`.

**Move timeline** (`move_timeline.py`, Bakugo `Pl02 Melee` and `Unique1`): the four layers join with no guessing.
- Lua: each `ActionAttackX_Ground_N()` calls `InitializeActionAttack(N)` and plays an `EPlNNAnimationId::<key>`;
  `DA_AnimTable_PlNN` maps the key to its `AM_` montage.
- DB step `N` is `AttackParam` `<X>_Ground_<N+1>`. Steps whose montage has no `ANS_AttackMelee` also have no
  hitbox entry (Pl02 Melee step 3), which confirms the mapping.
- Montage notifies carry their settings in sub-objects: cancel lists, camera presets, `AN_SetAttackMoveSpeedV`,
  Bakugo's homing-shot counts, `ANS_AnimSpeed` speeds. Speed windows (0.3x to 2x) are common, so the timeline
  must count frames through them: Bakugo's 1st jab hits on game frames 5-7, the last combo hit on 67-71.
  Some `ANS_AnimSpeed` have no stored speed (class default, still unknown).
- **Effects, sounds and face changes are notifies on the clips, not the montages**: `AN_PlayEffect` with
  template, socket and location/rotation offsets, sound cues with their bone, `ANS_ChangeFace`. Bakugo's combo
  trails are Cascade (`P_ef_Pl02_attack_trail`).
- fmcli bug found: when an asset exists in several paks, `json` writes every copy to the same file without
  truncating, leaving a tail of the longer copy. The spike reads the first object; fmcli should be fixed.

**Effect census** (`fx_census.py`, 298 folders, ~10 min):

| | Count |
|---|---|
| Systems | 5,498 Cascade, 2,723 Niagara |
| Niagara emitters | 12,032 CPU (bytecode, 45.8 MB in all), 3,183 GPU |
| Cascade emitters | 27,105; 3,094 use GPU type data (still module data, so no harder) |
| Niagara renderers | mesh 7,839, sprite 6,309, ribbon 435, light 257, decal 141 |
| VM external calls | curves ~93% (`SampleCurve` 43k, vector 9.3k, colour 4.6k, 2D 1k), `GetSubUVDetails` 3.9k, collision query 898, vector field 569, skeletal-mesh bone sampling ~750, particle read ~200 |
| Cascade modules (top) | Spawn, Required, ColorOverLife, Lifetime, Size, SizeMultiplyLife, TypeDataMesh, Velocity, ColorScaleOverLife, MeshRotation, SubUV, Location, ParameterDynamic, AccelerationDrag, Rotation, primitive sphere/cylinder |
| Materials referenced | 3,223 |

What this means for the renderer:
- **Cascade first.** Two thirds of the systems, and Bakugo's combo trails are Cascade. About 25 module types
  cover nearly all of it; mesh particles are as common as sprites.
- **Niagara CPU is reachable:** a VectorVM interpreter plus curve data interfaces covers ~93% of external calls.
  Then sub-UV, skeletal-mesh bone sampling (needs the posed skeleton, which the viewport has), vector fields,
  and collision against a floor plane.
- **GPU Niagara** is ~21% of Niagara emitters, spread over all fighters: approximation is needed from the start.
- **Materials are the biggest fidelity risk:** 3,223 of them. The next spike should group them by parent material;
  if a few dozen parents cover most, per-parent shader templates are realistic.

## 9b. Phase 1 status (2026-12-05)

`app/` is the read-only viewer (Rust, eframe/egui 0.34 + wgpu 29). Tested on Bakugo (Pl02, `SK_pl02_100`):
16 attacks, every Melee step's montage, clip and hitboxes load; the jab's hit window is f5.0-7.1 as in the spike.
Model and anims stay in UE space (`.uemodel`/`.ueanim` from `fmcli export --mesh ueformat`); bone check: R_hand's
bind position sits on the vertices weighted to it. Clip notifies (effects, sounds, faces) are mapped into montage time
through the montage's slot segments and shown on the timeline. Not done yet: materials/textures (flat grey), root
motion handling, section jumps (plays straight through), bone/socket overlay.

## 9c. Phase 2 status (2026-12-05)

Done: hitbox and DamageParam editing with live preview; a project is a folder holding a dbedit edit file
(`edits.txt`), autosaved; export = dbedit apply against the fmcli cache -> pakbuild build -> pakbuild list.
Tested on Bakugo: radius 45 -> 80, offset X 0 -> 20, jab damage 5 -> 7 gave a 2-file pak that reads back clean.
Not loaded in game yet (installing to the game is the user's / the Linux coordinator's step).

Notify timing (done 2026-12-05): drag montage notifies or their edges on the timeline (frame snap), or type start/length.
Saved to `timing.txt`; export = `retoc to-legacy` of the game's montage (cached) -> uatool JSON edit (LinkValue,
Duration, EndLink, segment link fields as in Deluxe's monoma_copy/make_moves.py) -> `retoc to-zen` into
`zzz_<Name>_P.utoc`, holding only the changed montages, then converted back and checked. Tested on Bakugo's jab
(hit window 0.035 -> 0.100 s, cancel window moved): reads back exact. Not loaded in game yet.

Clip notifies and removal (done 2026-12-05): effects, sounds and face changes on the AnimSequence can be moved or
removed, and so can montage notifies. Since clips are shared, export writes the edited clip as a new package
`<montage dir>/MovesetStudio/<montage>/<clip>` (same object name, FolderName set) and repoints the montage's package
import to it. Checked: the copy's animation data reads back byte-identical, notifies match, and the montage
import resolves to the copy inside the container. Timeline: simple named lanes by default, Advanced shows raw rows.
Not loaded in game yet.

Still to do in phase 2:
- Adding or removing hitboxes and DB rows (dbedit only changes existing values), and `dblist.txt` for new files.
- ActionAttackParam / CustomizeAttackParam panels.
- Port dbedit/pakbuild into the app so export needs no Python.

## 9d. Effects status (2026-12-10)

First target: Alt AFO's Q2 sweep (vanilla `NS_ef_Pl216_Unique03_swing02`, Alt AFO's copy `NS_ef_AFO_Q2swing_purple_arc`).
Both are 9 emitters, **all CPU**, all mesh renderers. So the sweep runs on the game's own bytecode.

- `niagara.rs` reads a cooked system from fmcli json: emitters, renderers, meshes/materials, scripts (bytecode,
  literals, attributes, parameter store), data interfaces (curves keep only their cooked `ShaderLUT`).
- `vvm.rs` is the VectorVM: encoding and kernels follow UE 5.4's `Runtime/VectorVM` (legacy bytecode format, which
  is what cooked assets hold). All 20 scripts of the sweep decode exactly to `done`.
- `niagara_sim.rs` runs a system as `NiagaraSystemSimulation`/`NiagaraEmitterInstanceImpl` do: system spawn/update
  on the system data set, execution state and spawn infos to the emitters, system values bound by name into the
  particle parameter stores (PREV_ half for interpolated spawn), particle update then spawn. Constant tables as the
  game binds them: particle scripts [global, system, owner, emitter, store, (previous frame's five), literals];
  system scripts [global, store, literals]. Curve DIs sample the LUT as `SampleCurveInternal<UseLUT>`.
- `--fx <path> [--paks <dir>] [--disasm] [--sim N]` headless; the Effects panel lists a notify's system.
- Mod effects: `--paks` takes a folder of vanilla paks plus the mod's (hardlinks); e.g. `D:/AJTools/aj-layer-altafo`.

- `fx.rs` draws effect notifies in the viewport (toggle "effects"). Per notify one `FxRun`: the simulation stepped at
  1/60 s from the notify's start and kept per frame, so scrubbing (forwards or back) shows the same frames. The owner
  is the notify's component: socket (posed at that moment) * `LocationOffset`/`RotationOffset`/`RelativeScale3D`, and
  it stops following after `DetachOnTimeElapsed`. Local-space emitters are drawn in the component's space. A run is
  keyed by fighter, move, notify, timing and props, so a retime gives a fresh run.
- Mesh renderers: meshes exported with fmcli (`<cache>/fx/<layer>/<name>.export`), particle transform
  T(Position) R(MeshOrientation) R(entry) S(Scale * entry scale). Entries with scale 0 are skipped (Alt AFO's hidden
  slashes). Only the first mesh of a renderer is used (no MeshIndex yet).
- Materials run their own compiled pixel shaders (9f). The phase 2 stand-in is the fallback for a material that
  doesn't translate: the MI chain's main texture as opacity, particle colour as emission (1 - exp(-c)), premultiplied
  blend. Distortion/refraction materials are skipped. `MS_FX_STANDIN=1` draws everything with the stand-in.
- `--fx <path> --assets` lists the meshes (bounds) and the texture picked per material. `MS_AUTOSHOT_CAM=yaw,pitch,
  dist,z` sets the autoshot camera.

Not yet: sprite/ribbon renderers, Cascade, GPU emitters, the editor; no in-game side by side.

## 9e. Materials plan (phase 3, 2026-12-10)

The game's effect materials are compiled code: a slash is a ring mesh that a scrolling, masked, dissolving pixel shader
cuts down to an arc. So the viewport runs the game's own pixel shader, translated to WGSL, not a reconstruction.

Where the code is: AJ cooks each material's shader map into the asset (fmcli json: `LoadedMaterialResources[0].
LoadedShaderMap`, `Code.ShaderEntries` Oodle-compressed DXBC). The map to use is the nearest one up the parent chain
(an MI with static switches has its own: the sweep's slashes use `MI_ef_C1_uvscrollparam_tr` and
`MI_ef_toneMapDissolve_2SdAF`, not their masters). `Content.OrderedMeshShaderMaps[VF = FNiagaraMeshVertexFactory]`
names the pair: `TBasePassPSFNoLightMapPolicy` / `TBasePassVSFNoLightMapPolicy` by `ResourceIndex` (uvscroll: PS 26,
VS 9; toneMapDissolve: PS 23, VS 4). Pick by vertex factory and type, never "the largest" (a masked material's
largest PS is an editor pass).

Steps:
1. Rust: Oodle-decompress (the oodle dll fmcli uses), cut out DXBC, parse SHEX tokens directly (no d3dcompiler, so it
   also works on the box). Check the parser against `ue_shader_extract.py` disassembly of the same shaders.
2. Translate the pixel shader to WGSL: registers as `vec4<u32>` bits with bitcasts per instruction (integer and bit
   tricks survive), `discard`, sample/sample_l/sample_b/ld, derivatives; branches and loops structured as SM5 has them.
   Flush denormals where `exp` expects it (trap from the bake tool).
3. Inputs from our vertex shader, laid out as the Niagara mesh VF interpolants (UE 5.4
   `NiagaraMeshVertexFactory.ush`): TEXCOORD10/11 tangent basis, TEXCOORD0 UVs, COLOR0 vertex colour, COLOR1 particle
   colour, COLOR2.. dynamic parameters, PARTICLE_POSITION, PRIMITIVE_ID; base-pass extras (TEXCOORD7/9, SV_Position)
   computed the way the base pass VS does. The game's VS is not translated at first.
4. Constant buffers: the material buffer (last bound) from the uniform expression set's preshaders over the MI
   chain's parameters (port `ue_material_bake.preshaders`); parameter collections; View rows the shader reads (time at
   [150].yz, pre-exposure [143].z, [146]=(0,0,0,1), [149].w=1, camera rows) and Primitive [25].z = 3 when the emitter
   writes dynamic parameters. Unknown rows read as zero and get listed.
5. Textures: `UniformTextureParameters` slot -> TextureIndex -> the MI chain's values; the colour-curve atlas slot
   (`None`) is the referenced `CA_` texture. Engine resources (fog volume, structured light data) get neutral stand-ins.
6. Output: SV_Target0 is the translucent colour (premultiplied per the blend mode in the material's
   `BasePropertyOverrides`); HDR into an Rgba16Float target, then a simple tonemap for display.
7. Per material, the Effects panel says exact (every instruction and binding translated) or approximate (what was
   stubbed), and falls back to the phase 2 stand-in if translation fails.

Checks: per material, render a quad grid with both the WGSL and `ue_shader_run.py` (CPU, same constants) and diff;
then the sweep in the viewport against an in-game capture when the Aj Deluxe session is running.

## 9f. Materials status (phase 3, 2026-12-10)

Built as planned in 9e, with these differences: the target is sRGB 8-bit, not Rgba16Float with a tonemap (see "Not
yet"), and Primitive [25].z is the NiagaraMeshVF buffer (cb2), set per draw from the DynamicMaterialParameter sets
the emitter writes.

- `dxbc.rs`: Oodle (the dll beside fmcli, or `MS_OODLE`) or LZ4, then the DXBC container, signatures and SHEX
  tokens. Its disassembly matches d3dcompiler's op for op on the sweep's shaders.
- `matshader.rs`: the material chain, the shader map to use, the shader by vertex factory and type, and UE's
  `FShaderResourceTable` (which uniform buffer resource lands in which t/s register).
- `wgsl.rs`: DXBC to WGSL. Registers are `vec4<u32>` bits with bitcasts per instruction. cbN is binding N, tN 16+N,
  sN 48+N, and structured buffers are storage `array<u32>`. Inputs are locations by register, plus 15 for UE's clip
  z/w (SV_Position z is UE's reversed-Z depth, not ours). naga validates the output.
- `fxmat.rs`: everything else a material needs.
  - Preshaders: stock 5.4 opcodes over the MI chain's values.
  - Parameter collections: found by StateId. An index is cached at `<cache>/fx/mpc_index.json`. The stage light
    colour is white.
  - Textures: chosen by the resource table (sRGB as the texture says) and given mips. Samplers follow the
    material's SamplerSource or the texture's address mode.
  - Blend mode and two-sided come from the material.
  - The vertex shader writes the Niagara mesh VF interpolants by semantic.
  - The View buffer is built in AJ's layout (stock 5.4 to row 147, then 3 more floats: time [150].yz, mip bias
    [151].x). Its matrices come from our camera with a reversed infinite projection, near 10.
  - Engine resources are neutral: fog volume clear, scene depth far (depth fade full), primitive data zero.
- `render.rs`: one pipeline per material (auto layout). Bind group 0 is made per dynamic-parameter mask, group 1
  holds the VS camera. Errors are caught in an error scope, and that material falls back to the stand-in.
- The Effects panel lists each material: where its shader map came from, blend, textures, and notes on what was
  stood in (hover for them).
- Checks:
  - `--shader <mat> [--wgsl f] [--material] [--probe dir]` prints the chain and disassembly, writes and validates
    the WGSL, dumps constants, textures and notes, or renders 64 random-input pixels on the GPU and dumps everything
    the CPU interpreter needs.
  - Probes of `MI_ef_C1_uvscrollparam_tr` (PS 26) and `MI_ef_toneMapDissolve_2SdAF` (PS 23), 6 seeds each, against
    `ue_shader_run.py` over the same disassembly, inputs, constants and textures: same discards, largest difference
    under 0.001, which is bilinear filtering precision.
  - All 10 materials of the vanilla sweep translate and build.
  - The comparison script is kept on this PC only (D:/ClaudeScratch/effects/probe/compare.py).

Not yet:
- HDR: the material output clamps at 1 per draw, where the game blends in HDR and tonemaps.
- The game's vertex shader isn't translated (WPO and custom UVs are ignored). COLOR3-5 (dynamic parameter sets
  1-3) read zero.
- There are no fog, scene colour or depth: depth fade is always full, so soft edges against the floor don't fade.
- Engine textures beyond the stand-ins, and cube textures (a material that samples one falls back).
- An in-game side by side. The viewport now shows the sweep's materials soft, textured and scrolling, but the rings
  still draw nearly whole from the camera's spot. Whether the game cuts them to an arc through inputs we don't feed
  yet (dynamic parameters, time) needs a capture from the Aj Deluxe session.

## 9g. Effect editor plan (phase 4, 2026-12-10)

Goal: edit an effect in the app, see it change in the viewport, and export it into the project's pak the way the game
will load it. First target: Alt AFO's Q2 sweep. What `AltAFO/tools/fx_swing.py` + `kit.py` do by hand today is the
first feature list:
- copy the system (and any shared material instance it recolours) to a new package path of the same length, so
  vanilla and other fighters are untouched, and point the notify at the copy;
- recolour colour curves (their cooked `ShaderLUT` samples are the colour; the curve keys are editor-only);
- hide an emitter (mesh entry Scale 0) or scale its meshes;
- material instance colours/scalars (`Base/Mid/Highlight Color`) in the copied MI;
- the notify's placement (LocationOffset, RotationOffset, RelativeScale3D) in the montage/clip.
Plus what the script could not do: particle colours baked into the VM bytecode as literals ("no readable constant")
are readable here (vvm.rs knows each script's literal table), so they become editable numbers.

Rules (from the game, not taste):
- Only parameters change. No new materials or shader code (AJ's modified 5.4 crashes or draws black on new shaders);
  material instances stay parented to AJ's masters.
- A cooked Niagara system is never re-saved through UAssetAPI: its scripts' native data would be dropped and the
  effect silently never spawns. The system is patched in its cooked bytes: same-length renames in the header, and in
  the uexp only the bytes of the edited values (byte length unchanged). Material instances and montages are plain
  UAssetAPI assets and go through uatool as montages already do.

Pieces:
1. Mod layers in the GUI: a Paks folder setting (vanilla + a mod's paks, hardlinked, e.g. `D:/AJTools/aj-layer-altafo`)
   that fmcli reads; caches keyed per layer. Pl170 then opens, and its sweep is `NS_ef_AFO_Q2swing_purple_arc`.
2. Edit model: `effects.txt` in the project, one edit per line against the base asset (vanilla or the layer's):
   `copy`, `mesh` (scale/hide), `lut` (hue/saturation/value/tint over a curve's samples), `literal` (a script
   constant), `mi` (an instance's vector/scalar). The same edits apply to the loaded system and materials in memory,
   so the viewport re-simulates and re-shades on every change.
3. Editor UI in the Effects panel: per emitter show/hide and mesh scale; per colour curve a gradient preview with
   hue/saturation/value/tint; per material its instance parameters (colour pickers); per script its float literals
   (advanced); the notify's placement. Each value shows its base value; edits list in `--changes`.
4. Export (with the montage export, one container): `retoc to-legacy` the base system; locate each edited value's
   bytes from a UAssetAPI read (read only: an edited save and a plain save are diffed to find the changed bytes,
   which are moved into the original by anchored search, as fx_swing.bincopy does) or, for script literals, the
   literal table's bytes in the script export; patch; same-length renames; `retoc to-zen`. Check: read the container
   back and compare every edited value and every export's size and bytes outside the edits with the base.
5. Headless: `--fx-edit <project> ...` and `--fx-show <project> <system>` for agents, as for DB edits.

Checks: the vanilla sweep exported with no edits is byte-identical to the base; Alt AFO's purple arc rebuilt from
vanilla with the editor matches fx_swing.py's output bytes; then an in-game check through the install coordinator
(Ajbot folder git sync) with the Aj Deluxe session's capture.

Status (2026-12-10): pieces 1 to 5 are built.
- Layers: `MS_LAYER` / the GUI's Paks field; caches at `<cache>/layer-<name>/<Pl>` and `<cache>/legacy/<name>`.
  Pl170 has no body of its own: the body of the fighter its anim table borrows from (Pl16; `MS_BODY` overrides).
- `fxedit.rs` holds the edits and applies them to a copy of the loaded system. Targets are named by export id (outer
  names + name, e.g. `Slash01_4.SpawnScript.NiagaraDataInterfaceColorCurve_0`), because names alone repeat per
  emitter and script. Material instance edits re-run the material's preshaders (`FxMaterial::with_params`).
- Panel: per emitter, show/scale each mesh, its materials' parameters, one gradient per distinct colour curve (the
  copies in the spawn and update scripts are edited together), and the scripts' float literals.
- `fxexport.rs` writes systems by patching (two UAssetAPI saves diffed, runs put into the cooked export by anchor;
  literals by finding the literal table in the script export) and material instances through UAssetAPI.
- Checks run: Alt AFO's arc with 8 colour-curve edits, a hidden mesh, a script literal and an MI colour exported
  through `retoc to-zen`. The container reads back byte for byte. An independent uatool read of the patched package
  shows each edited curve equal to the recolour recomputed in Python, the other 8 curves and meshes unchanged, and
  only Slash02 at scale 0. The MI reads back with Base Color changed and the other colours untouched.
- Copies (piece 1): `copy` lines in effects.txt, one per (montage, clip) that plays the copy; one move shares one
  copy. Path: the source's with the first folder below /Game/ replaced by "M" + a tag from a hash of project name and
  source (same length, so the system is copied byte for byte and its header renamed in place, as fx_swing.py does;
  cooked name entries carry zero hashes). The short name stays the same, so only the package path names change. The
  montage (or the clip's per-montage copy) is repointed with UAssetAPI. Material instance edits made on a copy go
  into a copy of the instance at the copy's tag, and the copy's header is renamed to import it.
  Checked on Rewind (Pl216) ExUnique1, whose sweep is played by montage notify #6 and clip notify :7. In the read-back
  container, the montage and the clip copy import the copy, and the copy's header names only the copy and MI copy
  paths. Against vanilla it changed the same two path names Alt AFO's hand-made copy did (which works in game);
  Alt AFO also renamed the short names.
- Not yet: the notify's placement isn't edited from the panel. A mesh entry whose Scale is the default (not cooked) can't be
  patched in place. A material parameter the instance inherits can't be added. And no exported edit has been seen
  in game: that needs an install through Ajbot folder git sync and a capture. The container's priority over the
  mod's own `zzz_AltAFO_P` hasn't been checked either.

## 10. Phases

| Phase | Scope |
|---|---|
| 0. Spike | CLI: print one move's timeline (montage notifies + AttackParam steps + DamageParam rows). Count Niagara opcodes/data interfaces/CPU-vs-GPU across all of AJ's effects to size the renderer |
| 1. Viewer | App shell; fighter import; move list; model + animation; hitboxes; timeline. Read-only |
| 2. Editor + export | Edit DB values, hitboxes, notify timing; diff project; pak export |
| 3. Lua | Lua editor + sandboxed preview VM driving the viewport and timeline |
| 4. Effects | Cascade first, then CPU Niagara (VectorVM) + material templates per parent material; GPU emitter approximation |
| 5. Animations | Blender import/export, background bake |
| 6. Later | New-move wizard (clone a move, new DB rows, montage, Lua), effect authoring, CPU combo editor, cancel-route graph |
