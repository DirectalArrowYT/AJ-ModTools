# Moveset Studio (app)

Open a fighter, pick a move, scrub its timeline, and watch the model animate with hit windows and hitboxes.
Edit hitboxes, damage values and notify timing (hit and cancel windows) with a live preview, then export a mod pak. This is the main tool of AJ-ModTools:
the intended workflow is this app plus Blender (see `../DESIGN.md`).

Everything is read from **your own game** through `fmcli` (FModel's headless CLI) into a local cache.
Nothing is written to the game folder, and no game files are in this repo.

## Build and run

```bash
cargo build --release
FMCLI=/path/to/fmcli ./target/release/moveset-studio Pl02
```

| Env var | Meaning |
|---|---|
| `FMCLI` | path to fmcli (can also be typed in the top bar) |
| `MS_CACHE` | export cache (default: your user cache dir, `moveset-studio/`) |
| `MS_PROJECT` | project folder to open at start (default `Documents/MovesetStudio/MyMoveset`) |
| `MS_TOOLS` | the AJ-ModTools `tools/` folder, if the app cannot find it (export uses `dbedit` and `pakbuild`) |
| `RETOC`, `UATOOL` | retoc and uatool, for timing edits (default: a release build's built-in uatool, then `AJ-ModTools/tools/bin`, then `PATH`; a set `UATOOL` wins over the built-in one) |
| `MS_AES` | AJ's AES key (required; normally saved from Settings > Setup) |
| `MS_GAME`, `MS_PAKS` | the game folder (holding HeroGame), or its `Paks` folder directly. Studio hands fmcli the folder, key and version (`fmcli custom --dir --aes --ver`): no `games.json` is needed |
| `MS_OODLE` | the Oodle library (default: next to fmcli, next to Studio, then Studio's tool folder) |
| `MS_UPDATE_CHECK` | `1`: check GitHub for a newer release at start (off by default; Settings > Updates) |
| `MS_CJK_FONT` | a font with Japanese glyphs, if none of the usual system ones are found (the DB is in Japanese) |

On Linux fmcli runs under `systemd-run --user --scope -p MemoryMax=6G` when available.
The first Open of a fighter takes a few fmcli runs; moves load lazily (montage, clip notifies, `.ueanim`).

### Setup and updates (Settings)

**Settings > Setup** lists what Studio needs (fmcli, retoc, uatool, the Oodle library, the game folder, the AES
key), whether each is found and where, with Browse, Re-check and, per item, Download (only from a source in
`setup-sources.txt` with its sha256 and licence: retoc's upstream release, and the OodleUE build of Oodle that
FModel itself downloads, and fmcli from our FModel fork's release), uatool built into release builds (else its Download: the self-contained build
in the latest Moveset Studio release, checked against its SHA256SUMS), "Copy from my game install" (Oodle) and "Find in Steam"
(the game). Found paths and the AES key go in `~/.config/moveset-studio/settings.txt` (on Windows
`%APPDATA%\moveset-studio\settings.txt`), and into the launcher's `env` file when that sets the same name. Downloads
unpack into the `tools` folder beside it. The key is never shown or logged.
A first run (no settings file) with something missing opens Settings on this page.

**Settings > Updates** checks the latest release of github.com/DirectalArrowYT/AJ-ModTools (no login), shows its
notes and this platform's download, and on your click downloads it, checks it against the release's `SHA256SUMS`
and replaces the exe (the old one is kept as `moveset-studio.old` / `moveset-studio.exe.old`); restart afterwards.
A source build (in a git checkout or cargo target, like `tools/bin`) is updated with git pull instead.

### App menu (Linux)

`./install-desktop.sh` builds a release binary into `AJ-ModTools/tools/bin/` (with retoc and uatool copied next to
it when they're on `PATH`) and adds **Moveset Studio** to the app menu. Machine paths (`FMCLI`, `MS_CACHE`,
optional `MS_PROJECT`) go in `~/.config/moveset-studio/env`, written on the first install from your current
environment. Re-run it after pulling to update.

## Using it

- Top left: the fighter list: the game's selectable roster (fighters with a command list, plus the Deluxe Edition
  clones from `DeluxeEdition/clones.txt`), named from the game's own text. Click it, type part of a name or Pl number,
  pick one (or press Enter on a single match, or on an unlisted `Pl123`). Fighters a mod changes are marked
  `· modded`. A Deluxe clone uses its base fighter's model and every Lua script it doesn't ship itself, as the game
  does (ajclone).
- **with mods** (top bar, on by default, saved in the project): you edit what the game runs. Every legacy pak in the
  game's `Paks` folders (`~mods`, `~deluxe_mods`, ...) that carries the fighter's attack DB or Lua is laid over the
  vanilla files, in the game's pak priority (`_P`, then `_N_P` by N, then by name), so rows and values that only
  exist in a mod can be edited too. Mod IoStore containers (`.utoc`/`.ucas`) are read the same way for the anim
  table and montages: a mod that remaps an anim id to a montage of its own, or replaces one, shows its montage,
  timing, notifies and cancels (each container is indexed once with fmcli and cached under `<cache>/_iostore/`). The top bar
  names the mods in use. Untick it to edit the vanilla game. Your own exports (`zzz_<Name>loose*`, `zzz_<Name>[_N]_P`)
  are never read as mods.
- Left: the moves under their in-game names (Jab combo, Quirk 1 · *move name*, Counter attack, Plus Ultra…), hover
  for the input. Anims come from the move's Lua, including ids built in local helpers (`ANIM .. "name"`, ids in
  constants, `EBattleAnimId::`), as mods often write them. Each move's anims are grouped into steps (Jab 1/2/3, Ground/Air, Hit N); the small buttons pick a
  part of a step. The blue `→ Dash, Quirk 2` after a step is what it can cancel into (from `ANS_AttackCancelFlag`).
- Bottom: the timeline. By default it shows named lanes (Hit window, Cancel window, Combo link, Speed change,
  Effects, Sounds, Face) and hides engine bookkeeping; tick **Advanced** for one row per raw notify, with the clips'
  own notifies in green. Frame numbers are game frames at 60 fps after `ANS_AnimSpeed`. Click to scrub, click a
  notify to inspect it.
- Names and values show in English (from `locale/`); hover one for the Japanese the game uses.
- Centre: the fighter in its default costume, textured (diffuse textures from your game, plain two-tone light; the
  costume's colour slots come from its first colour variant, e.g. `Pl02_101`, and damage-only pieces are hidden).
  Drag to orbit, right/middle drag to raise the camera, scroll to zoom. Hitboxes are solid red while
  `ANS_AttackMelee` is open, faint otherwise. With **effects** ticked, each effect shows as a cyan marker with its
  name at its socket and offset while it plays (the particles themselves aren't simulated).
- Posing follows the game: `_EX` helper bones (elbow, knee, wrist, shoulder, hip) are driven from their joint the
  way the game does at runtime (same rules as the PSK/PSA Blender addon's rig builder), and bones a clip only keys
  once (face, helpers) keep this mesh's own bind length, so faces don't distort on clips made for another skeleton.
- Right: **Quick** (default) shows what you usually change, in plain words: the hit and cancel windows in frames
  (with what the cancel leads to), each hitbox's size, bone and offset, and the damage row's main values. **Full**
  shows every DB value, the raw notify JSON and the Lua plan, plus the move's other damage rows (ones the Lua applies
  by name, with no hitbox pointing at them).
- **Projectiles this move fires** (Quick, collapsed; also in Full): every `Projectile/Prj*.json` the move's
  ActionAttackParam names under `弾`, with all values editable (size `スケール`, hitbox `コリジョン` radius, lifetime
  `寿命`, speed...), including projectile files only a mod has.
- Anims a move's Lua names that the fighter's anim table lacks are greyed, with why on hover: `dm*` keys are the
  grabbed opponent's reactions, others the game resolves natively (no preview).
- A move whose Lua the app can't read (no animations found) is listed with a **Values (no animation)** entry: all its
  damage rows, editable, without timeline or preview. A fighter with no model of its own and no clone base still opens,
  without the 3D view.

## Editing and export

- Every hitbox field (socket, radius, offset, shape, damage row) and every damage-row value is editable in the right
  panel. Changed values turn yellow; the round arrow puts one back to vanilla. The viewport shows the change at once.
- Changes are saved as you go to `<project>/edits.txt`, in [dbedit](../../dbedit/) format, so you can read and
  diff it. The Changes list at the bottom of the right panel shows them all, each with a revert button.
- **Export pak** runs dbedit (which checks each change against your vanilla export and stops on any mismatch) and
  then [pakbuild](../../pakbuild/), and reads the pak back. Output: `<project>/out/zzz_<Name>loose_P.pak` + `.sig`,
  with the dbedit change list next to it. Copy both into `~mods` yourself; the app never writes to the game.
  When the edited fighters are modded (and **with mods** is on), the pak holds the modded files with your edits and
  is named `zzz_<Name>loose_<N>_P.pak`, with N picked to load after those mods; the mods themselves stay as they are.
  If a mod changes later, export stops on any edit whose old value no longer matches.
- **New things**: **Clone** under a projectile (in **Projectiles this move fires**) makes a new `Prj*.json`, a copy,
  and a copy of the move's `弾` entry that fires it, so the move fires both; edit the copy's values as usual. From
  the command line, `--add-row` (a damage or attack row under a new name), `--add-item` (a copy of a list entry,
  e.g. a hitbox `コリジョン[N]`), `--add-key` (a key a row lacks) and `--add-file` do the rest. They're saved in
  `<project>/adds.txt` and applied in order to a copy of the fighter's DB (`<project>/stage/`) before the edits,
  so the new values are edited and checked like any other. They're in the Changes list; reverting one drops the
  edits on what it made. New files need a `DB/dblist.txt` line: export puts the dblist the game would load (the
  highest-priority mod's, else the game's) in the pak with the new lines merged in.
- Needs Python 3 for now (dbedit and pakbuild are Python). `moveset-studio --export <project>` does the same without a window.

### Timing (hit windows, cancel windows, effects, sounds, any notify)

- On the timeline, drag a montage notify to move it, or drag its left or right edge to change when it opens or
  closes. It snaps to game frames (hold Alt to place it freely). The selected notify also has start/length number
  fields in the right panel. Edited notifies get a yellow outline with the vanilla position in grey, and the
  viewport's hit window follows at once.
- **Remove** (button, or the Delete key) drops the selected notify from this move; it stays on the timeline struck
  through, with **Restore** to bring it back.
- Effects, sounds and face changes usually live in the animation clip, which other moves and fighters may share.
  Moving or removing one makes the export write a copy of the clip under
  `<montage folder>/MovesetStudio/<montage>/` and points only this montage at it; the game's clip stays as it is.
- Saved to `<project>/timing.txt` (`@ <montage>` then `[clip <clip>] <index> <NotifyName> <old start> <old length>
  -> <new start> <new length>` or `-> removed`; clip entries are in clip seconds).
- Export turns them into a small IoStore container, `<project>/out/zzz_<Name>_P.utoc/.ucas/.pak`, holding only the
  changed montages and clip copies: your game's montage is converted to a legacy asset (`retoc to-legacy`, cached), edited as
  UAssetAPI JSON (`uatool`), and packed with `retoc to-zen`. Export converts the container back and checks every
  value. Copy the three files into `~mods` with the loose pak. A montage or clip a mod carries is edited from the
  mod's copy (converted on the game's containers plus that mod's, so its imports keep their names, and checked
  against the mod's container alone), and the container is named `zzz_<Name>_<N>_P` to load after that mod.
- Needs two helpers, built once into `AJ-ModTools/tools/bin`:
  - `uatool`: built into release builds (`MS_EMBED_UATOOL=<self-contained uatool> cargo build`, see build.rs and src/embedded.rs; tools/release-studio.sh does it). A plain build has none: Settings > Setup > Download, or `../uatool/build.sh` (needs git and the .NET 10 SDK; clones [UAssetAPI](https://github.com/atenfyr/UAssetAPI), MIT).
  - `retoc`: `cargo install --git https://github.com/trumank/retoc retoc_cli --root <AJ-ModTools>/tools`,
    or any retoc on `PATH`.

Everything also works without a window (`moveset-studio --help`): `--roster`, `--list`, `--show`, `--base`, `--set`, `--time`,
`--clone-prj`, `--add-row`, `--add-item`, `--add-key`, `--add-file`, `--revert`,
`--changes`, `--export`, and `--check Pl02 Melee` (smoke test). See [../AGENTS.md](../AGENTS.md).

## Layout

| File | |
|---|---|
| `src/ueformat.rs` | `.uemodel` / `.ueanim` readers (UE space: cm, Z up) |
| `src/import.rs` | fmcli export into the cache |
| `src/data.rs` | Lua plan, anim table, montage + clip notifies, frame mapping, AttackParam/DamageParam |
| `src/skel.rs` | posing and CPU skinning |
| `src/render.rs` | wgpu offscreen viewport shown as an egui image |
| `src/modpaks.rs` | installed mods: pak index reader, modded cache per fighter |
| `src/roster.rs` | roster, move names, cancels, move grouping |
| `src/project.rs` | project edits (dbedit format), timing edits, live apply, export |
| `src/zen.rs` | montage timing export: retoc + uatool, IoStore container, read-back check |
| `src/cli.rs` | headless commands |
| `src/main.rs` | UI |
