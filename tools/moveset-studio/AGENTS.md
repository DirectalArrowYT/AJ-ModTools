# Moveset Studio for agents (headless)

Moveset Studio is the main AJ-ModTools tool. Use it for moveset work instead of hand-editing DB JSON or
running dbedit/pakbuild yourself. When it can't do something you need, **add it to
[FEATURE_REQUESTS.md](FEATURE_REQUESTS.md)**. Finding those gaps is half the point of using it.

Everything below runs without a window. Changes land in a project folder (`edits.txt` + `timing.txt`), the
same files the app opens, so the user can open your project in the GUI and see every change.

## Setup (once per machine)

```bash
cd AJ-ModTools/tools/moveset-studio/app
cargo build --release                      # binary: target/release/moveset-studio
../uatool/build.sh                         # only for timing/effect edits: tools/bin/uatool (needs .NET 10 SDK)
cargo install --locked --git https://github.com/trumank/retoc retoc_cli --root ../..   # timing/effect edits: tools/bin/retoc
                                           # (--locked: without it a newer jmap breaks the build)
                                           # elsewhere: set RETOC and UATOOL to the binaries
export FMCLI=/path/to/fmcli                # FModel's headless CLI; its games.json gives the AES key and Paks path
export MS_CACHE=/somewhere/with/space      # export cache (Linux desktop: under /mnt/OneForAll/tmp, never /tmp)
```

On Linux, fmcli runs under a 6 GB memory cap by itself. The first `--list` of a fighter exports its DB, Lua, anim
table and mesh into the cache, which takes a minute. After that, commands take about a second.

### On AllMight (the box)

Notes from 2026-12-16 (a Deluxe clone port ran with these):

```bash
cd /mnt/ssd/Git/AJ-ModTools/tools/moveset-studio/app      # or your own clone
CARGO_TARGET_DIR=/mnt/ssd/tmp/moveset-target cargo build --release -j4   # box memory limits: keep -j4
export FMCLI=/mnt/ssd/tmp/fmcli-build/out/fmcli           # plain fmcli: fmcli-box appends --dir <vanilla paks>,
                                                          # which overrides MS_LAYER / MS_PAKS
export MS_LAYER=/mnt/ssd/tmp/<your-layer>/HeroGame/Content/Paks   # vanilla paks + the mods you build on (flat)
export MS_CACHE=/mnt/ssd/tmp/<your-cache>                 # never /tmp
export RETOC=/mnt/ssd/tmp/stages/se/bin/retoc
export UATOOL=/mnt/ssd/tmp/stages/se/bin/uatool/uatool
```

- Leave the shared `games.json` alone; the AES key comes from the one beside fmcli. For vanilla only, point
  `MS_PAKS` at `/mnt/ssd/tmp/aj-vanilla-paks` (hardlinks of the 6 vanilla paks) instead of `MS_LAYER`.
- A layer is a folder of paks: vanilla `HeroGame-Windows*`/`global` plus top-level `zzz_*_P` mods (`.pak` plus
  `.utoc/.ucas`), and `HeroGame/DeluxeEdition/clones.txt` beside `Content/` for Deluxe clones. The game's load order
  applies (`_P` = 100, `_N_P` = 100(N+1)); exports are numbered after every mod holding what they change.
- Deluxe clones: with no DB, CommandList or Lua of their own, the app reads the base fighter's (as ajclone does).
  Edits to a borrowed DB file land at the clone's path, and --export adds its dblist line (ajclone only reads a
  clone's own file when the dblist lists it).
- Clone work: `--lua`, `--lua-step`, `--new-montage` and `--anim-row` (see the loop below and `--help`).

## The loop

```bash
MS=target/release/moveset-studio
P=~/MovesetProjects/BakugoJab              # a project = a folder; created on first write

$MS --list Pl02                            # attacks, and per attack: anim index, anim key, DB step, montage
$MS --show Pl02 Melee 1 $P                 # that move: notifies with #index and frames, then every hitbox
                                           # and damage value as `<file> <path> = <value>` (project edits applied)
$MS --set  $P Character/Player/Pl02/Attack/Melee/AttackParam.json 'Melee_Ground_1.コリジョン[0].半径' 60
$MS --time $P Pl02 Melee 1 '#1' f5 f10     # notify #1 (ANS_AttackMelee) open frames 5-10; seconds work too
$MS --remove $P Pl02 Melee 1 at001_Attack1_1:3   # drop a clip's effect from this move only (--restore undoes)
$MS --trim $P Pl02 Melee 2 f6 f47          # cut the anim to f6-f47 of the untrimmed move (- for start/end; off undoes);
                                           # --show/--time then use the trimmed move's frames
$MS --notify-classes Cancel                # notify classes you can add (from every cached fighter), with params
$MS --add-notify $P Pl02 Melee 0 ANS_AttackCancelFlag f5 f15 'CancelParam[0].Command=Dash' \
     'CancelParam[0].CancelPattern=HitCancel' 'CancelParam[1].Command=Unique1'   # new cancel window (+1)
$MS --add-notify $P Pl02 Melee 0 AN_PlayEffect_Niagara f6 - NiagaraTemplate=/Game/Effect/Pl02/Effect/NS_x  # instant
$MS --add-notify $P Pl02 Melee 0 at000_Attack1_0:1 f10 - SoundName=SeBattle_Footstep   # copy a clip's notify
$MS --add-notify $P Pl02 Melee 0 '#1' f13 -    # copy this move's notify #1; then --time/--remove/--notify-set '+N'
$MS --notify-set $P Pl02 Melee 0 +1 'CancelParam[0].CancelPattern' NotBlockedCancel
$MS --lua $P Pl02 Melee                     # copy the Lua the game runs into $P/lua/ (hand-edit; --export packs it)
$MS --lua-step $P Pl02 Melee ground --anim EPl02AnimId::at004_x   # new Melee_Ground_N+1, chained from N
$MS --new-montage $P AM_sa015_New /Game/Character/Player/Pl02/Animation/AM_at003_Attack1_3 at002_Attack1_2
$MS --anim-row $P Pl02 sa015_AttackUnique3Air_2 AM_sa015_New   # point an anim table key at it (montages.txt)
$MS --changes $P                           # everything the project changes
$MS --export $P                            # -> $P/out/zzz_<Name>loose_P.pak (DB) and zzz_<Name>_P.utoc/.ucas/.pak (montages)
$MS --revert $P all                        # or: <file> <path>   or: time <montage> <notify#>   or: add <N>

# new things (adds.txt), then --set their values like any other
$MS --clone-prj $P Pl247 ExtremeAction PrjToyaJetburn_L1 PrjToyaBig   # new Prj file + a 弾 entry firing it
$MS --add-row  $P Character/Player/Pl13/Attack/Unique2/DamageParam.json '地上個性2(投げ)' '地上個性2(叩きつけ)'
$MS --add-key  $P Character/Player/Pl13/Attack/Unique2/DamageParam.json '地上個性2.属性.スーパーアーマー無効' True
$MS --add-item $P <file> 'Melee_Ground_1.コリジョン[0]'          # a new hitbox: copy of [0] at the end of the list
$MS --add-file $P <file> <new file>                              # any DB file copied under a new path
$MS --keys     $P <file> '地上個性2.属性'                           # keys that object lacks that other rows/fighters have
# removes (adds.txt "drop" lines; --revert $P add <N> undoes): each warns about hitboxes, DB values and Lua naming it
$MS --remove-row  $P Character/Player/Pl02/Attack/Melee/DamageParam.json '地上格闘4(フィニッシュ)'
$MS --remove-item $P Character/Player/Pl02/Attack/Melee/AttackParam.json 'Melee_Ground_5.コリジョン[1]'   # a hitbox
$MS --remove-key  $P <file> <path>
$MS --remove-file $P Character/Player/Pl02/Projectile/PrjAwakingMissile.json   # export drops its dblist line
```

### Training stage run (`--sim`)

```bash
$MS --sim Pl02 Melee --frames 240               # run the move's Lua like the game: one line per 60 fps frame
$MS --sim Pl02 Melee --air --no-press           # air version, button pressed once (no combo follow-ups)
$MS --sim Pl02 Unique1 --hold 30 --hit --dist 500 --project $P   # held 30f, hit checks say yes, target 5 m, edits applied
$MS --sim Pl02 Melee --dummy stand --dist 150 --press $(seq -s, 1 6 240)   # vs the calibrated dummy (stand|air|guard)
$MS --sim Pl02 Melee --dummy guard --tech       # guarding dummy; --tech = dummy mashes jump while hit
$MS --sim-check Pl02                            # replay the AJBot recordings (calib/obs), error per mechanic
$MS --sim Pl02 "react:Melee/地上格闘2"            # the dummy's reaction to a DamageParam row, through the game's damage Lua
$MS --react-check Pl02                          # every recorded reaction vs the same hit through the damage Lua
```

- `--dummy stand|air|guard` puts the calibrated dummy at `--dist` and replaces `--hit` / `--block`: hits come from the
  hit test, and the dummy's act and position show on each line. The game has no crouch. Rules come from
  `calib/tables/rules.json` (DESIGN.md 9d phase 2), and anything it lacks is printed as "unmeasured". A hit with
  no recorded reaction (any fighter but Pl02, or rows Pl02's recordings miss) runs the game's own reaction: Common
  `Battle/Damage/ActionDamage*.lua` (`BeginDamage_<DamageType>`) as a `damage:` sim run of the dummy's fighter, with
  the damage.* natives read from the exe (calib/HIT_RULES.md: impact, gravity x GravityRate, additional time,
  return-to-normal = the dummy's free frame); its path, anims and free frame become the dummy's reaction (cached per
  fighter and row). In those runs the exe's native triggers are reproduced: `--tech` recovers (Recover /
  DownRecover once the script accepts it, unless the row forbids it), `--wall` bounces a blown-off dummy
  (WallBound, rows with 壁バウンド有効), and the scripts' invincibility (knocked down, getting up, teching) lets hits
  pass through. A blocked hit runs the Guard action's guard success (ActionGuard.lua: knockback over
  KnockBackTime, guard stun = KnockBackTime). Ours (flagged): the pitched damage direction, power > 1 scaling, the
  wall-bounce rate (0.2), the reaction root motion x0.6 and the guard knockback x0.45 (all fitted on Pl02's
  recordings), the anim picks, the picker's other situations, AirGuard (strong hits lifting a guarding dummy).
  `--sim <PlNN> "react:<attack>/<row>" [--block] [--tech] [--wall cm]` prints one reaction with its free frame and
  invincible frames. Play tests: `MS_AUTOSHOT_DUMMY="<cm>[,<wall cm>][,guard|air][,tech]"`.
  `--wall cm` puts a stage wall that far ahead: the dummy stops there and holds the attacker back.
  `--sim-check` prints the in-sample error (the recordings the table was fitted on) and, separately, the held-out
  error (recordings labelled ` ho`, which `fit.py` skips). Each recording gets its wall from the measured St809 bounds.
  Projectiles get their own lines: spawn frame error, place error (from the attacker at spawn: along, side, z), life
  (frames alive against the recorded track) and missed/extra counts. Flight is unmeasured: projectiles that would
  fly are held still and flagged (DESIGN.md 9d phase 3).
  With `--dummy`, a `frame data:` line follows the frames: startup, active, recovery, advantage (on hit, or on block
  for `--dummy guard`) and damage after scaling. Yellow notes / "unmeasured" mark what has no rule (knockdowns,
  reactions with no recording). The GUI shows the same as a **Frame data** strip above the sim timeline, with both
  advantages. `--sim-check` replays the `adv ...` recordings and prints attacker free, dummy free and advantage
  errors (DESIGN.md 9d phase 4).

- **Play** tab (GUI, third timeline tab): the training stage played live, pad first (gilrs) or keyboard. Pad: X
  Attack, Y Quirk 1, B Quirk 2, RB/RT Guard, A jump, LB dash (the game's default binding),
  stick up = Up, stick/d-pad left-right move; keyboard J/K/L, Shift, W, A/D, Space jump, I dash. RB + X/Y/B =
  Unblockable / Counter attack / Plus Ultra, stick + Y/B = Quirk 3/4 (research/commands-and-attacks.md).
  One session: the dummy carries from move to move (reaction, hit stop, combo scaling; a hit after its measured free
  frame starts a new combo); it reacts through the game's damage Lua where there's no recording (see `--dummy`). Moves run the Lua sim in real time (60 fps); presses of the move's button feed its
  combo; another move's press cancels into it inside an open AttackCancelFlag window naming it, or a cancel the
  move's Lua opened (action.SetHitAttackCancel("CF_Unique1") ...), when the hits allow its pattern. Movement runs
  the game's Common Lua actions (Run, RunEnd, DashBegin/Dash/DashEnd, JumpBegin/Rise/Top/Fall, Land, Guard) with
  the fighter's ActionParam speeds: the script's own SetFinishAndShiftAction chains them. Inputs follow the exe's
  dispatcher (calib/HIT_RULES.md "Movement input"): Guard > Dash > Jump > Run (stick) > RunEnd (stick off), only
  where the action allows the shift; Dash stops on release only after ダッシュ.最短時間 and opens DashJump / Guard at
  its ActionParam times; touchdown calls the action's OnTouchGround Lua (JumpFall -> Land); Land takes no input
  until its ReturnToNormal; JumpRise ends early on releasing jump once its Lua opens JumpTop; DashEnd allows Run once
  its Lua opens it. Each action's default open shifts come from the exe (play.rs default_open, HIT_RULES.md), and a
  move button interrupts movement only where Attack is open (not JumpBegin, not Land before its ReturnToNormal).
  In the air: guard -> AirGuard, dash -> AirChaseBegin, jump -> AirJumpBegin, counted per airtime from ActionParam
  (ours: the counts' keys and their reset on landing). A run ending in the air with nothing next falls (JumpFall,
  ours). Dodge: a right-stick flick (keys: Left/Right arrow; script O/P), Dodge / AirDodge where open, along the
  flick's x (straight up/down taken as away, ours); FastFall: jump double-tapped in the air (15-frame window, ours).
  Dodge's gauge cost and penalty aren't modelled. Each run is a fresh Lua state: the previous
  action's OnBeginFunction and End run first, and the body (height, speeds, direction) carries over. Panel edits
  apply on the next move. A parity line on the tab (`$MS --parity <PlNN>`) gives the sim's error against that
  fighter's AJBot recordings (held out / fitted), or says there are none. `$MS --sim <PlNN> action:<X>[|<prev>]`
  runs one movement action headless.
  Tests: `MS_AUTOSHOT_PLAY="J@10-12,WJ@40-42"` (keys J K L W S(hift) A D, U jump, I dash, session frames),
  `MS_AUTOSHOT_PLAY_END=<frame>` (prints each run, its end, the body and the carried dummy).
- Enum-like DB values (DamageType, DamageKind, ヒットエフェクト種類, ...) are dropdowns of every value the cached
  fighters' DBs use (most used first, with a hint where the reaction is known), plus a field to type any other value.
  `$MS --choices [<key>]` lists them.
- Inputs: `--air`, `--no-press` (pressed once) or `--press 1,12,20` (pressed on those frames; default: mashed every
  frame), `--hold N` (button held N frames), `--hit` / `--block` (what the script's hit checks answer when there is
  no `--dummy`), `--rising`, `--dist cm` (opponent straight ahead, static; default 200), `--frames N` (cap, default 600).
- Each line: frame, montage, montage frame (the same numbering as `--show`), montage time, play rate, DB step and
  AttackParam row, HIT when an attack window overlaps that frame, position (forward/up, cm), open notify windows,
  then events (montage changes, step changes, cancels set by the script, projectile spawns, notifies) and the count of
  stub calls. After the frames: the montages with their sim frames, the hit windows per montage, and the natives
  table. Each native is tagged `db` (reads the DB), `model` (the game's rule, written from the Lua/decomp),
  `approx` (a stand-in, not measured) or `stub` (unknown: returns a neutral value). Read stub and approx results as
  "not known", never as what the game does. Lua prints and errors go to stderr.
- The scripts (`Script/Character/Player/<Pl>`, the shared `Common` actions, `Script/Common`) are exported into the
  cache on first use. The modded Attack Lua (the mod's copy, else the clone base's) is used first.
- The GUI has the same run: the timeline's **Training stage** tab (inputs, Play/Pause, frame step, scrub, lanes per
  game frame, the natives table). `MS_AUTOSHOT_SIM=<frame>` with `MS_AUTOSHOT` screenshots that sim frame.
  The **Projectiles** row shows each live projectile (orange: collision on, brown: lingering, red: a hit), and the
  viewport draws their spheres. `MS_AUTOSHOT_DUMMY=<cm>[,<wall cm>]` puts a standing dummy (and a wall) in an autoshot.

- Copy `<file>` and `<path>` from `--show` output. Quote paths, since they contain Japanese and `[ ]`.
- `--set` checks the path exists and the type matches, and puts the vanilla value in the project. Setting a value
  back to vanilla removes the edit.
- Frames are game frames as the timeline shows them: one-based, 60 fps, after `ANS_AnimSpeed`. For an instant
  notify, give the same start and end.
- Notify ids: `#N` is a montage notify, `<clip>:N` one that lives in the animation clip (effects, sounds, faces).
  Both can be retimed or removed. A clip edit goes into a copy of the clip that only this montage plays, so a clip
  shared with other moves or fighters is left alone. `--show` notes when a clip carries its own effect/sound
  notifies: those fire in every montage that plays the clip, so check them before hunting in the montage.
- Adds (`--clone-prj`, `--add-*`) are applied, in order, to a copy of the fighter's DB before the edits, so a new
  row's or file's values are edited with `--set` against the copied values. `--changes` numbers them; `--revert $P
  add <N>` drops one with the edits made on what it created. New DB files get their `DB/dblist.txt` line on export:
  the pak carries the dblist the game would load (the highest-priority mod's, else the game's) with the new lines
  merged in, so re-export if that mod changes its dblist.
- Removes are adds too (`drop` lines), applied in the same order. Removing a list entry renumbers the edits on the
  entries after it (and back on revert); edits on what was removed go with it. A removed file leaves the dblist the
  pak carries, so the game stops loading it. A removed row or file that a hitbox, another DB value or the fighter's
  Lua still names is reported (CLI: `warning:` lines; GUI: yellow lines under it in **Changes**): fix those or the
  game may read a missing row.
- GUI (right panel, **Full**): each hitbox has **Duplicate** / **Remove** / **+ key**; each damage row **Clone row**
  (new name) / **Remove row** / **+ key**; each projectile **Clone** / **Remove file**. **+ key** lists the keys the
  same place has in other rows and fighters, with an example value. **Steps (ActionAttackParam /
  CustomizeAttackParam)** edits every step value (tracking 追従, turning 旋回, inertia 慣性, 弾 entries...), with the
  same buttons on each step and list entry, and shows each step's links (its AttackParam row and the anims that play
  it). The training stage reruns on each edit. Every add and remove is a line in **Changes** with a revert button.
  Tests: `MS_AUTOSHOT_DO="<adds.txt line>|..."` (tabs as `\t`) feeds adds through the panel's path,
  `MS_AUTOSHOT_FULL=1`, `MS_OPEN_STEPS=1`, `MS_WINDOW_SIZE=1500x1400`.
- Deluxe clones (`DeluxeEdition/clones.txt`): Lua the clone doesn't ship, and its model, come from the base fighter,
  as ajclone does in game. Anims the Lua names that the fighter's anim table lacks are listed with why: `dm*` keys
  are the grabbed opponent's reactions; others (e.g. `AttackGuardCancel`) the game resolves natively, no preview.
- Export checks every DB change against vanilla, reads the pak back, converts the montage container back and
  compares every value. A non-zero exit code means it failed; the message says why.

### Added notifies (`notifies.txt`)

- A new notify is a copy of a donor: a class name picks the simplest one of that class (this fighter's first),
  `#N` this move's notify, `<anim>:N` any montage or clip's notify. Params are the donor's values with yours on top
  (`A.B[0].C=v`; enums take the short name; an index one past the end adds a list entry). A sound's NotifyName
  follows its SoundName. Struct/vector values need a field path (`Offset.X=10`).
- GUI: the timeline's **+ Notify** menu adds at the playhead (cancel window, hit window, effect, sound, other
  classes). Added notifies show in green "added by this project" with **Duplicate**/**Remove**, drag-retime like any
  notify, and a value editor (enum combos, "+ entry", back to the donor's values). Ctrl+D duplicates the selected
  notify. The training stage and the right panel's "Cancels into" read added cancel windows.
- Export appends an export + Notifies entry to the montage (class/template/asset imports copied over) and reads the
  container back. Tests: `MS_AUTOSHOT_ADD="<class>|..."`, `MS_AUTOSHOT_NOTIFY=+N` selects added notify N.

### Effects

```bash
export MS_LAYER=/path/to/game/HeroGame/Content/Paks   # optional: read the game as installed: its Paks folder's
                                           # ~mods/~deluxe_mods are hardlinked with vanilla into <cache>/paks-installed
                                           # (the game folder is only read; the cache must be on the game's drive).
                                           # Or a flat folder (vanilla + a mod's paks). Caches are kept per layer, and
                                           # the fighter list names the fighters mods add (from retoc list).
$MS --fx-show /Game/Effect/AFOQ2/Effect/NS_ef_AFO_Q2swing_purple_arc   # what can be edited, with base values
$MS --fx-set $P <system> mesh Slash02 0 0 = 0 0 0                 # hide an emitter's mesh (or scale it)
$MS --fx-set $P <system> color Slash01_4.SpawnScript.NiagaraDataInterfaceColorCurve_0 = 150 1 1 1 1 1
                                           # hue (degrees), saturation x, value x, tint r g b; give every copy
                                           # (spawn and update scripts each hold one) the same edit, as the GUI does
$MS --fx-set $P <system> literal Slash01_4.SpawnScript 17 = 3.5   # a float the compiled script uses
$MS --fx-set $P <system> mi <material instance> "Base Color" = 0.1 0.6 0.9 1
```

- `$MS --fx <system> [--assets] [--sim N]` describes a Niagara or Cascade (`P_ef_*`) system: emitters, what isn't
  simulated, materials, particle counts per frame. Both play in the viewport (DESIGN.md 9i); Cascade systems aren't
  editable yet.
- Edits go in `effects.txt` and show in the GUI viewport. `--export` patches the system's cooked bytes in place (a
  Niagara system is never re-saved through UAssetAPI) and checks the container reads back byte for byte.
- An edit to a system changes it for every move that plays it. To change one move only, copy it first:
  ```bash
  $MS --fx-copy $P <system> <montage>            # prints the copy's path, e.g. /Game/M2kwxd/Pl216/Effect/NS_x
  $MS --fx-copy $P <system> <montage> <clip>     # again for a clip notify of the same move (same copy)
  $MS --fx-set $P <copy path> color ...          # edits to the copy change only that move
  ```
  `--show` lists the move's effect notifies; a move can play one effect from both its montage and its clip (Rewind's
  ExUnique1 sweep does), so copy it for each. The GUI's "Copy for this move" does all of the move's notifies at once.
  A copy's path is the source's with its first folder replaced by a same-length tag (the cooked bytes are renamed in
  place). Material instance edits on a copy go into a copy of the instance.

## Rules

- The tool never writes to the game folder. Installing the `zzz_*` files into `Paks/~mods` is the dev-install
  coordinator's job (on the Linux desktop, the coordinator session), and only while AJ is closed.
- Game files and exported paks stay off GitHub and public places. Projects belong outside the repo.
- Only builds of `main` go into `tools/bin/moveset-studio` (`.exe` on Windows), the copy the user launches.
  Run a branch build from its own target dir (`target/release/moveset-studio`, or your `CARGO_TARGET_DIR`),
  never copy it over the installed one. Otherwise the user runs unmerged work without knowing it.
- Don't bypass the tool for something it covers. If it's missing something, add a request; a stopgap by hand is
  fine as long as the request is filed.
