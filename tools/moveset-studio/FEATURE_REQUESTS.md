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

- [ ] Add and remove hitboxes and DB rows (maintainer, 2026-12-05)
  Missing: dbedit only changes existing values, so there's no new `コリジョン` entry, no new damage row and no
  `dblist.txt` for new files.
- [ ] ActionAttackParam / CustomizeAttackParam panels (maintainer, 2026-12-05)
- [ ] Export without Python (port dbedit and pakbuild into the app) (maintainer, 2026-12-05)
- [ ] Neither export has been loaded in the game yet (maintainer, 2026-12-05)
  Wanted: the first in-game test of a DB pak plus a timing container.
- [ ] Edit DB rows that only exist in a mod (base a project on a mod's pak or tree) (AFO Chaos via Aj Deluxe, 2026-12-05)
  Wanted: AFO Chaos's Q3 finisher row `個性2追撃フィニッシュ` in Pl249/Attack/ExUnique1/DamageParam.json. That row is
  ported from Pl244 by AFOChaos/tools/build.py, and vanilla Pl249 doesn't have it.
  Missing: `--set` only knows vanilla rows. Proposed: a project base layered on a mod's loose pak or folder,
  e.g. `--base <zzz_*loose_P.pak | dir>`, so `--show`/`--set` see modded rows and export diffs against that base.
  Stopgap: edited build.py by hand (AJ-DeluxeEdition 1ac73fdd, branch afochaos-phase2).

- [ ] Clone a damage row under a new name (Aizawa rework, 2026-12-05)
  Wanted: Aizawa (Pl13) Q2 "Slam": rows `地上個性2(叩きつけ)` / `空中個性2(叩きつけ)` in Unique2/DamageParam.json,
  copies of `地上個性2(投げ)` with DamageType StrongBound, pitch -60, 30 damage. Lua applies them with
  `state.AddDamageToGrabTarget`, so no hitbox points at them.
  Missing: no way to add a row (see "Add and remove hitboxes and DB rows"). Proposed: `--clone <project> <file> <row> <new row>`,
  after which `--set` works on the new row's values.
  Stopgap: AJ-DeluxeEdition Aizawa/tools/add_rows.py on the export's build tree (branch aizawa-rework).
- [ ] Add a key that an existing row lacks (Aizawa rework, 2026-12-05)
  Wanted: `属性.スーパーアーマー無効 = True` on Pl13 `地上個性2` (Unique2) and the ExUnique2 grab rows, so the grabs beat
  super armor. The Unique2 rows have no `属性` block at all; the ExUnique2 rows have `属性` without that key.
  Missing: `--set $P Character/Player/Pl13/Attack/Unique2/DamageParam.json '地上個性2.属性.スーパーアーマー無効' True`
  -> `Error: ... not found ... (dbedit only changes existing values)`. Proposed: `--set --add` (or a list of known
  optional keys per row type, taken from all vanilla rows) that creates the key/block.
  Stopgap: same add_rows.py.
- [ ] Ship Lua with the DB export (Aizawa rework, 2026-12-05)
  Wanted: one `zzz_<Name>loose_P.pak` holding the DB edits plus the fighter's edited `ActionAttack*.lua`.
  Missing: export only packs DB JSON. Proposed: a project `lua/` folder (paths under Script/) packed into the same pak.
  Stopgap: Aizawa/tools/build.sh copies the export's build tree, adds the Lua, and packs with pakv11.py.
- [ ] Effects in the viewport and an effect editor (user, 2026-12-10)
  Wanted: effects rendered as close to the game as possible, and edited in the app; first Alt AFO's Q2 sweep.
  Done so far: system loader, VectorVM interpreter, CPU Niagara simulation, Effects panel, mesh particles drawn in
  the viewport on the notify's socket and scrubbable (DESIGN 9d), materials running their own compiled pixel shaders
  translated to WGSL and checked against a CPU reference (DESIGN 9f), and an editor (DESIGN 9g): show/hide and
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

## Done

- [x] GIF of a move from the editor camera (maintainer, 2026-12-15)
  Timeline "GIF" menu: record the whole move or from the playhead, at game speed (slow motion included), width and
  fps; frames are read back from the viewport and encoded in the background to `<project>/gifs/`. Tests:
  `MS_AUTOSHOT=Attack:anim:from:out.gif` (with `MS_AUTOSHOT_OFFSCREEN=1` to keep the window off the desktop).

- [x] Variant fighters without a body of their own (maintainer, 2026-12-10)
  Pl216 ships only skeleton carriers and a physics asset, so `--list Pl216` failed with "no .uemodel". The importer
  now skips physics/ragdoll assets and falls back to the base fighter's body (Pl216 -> Pl16).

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

