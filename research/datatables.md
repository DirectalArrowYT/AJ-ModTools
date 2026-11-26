# DataTables and DB files in All's Justice

Research notes from the AJ Deluxe Edition mod. For modders who know FModel, retoc and UE basics.

AJ keeps game data in two different systems. Know which one you are editing:

1. **Cooked DataTables** (`DT_*.uasset`/`.uexp`), in IoStore. Edit them as UAssetAPI JSON and repack with retoc.
2. **JsonDB files** (`HeroGame/Content/DB/...*.json`), loose files in the legacy `.pak`. These are plain JSON
   (UTF-8 with BOM, CRLF line ends, Japanese key names). Character params, attacks, damage, accessory fits.

## 1. Tables that matter

### Customize items: `/Game/DB/Item/`

| Table | Holds |
|---|---|
| `DT_01_Item_Motion` | start and win poses (one table for both) |
| `DT_06_Item_Costume` | costumes |
| `DT_07_Item_BannerPose` | banner poses |
| `DT_12_Item_VoiceEntry` | entrance voice |
| `DT_13_Item_VoiceVictory` | victory voice |
| `DT_14_Item_VoiceAttackSet` .. `DT_17_Item_VoiceChat` | voice packs and chat |
| `DT_ItemHead`, `DT_ItemFace`, `DT_ItemNeck`, `DT_ItemBody`, `DT_ItemArm`, `DT_ItemLeg` | OJ2's accessory items, left over in AJ and unused (see `accessories.md`) |

There are 46 files in that folder in total. We only edited the ones above.

Row fields we used (all rows in these tables share them):
- `SaveId`: the key the save file uses, e.g. `cos_1557`, `motion_0815`, `ba_po_...`. **Never move a key** that
  players may already own.
- `GameId`: we always set it equal to `SaveId`.
- `CharacterId`: the fighter id (number).
- `AssetId`: which asset the row shows (for costumes, `GGCC`; see `costumes-and-materials.md`).
- `ReleaseFlag`: `1` shown/released, `0` unreleased, `2` "Earned through Events".
- `Price`, `bInitialSale`, `bInitialEquipment`.
- `DownLoadContent`: not `None` for DLC rows. We never touched those.
- Name text: rows point at a string table entry by namespace and key (e.g. `Name_NameSpace`, `Name_Key` in the
  accessory tables). Unlock text is a key such as `Common_Text_0090`.

### Character select grid: `DT_VsCharSelect`

`/Game/GUI/Common/DataTable/VsCharSelect/DT_VsCharSelect`. One row per grid slot (about 71 rows in vanilla, with
names from `0` to `71`), and **the grid follows row order**. Fields we used:
- `SelectCharacterId`: an `ECharacterId::<Name>` enum value.
- `CharacterName`: a developer label only. The grid shows the fighter's icon and name textures, not this.
- A category field of type `EVsCharCategory`.

To add a slot, copy the row of the fighter you want it next to, give it a new unique row name, set
`SelectCharacterId`, and insert it right after that row. A brand new character id is not in the `ECharacterId`
enum, so the game can't resolve it from a DataTable without native help (we added enum entries at runtime). An id
that is already in the enum but has no slot works with the vanilla enum: our row for OJ2's black-suit Shigaraki
(Pl15) uses `ECharacterId::Shigaraki`, and one new row was enough to put him on the grid. (Making him playable
took a lot more than the row.)

### Other tables we saw

- `DT_AwakingAuraParam_PlNN` (per fighter): Rising aura settings. AJ's Pl15 copy asks for an aura part effect
  that doesn't exist; cloning Pl39's fixed the missing-asset error.
- `DA_AnimTable_PlNN` (a data asset, not a DataTable): maps battle animation ids to montages. Adding a montage for
  an unused id (we used `pc090`) means rebuilding this asset.
- `DT_CharacterIdleRelax`: a row per fighter, only used on adventure screens. A missing row only logs a warning.

## 2. Format and tools

- **Get the files.** IoStore assets: `retoc to-legacy` (needs the game's AES key, which you must get from your own
  copy; we don't publish it). Loose DB JSON: extract `HeroGame-Windows.pak` with UnrealPak (same key) using a
  filter, e.g. `-Filter=*DB/Character/Player/*`. FModel shows both if you just want to read.
- **Edit DataTables as JSON.** We used a UAssetAPI-based command line tool (`tojson` / `fromjson`). UAssetGUI
  does the same job by hand. Rows are under `Exports[...].Table.Data`; each row has `Name` and a `Value` list of
  properties with `Name` and `Value`.
- **Repack.** `retoc to-zen --version UE5_4 <legacy root> <out>.utoc`. Delete stray `*.json` from the legacy root
  first. Copy any existing mod `.sig` next to it.
- **Loose JSON.** Pack with UnrealPak (or any pak v11 writer) into a normal `.pak`. Keep the BOM and CRLF. Our
  edits to these files were byte edits, so nothing else in the file changed.

### Name map pitfall (important)

When you add a new name to a DataTable (a new row name, a new enum value, a new `SaveId`), UAssetAPI appends it to
the name map. `retoc to-zen` keeps only the first `NamesReferencedFromExportDataCount` names; the rest are treated
as import-only and dropped. The game then dies on load with `Bad name index N/count`.

Fix: after editing, set `NamesReferencedFromExportDataCount` to the full length of `NameMap`, or insert new names
before that index. Do this every time you add names.

Related: a name like `SK_pl01_000` is not stored as FName base + number (the `_000` has a leading zero). If you
patch names by hand, write the whole string as one name map entry.

## 3. One table, one pak (the biggest pitfall)

A pak can only replace a whole DataTable. If two mods both ship `DT_06_Item_Costume`, the one that mounts last
wins and the other mod's rows disappear. No error.

What we did: ship **one** copy of each shared table, built from every sub-mod's small "rows to add" spec. If you
make several mods that touch the same table, do the same, or ask other modders to share one merged copy.

Same rule for `DB/dblist.txt` (below).

## 4. How we added rows

### Copy rows from another fighter (new or cloned characters)

Spec example:
```json
{"mod": "MyMod",
 "clones": [{"from": 39, "to": 15,
             "tables": {"DT_01_Item_Motion": null,
                        "DT_06_Item_Costume": [1],
                        "DT_07_Item_BannerPose": [1, 2, 3, 4, 5, 6, 7, 12]}}]}
```
- `null` copies every released row of `from` in that table; a list copies only those `AssetId`s.
- Each copied row gets `CharacterId = to` and a new `SaveId`/`GameId`.

### Add a new costume or pose row from a template

`[new AssetId, template AssetId]` per character, e.g. costume `301` copies colour `1`'s row of the same fighter.
Names and unlock text come from the template, so a new card reads like its template until you give it its own
string.

### Release hidden vanilla rows

AJ has many costume rows the shop never shows (`ReleaseFlag` 0 or 2): mostly colours 3/4/5/9 and `1009` per
character, plus whole outfits that have a model folder but no row (Shigaraki's shirtless `101..110`, several
`1201` battle-damaged sets). We set them shown and free. 186 vanilla rows released and 33 rows added.

Check first that the material folder `Character/Player/PlNN/Model/PlNN_GCC` exists in the game, and that the mesh is
not a stub (see `costumes-and-materials.md`). Folder mapping we found: AssetId `9CC` reads folder `0CC`, and a
character with no `1xx` folders reads its `1CC` rows from `0CC`.

## 5. Keys, ownership and saves

- **Keys are permanent.** Saves store item keys. Keep a registry of every key you hand out and never reuse or move
  one. New keys should continue the vanilla numbering (next number after the highest vanilla key). A far-off
  range like `_9150` crashed the game when the hub loaded.
- **Use free shop rows, not starting items.** The game grants `bInitialEquipment` items only when a save is
  created. On an existing save, a new initial row is never owned: the card shows a cart and 9999, says "Starting
  Item", and the list cursor gets stuck on the first card. As `bInitialSale = true`, `Price = 0`,
  `bInitialEquipment = false`, the player takes it for 0 coins and the cursor moves freely. The card still shows a
  cart and "9999"; that is cosmetic.
- **Thumbnails.** Motion thumbnails are keyed by motion number: `T_ui_com_thumb_Motion_NNNN` for `motion_NNNN`.
  Every new motion key needs its own thumbnail (we copied the source's and renamed it in place; equal-length names
  let you patch bytes). Without one the card shows a stale image. Costume and banner thumbnails are keyed by
  character and AssetId (`T_ui_com_thumb_Costume_plNN_GGCC`, `T_ui_com_BannerPose_plNN_<AssetId>`).
- **New character ids** need more than rows. The Customize screen saves a character only if the save already has
  an entry for it, and ownership of new keys has to be answered somewhere. We solved both in native code; a pure
  pak mod can't.

## 6. Names and localization

- Item names are string table references (namespace + key), not text in the row. Reusing a template row reuses
  its name.
- OJ2's accessory names are in its `ST_accessory_*` string tables. We exported them to a TSV and joined them to
  the `DT_Item*` rows by `SaveId` (`acNNNN_VV`).
- Fighter names on character select and the HUD are textures, not text (see `costumes-and-materials.md`).
- We did not add new string table entries or `.locres` files. Not covered here.

## 7. JsonDB (`DB/`) files

- **JsonDB reads only files listed in `DB/dblist.txt`** (about 11,900 entries in vanilla). A new JSON file in a
  pak is ignored until it is listed. Symptom: log lines like `Can't find field ... Field:Pl15`.
- Overriding a file that is already listed needs no dblist change.
- `dblist.txt` is one file. Only one pak can override it. If two mods ship their own copy, one is lost. Merge
  everyone's lines into one copy.
- A listed file that no pak provides costs about 1 s at boot and logs `File loading error` plus about 10 retry
  lines. The game still starts.
- JsonDB reads a node as a whole. To change one value for a new character you ship that character's whole file.
- `Manifest_UFSFiles_Win64.txt` in the game folder plays no part (tested).
- Lua scripts and DB JSON are read only from a legacy `.pak`, not from IoStore. Cooked assets need IoStore. So a
  mod with both ships two pak sets.
- After a game update, check that your edited files still match vanilla before you overwrite them. Our balance
  tool stores the expected vanilla value for each edit and stops when it no longer matches.

## 8. Pak names and mount order

- `_N_P` sets a patch index: `zzz_Foo_2_P` mounts above `zzz_Foo_P`. We needed this to override assets inside
  another mod's pak.
- `-` sorts before `_`, so `zzz_Foo-bar_P` mounts after `zzz_Foo_P`.
- Don't round-trip someone else's cooked IoStore pak through `to-legacy`/`to-zen` just to edit one asset. Twice
  it broke loading for us (a fighter's anim BP, and 3v3 loading). Ship the change as a small override pak instead.
