# All's Justice modding tools

Tools and research for modding *MY HERO ACADEMIA: All's Justice* (AJ), gathered while making AJ Deluxe Edition.
Use them for any AJ mod, not only Deluxe.

No game files are included. Export what you need from your own copy of the game.

## Tools

| Tool | What it does | Status |
|---|---|---|
| [Unreal PSK/PSA for Blender (AJ fork)](https://github.com/DirectalArrowYT/io_scene_psk_psa) | Blender import/export of PSK meshes and PSA animations. Adds bone tails that point at the next joint, an animation control rig (IK/FK, foot roll, fingers, eyes, face), automatic material and texture setup for FModel exports, and scale keys on PSA export. | Available |
| [English locale](locale/) | English for the Japanese in AJ's scripts: the developer comments in its Lua files and the Japanese parameter names in its DB files. Run it on your own export, and it adds the English next to the Japanese. | Available |
| [Research notes](research/) | How AJ finds characters, scripts and DB files; costumes and materials; DataTables; packing paks; the Lua functions; command and attack ids. | Available |

## Basics

- AJ is an Unreal Engine 5 game. Its content is in IoStore paks (`.utoc`/`.ucas`). [FModel](https://fmodel.app/)
  opens them, and [retoc](https://github.com/trumank/retoc) packs mods back into IoStore.
- Mod paks go in `HeroGame/Content/Paks/~mods/`. AJ checks pak signatures, so mod paks also need a signature
  bypass loaded with the game.

## License

Each tool has its own license. The PSK/PSA addon is GPLv3, like the addon it is forked from.
