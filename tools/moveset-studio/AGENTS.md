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

Nothing is built there yet. Notes from 2026-12-05:

```bash
cd /mnt/ssd/Git/AJ-ModTools/tools/moveset-studio/app      # or your own clone
CARGO_TARGET_DIR=/mnt/ssd/tmp/moveset-target cargo build --release -j4   # box memory limits: keep -j4
export FMCLI=/mnt/ssd/tmp/fmcli-build/out/fmcli-box     # wrapper: adds --dir <vanilla paks> for "aj"
export MS_PAKS=/mnt/ssd/tmp/aj-vanilla-paks              # hardlinks of the 6 vanilla paks, no mods
export MS_CACHE=/mnt/ssd/tmp/moveset-cache                # never /tmp
```

- Leave the shared `games.json` alone: its `aj` entry points at the desktop's path. `fmcli-box` (Aj Deluxe,
  2026-12-05) passes `--dir /mnt/ssd/tmp/aj-vanilla-paks` instead, and the AES key still comes from the
  `games.json` beside it. Both reads and exports then see vanilla only. A full import and export with these
  variables hasn't been run yet; if one fails, file it.
- Timing and clip exports also need retoc and uatool (setup above), put in `AJ-ModTools/tools/bin`.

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
$MS --changes $P                           # everything the project changes
$MS --export $P                            # -> $P/out/zzz_<Name>loose_P.pak (DB) and zzz_<Name>_P.utoc/.ucas/.pak (montages)
$MS --revert $P all                        # or: <file> <path>   or: time <montage> <notify#>
```

- Copy `<file>` and `<path>` from `--show` output. Quote paths, since they contain Japanese and `[ ]`.
- `--set` checks the path exists and the type matches, and puts the vanilla value in the project. Setting a value
  back to vanilla removes the edit.
- Frames are game frames as the timeline shows them: one-based, 60 fps, after `ANS_AnimSpeed`. For an instant
  notify, give the same start and end.
- Notify ids: `#N` is a montage notify, `<clip>:N` one that lives in the animation clip (effects, sounds, faces).
  Both can be retimed or removed. A clip edit goes into a copy of the clip that only this montage plays, so a clip
  shared with other moves or fighters is left alone. `--show` notes when a clip carries its own effect/sound
  notifies: those fire in every montage that plays the clip, so check them before hunting in the montage.
- Export checks every DB change against vanilla, reads the pak back, converts the montage container back and
  compares every value. A non-zero exit code means it failed; the message says why.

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
- Don't bypass the tool for something it covers. If it's missing something, add a request; a stopgap by hand is
  fine as long as the request is filed.
