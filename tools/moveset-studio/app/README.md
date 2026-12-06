# Moveset Studio (app)

Phase 1: a read-only viewer. Open a fighter, pick a move, scrub its timeline, and watch the model animate with
hit windows and hitboxes. Editing and export come in phase 2 (see `../DESIGN.md`).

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

`moveset-studio --check Pl02 Melee` loads without a window and prints what joined up (a quick smoke test).

## Layout

| File | |
|---|---|
| `src/ueformat.rs` | `.uemodel` / `.ueanim` readers (UE space: cm, Z up) |
| `src/import.rs` | fmcli export into the cache |
| `src/data.rs` | Lua plan, anim table, montage + clip notifies, frame mapping, AttackParam/DamageParam |
| `src/skel.rs` | posing and CPU skinning |
| `src/render.rs` | wgpu offscreen viewport shown as an egui image |
| `src/main.rs` | UI |
