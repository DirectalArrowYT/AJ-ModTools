# itemrows: customize-item rows for new or cloned fighters

`aj_itemrows.py` adds rows to the customize-item DataTables of *MY HERO ACADEMIA: All's Justice* (UE 5.4):
costumes, start/win poses, banner poses, voices and the leftover accessory tables. You write a small spec. The tool
edits your own JSON export of each table and writes JSON you turn back into `.uasset`/`.uexp`.

It follows the rules in `research/datatables.md`: permanent keys, free shop rows instead of starting items, and the
name map count fix.

Pure Python 3 (3.8 or newer). No other packages.

## Before you start

1. Extract the tables from your own copy of the game with [retoc](https://github.com/trumank/retoc) `to-legacy`.
   The customize tables are in `HeroGame/Content/DB/Item/`: `DT_01_Item_Motion` (start and win poses),
   `DT_06_Item_Costume`, `DT_07_Item_BannerPose`, `DT_12_Item_VoiceEntry` .. `DT_17_Item_VoiceChat`.
   OJ2's accessory tables are `DT_ItemHead`, `DT_ItemFace`, `DT_ItemNeck`, `DT_ItemBody`, `DT_ItemArm`,
   `DT_ItemLeg` (we found them under `GUI/Common/DataTable/Customize/`).
2. Save each table as JSON with [UAssetGUI](https://github.com/atenfyr/UAssetGUI) or another
   [UAssetAPI](https://github.com/atenfyr/UAssetAPI) tool.
3. Export the **vanilla** tables. Re-running on a table this tool built is fine (rows with the same key are
   replaced), but don't feed it a table another tool changed.

## Usage

```
python3 aj_itemrows.py list  TABLE.json [--char N]
python3 aj_itemrows.py rows  TABLE.json [TABLE.json ...] --spec SPEC.json [--spec ...] --registry KEYS.json --out DIR
                             [--thumbs DIR] [--thumbs-out DIR]
python3 aj_itemrows.py fit   --db DB_ROOT --from N --to M --out OUT_DB_ROOT [--group 000] [--dblist dblist.txt]
```

- `list`: print the rows (key, fighter, AssetId, ReleaseFlag, price, DLC). Use it to write the spec.
- `rows`: build the rows. Writes `DIR/<same file name>.json` per table and `DIR/itemrows_report.json`.
  - `--spec` can be given several times (one per mod, each with its own `mod` name). They are applied in order
    into one copy of each table.
  - `--registry`: your key file. Created on the first run. **Keep it forever** (commit it with your mod).
  - `--thumbs`: a folder with legacy `T_ui_com_thumb_Motion_NNNN.uasset/.uexp`. Each new pose key gets a copy of
    its source's thumbnail, renamed. Without it, the report lists which ones you need.
- `fit`: copy a donor fighter's accessory fit table (see "Accessories" below).

Then convert each JSON back with UAssetGUI (or your UAssetAPI tool), put the `.uasset`/`.uexp` in your legacy root and
pack with `retoc to-zen --version UE5_4`.

## Spec

```json
{"mod": "MyFighter",
 "clones": [{"from": 39, "to": 15, "base_outfit_9cc": true,
             "tables": {"DT_01_Item_Motion": null,
                        "DT_06_Item_Costume": [1],
                        "DT_07_Item_BannerPose": [1, 2, 3]}}],
 "add":     {"DT_06_Item_Costume": {"15": [[301, 1], [302, 2, 39]]}},
 "release": {"DT_06_Item_Costume": {"2": [104, 105]}},
 "rows":    {"DT_ItemHead": [{"key": "ac0150_01", "template": "ac0101_01"}]}}
```

`mod` names your mod in the key registry. Every section is optional.

### `clones`: copy rows from another fighter

For a new fighter id, or a clone of an existing fighter.
- `from`, `to`: fighter ids (`CharacterId`).
- `tables`: per table, `null` copies every shown row of `from`; a list copies only those `AssetId`s.
- Rows with `ReleaseFlag` 0 (hidden) and DLC rows are not copied. `"include_dlc": true` copies DLC rows too.
- `base_outfit_9cc`: costume `AssetId`s 1..99 become `9CC` (901..999). Use it when your fighter ships its own
  `_000` mesh: in `co_plNN_GGCC`, group `00` is read as group 1 (mesh `_100`), and `9CC` gives mesh `_000` with the
  materials in `PlNN_0CC`. Leave it off for a clone that wears the source fighter's meshes.
- `include_added`: also copy rows this spec added earlier for `from` in the same run (`add`, `rows`).
- `set`: field values to change on every copied row, e.g. `{"Name_Key": "..."}`.

Each copied row gets `CharacterId = to` and a new key. The report's `keymap` lists source key to new key per fighter.

### `add`: new rows from a template row

`{"<CharacterId>": [[new AssetId, template AssetId], ...]}`. The template is that fighter's row with that `AssetId`.
A third number picks the template from another fighter: `[901, 1, 39]` (for a fighter with no rows of its own).
The long form takes `set`: `{"asset_id": 902, "template": 1, "template_char": 39, "set": {"Name_Key": "X"}}`.

Names and unlock text come from the template. A new card reads like its template until you give it its own string.

### `release`: show hidden rows

`{"<CharacterId>": [AssetIds]}`. Vanilla rows with `ReleaseFlag` 0 or 2 become shown and free. Their keys do not
change. DLC rows are refused. Check first that the costume's material folder `PlNN/Model/PlNN_GCC` exists and that
its mesh is not a ~37 KB stub (see `research/costumes-and-materials.md`).

### `rows`: rows with a key you choose

For tables whose keys are not a running number, like the accessory tables (`acNNNN_VV` = accessory NNNN, colour VV).
`{"key": "ac0150_01", "template": "ac0101_01", "set": {...}}`. The key must not exist already.

### Other options

- `"price": N`: price for every new or released row. Default 0 (free); copied shop rows keep their price.
- `"unlock_key": "..."`: unlock text key for new rows. Default `Common_Text_0090`, which is what we used.
  `null` keeps the template's.

## Rules the tool follows

- **Keys are permanent.** Saves store item keys (`SaveId`). The registry maps each row's stable id
  (`<mod>:<fighter>:<source key>`, `<mod>:<fighter>:a<AssetId>` or `<mod>:key:<key>`) to its key. The same spec
  always gives the same keys. A key is never reused, even if you drop it from the spec. Never edit or lose the
  registry.
- **New keys continue the vanilla numbering**: the next number after the highest key in the table and the
  registry. A far-off range (like `_9150`) crashed the game when the hub loaded.
- `SaveId` and `GameId` are both set to the key. You cannot set them in `set`.
- **Free shop rows, not starting items.** New and released rows get `bInitialSale = true`, `Price = 0`,
  `bInitialEquipment = false`, `ReleaseFlag = 1`. The game grants starting items only when a save is created. On an
  existing save, a new starting item is never owned: the card shows a cart and "Starting Item", and the cursor sticks
  on the first card. As a free shop row the player takes it for 0 coins. The card still shows a cart and 9999; that
  is cosmetic.
- **Name map.** New row names go into `NameMap`, and `NamesReferencedFromExportDataCount` is set to its full length.
  Without that, `retoc to-zen` drops the new names and the game dies on load with `Bad name index`.
- Every new row is a copy of a real row, so it has exactly the template's fields, types and order. `set` can only
  change fields that exist.

## What you still have to do

- **One table, one pak.** A pak replaces a whole table. If two mods ship `DT_06_Item_Costume`, the one that mounts
  last wins and the other's rows vanish with no error. Build one copy with every mod's rows: pass all the specs
  (`--spec a.json --spec b.json`) with one shared registry. Or agree on one shared copy with other modders.
- **Thumbnails.** Pose thumbnails are keyed by motion number (`T_ui_com_thumb_Motion_NNNN`); use `--thumbs` or copy
  them yourself. Costume and banner thumbnails are keyed by fighter and `AssetId`
  (`T_ui_com_thumb_Costume_plNN_GGCC`, `T_ui_com_BannerPose_plNN_<AssetId>`). Your mod's pak has to ship those.
- **New fighter ids need more than rows.** The Customize screen saves a fighter only if the save already has an entry
  for it, and something has to answer ownership of the new keys. We did both from native code; a pak-only mod
  cannot. The report's `keymap` and `owned` lists are there for whatever does that job. A fighter id that already
  exists in the game is fine with rows alone.

## Accessories

AJ still has OJ2's accessory data but never spawns accessory meshes and has no accessory menu. You need a native
plugin for them to show at all (see `research/accessories.md`). Two parts are data:

- **Item rows** (`DT_ItemHead` etc.): `CharacterId` 0, keys `acNNNN_VV`. Add them with the `rows` section. A cloned
  fighter needs no accessory rows of its own.
- **Fit tables** (JsonDB, `DB/Character/Accessory/Costume/PlNN/PlNN_G00.json`): where each accessory sits on that
  fighter. Fighters added after OJ2 have none. All AJ fighters share one skeleton and fits are bone-relative, so a
  fighter can borrow a donor's fit:

  ```
  python3 aj_itemrows.py fit --db extracted/HeroGame/Content/DB --from 1 --to 203 --out mod/HeroGame/Content/DB \
          --dblist extracted/HeroGame/Content/DB/dblist.txt
  ```

  The file is copied byte for byte (it is UTF-16 with BOM and CRLF). JsonDB reads only files listed in
  `DB/dblist.txt`, so `--dblist` writes a copy with the new line added. Only one pak can ship `dblist.txt`; merge
  your lines with other mods. Loose DB files go in a legacy `.pak`, not IoStore. Pick the base fighter as donor for
  a variant, else the closest build. Borrowed fits may need nudging.

## Example

```
python3 aj_itemrows.py list DT_06_Item_Costume.json --char 39
python3 aj_itemrows.py rows DT_01_Item_Motion.json DT_06_Item_Costume.json DT_07_Item_BannerPose.json \
        --spec myfighter.json --registry myfighter_keys.json --out built --thumbs legacy/.../Thumbnail/Texture/Motion
# built/DT_06_Item_Costume.json -> UAssetGUI -> legacy/HeroGame/Content/DB/Item/DT_06_Item_Costume.uasset
retoc to-zen --version UE5_4 legacy zzz_MyFighterItems_P.utoc
```

## Tested

On small synthetic tables shaped like UAssetAPI JSON (no game files in this repo):

- Every generated row has the template's exact field set (names, types, order); `SaveId` = `GameId` = row name;
  every row name is in the name map; `NamesReferencedFromExportDataCount` equals the name map length; no duplicate
  keys.
- Clone of all rows and of chosen `AssetId`s; hidden and DLC rows skipped; `9CC` rewrite; shop rows keep their price,
  starting items become free.
- Keys: the same spec gives the same keys on a fresh table; a grown spec keeps old keys and numbers new ones after
  the registry; a dropped row's key is not reused; a re-run on its own output replaces rows instead of duplicating.
- `add` (same fighter, other fighter's template, `set`), `release`, accessory `rows`, and the errors (unknown table,
  unknown field, hand-set `SaveId`, DLC release, taken accessory key, missing `mod`, output over input).
- Two specs into one table with one registry; two specs with the same `mod` name are refused.
- Motion thumbnail copy with a renamed path, and `fit` with the UTF-16 file and a CRLF `dblist.txt`.

Run them with `python3 -m unittest discover -s tests` from this folder. We also ran `rows` locally on a real
UAssetAPI export of the costume and pose tables: it read them and produced rows of the right shape. The rules come
from our in-game tests, but this tool's own output has not been loaded in game yet.

## Limits

- Edits JSON only. Converting to and from `.uasset` is up to UAssetGUI or your UAssetAPI tool.
- No new string table entries or `.locres`: names come from template rows or a `Name_Key` you point at an existing
  entry.
- `DT_VsCharSelect` (the character select grid) and other tables are not handled.
- Accessory fits for arm and leg bones were never verified in our tests, and accessories need a native plugin to
  appear at all.
- Fighter ids are numbers; `fit` builds the file name as `Pl%02d` (so `Pl01`, `Pl203`).
