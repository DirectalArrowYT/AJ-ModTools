# Moveset Studio: gaps and feature requests

Everyone using the tool, people and agents alike, adds what they hit here. Moveset Studio's maintainer works through
the list. If you can't commit to AJ-ModTools, send the entry to the Moveset Studio session, or to the coordinator
session that relays to it.

One entry per gap, newest at the bottom of **Open**:

```
- [ ] <short title> (<who>, <date>)
  Wanted: what you were trying to do (fighter, move, value).
  Missing: what the tool couldn't do, or did wrong (command + output if it errored).
  Stopgap: what you did instead, if anything.
```

When an entry is done, move it to **Done** with the commit hash.

## Open

- [ ] Export without Python (port dbedit and pakbuild into the app) (maintainer, 2026-12-05)
- [ ] Neither export has been loaded in the game yet (maintainer, 2026-12-05)
  Wanted: the first in-game test of a DB pak plus a timing container.
- [ ] Effects in the viewport and an effect editor (user, 2026-12-10)
  Wanted: effects rendered as close to the game as possible, and edited in the app; first Alt AFO's Q2 sweep.
  Done so far: system loader, VectorVM interpreter, CPU Niagara simulation, Effects panel, mesh particles drawn in
  the viewport on the notify's socket and scrubbable (DESIGN 9e), materials running their own compiled pixel shaders
  translated to WGSL and checked against a CPU reference (DESIGN 9g), and an editor (DESIGN 9h): show/hide and
  scale meshes, recolour colour curves, material instance parameters and script constants, live in the viewport,
  exported by patching the cooked system in place.
  Copies: "Copy for this move" (or `--fx-copy`) gives a move its own copy of an effect, so edits change only
  that move (the maintainer's workflow: Rewind's sweep -> copy -> edit).
  Missing: the notify's placement in the editor, putting a copy on another fighter's move, HDR blending, the game's vertex shaders, sprites/ribbons, Cascade, GPU
  emitters, an in-game check of an exported edit.
- [ ] Read mod paks in the GUI (maintainer, 2026-12-10)
  Done: a Paks field in the GUI and `MS_LAYER` for the CLI read a vanilla+mod folder, or the game's own Paks folder
  with every installed mod (linked into the cache); the fighter list shows the fighters mods add, by mod name
  (maintainer's PC: Pl160-171); caches are per layer; a clone
  without a body (Pl170) uses the body of the fighter its anim table borrows from. Pl170 opens and its moves play.
  Missing: DB edits to rows that only exist in the mod still export against vanilla (see "Edit DB rows that only
  exist in a mod").

- [ ] Training stage parity per fighter (user, 2026-12-15)
  Wanted: the Play tab close enough to the game to hot-load and develop against ("that would speed things up really
  fast"); parity is the goal of the tab. Now: the Play tab shows a parity line per fighter (`--parity <PlNN>`): the
  sim replayed against that fighter's AJBot recordings, held-out / fitted mean errors. Pl02 on studio-exesim (49 recordings):
  hit frame 0.9 / 1.1 f, reactions 46/50 / 76/81, dummy position 57.3 / 64.1 cm, attacker position 39.9 / 84.9 cm,
  advantage 1.2 / 0.9 f, projectile spawn 0.2 f. Main (da5ebd8): hit frame 4.4 / 4.7 f, reactions 27/34 / 54/64,
  dummy 46.0 / 60.5 cm, attacker 126.9 / 75.8 cm (main replays the recorded Pl02 reaction curves; this branch runs
  every reaction through the game's Lua). Every other fighter: no recordings (Pl169 all unmeasured).
  Direction (user, 2026-12-16): "the simulation should come from ghidra work, not measuring." Every rule is read
  from the exe (box Ghidra, notes in calib/HIT_RULES.md) or the game's data and Lua; nothing is fitted to AJBot
  recordings. The recordings stay only as the check (--sim-check / --parity), never as a source. No new recording
  campaigns. Rules read from the exe hold for every fighter and every edited value, which a Pl02 fit can't.
  What is still measured or fitted today, and the exe code to read in its place (12-02 build addresses):
  Status 2026-12-17 (branch studio-exesim; addresses and data sources in calib/HIT_RULES.md):
  1. Done (7525f58): reactions and stun only from the damage Lua; the recorded curves only check it.
  2. Done: k at 0x148401d30 read = 1/60 exactly; guard stun = ActionGuard's KnockBackTime, hit stun =
     SetReturnToNormalFromDamage(frames) + AdditionalFrame (no GUARD_STUN / WEAK_STUN constants left).
  3. Done: combo scaling = the asset FC_DamageComboAdjust at the victim's ComboPower gauge (FUN_1458a1760), floored
     to 0.001, at least the row's ComboPowerMinRate; the gauge grows by ComboPower (x ActionParam
     ガード時のコンボ補正増加倍率 on guard, the component's +0xa40), capped at GaugeParam ComboPower's max. Read at run
     time from the game files. Open: when the gauge empties after a combo (the reload tick 0x1458ed930 is read,
     not modelled; the sim still starts a new combo when a hit lands after the dummy's free frame).
  4. Done: damage FUN_1458a27d0: chip x clamp(GuardMitigationRate, 0, 1), FC_DamageVitalAdjust (constant 1 in this
     build), the combo damage cap (0.9 x max health, then floor(d x 0.02) in 0.1..1). Not modelled: attacker
     buffs / status (1 and 0 with none), the victim's guard factor +0x1d4 (not read; the recordings fit 1), the
     0.8 cap when the hit's +0x34f is set.
  5. Half: the seconds are read (FUN_1458a2cf0: AtGuard only when >= 0, the just guard / guard break / forced
     blow-off additions); the countdown (frames a timer stays > 0) is still the fitted rule, and who gets a
     projectile's hit slow is still fitted per case (sim.rs prj slow, PRJ_SLOW_RATE 0.02). Next: the IsHitSlow
     timer tick (state binding 0x14586c970 registers the Lua closure; the timer itself not found yet).
  6. Done by studio-victim: capsule from CharacterParam CapsuleSize. Open: the push-apart code and how the push is
     split between the two fighters (not read).
  7. Done by studio-victim: health from GaugeParam Health ゲージ最大量.
  8. Mostly done: SetAttackSpeedHByDistance (0x14581c230) and CheckTrackingFinish (0x145800ba0) read and in the sim
     (speed max / time, the hit / speed-time / max-distance ends, the after-tracking inertia). The distance is now the
     exe's (0x14581b8b0 / 0x145834510: centre to the target point less the attacker's radius only, flat in the ground
     state, 3D otherwise): every short jab reach hits on the recorded frame (~1 cm). CheckPrevAttackHit is now the
     exe's (0x145800940: no tracking only after an attack that made no contact; the sim had it inverted), so jab 2
     tracks after jab 1 and chain 110's first four hits land on the recorded frames. Open: the target point's local
     offset (taken as the centre), the other end cases (passing the enemy, wall, angle ...), SetUpInertia
     0x14581e950 now in (the step's 慣性 at InitializeActionAttack and the Lua's SetUpInertia), and the Lua speed
     calls restart the speed every call as in the exe. The open-floor chain (chain 150) lands jab 2's second hit on
     the recorded frame and stops at 3 of 9: the dummy's StrongBound flight (power 0.6) is ~1.6x too far, so jab 3's
     explosion misses (item 10). The forced air guard (bForceAirGuard) is now in, and the guard chains land 9 of 9. The attacker's position error
     grew (153 -> 212 cm held out): on block the game's attacker doesn't push the guarding dummy along (jab 4), the
     sim's does (the push split, item 6).
  9. Done: the reaction root motion x0.6 was the mover's velocity scale (+0x358) = the hit's DamagePower (Pl02 jab 1's
     row is 0.6). See 10.
  10. Done: a hit sets the mover's velocity scale +0x358 to the damage component's DamagePower (0x1458b51b0, not
      clamped); the mover tick (0x14592b3f0) multiplies the whole velocity (Lua speeds and root motion) by it, before
      inertia and impacts are added. damage.SetGroundState (0x1458bfef0) and SetWallBoundState (0x1458c2210) set it
      back to 1. Replaces the fitted DMG_ROOT_SCALE 0.6 and the fitted "x power over 1". Also from the exe:
      SetBlowOffState leaves the ground state (0x1458e6b40), so the reaction's SetDamageImpact (0x1458bf670 -> the
      mover's knockback 0x14594a860) pushes along the damage direction with its pitch. Every chain now lands 9 of 9.
      Open: the attacker's own speed in Pl02 jab 4 against a guard is ~0.6 of its Lua speed (1092 vs 1800 cm/s) and
      flat where the Lua ramps it; not found (the distance slow 距離スロー has rate 1.0, the angle slow doesn't apply
      on a line). That is most of chain_guard 110's dummy error.
  11. Done: the wall-bounce rate is the row's 壁バウンド時の初期速度倍率, default 1.0 (was fitted 0.2); the guard
      knockback rate is the row's DamagePower (FUN_1458b6b70 -> OnGuardSuccess -> +0x160; was fitted 0.45).
  12. Open (not read): projectile collision delay / spawn wait, the 38 cm wall death, HomingBase flight.
  13. Open (not read): the air jump table (Pl02's recorded jump for the air stance), the attack-out-of-run fade,
      walk speed 450.
  14. Open (not read): the reaction picker's other situations, knockdown stun. Sideways knockback: the row's
      DamageDirectionAdjustYaw (exe 0x145892a10) turns the reaction, and the attacker turns after the dummy
      (instantly; the 旋回 rate not modelled). Open: walls at an angle to the line (tech 110 slides along one).
  Each item lands with its address in HIT_RULES.md, the fitted constant removed, and --parity rerun as the check.
  The Ghidra project is the 11-18/12-02 build, not the current one: confirm a rule is unchanged where it matters.

- [ ] Clone port follow-ups (Deluxe clone port, 2026-12-16)
  Wanted: the rest of a Deluxe clone port in the app.
  Missing: none of the clone exports below has been loaded in the game yet. (montages.txt loads in the app and
  --list/--show/--sim since studio-live, see Build moves.)
  Then steps with no row of their own (studio-list-steps): --list prints a line under the row whose montage a step
  goes on in (no anim of its own: the game's Pl02 Melee steps 2 and 5, a `--lua-step` step) or plays again (the
  anim of a step before it), and the GUI move list's hover names them.

- [ ] Play like the game in the Play tab (user, 2026-12-16)
  Wanted: dev without booting the game: pick a fighter in development (a Deluxe clone), switch to the Play tab and play
  them as in the game, edits applying live, the sim accurate.
  Done (branch studio-live): in-dev clones pickable and running their base's Lua on Windows (clones.txt through the
  Paks mirror); one session dummy across moves (reaction, hit stop, combo scaling go on; a hit after the dummy's free
  frame starts a new combo); cancels the move's Lua opens (action.Set*AttackCancel CF_*) allowed besides
  AttackCancelFlag windows; the game's pad layout (RB+Y Counter attack, no stick+X move).
  Plan, in order:
  Done since: movement through the Common Lua actions (step 2) and pad commands (step 3), see AGENTS.md Play.
  Done since: the dummy's reactions run the game's damage Lua (Common/Battle/Damage) where there's no recording,
  with the damage.* natives read from the exe (calib/HIT_RULES.md); `--react-check Pl02` compares them with the
  recordings (first hits: 36 cm along, 0.3 cm height mean error).
  Done since: tech (Recover / DownRecover), wall bounce (WallBound) and the reactions' invincibility, through the
  same Lua and the exe's triggers (calib/HIT_RULES.md).
  Done since: guard reactions through ActionGuard (guard stun = KnockBackTime, its knockback); the impact is an
  ExpoOut distance (read from the exe).
  Done since: the input -> movement action rules from the exe's dispatcher (Dash timings, landing through
  OnTouchGround, Land's ReturnToNormal, the Lua's SetEnableActionToShift).
  Then each action's default open shifts and where an attack may interrupt movement (from the exe's action classes).
  Then air guard, air dash (chase), air jumps, dodge (right-stick flick) and fast fall (jump double tap).
  Open: dodge gauge / penalty, the double-tap window, the picker's other situations, AirGuard, the anim picks, and the fitted factors (power > 1, reaction root motion
  x0.6; the wall-bounce rate and guard knockback are now the exe's, studio-exesim).
  1. Exact hit rules from the exe (in progress: Ghidra on the 12-02 AJGAME.exe through ghidra-remote, project
     P_AJGAME_exe; scripts LuaNatives/StrRefs/Callers in qwen_scripts). Anchors (12-02 build, from the Deluxe plugin
     sources): reaction picker 0x1458bc570, damage action 0x1458a9180 (damage component vtable slot 175), damage apply
     0x1458a98b0 / 0x14589bd60, armor check 0x1458a7190, a `state` Lua method registered at 0x145889b34. The 11-18 Lua
     battle registration was 0x14587b050 (AJGAME.gpr, box:/mnt/ssd/ghidra/out/aj/REPORT.md). Goal: reaction per
     DamageType and situation, hitstun, guard stun, knockback motion, knockdown, combo scaling -> dummy.rs, replacing
     the Pl02-only fits so every fighter's hits react.
  2. Movement through the game's Common Lua actions (ActionIdle/Run/Dash/Jump/Air*/Guard/Dodge): the sim runs the
     current action (Begin_Action<X>, its coroutine) and switches on SetFinishAndShiftAction; move.SetSpeedH/V,
     SetInertia, animation.PlaySimple and character.GetActionParamAsFloat (the fighter's ActionParam DB) as natives.
     The input -> action table (which button starts Dash/Jump/Guard, when a dash ends) is native: Ghidra.
  3. command.IsEnableCommand / Attack.CheckPressCommand from the pad (PressJump, Guard, GuardEnd, Dash), hold
     Y/B for the charged quirks, A jump.
  4. The opponent: guard, air and tech stances as live toggles; then the dummy's own actions through the same runner.

- [ ] Build moves in the app: timeline, effects, sounds, steps (user, 2026-12-16)
  Wanted: the simple view made for making movesets; add effects (and see them), sound cues, everything a move needs
  on the timeline; add, remove, replace and copy moves / parts of moves.
  Done (studio-live): timeline lanes always shown with a + each (hit, cancel, combo, speed, effects, sounds, face;
  armor, movement, projectiles, recovery, camera, look, other when used or through More), labels on bars, right-click
  menu, Ctrl+wheel zoom / Shift+wheel pan; an effect picker (the game's Niagara and Cascade systems, searchable) and a
  sound picker (names the cached fighters' moves play); bone dropdowns, number fields and ticks in the notify editor;
  Edit values on the game's notifies (an editable copy takes its place); Replace... a step's animation (another clip
  keeping the timeline, or another montage; montages.txt now loads in the app and --list/--show/--sim); the Quick
  panel's frame data; steps +/- in the move list (a new combo step after the last, with its DB entries and an
  ANS_ShiftChangeAnimation window; cut the last step).
  Then Cascade and sprite effects in the viewport (DESIGN 9i); copy in... (a move slot replaced by any fighter's
  move: Lua renamed, anim keys remapped with table rows to the source's montages, DB files and projectiles put in
  place; Pl12 Unique2 into Pl02 Unique1 hits like the original in the sim and exports, read back).
  Then single steps (studio-step-copy): "Ground/Air step" menu > "a copy of any move's step..." picks any cached
  fighter's move and one of its steps and adds it as this move's last step of that kind: the step function renamed
  and chained (the step before checks NextAttack and calls it), its own next-step call commented out, anim keys
  kept (same fighter) or mapped to free keys with table rows to the source's montages, the DB step entry, hitbox
  row and damage rows copied in (rows that differ come in renamed `<row>_<PlNN>`), shapes the copy lacks made with
  key/drop/item adds so export's dbedit takes it. `MS_AUTOSHOT_COPYSTEP=<PlNN>:<move>:<step function>:<move>`.
  Pl01 Melee step 1 into Pl02 Melee exports and reads back.
  Then sound preview (studio-sound-preview): a "▶" by a sound notify's SoundName and by each row of the sound
  picker plays its cue; the picker lists every cue in the game (listed once in the background); a "sounds" toggle
  in the toolbar plays the cues the playhead crosses. A cue's sheet is exported once with fmcli audio into
  `<cache>/sound`; selector cues play their `_M` variant, voices use MS_SOUND_LANG (default en, then ja); plays
  through pw-play/paplay/aplay (afplay, PowerShell elsewhere). `moveset-studio --sound <cue> [--play]`.
  Then a copied step's projectiles (studio-step-projectiles): a step copied from another fighter brings the
  projectile files it fires beside the destination's (renamed `<name>_<PlNN>` where it has one by that name, the
  entry pointing at the copy); lists and objects the destination entry lacks (most entries have no `弾` list) come
  in as a new `tree` add; per-character exports now carry the project files `put` adds read (whole-move copies'
  too). Pl01 Unique1 step 0 (two projectiles) into Pl02 Melee exports and reads back.
  Then helper functions (studio-copy-helpers): a step or move copied from another fighter brings the functions it
  calls (and what those call) that the destination's scripts lack, from the source move's file or its fighter's
  other scripts (both `function X(` and the game's `X = ( function` style), anims mapped like the step's; a
  destination that already defines one keeps its own. A same-fighter step copy needs none (one Lua state per
  fighter); a same-fighter move copy brings what only the replaced file defined. Pl02 Melee Air step 3 into Pl10
  Melee brings CheckReturnToNormal and exports.
  Then montages with no Notifies list (studio-notify-empty): the game leaves an empty list out, so a notify added
  there (the next-press window on Pl10's AM_co023_Fall) makes the list from the donor's, emptied, and puts its
  property, struct and enum names in the NameMap; timing edits on such a montage are a no-op. Pl02 Melee Air step 3
  into Pl10 Melee now exports with its window on AM_co023_Fall.
  Open: a new move slot; the free anim keys are a heuristic (the game may play some natively); none of it loaded
  in the game yet.

- [ ] Plus Ultra flow as data (clone port, 2026-12-17)
  Wanted: build a Plus Ultra from clips: Begin / Rush (the hit-confirm window) / Confirm / End, the victim key, the
  camera per phase, the confirm window and its reach.
  Missing: the dx entries are covered, but the Plus Ultra Lua flow, its camera assets and the victim pairing are
  hand work.
- [ ] Camera assets: what editing still lacks (clone port, 2026-12-18)
  Missing: key times, adding or removing keys, the filmback (an unsaved class default, so nothing to patch in place), a
  GUI for it, and the post-process float tracks of a clone's own cameras (the vanilla one tested has none).
- [ ] Face montages: what the head preview does not show (clone port, 2026-12-17)
  Done: bone preview (below). Missing: the eyes and mouth. The game drives most of a face's look with material UV offsets
  and textures, not bones, so a bone overlay changes the head only a little (a handful of pixels for most face montages
  on a fighter seen from the usual camera); eye and mouth looks need the face materials' UV curves (see the costume and
  eye materials item). Whether the game accepts an EFaceAnimType name its enum doesn't list is still untested.
- [ ] Clone registration: gamemode rows and a Lua path check (clone port, 2026-12-17)
  Wanted: gamemode rows for a new character; a check that a clone's new Lua paths are loadable (a Deluxe clone's Rising
  grab failed once because new paths weren't listed). Done part: `--clone-check` (below).
  Missing: which gamemode tables take a character row isn't known to the app; DB/dblist.txt lists DB json only (export
  already adds lines for a clone's own copies of DB files), so what list a clone's Lua paths need is to be learned from
  its loader. Tell me where the game reads those.
- [ ] Port rigs: the GUI line (user, 2026-12-14; clone port, 2026-12-17)
  Missing: a "Port rig" line in the Changes panel with the `--rig-check` counts when the fighter's model has bones beyond
  vanilla; importing a port's bones into the editor stays with the devloop (skeleton-registry branch).
- [ ] Costume and per-part colours, eye materials (clone port, 2026-12-18)
  Wanted: per-part material colour and texture-slot changes (a coat colour, two different eyes); tools/recolor
  exists, so decide whether the Studio calls it. Some eyes are driven by UV-offset curves on their materials,
  which the app can't edit yet. Also: after an export, recheck an effect's material path (an effect edit once left
  a shockwave opaque grey).

- [ ] New animation clips without Unreal (user, 2026-12-19) (branch studio-no-unreal-plan)
  Wanted: Studio not needing UE 5.4, the bake included (NO_UNREAL_PLAN.md).
  Done: animseq.rs writes a new clip from a .ueanim (montages.txt `clip <package> <file> [<donor>|-] [root|noroot]`,
  `--clip`, `--anim-write`): resampled to 60 fps, cloned from a vanilla PerTrack clip (default Pl12 co022_JumpTop),
  keys as Float96NoW, RetargetSource SK_<PlNN>_001 from the path; a `new` montage playing it takes its length; export
  checks the keys before and after the container round trip; the viewport previews the file. fmcli decodes the
  exported clip to the source pose (0.015 cm FK; one CUE4Parse resample glitch on an ACL-sourced clip, keys exact).
  Then the GUI (clipui.rs): the step's Replace... > "A clip from Blender (.psa / .ueanim)..." window (file, the
  folder's .psa/.ueanim newest first, the PSA's sequence, joint helpers held at rest unless kept, name, root motion,
  "Use for <key>"): the file goes into <project>/clips/ with a .source.txt, the step plays it through a new montage
  copying its own (timeline kept), and the Animation row tags it "your clip". Changes lists it with "re-import" (reads
  the source again after a new Blender export; `--clip-reimport <project> <clip>`). Test hook:
  `MS_AUTOSHOT_CLIP="<file>[|use]"`.
  Then Browse... opens the system file dialog (rfd: Windows' own, the desktop's through the XDG portal on Linux; seen
  as KDE's dialog, filtered to .psa/.ueanim, on a thread so the window keeps drawing).
  Missing: an in-game test; smaller UE-style quantised keys (clips are ~2x vanilla size).

## Done

### Export: a copied AN_PlayEffect_Niagara without RotationOffset (done)
Export failed with "the copied notify does not set RotationOffset" for a copy of the game's own Niagara effect
notify. The check was right to want the property but the fallback missed it: UE leaves a default-valued
RotationOffset out of the asset, and the writer-from-class-defaults only knew UE's stock `Template` field, not this
class's `NiagaraTemplate`. It now writes LocationOffset, RotationOffset and SocketName from their defaults for it
(not Attached / Scale: nothing shows the class has them). Test: a donor with no RotationOffset takes a Yaw.
### Sim: a combo-link press must land inside the ANS_ShiftChangeAnimation window (done)
The sim kept any earlier press until the link window opened (a latch), so a string of presses always chained. It now
takes a press only on a frame the window is open (`--press-buffer N` keeps a press N frames; default 0, the game's
reported behaviour, the in-game check is pending). The sim already applied montage trims to the notify windows (a
window wholly outside the trim is cut, one at the edge is shortened to a sliver of a frame or two), so a trim that
leaves a sliver now shows up as a chain that doesn't complete. Tests: a synthetic trimmed window, press freshness.

### Combo inputs are game actions (done)
The Combo grid's input column takes X, RA (Rising Action, guard + jump), Q1, Q2, TQ1, TQ2, CA, PU, UB, Jump, Dash and stick directions (Up, Fwd, Back,
DodgeFwd, DodgeBack), joined with `+` (hover lists them; a ▾ menu inserts them). combos.txt gets a `# actions` line;
files without it hold the old keyboard letters and are converted on load (SK -> CA, WJ -> X), so saved combos play
the same buttons. Letters typed into a row still play.

### Combo: collapsible Results panel; a toggled cancel re-runs the script (done)
The Results panel has a ▼/▶ toggle (the totals line stays, the hit list folds; remembered in view.txt). A cancel edited
in the Cancels checklist did reach the sim (the added window is what the Play/Combo cancel check reads) but nothing
re-ran the combo, so the results showed the old run until something else changed. The Combo tab now fingerprints the
project's timing, added notifies, DB edits and adds, and re-runs when it changes. Tests: a ticked Counter attack
cancel opens only inside its window and after contact; the stamp changes with a cancel edit.

- [x] Face montages: head preview from the face bones (clone port, 2026-12-17) (branch studio-face-preview)
  Done: when the playhead is inside a face-change notify (ANS_ChangeFace / ANS_BattleChangeFace) whose FaceAnimType names a
  montage, the fighter's face montage (`/Game/Character/Player/<PlNN>/Animation/AM_fa###_..`) is read once in the
  background and its pose is laid over the bones under the head (each driven bone keeps its place relative to the head).
  The later of two overlapping windows wins; an instant one holds until the next. Seen working on the face montages of a
  vanilla fighter (the clip keys all 2536 bones); the visible change is small (see the open entry). Tests: which face is in
  force at a time, which bones the overlay drives.

- [x] Port rigs: bone registry coverage check (user, 2026-12-14; clone port, 2026-12-17) (branch studio-bones2)
  Done: `moveset-studio --rig-check <model.uemodel | clip.ueanim | folder> --owner <PlNNN|0> [--registry <file>] [--pl <PlNN>]`,
  read only (the registry, DeluxeEdition/deluxe_skeleton.txt, is never written). Vanilla names are the first vanilla_count
  bones of the game's Pl00 skeleton asset (the rest, with the registry pak mounted, are its rows; any other bone count is
  reported, not guessed). Reports the port's bones as vanilla / registered / not in the skeleton, prints the rows to
  request (name `DX<owner>_<part>` with the name rules applied, nearest known parent, owner, rest pose composed to that
  parent) for the missing ones, lints the registry (names, dense indices, parents, statuses), and errors when a registry
  bone is used by a socket (the model's, and with --pl the bones its cached DB and montages name as sockets); warns on a
  retired bone, on a clip keying a retired bone or another owner's bone. The real registry (251 rows, 2787 bones) lints
  clean and a vanilla fighter's model checks as all vanilla. Tests: synthetic registry and rig.

- [x] Camera assets: editing numbers in place (clone port, 2026-12-18) (branch studio-cam-edit)
  Done: `--cam-set <project> <asset> <track property | FieldOfView> scale <x> | key <i> <v> | set <v>`: scale a float
  track's key values and tangents (the curve keeps its shape; focal length, focus distance, aperture, post floats),
  set one key's value, or set the camera's FieldOfView. UAssetAPI can't write a LevelSequence back (its MovieScene
  export fails in the object-locator data), so the cooked bytes are patched where they are (28-byte key records found
  by their original values; nothing changes size) and the export reads the container back byte for byte. Pl01_pu000_cam:
  focal length x0.5 and FieldOfView 50 exported and read back. Project file cam.txt. Tests: synthetic cooked bytes.
  Not loaded in the game.

- [x] Camera assets: viewing (clone port, 2026-12-18) (branch studio-cam-view)
  Done: `moveset-studio --cam <game path | Pl01_pu000_cam>` reads a /Game/Sequencer/... LevelSequence: the camera's
  FieldOfView, AspectRatio, near plane, Filmback (or that it isn't saved, so the class default), the post-process
  settings it sets, and every float track (focal length, focus distance, aperture, ..) with key count, frame range
  at 60 fps, value range and default; the transform track is named. Pl01_pu000_cam: focal length keyed over 215
  frames (18.2 to 61.2), focus and aperture constant. Tests: synthetic asset.

- [x] Face montages at moments of a move: placing them (clone port, 2026-12-17) (branch studio-face-type)
  Done: the Face lane's + adds ANS_ChangeFace (or ANS_BattleChangeFace); its FaceAnimType is a pick list of the values
  the cached moves use, and now also a box in that list to type another name (`AM_fa600_Name` or the full
  `EFaceAnimType::...`). `--add-notify ... ANS_ChangeFace .. FaceAnimType=EFaceAnimType::AM_fa004_FaceDmgStrong`
  exported and read back exactly. Preview on the head stays open (above).

- [x] Tint an effect for one move; add Cascade effects; stacked timeline lanes (user, 2026-12-18)
  "i want a way to easily tint effects", "there isnt a way to add cascade effects", "effects and such need to be on
  seperate foldable rows". Tint (swatch + brightness) on any effect notify: the move plays its own copy, whose
  colours are multiplied, patched in the cooked bytes at the same size: Niagara colour curves and the script
  literals that set the particle colour; Cascade colour modules (the game's cooked effects keep only the baked
  lookup tables; a Deluxe clone's mod also keeps the distribution objects). An effect whose colour comes only from its
  textures says so instead of offering the swatch. + Notify and the Effects lane offer Cascade
  once / held; a lane's overlapping notifies stack on rows of their own, the lane folds (▾/▸). Export also reads a
  notify copied from a montage the project makes from the montage it was made from.

- [x] Clone registration check (clone port, 2026-12-17) (branch studio-clone-reg)
  Done: `moveset-studio --clone-check <PlNNN> [<PlBase> <Name>]` reads HeroGame/DeluxeEdition/clones.txt (beside the
  layer, else the game's Paks): the clone's line and base when registered, else the line to add, with any trailing flags
  copied from a clone with the same base. It never writes the file (it sits in the game's folder). Tests: lookup and
  suggestions on synthetic lines.

- [x] Effect attach mode and socket (clone port, 2026-12-17) (branch studio-fx-attach)
  Wanted: set a play-effect notify's attach mode and socket; a detached effect's RotationOffset was ignored in the game.
  Done: the Placement section already had the socket picker and the "follows it" switch (Attached), exported and read
  back. Added a warning under it when Attached is off and a rotation is set, saying this was reported not to take effect
  in the game and that the fix was the effect root socket with "follows it" on. Not verified in the exe: the warning
  is from play reports (a read of the effect notify's detached branch in the game's code would settle it). The viewport
  draws the rotation either way.

- [x] Faster effect loading (user, 2026-12-18) (branch studio-fx-speed)
  Measured (desktop, `MS_FMCLI_TRACE=1` prints every fmcli run): each fmcli run maps the whole game, ~1.3 s fixed. An
  effect with 20 references took 24 runs = 38.6 s cold (warm 0.3 s); the effect picker's list 3 runs = 4.2 s on every
  start; the first shader material built the parameter-collection index with 44 runs (~65 s) once per cache.
  Done: a system's references (meshes, materials, instances, textures) come from ONE `export --props` run filed into the
  per-asset cache (effect_prefetch / distribute, byte-identical to the per-asset files): the example 38.6 s -> 5.0 s cold;
  the effect list is one `ls` kept on disk per mount (2.4 s once, then a file read); the parameter-collection index is one
  `json` run (44 runs -> 1); fmcli runs are serialised (one at a time). A pak change still re-reads everything (the mount
  stamp), mod effects still win (fmcli picks the game's winning copy). Tests: filing and invalidation, list split and cache.

- [x] Slow motion and hit-stop authoring (user, 2026-12-18) (branch studio-slowmo, camera part still open)
  Wanted: slowed stretches and 1-frame hit-stops inside a move or cinematic.
  Done: the Speed change lane already added an ANS_AnimSpeed window (its Speed editable in the notify's values; both
  export and read back). Its + now offers "Slow motion (x0.1)" and "Hit-stop (1 frame, near standstill)": the stop is
  a window one game frame long at x0.01 (a montage frame rounds a window up, so it is set after adding; its montage
  length is 1/60 x 0.01 s, so select it from the Changes list or the notify's values rather than by dragging).
  Also exists: a "Camera / slow-mo" lane (ANS_ChangeGameSpeed, game-wide slow motion). Test: frame cost of both presets.
  Still open: camera assets' own speed (see the camera item).

- [x] Rising aura colour picker (user, 2026-12-18) (branch studio-aura)
  Wanted: pick a character's Rising aura colour in the editor.
  Done: a "Rising aura colour" section (above Changes): start from a character's table (the game's own table of any
  fighter), a hue turn (slider or a colour picker) and an intensity, swatches of the three rows, and every field
  (AuraColor, the two OutlineBloomParam structs' four line colours and OutlineGlow, per row) editable by hand after the
  turn. The turn is a rotation about the grey axis in linear RGB, so black/grey/white stay, ratios between channels
  are kept and HDR values stay above 1. Export writes `DT_AwakingAuraParam_<PlNNN>` into the container (a table the
  character lacks uses its base fighter's, so nothing else is needed) and reads it back byte for byte.
  Project file aura.txt; `--aura <project> <PlNNN> [--from] [--hue] [--gain] [--set <field> v..] [--clear]`,
  `--aura-show <PlNNN>`. Note: the table's package path on disk is DB/Ingame (names inside say InGame). Not loaded in
  the game yet.

- [x] Point an anim-table key at an existing montage in the GUI (user, 2026-12-18) (branch studio-anim-row-ui)
  Wanted: a dx key (or any anim-table key) pointed at a montage Studio didn't create, such as one an installed mod's pak
  carries, without `--anim-row` or editing montages.txt.
  Done: Changes panel > "Point an anim key at a montage": the table (a fighter, or a /Game path), the key (typed, or
  picked from the open fighter's own), the montage (typed, or searched in the list of every montage of the game and
  the installed mods' containers, mod ones marked), and a button that writes the montages.txt `row` op (same table and
  key again replaces it). A line says where the montage was found (game, a mod, this project's new montages) and a
  warning shows when no installed pak has it. `--anim-row` shares the code (animrow.rs). Mod montages list in lower
  case (the container lists them so). Tests use synthetic ids.

- [x] Loop points in the Training stage (user, 2026-12-18) (branch studio-train-loop)
  Wanted: loop one part of a combo (jab 3 of the target jab) or a frame range on Training stage, and keep editing values
  while it plays.
  Done: a "loop" row above the timeline: a tick-box, in / out (at the playhead), "this part" (the montage playing now),
  "this step" (the DB step), clear, and Shift + drag on the timeline; the range is shaded. The playhead wraps from the
  out frame to the in frame carrying the fraction. A run is a fixed list of frames replayed, so every pass starts from
  the same state (fighter, dummy, script events, montage time are in the frame); an edit re-runs the script from frame 1
  in the background and the next pass shows it, the loop cut to the new run's length. The move changing clears the loop.
  Tests: wrap and repeat, range after a shorter re-run, part boundaries. Not checked while editing live in the window.

- [x] Edit the move's Lua in the app (Full) (GUI review, 2026-12-16) (studio-lua-edit)
  Done: Full > "Edit Lua..." opens ActionAttack<move>.lua in a code window: Lua colouring, line numbers, Go to
  function, a compile check on every change (Save is off until it compiles) and warnings for anim keys the
  fighter's table lacks plus the dx rules export warns about (click one to jump to its line). Save / Ctrl+S writes
  the project's copy (the one --lua and steps +/- make): the training stage reruns, export ships it, Ctrl+Z undoes
  it. "Back to the game's" drops the copy. Unsaved text stays when the window closes. `MS_AUTOSHOT_LUA=<line>[:<text>]`.
  Not yet: completion for the game's Lua API (DESIGN 4).
- [x] Per-step overview table with editable cells (GUI review, 2026-12-16) (studio-step-table)
  Done: "All steps (N)" in Quick (moves with more than one step): one row per step with startup, active, free at,
  damage, hitstun + and cancels. Startup moves every hit window, active edits a single window, free at moves
  AN_AnimEnd, damage/hitstun edit the first hitbox's damage row (yellow when edited, vanilla on hover, ↺);
  cancels are read-only. Click a step to open it. Other steps load in the background. Steps whose hits come
  from Lua/DB show startup "none". Also fixes the props panel collapsing to its minimum width.
- [x] Compare a DB row side by side with vanilla or another fighter's row (Full) (GUI review, 2026-12-16) (studio-row-compare)
  Done: "Compare..." on every top-level DB row's bar (damage rows, AttackParam rows, ...): as shipped, another row
  of the same file, or a row of the same file of any cached fighter. The row (with the project's edits, edited
  values in yellow) shows beside it by key, differing values in orange, "differences only" on by default, a key
  only one row has as "—". Read-only (no "take this value" yet). `MS_AUTOSHOT_COMPARE=<row>=<PlNN>:<row>`.
- [x] Edit game notify values directly in Full (copy implicitly) (GUI review, 2026-12-16) (studio-notify-direct)
  Wanted: change a value on a game notify without first making a copy by hand.
  Done: a game notify's values show in the same editor as an added one's; the first change (or Pick...) swaps in
  this move's editable copy at the same time and puts the change on it (`game_value_set`). The timeline's right-click
  Edit values stays. `MS_AUTOSHOT_GAMESET=<path>=<value>` drives it in autoshots.
- [x] Training-stage timeline labels overlap (GUI review, 2026-12-16) (studio-timeline-labels)
  Done: montage and DB step bar names are cut to their bar with "…" (left out when the bar is narrower than a
  letter), lane names to the name column, and the frame numbers' spacing (1, 2, 5, 10, 20, 50 ...) leaves room
  for the widest number at any width. Same lanes on Play and Combo.
- [x] Add, remove or retarget cancel routes in Quick (GUI review, 2026-12-16) (1aaf69b)
  Missing: Quick lists cancel routes but can't add, drop or repoint one.
  Done: the "Cancels into:" checklist under Timing (CANCELS_PLAN.md step 1): tick / untick a route, its condition
  (always / on hit or block / on hit, not blocked), no-op commands flagged; repoint = untick one, tick another.
- [x] Show the AnimSpeed default warning once, or on hover (GUI review, 2026-12-16) (branch studio-gui-polish)
  Missing: the yellow "class default (unknown)" line repeats on every move and pushes the Timing grid down.
  Done: an ⓘ on the Animation line with the note on hover; the other load warnings stay as lines.
- [x] Move the fmcli / Paks / Project fields into a settings popup (GUI review, 2026-12-16) (1cf7550)
  Missing: they fill the top bar but are set once.
  Done: the Settings panel (studio-settings).
- [x] The move list doesn't open to the current move (GUI review, 2026-12-16) (branch studio-gui-polish)
  Done: a newly opened move opens its header in the list (even one collapsed by hand) and scrolls it into view, once.
- [x] Model leaves the viewport mid-move (GUI review, 2026-12-16) (c90ad9e)
  Seen: Pl169 Melee Jab 3 at 0.5 s (frame 26) shows an empty stage; Jab 1 at 0.3 s is fine. Maybe the camera doesn't
  follow root motion. Reproduce: `MS_AUTOSHOT="Melee:3:0.5:out.png"`.
  Done: combo steps' root tracks carry the earlier steps' travel; the Montage "follow" camera (studio-view-toggles)
  keeps the fighter centred, follow off holds the move's start spot.

- [x] Place effects in a move; pick the effect an added notify plays (user, 2026-12-17)
  "no way to rotate effects in the move, move its position" (a Deluxe clone, jab 2) and "no way for me to select an effect"
  (jab 4). The notify panel's Placement section (socket, follows it, position, rotation, scale) and viewport axis
  handles (drag a tip to move, Shift + drag to rotate) edit any effect notify; a game notify is swapped for an
  editable copy on the first change. An added effect with an empty slot shows "no effect yet  Pick..."; the picker
  lists PS_* Cascade systems too and has a "Used in moves" tab. The notify catalog now reads what the game loads
  (not each mod pak's version: a copy of #3 had become a hit window at export), skips the project's own montages,
  and export refuses a donor whose class changed.

- [x] The game's frame finish: HDR, bloom, colour grade (maintainer, 2026-12-17)
  "the effect renderer doesn't quite look 1:1 in game yet". The viewport clamped colours in 8-bit with no bloom;
  it now renders HDR and finishes with AJ's stage settings (no film curve, colour gamma, vignette, exposure 2) and
  UE's Gaussian bloom, which Ghidra showed AJ runs unchanged (DESIGN 9j). "game look" checkbox to compare.

- [x] Quick view: end lag, hitstun, per-step frame data, hit part, undo (GUI review, 2026-12-16) (branch studio-gui)
  Wanted: Quick should make common edits fast (Full keeps every value).
  Done:
  - Timing gets "Free at frame N" (AN_AnimEnd; frames after the hit window shown) and Combo link rows (lane 2 and any
    ShiftChangeAnimation notify), editable with revert.
  - Damage gets Hitstun (extra) (AdditionalFrame); hitstop attacker/target and knockback time edit in frames,
    seconds on hover.
  - The frame-data box shows the open step's own numbers (a press timed to reach that step, then let go) and says
    which step they are for; it falls back to the first press / whole string and says so.
  - A multi-part step opens on the part with the hit window (not a step-in part).
  - Undo / redo (Ctrl+Z, Ctrl+Shift+Z or Ctrl+Y, and buttons above Changes) over project edits, Lua copies and
    montages.txt, including notify drags and value edits; 300 steps; cleared when a project opens.
  - MS_AUTOSHOT anim "gN" opens the move list's Nth step the way a click does.
  Checked: autoshots on Pl169 Melee (step g0 opens Jab 1 (b); Jab 3 shows its own frame data). Undo is not checked in
  the GUI yet; imports/ and effects files are not covered by undo.

- [x] Remove any combo step, including the first (user via the editor session, 2026-12-16) (branch studio-steps)
  Wanted: cut step N for any N, not only the last; with step 0 gone the move starts on step 1 (its function, row
  and hitboxes) and the chain goes on from there. Shown in Changes with revert, like + step / cut step.
  Done: right-click a step in the move list, Remove this step, or --remove-step <project> <PlNN> <Attack>
  <ActionAttack.._N>. Whatever called step N (step N-1, or the Coroutine entry for step 0) calls the step N went
  on to instead (`-- was ..._N()` note on the line); the last step's call comes out as Cut does. Step N's function
  and DB entries stay, unreached, and the move list hides it (data::removed_step). The next step runs its own
  InitializeActionAttack, so it keeps its own row and hitboxes. Revert in Changes (the project's Lua copy).

- [x] Split a part in two (a proper A and B from one clip) (user via the editor session, 2026-12-16) (branch studio-steps)
  Wanted: a Deluxe clone's jab 1 has (a) as a crouch wind-up and the whole move on (b); split (b) at a
  frame so the first stretch becomes (a), the rest (b).
  Done: Trim menu, Split part here (at the playhead), or --split <project> <PlNN> <Attack> <anim> <time>. The
  step's lead-in key (TrackingProcess's TrackingAnimId, read from the Lua) is pointed at a new montage copying
  (b), trimmed to [start, cut]; (b) is trimmed to [cut, end]. The Lua is untouched, so (a) keeps its rush-in role
  (it plays while closing in); hit windows and notifies keep their place on the clip. Four montages.txt lines
  (new, row, two trims), each in Changes with revert. Refused on a step with no lead-in, or one dropped (revert
  the drop first). Notes when the lead-in key is played by another move too.
  Checked: Pl169 jab (b) split at f3 and f8: --sim --project plays the copy, then (b) from the cut, the hit at its
  clip time; unit test steps::lead_in_of_step. Not checked in the game yet; notify retimes made on (b) before the
  split don't carry to the copy.

- [x] Drop a part of a step (a step that starts on its second part) (user via the editor session, 2026-12-16) (branch studio-steps)
  Wanted: a Deluxe clone's jab 1 without part (a), so the move starts on (b).
  Missing: parts (a)/(b) are one step: (a) is TrackingProcess's TrackingAnimId (the rush-in played while closing in)
  plus WaitingTurn on it, so there was nothing to cut.
  Done: right-click a part in the move list, Drop this part. The project's Lua copy gets TrackingAnimId nil (the
  common TrackingProcess then plays the hit part straight away) and WaitingTurn on the kept part; a plain
  PlayAnimation of the part is commented out. The part holding the hit can't be dropped. Revert in Changes (the
  move's Lua copy). MS_AUTOSHOT_STEP="<Attack>:drop:<anim key>" does it headless.
  Checked: Pl169 Melee with at000 dropped plays at001, at002... in --sim --project; unit test steps::drop_lead_in.
  The rush-in movement (a) carried is gone too: the step starts where the attacker stands.

- [x] Deluxe clones 172-176 missing from the fighter list (Deluxe clone port, 2026-12-16) (branch studio-airsim)
  Wanted: pick Deluxe clones 172-176 in the app's fighter list (they only opened as argv[1]).
  Missing: the roster came from DT_CommandListPlNNN only, and these clones have no command list of their own (see
  gap C), so the background roster load replaced the first list (which had them from mods.tsv) without them.
  Done: the roster (app and --roster, cached roster.tsv too) adds fighters with no command list from clones.txt
  beside the layer (MS_LAYER) and the game's Paks, and from mods.tsv, sorted by number.
  Checked: --roster on the box with the clone layer lists PlNNN; on the desktop it lists the mods.tsv clone too.

- [x] Set notify properties the copied notify doesn't save (Deluxe clone port, 2026-12-16) (branch studio-airsim)
  Wanted: `--add-notify ... '#3' ... LocationOffset.X=54.6` on an AN_PlayEffect, plus RotationOffset, Attached,
  SocketName and RelativeScale3D.
  Missing: "AN_PlayEffect has no parameter LocationOffset.X". UE saves only properties that differ from the class
  default, so each copied variant has a different subset, and --add-notify / --notify-set accepted only that subset.
  Vector / Rotator fields (X, Pitch...) could not be written at all, even where the variant had them.
  Done: a property the copy doesn't save is borrowed at export from another cached notify of the same class (the
  catalog now also reads am_all, every montage of a fighter) and reset to the class default before the value is set
  (floats 0, scales 1, bools flipped, names None). For the effect notifies, the UE AnimNotify_PlayParticleEffect /
  PlayNiagaraEffect fields no cached variant saves are written fresh (LocationOffset, RotationOffset, Attached,
  SocketName; Niagara Scale, bAbsoluteScale). Both commands print where each property comes from, and so does the
  export report. Vector / Rotator fields can now be set. "added as +N" now prints the real id (it counted per montage).
  Checked: a PlNNN export with LocationOffset.X/Z, RotationOffset.Yaw/Pitch, Attached=false, SocketName and
  RelativeScale3D.X read back exactly, with those values in the built package. Not yet seen in game.

- [x] Say when clone fallback is off (Deluxe clone port, 2026-12-16) (branch studio-airsim)
  Wanted: a Deluxe clone read from an MS_LAYER that had no HeroGame/DeluxeEdition/clones.txt.
  Missing: every clone fallback dropped silently (--list lost anim entries, move names and inputs; --sim said
  "Initial not in the cache"), which looked like a pak-duplicate bug.
  Done: a fighter with no Initial script or attack DB of its own, and no clones.txt beside the layer or the game's
  Paks, prints "<Pl> has no <what> of its own and no clones.txt was found at <dirs>: clone fallback is off"
  (also on a failed attack DB export).

- [x] Air moves vs the air dummy never hit (Deluxe clone port, 2026-12-16) (branch studio-airsim)
  Wanted: `--sim PlNNN Melee --air --dummy air` to land Melee_Air_1 (s4: R_hand r50 + COG r50), as it does in game.
  Missing: 0 hits. The tracking itself stopped near the dummy, but the sim moved an air attacker along the facing
  line only, at its 300 cm start height, while the air dummy jumps from the ground: the rush after tracking
  (GetLastSpeedH, then the 1200 cm/s step-in) carried it over the dummy, the capsules never met in height, and the
  hit frames opened 350 cm past it (the HIT column marks the open hit window, not an overlap).
  Done: an air move's forward speed is aimed at the dummy's centre (height included) until the step's
  AN_DisabledHoming, so the capsule contact stops the rush and the hit lands (空中格闘1, 45). Unmeasured: the
  homing model is a guess (direction only, no turn rate), noted in the sim's output. --sim-check is unchanged.

- [x] Trim a move's animation (user, 2026-12-16) (branch studio-trim)
  Wanted: cut extra frames off the start and/or end of a move's animation (OJ2 Bakugo Pl169 jabs), e.g. so Jab 2
  starts a few frames into its swing when chained from Jab 1.
  Done: `--trim <project> <PlNN> <Attack> <anim> <from> <to> | off` and the timeline's **Trim** menu (start / end at
  the playhead, play whole move); a `trim` line in montages.txt (untrimmed seconds). Export refits the montage's one
  segment (AnimStartTime/AnimEndTime, StartPos), SequenceLength and sections and shifts the notifies: a window cut by
  an edge is shortened, notifies wholly outside are dropped, an instant montage notify at the start stays there
  (setup, e.g. AN_NextEasyComboDetail); clip notifies outside don't play. The timeline, viewport, --show and the sim
  show the trimmed move; retimes and added notifies are kept in untrimmed seconds, so changing the trim keeps them.
  Checked: Pl169 Jab 2 trimmed f6-f47 with a retime and an added cancel window exports and reads back exactly; the
  sim's Jab 2 hit moves from its f15 to f10. Gaps: montages with several segments, a looping or reversed segment are
  refused; trim handles are menu buttons (no drag handles on the timeline yet); not loaded in the game yet.
- [x] + Notify menu empty on Windows (user, 2026-12-16) (branch studio-trim)
  The notify catalog split cache paths on `/HeroGame/Content/`, which never matched Windows paths, and skipped the
  `am_all` folder (a fighter's every montage). Both fixed; an empty catalog is read again (at most every 2 s) and the
  menu says why it's empty. `--add-notify <class>` also falls back to this move's own notify of that class.

- [x] Deluxe clone port gaps (Deluxe clone port, 2026-12-16) (branch studio-clone)
  Wanted: port a Deluxe clone on AllMight with `MS_LAYER` = vanilla + zzz_Deluxe_P + the
  clone's mod paks. Nine gaps, most blocking first:
  1. Lua in a project: `<project>/lua/` (paths under Script/) is read by --list/--sim/--show and packed by --export
     (this also closes "Ship Lua with the DB export", Aizawa rework 2026-12-05). `--lua <project> <PlNN> <Attack>`
     copies the Lua the game runs (mod or clone base) in; `--lua-step <project> <PlNN> <Attack> ground|air
     [--row N] [--anim X]` adds Ground_N+1/Air_N+1, chains it from N (adds the NextAttack check when N has none)
     and reports the DB row to add.
  2. Duplicate files across mod paks: the mod list and fighter files are the game's winner (patch order: _P = 100,
     _N_P = 100(N+1); then name), not fmcli's pick; IoStore mods' .pak halves (Lua, JSON) count.
  3. The notify donor catalog reads layer caches (`MS_CACHE/layer-*/<Pl>/`).
  4. A clone with no DB of its own reads its base's DB files (as ajclone does); the first edit copies them to the
     clone's path in the project.
  5. New montage from a clip: `--new-montage <project> <AM name> <from montage> [<clip>] [--len s]` copies montage X
     (its notifies included), points it at the clip and refits its segment, sections and length; `--anim-row
     <project> <PlNN|table> <key> <montage>` points an anim table key (e.g. a free sa0xx key) at it. Both live in
     `<project>/montages.txt` and go into the timing container, checked on read-back.
  6. Clone DB paths and dblist: ajclone loads a clone's JSON from the base only when the clone's node is missing,
     and the dblist merge lists the base's files for folders where the clone lists its own. So an edited copy of a
     borrowed file needs its own dblist line under the clone's path; --export now adds one for every build DB file
     the dblist lacks, and names them in the report.
  7. Export suffix: both the loose pak and the timing container are numbered to load after every mod holding what
     they change, on a hand-made layer too (indexed with `retoc list`).
  8. A clone with no CommandList uses its base fighter's move names.
  9. AGENTS.md's AllMight setup: plain fmcli with `MS_LAYER` (fmcli-box's `--dir` overrides it), and the box's
     retoc/uatool paths.
  Not covered: sim accuracy (tracked under the parity plan).

- [x] Enum fields as dropdowns (user, 2026-12-15) (4e6e4d8)
  Wanted (while tuning OJ2 Bakugo Pl169 jab 3's stun): DamageType / DamageKind and the like as lists to pick from.
  Done: every DB key whose values are words that repeat (2-80 of them) across the cached fighters' DBs is a dropdown,
  most used first, with a typed-value field; hints for DamageType values the sim's reaction anims back (StrongBound =
  knockdown, ...). `--choices [<key>]`. Notify params (CancelPattern, Command) were already dropdowns. Gap: only
  fighters in the fmcli cache count (11 here); hints for the rarer DamageTypes are left out rather than guessed.
- [x] Playable training stage (user, 2026-12-15) (4e6e4d8)
  Wanted: a third timeline tab where you play the fighter live (pad first) against the dummy, edits applying without
  a restart. Done: the **Play** tab (AGENTS.md, training stage): live Lua sim at 60 fps from the pad or keyboard,
  combos from repeated presses, cancels through AttackCancelFlag windows, frame data / hitboxes / dummy lanes as in
  the Training stage tab, unmeasured parts noted. Checked headless with scripted input: Pl02 jab x3 chains 3 hits,
  Quirk 1 cancels into Up + Attack inside its window. Gaps: the dummy's state resets at each new move (a combo
  across moves restarts its reaction and scaling); no jump/dash/guard/walk anims (walk is a gap change); the button
  layout is assumed (X/Y/B), not read from the game's config; not yet played by hand.

- [x] Add notifies to the timeline (user, 2026-12-15) (a1c8df8)
  Wanted: add cancel flags, effects, sounds etc. to a move, not just retime/remove. `--add-notify` / `--notify-set` /
  `--notify-classes` and the timeline's **+ Notify** menu, Duplicate, Ctrl+D and a value editor; `notifies.txt`.
  Checked: 4 notifies added to Pl02 Jab 1 (cancel window with 2 CancelParams, Niagara with a new system, copied clip
  sound renamed, duplicated AN_TurnAnimEnd) export and read back exactly. Not checked in game yet. Gaps: donors come
  from cached fighters only; an object param change leaves the donor's old import unused (harmless); the move list's
  "cancels into" doesn't count added cancels (right panel and training stage do).

- [x] Remove hitboxes, DB rows and list entries (maintainer, 2026-12-05) (e80344d)
  `--remove-row/-item/-key/-file` and GUI buttons (**Remove**, **Remove row**, **Remove file**), plus GUI buttons for
  the adds (**Duplicate**, **Clone row**, **+ key** with the keys other rows have; `--keys` in the CLI). Removes are
  `drop` lines in adds.txt, undone from **Changes**; a removed file leaves the exported dblist; hitboxes, DB values
  and Lua still naming a removed row/file are warned about. Checked: an export with 8 adds/removes reads back as
  expected (pakbuild extract).
- [x] ActionAttackParam / CustomizeAttackParam panels (maintainer, 2026-12-05) (e80344d)
  **Steps** in the Full panel: every step value editable (tracking, turning, inertia, 弾 lists), steps and entries
  duplicated/removed, keys added, each step's AttackParam row and anims shown; the training stage reruns on edits.

- [x] GIF of a move from the editor camera (maintainer, 2026-12-15)
  Timeline "GIF" menu: record the whole move or from the playhead, at game speed (slow motion included), width and
  fps; frames are read back from the viewport and encoded in the background to `<project>/gifs/`. Tests:
  `MS_AUTOSHOT=Attack:anim:from:out.gif` (with `MS_AUTOSHOT_OFFSCREEN=1` to keep the window off the desktop).

- [x] Variant fighters without a body of their own (maintainer, 2026-12-10)
  Pl216 ships only skeleton carriers and a physics asset, so `--list Pl216` failed with "no .uemodel". The importer
  now skips physics/ragdoll assets and falls back to the base fighter's body (Pl216 -> Pl16).

- [x] Create and edit projectile files a mod adds (Toya Pl247 session via Aj Deluxe, 2026-12-05)
  Wanted: resize Toya's custom fist projectiles, DB/Character/Player/Pl247/Projectile/PrjToyaJetburn{,AJ}_L1..L3GB.json:
  `パラメータ.スケール` (開始性能 / 最終性能 / 開始～最終への到達時間 / 開始～最終への推移タイプ), `コリジョン[0].半径`,
  `パラメータ.寿命`. They're referenced from Attack/ExtremeAction/ActionAttackParam.json `地上[0].弾`.
  Missing: the files aren't in vanilla and `--set` only edits vanilla paths. Wanted: clone a new Prj*.json from a
  vanilla one (e.g. PrjMeleeFinish), edit it, add it to a `弾` list, and emit the dblist lines a new file needs.
  Partly done (2026-12-06): existing Prj files, vanilla or a mod's, are read and editable (**Projectiles this move
  fires**; `--show` prints them, `--set` edits them, export packs them above the mod). Still missing: cloning a new
  Prj file, adding it to a `弾` list, and its dblist lines. Overlaps "Add and remove hitboxes and DB rows"; one
  feature may cover all three.
  Stopgap: ToyaGamma/tools/build_data.py (branch toya-gamma, a2e3a8dc). Full note on AllMight:
  ~/.config/Claude/side-session-notes/local_7f2c32da-e47d-4b69-be99-8834fb7f659f/toya-r2/moveset-studio-gap.txt
  Done (2026-12-06): **Clone** under a projectile, or `--clone-prj <project> Pl247 ExtremeAction
  PrjToyaJetburn_L1 <NewName>`: a new Prj file copied from it plus a copy of the move's `弾` entry firing it; then
  edit its values. Export merges its `DB/dblist.txt` line into the dblist the game loads.
- [x] Clone a damage row under a new name (Aizawa rework, 2026-12-05)
  Wanted: Aizawa (Pl13) Q2 "Slam": rows `地上個性2(叩きつけ)` / `空中個性2(叩きつけ)` in Unique2/DamageParam.json,
  copies of `地上個性2(投げ)` with DamageType StrongBound, pitch -60, 30 damage. Lua applies them with
  `state.AddDamageToGrabTarget`, so no hitbox points at them.
  Missing: no way to add a row (see "Add and remove hitboxes and DB rows"). Proposed: `--clone <project> <file> <row> <new row>`,
  after which `--set` works on the new row's values.
  Stopgap: AJ-DeluxeEdition Aizawa/tools/add_rows.py on the export's build tree (branch aizawa-rework).
  Done (2026-12-06): `--add-row <project> <file> <row> <new row>`, then `--set` on the new row.
- [x] Add a key that an existing row lacks (Aizawa rework, 2026-12-05)
  Wanted: `属性.スーパーアーマー無効 = True` on Pl13 `地上個性2` (Unique2) and the ExUnique2 grab rows, so the grabs beat
  super armor. The Unique2 rows have no `属性` block at all; the ExUnique2 rows have `属性` without that key.
  Missing: `--set $P Character/Player/Pl13/Attack/Unique2/DamageParam.json '地上個性2.属性.スーパーアーマー無効' True`
  -> `Error: ... not found ... (dbedit only changes existing values)`. Proposed: `--set --add` (or a list of known
  optional keys per row type, taken from all vanilla rows) that creates the key/block.
  Stopgap: same add_rows.py.
  Done (2026-12-06): `--add-key <project> <file> <path> <value>` (creates the `属性` block if missing).
- [x] Edit DB rows that only exist in a mod (base a project on a mod's pak or tree) (AFO Chaos via Aj Deluxe, 2026-12-05)
  Wanted: AFO Chaos's Q3 finisher row `個性2追撃フィニッシュ` in Pl249/Attack/ExUnique1/DamageParam.json. That row is
  ported from Pl244 by AFOChaos/tools/build.py, and vanilla Pl249 doesn't have it.
  Missing: `--set` only knows vanilla rows. Proposed: a project base layered on a mod's loose pak or folder,
  e.g. `--base <zzz_*loose_P.pak | dir>`, so `--show`/`--set` see modded rows and export diffs against that base.
  Stopgap: edited build.py by hand (AJ-DeluxeEdition 1ac73fdd, branch afochaos-phase2).
  Done (2026-12-06): mods are the base by default. The app lays every installed loose pak that touches the fighter's
  attack DB/Lua over vanilla (game pak priority); `--show`/`--set` and the UI see modded rows; export names the pak
  `_N_P` to load after them. `--base <project> vanilla` (or untick **with mods**) goes back to vanilla.
- [x] Retime clip notifies (effects, sounds, face changes) (maintainer, 2026-12-05)
  Missing: they live in the AnimSequence. It needs the same retoc/uatool round trip as montages.
- [x] Remove clip notifies, or give a montage its own stripped clip copy (Alt AFO session, 2026-12-05)
  Wanted: Pl170's Q2 swing montage AM_AFO_sp121_AttackExtreme3_1 reuses AFO Rewind's clip
  Pl216/Animation/sa/sa041_AttackUnique3_1. That clip's own notifies (AN_PlayEffect_Niagara Beam on R_hand, swing02
  arcs x6 at jointroot, AN_PlayMojiEffect_Niagara SLAAAASH) fired in their montage, and several test launches went
  into stripping montage notifies before they found that out.
  Missing: a way to drop or disable a clip notify for one fighter. Since the clip is shared, that means writing a
  copy of the clip under the fighter's path and repointing the montage's AnimReference to it. A warning in --show
  when a montage's clip carries effect notifies would also have saved the hunt.
  Done: `--remove`/`--restore`, the Remove button and Delete key; export writes a per-montage clip copy and
  repoints the montage; `--show` notes clips that carry their own effect/sound notifies.
  Stopgap: AltAFO/tools/kit.py swing_seq() loads the clip with uatool, filters its Notifies by export, renames the
  package path to Pl170/Animation/sa/, and renames the montage's import to match (confirmed in game 2026-12-05: the clip
  copy + import rename approach works, so the export's method should too; Alt AFO will compare it on an instance).


- Done: the Training/sim dummy is drawn as its fighter's model (Pl01 by default; MS_VICTIM picks another), posed by the victim anim (dm* reactions, bind pose when none) at the sim position and facing. The green dots remain when the model cannot load. No in-app picker yet.
