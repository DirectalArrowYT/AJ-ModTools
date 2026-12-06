# All's Justice modding tools

Tools and research for modding *MY HERO ACADEMIA: All's Justice* (AJ), gathered while making AJ Deluxe Edition.
Use them for any AJ mod, not only Deluxe.

No game files are included. Export what you need from your own copy of the game.

## Moveset Studio: the main tool

[Moveset Studio](tools/moveset-studio/) is the dev tool this repo is built around: a standalone app for making
and editing movesets without opening Unreal Editor. Open a fighter, scrub a move, see the model, hitboxes and
effects, change the move, and export a mod pak. The intended workflow is **Moveset Studio + Blender**, nothing else.
Status: phase 2. Edits hitboxes, damage values and notify timing (hit/cancel windows) with a live preview, and exports
a DB pak plus an IoStore container for montages. See its [app README](tools/moveset-studio/app/README.md) and
[design](tools/moveset-studio/DESIGN.md).

**Agents:** use it headless (list → show → set/time → export); see [AGENTS.md](tools/moveset-studio/AGENTS.md).
Add anything it can't do to [FEATURE_REQUESTS.md](tools/moveset-studio/FEATURE_REQUESTS.md).

## Other tools

These still work on their own, but they are moving into Moveset Studio, which wraps them
(see "App-first" in the design). Reach for them directly only for what the app cannot do yet.

| Tool | What it does | Status |
|---|---|---|
| [Unreal PSK/PSA for Blender (AJ fork)](https://github.com/DirectalArrowYT/io_scene_psk_psa) | Blender import/export of PSK meshes and PSA animations. Adds bone tails that point at the next joint, an animation control rig (IK/FK, foot roll, fingers, eyes, face), automatic material and texture setup for FModel exports, and scale keys on PSA export. | Available |
| [English locale](locale/) | English for the Japanese in AJ's scripts: the developer comments in its Lua files and the Japanese parameter names in its DB files. Run it on your own export, and it adds the English next to the Japanese. | Available |
| [Research notes](research/) | How AJ finds characters, scripts and DB files; costumes and materials; DataTables; packing paks; the Lua functions; command and attack ids. | Available |
| [Pak builder](tools/pakbuild/) | Builds the legacy `.pak` that holds Lua and DB JSON mods, merges new DB files into your own `dblist.txt`, and checks a pak by reading it back. | Available, not yet loaded in game |
| [DB value editor](tools/dbedit/) | Applies edits like `ダメージ 120 -> 100` to DB JSON. Each old value must match your vanilla export, and it prints a list of the changes. | Available |
| [Animation tools](tools/anim/) | Gets Blender/PSA animations into AJ, and retargets Ultra Rumble animations onto AJ skeletons. | Available, Blender and editor steps not re-run since cleanup |
| [UE cook pipeline](tools/ue-pipeline/) | Sets up a stub UE 5.4 project that cooks assets AJ accepts. Includes a headless editor launcher and costume and accessory builders. | Available, scripts not re-run since cleanup |
| [Texture recolor](tools/recolor/) | Recolours a cooked texture in place (DXT1, DXT5, BC7) without the UE editor. | Available, not yet loaded in game |
| [Item rows](tools/itemrows/) | Generates costume, pose and accessory DataTable rows for a new or cloned fighter from your own exported tables. | Available, not yet loaded in game |
| [ASI starter kit](tools/asi-kit/) | A Rust template for native mods: safe loading, hooks, UE reflection without an SDK, code on the game thread. No game addresses included. | Available, not yet run in game |

## Basics

- AJ is an Unreal Engine 5 game. Its content is in IoStore paks (`.utoc`/`.ucas`). [FModel](https://fmodel.app/)
  opens them, and [retoc](https://github.com/trumank/retoc) packs mods back into IoStore.
- Mod paks go in `HeroGame/Content/Paks/~mods/`. AJ checks pak signatures, so mod paks also need a signature
  bypass loaded with the game.

## License

Each tool has its own license, in its folder. The PSK/PSA addon is GPLv3, like the addon it is forked from. The tools in `tools/` are MIT unless their folder says otherwise.
