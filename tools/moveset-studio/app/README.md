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
| `RETOC`, `UATOOL` | retoc and uatool, for timing edits (default: `AJ-ModTools/tools/bin`, then `PATH`) |
| `MS_AES`, `MS_PAKS` | AJ's AES key and `Paks` folder (default: read from fmcli's `games.json`, entry `aj`) |
| `MS_CJK_FONT` | a font with Japanese glyphs, if none of the usual system ones are found (the DB is in Japanese) |

On Linux fmcli runs under `systemd-run --user --scope -p MemoryMax=6G` when available.
The first Open of a fighter takes a few fmcli runs; moves load lazily (montage, clip notifies, `.ueanim`).

### App menu (Linux)

`./install-desktop.sh` builds a release binary into `AJ-ModTools/tools/bin/` (with retoc and uatool copied next to
it when they're on `PATH`) and adds **Moveset Studio** to the app menu. Machine paths (`FMCLI`, `MS_CACHE`,
optional `MS_PROJECT`) go in `~/.config/moveset-studio/env`, written on the first install from your current
environment. Re-run it after pulling to update.

## Using it

- Top left: the fighter list: the game's selectable roster (fighters with a command list, plus the Deluxe Edition
  clones from `DeluxeEdition/clones.txt`), named from the game's own text. Click it, type part of a name or Pl number,
  pick one (or press Enter on a single match, or on an unlisted `Pl123`).
- Left: the moves under their in-game names (Jab combo, Quirk 1 · *move name*, Counter attack, Plus Ultra…), hover
  for the input. Each move's anims are grouped into steps (Jab 1/2/3, Ground/Air, Hit N); the small buttons pick a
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
  shows every DB value, the raw notify JSON and the Lua plan.

## Editing and export

- Every hitbox field (socket, radius, offset, shape, damage row) and every damage-row value is editable in the right
  panel. Changed values turn yellow; the round arrow puts one back to vanilla. The viewport shows the change at once.
- Changes are saved as you go to `<project>/edits.txt`, in [dbedit](../../dbedit/) format, so you can read and
  diff it. The Changes list at the bottom of the right panel shows them all, each with a revert button.
- **Export pak** runs dbedit (which checks each change against your vanilla export and stops on any mismatch) and
  then [pakbuild](../../pakbuild/), and reads the pak back. Output: `<project>/out/zzz_<Name>loose_P.pak` + `.sig`,
  with the dbedit change list next to it. Copy both into `~mods` yourself; the app never writes to the game.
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
  value. Copy the three files into `~mods` with the loose pak.
- Needs two helpers, built once into `AJ-ModTools/tools/bin`:
  - `uatool`: `../uatool/build.sh` (needs git and the .NET 10 SDK; clones [UAssetAPI](https://github.com/atenfyr/UAssetAPI), MIT).
  - `retoc`: `cargo install --git https://github.com/trumank/retoc retoc_cli --root <AJ-ModTools>/tools`,
    or any retoc on `PATH`.

Everything also works without a window (`moveset-studio --help`): `--roster`, `--list`, `--show`, `--set`, `--time`, `--revert`,
`--changes`, `--export`, and `--check Pl02 Melee` (smoke test). See [../AGENTS.md](../AGENTS.md).

## Layout

| File | |
|---|---|
| `src/ueformat.rs` | `.uemodel` / `.ueanim` readers (UE space: cm, Z up) |
| `src/import.rs` | fmcli export into the cache |
| `src/data.rs` | Lua plan, anim table, montage + clip notifies, frame mapping, AttackParam/DamageParam |
| `src/skel.rs` | posing and CPU skinning |
| `src/render.rs` | wgpu offscreen viewport shown as an egui image |
| `src/project.rs` | project edits (dbedit format), timing edits, live apply, export |
| `src/zen.rs` | montage timing export: retoc + uatool, IoStore container, read-back check |
| `src/cli.rs` | headless commands |
| `src/main.rs` | UI |
