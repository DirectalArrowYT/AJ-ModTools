# Moveset Studio (app)

Open a fighter, pick a move, scrub its timeline, and watch the model animate with hit windows and hitboxes.
Edit hitboxes and damage values with a live preview, then export a mod pak. This is the main tool of AJ-ModTools:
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
| `MS_CJK_FONT` | a font with Japanese glyphs, if none of the usual system ones are found (the DB is in Japanese) |

On Linux fmcli runs under `systemd-run --user --scope -p MemoryMax=6G` when available.
The first Open of a fighter takes a few fmcli runs; moves load lazily (montage, clip notifies, `.ueanim`).

## Using it

- Left: attacks (DB `Attack/<Name>`), each with the anim ids its Lua plays and the `InitializeActionAttack` step.
- Bottom: the montage notifies (white/red/blue) and the clips' own notifies (green: effects, sounds, face changes).
  Frame numbers are game frames at 60 fps after `ANS_AnimSpeed`. Click to scrub, click a notify to inspect it.
- Centre: drag to orbit, right/middle drag to raise the camera, scroll to zoom. Hitboxes are solid red while
  `ANS_AttackMelee` is open, faint otherwise.
- Right: the selected notify's properties, the step's AttackParam hitboxes and their DamageParam rows, the Lua plan.

## Editing and export

- Every hitbox field (socket, radius, offset, shape, damage row) and every damage-row value is editable in the right
  panel. Changed values turn yellow; the round arrow puts one back to vanilla. The viewport shows the change at once.
- Changes are saved as you go to `<project>/edits.txt`, in [dbedit](../../dbedit/) format, so you can read and
  diff it. The Changes list at the bottom of the right panel shows them all, each with a revert button.
- **Export pak** runs dbedit (which checks each change against your vanilla export and stops on any mismatch) and
  then [pakbuild](../../pakbuild/), and reads the pak back. Output: `<project>/out/zzz_<Name>loose_P.pak` + `.sig`,
  with the dbedit change list next to it. Copy both into `~mods` yourself; the app never writes to the game.
- Needs Python 3 for now (dbedit and pakbuild are Python). `moveset-studio --export <project>` does the same without a window.

`moveset-studio --check Pl02 Melee` loads without a window and prints what joined up (a quick smoke test).

## Layout

| File | |
|---|---|
| `src/ueformat.rs` | `.uemodel` / `.ueanim` readers (UE space: cm, Z up) |
| `src/import.rs` | fmcli export into the cache |
| `src/data.rs` | Lua plan, anim table, montage + clip notifies, frame mapping, AttackParam/DamageParam |
| `src/skel.rs` | posing and CPU skinning |
| `src/render.rs` | wgpu offscreen viewport shown as an egui image |
| `src/project.rs` | project edits (dbedit format), live apply, export |
| `src/main.rs` | UI |
