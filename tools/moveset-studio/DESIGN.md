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

## 9d. Training stage: the editor mimics the game (planned 2026-12-14, phases 1-4 built)

The user wants to craft movesets without leaning on agents, and to test them
**in the editor, not in the game**. So Studio gets a training stage. It is a
fighter and a dummy on a flat floor, running the move the way the game would.
Loading the real game becomes a rare last check, not the edit loop.

### Layers

1. **Run the move.** The move's Lua runs as a coroutine in a sandboxed VM (the
   phase-3 VM, see section 4). The Lua picks the AttackParam step and the montage.
   Montage notifies drive the hit windows, cancel windows, ANS_AnimSpeed and
   projectile spawns. Root motion and ActionAttackParam tracking apply too. All of
   it steps at 60 fps with pause, single-frame step and scrub.
2. **Dummy.** Hitboxes are tested against the dummy's hurtboxes, and the dummy is
   either hit or blocking. DamageParam drives the result: hit stop
   (Group_HitSlow), hitstun (AdditionalFrame), knockback (DamagePower,
   Group_Direction, GravityRate), launch, bury, guard break and combo scaling
   (ComboPower). The dummy plays the real reaction animations (dm*). Dummy
   options: stand, air, guard, tech or no tech. The game has no crouch (no
   crouch anims, no crouch state), so there is no crouch option.
3. **Projectiles.** Prj files drive speed, homing, acceleration, lifetime,
   collision and death conditions. Projectiles spawn from the montage or Lua
   frame and hit the dummy like any other hitbox.
4. **Inputs and combos.** You can type or record an input string ("5A 5A 5A >
   2B > special"), then replay it. Cancel windows decide whether each link comes
   out. Live readout: startup, active and recovery frames, on-hit and on-block
   advantage, combo damage after scaling.
5. **Effects.** These come from the phase-4 renderer when it lands; until then,
   effect notifies show as markers.

### Matching the game: measure, don't guess

The hit rules (knockback curve, hitstun, hit stop, scaling, gravity, guard
break) are native code, and nobody has their formulas (see
research/commands-and-attacks.md). So they are **measured once from the real
game with AJBot**. AJBot hooks the game (TCP 47380) and drives a virtual pad.
It runs scripted scenarios on a training dummy: each DamagePower and Direction
bucket, grounded and airborne, at several combo counts. It records frame-by-frame
positions, states and timers. The results are stored as tables in the repo
(numbers only, no game files), and the sim reads those tables.

- **Fidelity check.** `moveset-studio --sim-check` replays the same scenarios in
  the sim and reports the error per mechanic (frames off, distance off). This is
  the number that says whether the editor can be trusted.
- **Unmeasured means flagged.** If a move uses a value or mechanic with no
  measured data, the sim shows it as "unmeasured" in the timeline and readout. It
  never shows a guess as fact.
- New values a move introduces get measured on demand. The tables grow, and the
  in-game check gets rarer.

### Phase 2 status (2026-12-15)

Built: the dummy (`dummy.rs`), the hit test, the calibration pipeline
(`calib/`), the rules table and `--sim-check` (`simcheck.rs`).

- **Calibration.** `calib/scenarios.py` holds the AJBot scenarios: reach, jab
  chains, guard, Unguardable, Unique1/2, air and tech. `calib/rec.py` records them
  frame by frame from the real game (AJ Steam build 24120091, offline, gym stage
  St809, Pl02 attacking Pl02). `reduce.py` cuts the runs down to `calib/obs/`,
  and `hits.py`/`fit.py` fit `calib/tables/rules.json`. Only numbers and labels
  are stored, no game files. To refit, run the game headless on the box (one
  instance), then run `rec.py`, `reduce.py` and `fit.py`.
- **Measured rules** (rules.json):
  - HP 250.5.
  - Combo scale: 1 − k × the ComboPower of earlier hits, with k 0.0195 (0.0105 on guard).
  - Chip: DamageValue × GuardMitigationRate × scale.
  - Hit stop: the HitSlowSec timers count down by 1/60 per frame.
  - Push: the attacker pushes the dummy at a 76 cm center gap.
  - Reaction anims and knockback curves per DamageParam row and combo hit index.
- **Tracking.** The attacker's tracking (ActionAttack TrackingProcess) was
  measured on the Pl02 jab only:
  - The speed is MaxDistance / MoveTimeH, whatever the gap.
  - It stops when the capsule gap (center − 76) ≤ StopDistance and the minimum time has passed.
  - Then the speed ramps down by the 追従終了時 慣性 rate and time (the hit-landed or not-yet-hit variant).
  - Vertical speed and root-motion rise wait for AN_SetAirialState.
- **Projectiles.** Spawned from Prj collision rows (socket, offset, radius,
  lifetime), held still at the spawn pose. Phase 3 below replaces this.
- **Stage walls.** The `bounds` scenario walks P1 into each wall of St809. `reduce.py` stores the extremes of
  both fighters' centers over every recording, x ±2355 and y ±2347 cm, as `bounds`, and each obs stores its line
  frame (`origin`, `dir`). `--sim-check` puts a wall where the line runs into the bounds at more than ~12 degrees
  (at a shallower angle the fighters slide along it). A dummy at the wall stops there and holds the attacker back at
  the contact gap. `--wall cm` and the GUI wall checkbox do the same by hand. Reaction curves recorded against a
  wall are flagged (`wall` in rules.json), and an open-stage curve is preferred.
- **Multi-hit interval.** The 連続ヒット interval timer stops while the attacker is frozen in hit stop, so a 0.15 s
  (9 f) row lands every 11 f on hit and every 12 f on guard.
- **Held-out recordings.** The `holdout` scenario (labels ending ` ho`: reach 160/140/110, chain 130, chain_guard
  140, q1 200, q2 250, tech 130) is skipped by `fit.py`. `--sim-check` reports it separately as out-of-sample.
- **Tech.** The tech scenario mashes jump only while the dummy is in a Damage act, so it no longer jumps out of
  Idle. The fit measures recovery 65 f after the hit.
- **--sim-check** (2026-12-15, after the wall, the interval fix and the KO filter):

  | | before (19 recs, all in-sample) | in-sample (19) | held out (8) |
  |---|---|---|---|
  | hit frame | mean 8.15 f, max 75 | mean 1.60 f, max 22 | mean 2.06 f, max 22 |
  | hits missed / extra | 14 / 1 | 10 / 1 | 4 / 0 |
  | damage within 0.5 | 35/41 | 44/45 | 30/31 |
  | hit stop dummy / attacker within 0.5 | 35/41, 32/41 | 43/45, 40/45 | 30/31, 28/31 |
  | reaction act | 35/41 | 44/45 | 30/31 |
  | dummy along, mean | 832 cm | 178 cm | 154 cm |
  | attacker along, mean | 441 cm | 169 cm | 163 cm |

  - Most hits are 1 f early. The sim's hit lands a frame before the game's damage frame, and this is reported, not hidden.
  - All the missed hits are q2, plus the last chain hit in the open-stage chains. q2 (Unique2) is one
    ReserveProjectileGenerate of three HomingBase projectiles (PrjUnique2_Ground_1..3: lifetimes 0.1/0.08/0.06 s,
    radius 40, 3 hits × 0.15 s each). In the game they hit at frames 22, 33, 42, 45, 51, 54, 63 from 150 cm and reach
    357 cm. The data has no homing speed, so this waits for projectile flight (step 3).
  - Position error is now mostly sideways knockback. The game drifts the dummy up to 7 m sideways in a long chain,
    and the sim keeps one line. The second cause is corner starts: in tech 110 the dummy hit the x wall and slid
    4.6 m along the y wall.
  - A gym KO/reset (a drop of half the health bar or more) is no longer read as a hit. Before this filter, the two
    250-damage "hits" at the end of q2 400 had pulled the combo k fit to 0.
- **Unmeasured** (flagged in the output, never guessed):
  - every fighter but Pl02, and moves other than the recorded ones;
  - reactions past a recording's next hit;
  - the hurt capsule height (184 cm, our model);
  - how the push is split between the two fighters, away from a wall;
  - sideways knockback and sliding along walls;
  - turning (the sim is one line);
  - air lead 6;
  - projectile flight.
- **GUI.** In the Training stage tab, choose dummy off/stand/air/guard and tech.
  The dummy draws as bone spheres playing its reaction: red during hit stop, blue
  while guarding. Its act and the hit count show in the status line.

### Phase 3 status (2026-12-15): projectiles

Built: live projectiles in `sim.rs` (`PrjSpec`, read by `main.rs` `prjfn` from the Prj file), drawn in the viewport
(orange while the collision is on, faint while it lingers, red on a hit) and on a **Projectiles** timeline row, hit
through the dummy's phase-2 rules, and checked by `--sim-check`.

- **Recordings.** `rec.py` now hooks the projectile actors (HomingBase) and stores their positions per frame. New
  Pl02 recordings: q1 at 120/175/320 cm, q2 at 100/150/200/300/400 cm and the held-out q1 200 ho, q2 175 ho and
  q2 250 ho. The old chain 120 recording was dropped (it started at a corner and slid along the wall).
- **Measured on Pl02:**
  - **No flight.** Every Pl02 projectile stays where it spawns: its data has acceleration 0.01 and homing 0, and the
    game shows no motion. A projectile with acceleration > 0.01 or homing > 0 is held at its spawn point and
    flagged ("flight unmeasured"). q2's "homing" hits come from three still projectiles spawned along the move
    at the attacker's pose, not from flight.
  - **Spawn.** The spawn timer starts at the notify's moment inside its frame. The projectile appears on the first
    frame where the elapsed time ≥ 生成待ち時間. q2's spawn frames match exactly.
  - **Launch point.** The collision socket at the spawn pose (root if none) plus 弾 発射時のオフセット座標 in the
    facing frame. Spheres sit at 相対座標, and the radius follows the スケール curve (its easing).
  - **Collision window.** On from the delay (counted from the frame after spawn) until 寿命, or until delay + active
    time. The actor then lingers for 終了動作/時間. 死亡条件 "キャラクタにヒットしたら死亡" ends it on the first hit.
  - **Multi-hit** is per projectile instance, and its interval runs in real frames (the projectile is not frozen
    with the attacker).
  - **Hit stop.** A Melee-purpose (仕様用途) projectile spawned with no wait freezes the character (q1). A Melee one
    spawned after a wait freezes nobody (q2 P1). A FlyingWeapon one slows only its own clock (×0.02 for the hit
    stop, each hit restarting it), and the character is not frozen (q2 P2/P3). Each was fitted on one projectile.
  - Projectiles keep ticking and hitting after the move ends.
- **--sim-check** (2026-12-15):

  | | in-sample | held out |
  |---|---|---|
  | hit frame | mean 1.19 f (n 70) | mean 1.69 f |
  | hits missed / extra | 3 / 5 | 1 / 0 |
  | hit stop dummy, mean | 5.46 f | 2.05 f |
  | hit stop attacker, mean (exact) | 1.77 f (65/70) | 1.41 f (37/39) |
  | dummy along, mean | 145 cm | 137 cm |
  | attacker along, mean | 146 cm | 149 cm |
  | projectile spawn frame, mean | 0.25 f (max 1, n 12) | 0.25 f (n 4) |
  | projectile place at spawn, mean | 16.8 cm (max 24.7) | 17.9 cm |
  | projectile life, mean | 14.1 f (n 11) | 21.0 f |
  | projectiles missed / extra | 0 / 0 | 0 / 0 |

  q2 from 100 and 150 cm now lands all 7 hits (the phase-2 sim landed none). From 200/300 cm and the held-out
  175/250 cm, 4 of 4.
- **Unmeasured** (flagged in the output, never guessed):
  - projectile flight: speed, acceleration and homing. No Pl02 projectile moves, so no homing rule could be
    fitted. Another fighter's moving projectile is needed;
  - the hit-stop rule beyond the one projectile per case it was fitted on;
  - the launch Y offset sign and the launch angles (no Pl02 move uses them);
  - q1 spawns 1 f early;
  - the q2 launch point is 12-22 cm further along and ~9 cm higher than the game's (the waist socket at the sim's
    pose);
  - lifetimes: q1 at 120/175 cm dying after 10 f was the stage wall (fixed in phase 4), q1 at 320 cm lives 155 f, an unhit q2
    P3 lives 7 f against the sim's 10, and the linger is 1 f long;
  - the q1 120 hit is missed (in the game it lands ~10 cm past our hurt capsule);
  - q2 400: the sim lands 6 hits, the recording 2 (it has an unidentified 9.54-damage hit with a 75 f hit stop);
  - spawns still pending when the move ends are dropped.

### Phase 4 status (2026-12-15): frame data

Scope (user, 2026-12-15): frame data for one move against the dummy. No input strings, pad recording, combo replay
or link measurements. Built: `Run::frame_data()` in `sim.rs`, a **Frame data** strip above the sim timeline (startup,
active, recovery, on hit, on block, damage after scaling), a `frame data:` line in `--sim`, and advantage lines in
`--sim-check`. The GUI runs the move twice (standing and guarding dummy) to get both advantages.

- **Recordings** (`calib/scenarios.py` `adv`, `adv_block`). Both fighters mash jump (1 f on, every other frame). The
  attacker starts at a frame past its move, and the dummy starts on its first hit, or after its blocks (it releases
  guard). The first frame each one leaves the ground is its free frame. 'lag' runs measure the jump's input lag: 0
  (JumpBegin shows on the press frame). `fit.py` skips the adv and lag runs, since mashing jump changes the curves.
- **Measured on Pl02:**
  - **Attacker free** is the frame after the move's end (SetFinishAndShiftAction). It matches within 1 f on jab, q1
    and q2.
  - **Block:** the dummy is free at its hit stop + 28 f (`dummy::GUARD_STUN`). The same holds for jab, q1 and q2.
  - **DamageWeak:** the dummy is free at its hit stop + AdditionalFrame + 41 f (`dummy::WEAK_STUN`). This was fitted
    on jab, q1 and Unblockable (all three have KnockBackTime 0.45).
  - Game advantage (repeated by the held-out runs):

    | move | on hit | on block |
    |---|---|---|
    | jab | −9 | −20 |
    | q1 | +24 | −7 |
    | Unblockable | +16 | – |
    | q2 | +95 (knockdown) | +8 |
  - **Projectile wall death:** with 死亡条件 背景（壁）にヒットしたら死亡, a projectile dies when its collision is on and
    its centre is more than 38 cm past the stage wall. This was the q1 "10 f life" at 120/175 cm.
- **--sim-check** (2026-12-15):

  | | in-sample | held out |
  |---|---|---|
  | attacker free, mean | 0.57 f (n 7) | 0.25 f (n 4) |
  | dummy free, mean | 2.80 f (n 5) | 0.67 f (n 3) |
  | advantage, mean (exact) | 2.40 f (3/5) | 0.33 f (2/3) |
  | projectile life, mean | 6.91 f (was 14.1) | 1.25 f (was 21.0) |

  Exact: jab hit −9 and q1 hit +24, q1 block −7. jab block is 1 f off (−21 against −20). q2 block is 11 f off
  (−3 against +8): the sim lands 2 of its 3 blocked hits.
- **Unmeasured** (the readout says "unmeasured" or shows a yellow note, never a guess):
  - knockdown stun: q2's dummy jumps 102 f after the last hit (techs); the sim has no rule, so q2 on hit is
    unmeasured;
  - reactions with no recording for that stance (Unblockable on a standing dummy: game +16, sim unmeasured);
  - how the stun scales with KnockBackTime (every measured row has 0.45), and which data field holds the guard stun;
  - fighters other than Pl02; air hits and air blocks; jump cancels; free frames for other actions than jump;
  - the jump probe resolves ±1 f, and the lag is assumed the same for the dummy;
  - q2 block's third hit; q1 at 320 cm living 155 f.

### Build order

1. Lua runner + timeline: the move plays from its Lua, montage notifies and
   AttackParam steps, at 60 fps, with frame stepping. No dummy yet.
2. Dummy with hit and block, using the AJBot-calibrated tables, plus `--sim-check`.
3. Projectiles from Prj.
4. Frame data and advantage readout (input strings and combo replay dropped 2026-12-15: the editor doesn't need them).
5. Effects (rides on phase 4).

The GUI adds and removes that are CLI-only today go in alongside: DB rows,
hitboxes, keys, projectiles and the ActionAttackParam/CustomizeAttackParam
panels. That way a move can be built, tested and tuned without leaving the app.

### Phase 1 status (2026-12-14): Lua runner + timeline

Built on branch `studio-sim-p1` (`app/src/sim.rs`, `app/src/simview.rs`, `--sim` in AGENTS.md).

What phase 1 does:
- It loads the game's own scripts in the game's order: Common.Initial, PlNN.Initial, Common.Battle.Initial, then
  PlNN.Battle.Initial. The Lua runs in mlua (Lua 5.4) with no file or OS access: no io/os/dofile/require, a
  sandboxed `doscript` that only reads the exported script trees, and an instruction budget and memory cap.
- The move's action runs through the game's own scheduler (ActionCommon Execute/Tick_ActionScript), one tick
  per 60 fps frame, until the script ends (SetFinishAndShiftAction and the like) or the frame cap.
- The Lua picks the AttackParam step (InitializeActionAttack and the step setters) and the montage (PlayAnimation,
  sections, SetAnimationSpeed). The montage then advances piecewise across ANS_AnimSpeed regions, so montage
  frames match the `--show` timeline. Instant notifies fire (AN_ChangeSection, AN_AnimEnd, AN_TurnAnimEnd,
  AN_ReserveProjectileGenerate), and notify-state windows give the hit, cancel, combo and shift windows.
- It applies root motion (bone 0 delta) and ActionAttackParam tracking (SetAttackSpeedHByDistance: a fixed
  speed per step towards a static target, capped by 最大速度（水平）).
- Every native the Lua calls is logged with its fidelity tag: db, model, approx or stub. Unknown natives get an
  on-demand stub returning a neutral value (false for flag-like getters, since 0 is truthy in Lua). They show in
  the timeline's stub lane and the natives table, never as silent guesses.
- GUI: Training stage tab in the timeline, with inputs, play, pause, frame step and scrub. Lanes per game frame
  show the montage, DB step/row, script events, stub calls and notify windows. The viewport poses the model at
  the sim position and shows the step's hitboxes (red on hit frames) and the target spot.
- CLI: `--sim`, one line per frame (AGENTS.md).
- Checked against `--show`: the hit frames of Pl02 Melee ground and air, Pl03 Melee, and Pl166 Melee (a
  Deluxe clone) land on the same montage frames. Pl02 Unique1/Unique2/PlusUltra1/ExMelee run to Idle with no
  Lua errors.

Not in phase 1:
- No dummy (no hurtboxes, hit/block result, hitstun, knockback, hit stop). `--hit`/`--block` only set what the
  script's hit checks answer. Nothing stops a root-motion rush either. Pl02's jab 4 travels about 15 m on its
  own root track.
- No projectile flight. Spawns show as events with their 弾名 only.
- No AJBot calibration and no `--sim-check`. Nothing is measured from the game yet.
- No input strings or combo replay. The button is mashed, pressed once, or pressed on given frames. There is no
  frame data or advantage readout.

Stand-ins (approx), to check against the game:
- Montage sections with no next section play straight through. Facing is fixed (GetEnableWaitTurnUp is false,
  since the target is always straight ahead). The target is static.
- Air moves start 300 cm up with no gravity. The gravity args of SetAttackSpeedV are ignored, and the fall is
  not modelled.
- Root motion is added on top of the script speeds. Whether the game scales root motion out while a speed is
  set is unmeasured.
- Modded Lua is layered for the Attack folder only (the mod's, else the clone base's). The rest of the character
  scripts come from the game.
- Rows a step names that AttackParam lacks (e.g. Pl02 PlusUltra steps 2/3) show as "(no row)", the same as
  the hitbox panel.

## 10. Phases

| Phase | Scope |
|---|---|
| 0. Spike | CLI: print one move's timeline (montage notifies + AttackParam steps + DamageParam rows). Count Niagara opcodes/data interfaces/CPU-vs-GPU across all of AJ's effects to size the renderer |
| 1. Viewer | App shell; fighter import; move list; model + animation; hitboxes; timeline. Read-only |
| 2. Editor + export | Edit DB values, hitboxes, notify timing; diff project; pak export |
| 3. Lua | Lua editor + sandboxed preview VM driving the viewport and timeline |
| 4. Effects | Cascade first, then CPU Niagara (VectorVM) + material templates per parent material; GPU emitter approximation |
| 5. Animations | Blender import/export, background bake |
| 3b. Training stage | In-editor game sim: Lua-driven move playback, dummy with AJBot-calibrated hit rules, projectiles, input strings + frame data (section 9d) |
| 6. Later | New-move wizard (clone a move, new DB rows, montage, Lua), effect authoring, CPU combo editor, cancel-route graph |
