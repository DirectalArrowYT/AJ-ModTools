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
  sim replayed against that fighter's AJBot recordings, held-out / fitted mean errors. Pl02 today (49 recordings):
  hit frame 1.5 / 1.1 f, reactions 47/49 / 78/84, dummy position 122 / 136 cm, attacker position 128 / 128 cm,
  advantage 0.3 / 2.4 f, projectile spawn 0.2 f. Every other fighter: no recordings (Pl169 all unmeasured).
  Plan (each step a box job: one headless game, gym St809, -j4 / 2 threads, AJBot read-only, own game killed after,
  box temp cleaned; refit with calib/reduce.py + fit.py; numbers only in the repo):
  1. Per-fighter data. calib/obs/<PlNN>.json per attacker (today one file, compiled in) read at runtime; rules.json
     per fighter; sim-check / parity / the dummy's reaction lookup keyed by the attacker. Recordings name both
     fighters. No game time.
  2. Dummy position on long chains (Pl02 chain 150: 594 cm mean, last hit f200 +22). Record chains at 110-170 cm with
     the hit index, plus single-hit runs per row with no follow-up (uncut knockback curves), open stage and at the
     wall. Then fit knockback from the row's values (DamagePower, KnockBackDistance/Time, pitch, GravityRate, combo
     index) instead of a curve per row, so an edited row moves the dummy too. Target: dummy position under 30 cm,
     hit frames within 1 f, held out. About 40 recordings, Pl02.
  3. Reactions that follow edits (the hot-load case: AdditionalFrame 55 -> 10 or Weak -> StrongBound must change the
     sim). Sweep a test row through Moveset Studio exports: DamageType each value, AdditionalFrame 0/10/30/55,
     DamagePower buckets, ground and air; fit hitstun / knockdown / launch per DamageType from those. Needs a test
     pak in the box game's mod folder (ask the user before installing it there). About 60 recordings.
  4. Every fighter. Run the suite (reach, chain, chain_guard, quirks, adv, tech, holdout) with each fighter attacking
     the Pl02 dummy: Pl169 first (the user's mod), then the Deluxe roster. About 50 recordings (~20 min) per
     fighter; the fitted model from 2-3 covers their rows, the recordings check it (held out).
  5. Movement layer for the Play tab: walk, dash, jump (arc, landing), guard (start/stop, guard stun), step, and the
     cancels into them (Dash/Jump/Guard in CancelParam). Record their speeds and timings per fighter, and check them
     against the fighter's movement DB values. Then a table-driven Idle/Walk/Dash/Jump/Guard state machine in the sim,
     played from the pad. About 30 recordings per fighter.
  6. Projectile flight: rec.py --prj already logs the tracks; fit acceleration and homing from the Prj values
     (加速性能, 水平/垂直ホーミング性能) over q1/q2 and other fighters' projectiles; drop the "held still" note.
  Each step adds held-out recordings and its own line to the parity check, and the Play tab line shows them.
  Order: 2, 3, 1+4 (Pl169), 5, 6.

- [ ] Clone port follow-ups (Deluxe clone port, 2026-12-16)
  Wanted: the rest of a Deluxe clone (Pl174) port in the app.
  Missing: new montages and anim table rows (montages.txt) are CLI only and don't show in the GUI or --list/--sim
  until exported and re-read from a layer; a `--lua-step` step that plays the same anim as the one before it shares
  its --list row; none of the clone exports below has been loaded in the game yet.

## Done

- [x] Say when clone fallback is off (Deluxe clone port, 2026-12-16) (branch studio-airsim)
  Wanted: a Deluxe clone (Pl174) read from an MS_LAYER that had no HeroGame/DeluxeEdition/clones.txt.
  Missing: every clone fallback dropped silently (--list lost anim entries, move names and inputs; --sim said
  "Initial not in the cache"), which looked like a pak-duplicate bug.
  Done: a fighter with no Initial script or attack DB of its own, and no clones.txt beside the layer or the game's
  Paks, prints "<Pl> has no <what> of its own and no clones.txt was found at <dirs>: clone fallback is off"
  (also on a failed attack DB export).

- [x] Air moves vs the air dummy never hit (Deluxe clone port, 2026-12-16) (branch studio-airsim)
  Wanted: `--sim Pl174 Melee --air --dummy air` to land Melee_Air_1 (s4: R_hand r50 + COG r50), as it does in game.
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
  Wanted: port a Deluxe clone (Pl174, a clone of Pl20) on AllMight with `MS_LAYER` = vanilla + zzz_Deluxe_P + the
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

