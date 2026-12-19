# Plan: new anim entries (dx keys)

Status: a plan only, for the Deluxe side to read. Nothing here is built yet. Implementation waits for their OK, and merging waits for the user.
Spec: the Deluxe side's "New anim entries (dx keys)" (2026-12-17; static plus live run 17 on a Deluxe clone, 9/9 PASS).

## What changes for the user
- Today a "new part after" split, and a new combo step, **borrows a free vanilla key** (`free_anim_keys` / `split_key` in main.rs). This means attack keys that no Lua names get repointed to a new montage. The number of these is limited, and their names read wrong ("its name says air…").
- With this plan, those actions **mint a new row** `dx###_<Move>` that plays its own montage. Borrowing is retired:
  - existing projects keep their borrowed rows, which still export;
  - the Changes panel offers "move to a dx key" per borrowed row.
- This is also what "more parts per step" builds on: each extra part is a dx row.

## 1. Minting a key (main.rs: split_after_plan and new-step; a new `dx_key()`)
- Key: `dx` plus 3 digits plus `_` plus Move.
  - Move is the attack name with the part number, in ASCII, e.g. `dx000_Melee4`, `dx001_Unique1b`.
  - The number is the next free one across the fighter's winning table (section 3) and this project's `row` lines in montages.txt.
  - It never reuses a vanilla key name.
- Montage: `/Game/Character/Player/<Pl>/Animation/DXP_<Pl>_<Move>`, one package per key.
  - A second split of the same move gets its own name: `_b`, `_c`, and so on.
  - Unsplit removes the key and its montage, as it does today for borrowed rows.
- montages.txt gets no new op kinds: `new` + `row` + `trim` already say everything. A dx row is any `row` whose key starts with `dx` followed by digits.
- Lua: `PlayAnimation("<prefix>dx000_Melee4")`.
  - `steps::anim_prefix` today reads only TrackingProcess. It will fall back to the fighter's existing `Attack.PlayAnimation("E…AnimationId::` calls, as the spec says to.
  - `steps::split_after` already writes a PlayAnimation and wait-loop pair; it only receives the dx key instead.

## 2. AN_AnimEnd (export refuses without it)
- **Found while planning:** `zen::trim_montage` / `data::Notify::trim` drop an instant notify past the trimmed end. So the **first half of every split loses its AN_AnimEnd today**. Borrowed rows hit this too, so some existing splits may never report finished in game. Worth a look on the user's split moves.
- New trim rule: an `AN_AnimEnd` past the new end moves to the end, instead of being dropped. It is moved, not copied: one per montage. The rule is the same in both places, so the app shows what export writes.
- New `dx_checks(project)`:
  - every montage a dx row points at has `Notifies[].NotifyName == "AN_AnimEnd"` with 0 < t <= its length, after trims;
  - the BaseSlot track is kept;
  - the source's other notifies (AN_ChangeSection and the rest) are kept, as new_montage already does.
- Where it shows:
  - Export and install **refuse**, naming the key and the fix.
  - The Changes panel and `--changes` list it.
  - The Quick panel gets one button on that part, "end here (AN_AnimEnd at the playhead)". It uses the existing notify insert, with the donor being the source montage's own AN_AnimEnd.
- Borrowed and repointed vanilla rows with no AN_AnimEnd only get a WARNING, so old projects still export.

## 3. Winning table (zen.rs export, modpaks.rs)
- Today's behaviour, unchanged:
  - The table JSON comes from `legacy()`, which takes the winning mod container's copy when one ships the table, not bare vanilla.
  - The container is numbered above every container it read (`patch_number_above`, or `_10_P` and up with --install).
  - The montages and the table go into the same utoc/ucas.
- Added:
  - **Always start from the winning table for a dx row,** even in a project based on vanilla. If a mod ships the table and the project is based on vanilla, export fails, saying to tick "with mods". Starting from vanilla would drop that mod's rows.
  - **Shipper scan:** every container whose package list holds `DA_AnimTable_<Pl>`:
    - A shipper at an equal order is blocked (equal order falls back to name order).
    - The report lists every shipper below with its order, e.g. "built on zzz_DLCAnimTables_9_P (1000); loads above it at _10_P".
    - The scan reads the containers' package lists, which match on path, not on the chunk id. Together with the spec's chunk-id check, this covers paks fmcli can't list.
  - **Known shippers not installed here:** an optional `known_tables.txt` in the cache, with lines of `<pak> <Pl>`. Those entries warn. A list from the Deluxe side is wanted (see the questions below).
  - **Release rows:** export also writes `out/dx_rows.txt` (`<table> <key> <montage package>` per dx row). The release zzz_Deluxe_P can then carry the same rows.
- **Readback:** after writing the table, export reads its JSON back and checks:
  - rows = winning rows + new rows;
  - each dx key points at its own DXP_ package;
  - no package is pointed at twice by dx keys.

  A failure stops the export.
- NameMap: `set_row` already adds the key, the package path and the asset name. `write_asset` sets NamesReferencedFromExportDataCount = len(NameMap). `new_montage` already renames FolderName, the export ObjectName and the NameMap. So the readback above is the only new piece.

## 4. Natives lint (steps.rs, at export, as a WARNING)
- A dx key passed to `PlayActionAnimation`, or to any call other than PlayAnimation, PlayAnimationWithSpecifyBlendInTime, PlayAnimationSimpleBySlot or PlaySimpleSlotAnimation, gets flagged.
- An IsFinished wait loop with no frame cap gets flagged. Studio's own loops already have one.

## 5. Sim and app
- `data::read_anim_table` plus the merge of montages.txt rows (main.rs ~1339) already resolve any key, so the Montage tab, Training and Play see dx rows unchanged.
- The sim already finishes a part at AN_AnimEnd (sim.rs:2151). A dx part without one shows "never finishes" in Training, which matches the game.
- The move list names the part from its Lua function, so dx keys read like any part.

## 6. Tests
- Unit tests:
  - dx_key numbering: gaps, the project's own rows, never a vanilla name;
  - the trim rule that keeps and moves AN_AnimEnd, in both copies;
  - dx_checks refuses a missing or out-of-range AN_AnimEnd;
  - shipper ordering: equal order blocked, lower order listed;
  - readback: a missing row or a shared package fails;
  - the anim_prefix fallback.
- E2e (desktop, Pl169 or a base fighter in a temp project, fake game tree):
  - a split gives one dx row;
  - export, then the table's JSON read back has the row;
  - the montage has AN_AnimEnd, and table and montage are in one container;
  - a fake higher shipper blocks the export.
- In game (the Deluxe side or the user): one dx part per fighter on first use, as the spec asks. Studio can't run the game here.

## Questions for the Deluxe side
1. **TrackingProcess:** does a dx key work as a TrackingAnimId (a lead-in)? It isn't on the spec's list of working natives.
   - If not, "replace the lead-in" keeps repointing the vanilla lead-in row (no dx).
   - If not, a new step's first part also needs a vanilla key to track.
2. **Repointed vanilla rows:** a split's first half repoints a used vanilla key to a new trimmed montage. Should those also be refused without AN_AnimEnd, or only warned (the plan's choice)?
3. **A list of known table shippers** (pak name and fighter) to ship as `known_tables.txt`, so a Studio user without Deluxe installed still gets the warning. Or is an installed-only scan enough?
4. **Release merge:** is `dx_rows.txt` the right handoff for zzz_Deluxe_P, or would the Deluxe build rather read each project's montages.txt?
5. **Two Studio projects on one fighter:** each ships a whole table, so the higher one drops the other's dx rows unless it was built with the other installed. The plan blocks only equal orders. Should a lower Studio export that holds dx rows the winner lacks also be blocked?
