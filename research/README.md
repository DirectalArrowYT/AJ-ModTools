# Research notes

What we learned about All's Justice while building AJ Deluxe Edition. Each page says which parts were tested in game
and which parts are still unsure. These notes contain no game files: export what you need from your own copy with
FModel or retoc.

| Page | Covers |
|---|---|
| [characters.md](characters.md) | Fighter ids, where a fighter's files live, how a fighter loads, adding fighters and clones. |
| [commands-and-attacks.md](commands-and-attacks.md) | Inputs and move names (Q1, Q2, TQ, CA, PU), attack and command ids, the DB files behind each move, cancels, CPU combos. |
| [lua.md](lua.md) | How the move scripts are built, the engine functions we used, ways to hook scripts, talking to native code. |
| [datatables.md](datatables.md) | The DataTables and DB files that matter, editing and adding rows, the name-map and one-table-per-pak pitfalls. |
| [costumes-and-materials.md](costumes-and-materials.md) | How costumes are picked, colours from material slots, outlines, porting costumes, Blender, portraits, taunts. |
| [accessories.md](accessories.md) | The accessory data left in AJ, fitting it to AJ bones, attaching at runtime, physics, the menu. |
| [packing.md](packing.md) | IoStore and legacy paks, retoc, load order, `.sig` files, the DB index, sound banks, what breaks when you repack. |
| [native-hooks.md](native-hooks.md) | Native (ASI) modding: hook types, UE reflection without an SDK, battle structure offsets, how each feature is done. |
| [stages.md](stages.md) | Registering stages, porting OJ2 stages, collision, cameras, lighting and time of day, cinematics. |

Start with characters.md and packing.md. The other pages build on them.
