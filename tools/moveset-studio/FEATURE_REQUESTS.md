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

## Done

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

