# Packing mods for All's Justice

Notes from building the AJ Deluxe Edition paks. AJ is Unreal Engine 5.4 (`UE5_4` in retoc), exe `AJGAME.exe`,
game content under `HeroGame/Content`. Everything here was learned on the Steam PC build. Where something is a
guess or only seen once, it says so.

You should already know FModel and basic UE asset layout. You need the game's AES key to read the vanilla
containers. It is not in these notes. Commands below write `<AES key>` where it goes.

## Two container formats, and you need both

AJ mounts two kinds of archive from `Content/Paks`:

| Format | Files | Holds | How we build it |
|---|---|---|---|
| IoStore ("zen") | `.utoc` + `.ucas` (+ a tiny `.pak`) | cooked assets: meshes, textures, anims, montages, DataAssets, DataTables, level sequences, sound cue assets, maps | UE editor cook, then `retoc to-zen` |
| Legacy pak | `.pak` | loose files: Lua scripts, DB JSON, `DB/dblist.txt` | a plain pak v11 writer (UnrealPak, repak, or a small script) |

The split matters:

- **Cooked assets must be IoStore.** The game loads `.uasset` packages through the zen loader.
- **Lua and DB JSON must be in a legacy `.pak`.** The game reads those as plain files, and only from legacy paks.
  `retoc to-zen` does not pack Lua or JSON, so you need a second tool for them.
- So a mod that changes both assets and scripts ships two pak sets, for example `zzz_MyMod_P.{utoc,ucas,pak,sig}` for
  assets and `zzz_MyModloose_P.{pak,sig}` for Lua/JSON.
- An IoStore set still has a `.pak` next to the `.utoc`. In our sets it is a 347-byte pak with no files in it. Keep
  it with the set.

Mount points we use (both work):

- IoStore containers: `../../../`
- Legacy loose paks: `../../../HeroGame/Content/` (paths inside start at `Script/...` or `DB/...`)

Our mod paks are **not encrypted and not compressed**, and the game loads them. The vanilla containers are encrypted.

## retoc

[retoc](https://github.com/trumank/retoc) converts between IoStore and legacy cooked packages. We use it two ways.

Extract vanilla assets as legacy `.uasset`/`.uexp` (for editing with UAssetAPI-type tools, or as cook templates):

```
retoc -a <AES key> to-legacy --version UE5_4 -f DA_AnimTable_Pl221 "<game>/HeroGame/Content/Paks" out/
```

`-f` filters by path substring. Give it the whole Paks folder: the global container (`global.utoc`) has to be
readable next to `HeroGame-Windows.utoc`.

Pack a legacy tree (your UE cook output, or edited legacy assets) into an IoStore container:

```
retoc to-zen --version UE5_4 my_content/ Paks/zzz_MyMod_P.utoc
```

`my_content/` holds `HeroGame/Content/...`. Delete any `.json` sidecar files your tools left in the tree first.

Extract vanilla loose files (Lua, DB JSON) with UnrealPak:

```
UnrealPak HeroGame-Windows.pak -Extract out/ "-Filter=*DB/Character/Player/*" -cryptokeys=crypto.json
```

`crypto.json` is the usual UnrealPak crypto-keys file with `<AES key>` in it. The Lua comes out as compiled
bytecode; you need a decompiler to read it. Our replacements are plain-text Lua and the game runs them.

### Do not round-trip a working container

This is the rule we learned the hard way, twice:

- A `to-legacy` then `to-zen` round trip of a pak that already worked (our cinematic Plus Ultra pak) broke 3v3
  match loading.
- The same round trip of a ported character pak crashed the game in `FAsyncLoadingThread` while loading that
  character's AnimBlueprint.

We don't know exactly what the round trip loses. What works:

- Convert once, from a real UE cook, straight to zen. Never feed a converted container back through.
- If you only need to change a few bytes in a cooked asset (a vertex fix, a flag), patch the `.ucas` in place and
  keep everything else byte for byte. We did this for an 80-byte mesh fix.
- Ship a change as a new, small override container (only the changed packages) that mounts above the original,
  instead of rebuilding the original.

## Where paks go

- `HeroGame/Content/Paks/~mods/` is the usual place. The engine mounts every pak under `Content/Paks`, subfolders
  included, so any folder name works. `~mods` is a convention.
- Because subfolders are mounted too, you cannot "park" paks somewhere inside `Content/Paks` to turn them off. Move
  them out of `Content/Paks` entirely.
- Deluxe Edition keeps its paks in `HeroGame/DeluxeEdition/Paks/` (outside `Content/Paks`). Its ASI hard-links them
  into `Content/Paks/~deluxe_mods/` at startup only when the game is launched with `-deluxe`, and empties that
  folder otherwise. This works because ASI plugins load before the engine mounts paks (see `native-hooks.md`).
  You can use the same trick for any "edition" or profile switch.

## Load order and names

Two paks can hold the same file or package. The one that mounts with higher priority wins. What we saw:

1. **`_P` suffix.** End every mod pak name in `_P` (patch pak). It then loads over the base game.
2. **`_N_P` suffix.** A number before `_P` raises priority: `_P` < `_2_P` < `_3_P` < ... We use this on purpose:
   `zzz_OJ2PU_2_P` is the base set, `zzz_OJ2BakugoPU_3_P` overrides some of its clips, `zzz_OJ2PUse_4_P` overrides
   those again, `zzz_OJ2PUroof_5_P` overrides seven cameras. This is the reliable way to stack overrides.
3. **`zzz_` prefix.** Convention so mod paks sort after the vanilla `HeroGame-Windows` names. Everyone uses it, so it
   doesn't order mods against each other.
4. **Same suffix: the name decides, and the rule is easy to get wrong.**
   - IoStore containers: we saw the name that sorts **first** win. `zzz_Pl15-fix_P` beat `zzz_Pl15_P`, but
     `zzz_Pl15fix_P` lost to it. `-` (0x2D) sorts before `_` (0x5F), and letters sort after `_`. So a
     `zzz_Name-extra_P` container overrides `zzz_Name_P`. We think the engine mounts in descending name order and the
     later mount wins.
   - Legacy loose paks: our notes record the opposite case. `zzz_Pl15loose_P` shipped a `DB/dblist.txt`, and its copy
     won over the one in `zzz_MonomaCopy_P`, which sorts before it.
   - We have not tested this properly. Don't rely on name order. Use `_N_P` numbers when one of your paks must win.
5. IoStore data is resolved **chunk by chunk** (per package export chunk, bulk data chunk, and so on). An override
   container only needs the packages it changes.

## The `.sig` file and the signature bypass

Every pak set needs a `.sig` file next to it with the same base name (`zzz_MyMod_P.sig`). AJ checks pak signatures.
Unsigned mod paks need two things in `HeroGame/Binaries/Win64/`:

- an ASI loader (Ultimate ASI Loader, as `dsound.dll`), and
- a signature-bypass ASI.

With those in place, the game only needs the `.sig` file to exist. Its contents are not checked. Our whole workflow is
"copy any AJ `.sig` next to the new pak". All our `.sig` files are copies of one file.

On Linux/Proton, the ASI loader needs a DLL override in the Steam launch options, for example:

```
WINEDLLOVERRIDES="dsound,dwmapi=n,b" %command%
```

## Compression and size

- Our legacy paks are uncompressed. The writer we use only does uncompressed, unencrypted pak v11. Lua and JSON are
  small, so it doesn't matter.
- Our IoStore containers are written by `retoc to-zen` with its defaults. The stage container is about 450 MB, so
  big content does get big. We have not tested which compression methods the game accepts in mod containers.
  Don't assume Oodle works until you test it.
- For distribution we zip the release with deflate (GameBanana has a file size cap). The zip compresses the
  uncompressed containers for download.

## The DB index: `DB/dblist.txt`

AJ's JSON database (JsonDB) loads **only the files listed in `DB/dblist.txt`**. The vanilla list has about 12,000
entries.

- **Replacing** a vanilla JSON file (same path) needs no dblist change. Our balance pak and CPU combo pak only replace
  files vanilla already lists.
- **Adding** a new JSON file (a new character's params, a new projectile) does nothing until its path is in
  `dblist.txt`. Example symptom: the log shows `Can't find field ... Field:Pl15` and the Customize preview is empty.
- **Only one pak's `dblist.txt` can win.** If two mods each ship their own list, one mod's new files silently
  vanish. We keep exactly one shared copy, owned by one pak. Every other mod adds its lines to that copy through a
  `dblist_add.txt`, and a build script merges them.
- Keep the file's line endings (CRLF) and put new lines next to related ones.
- One more JsonDB note: the initial values in `Common/GaugeParam.json` were ignored when loaded from a loose pak.
  Other files we replaced worked. We don't know why.

## Sound: CriWare

- Cue sheets (`.acb`, as cooked sound assets under `/Game/Sound/...`) go in IoStore like other assets.
- **Streamed wave banks (`.awb`) cannot go in a pak.** The game streams them as loose files from
  `HeroGame/Content/CriWareData/Common/`. A mod that adds a streamed bank has to put the `.awb` there. Deluxe
  hard-links it in at startup and removes it without `-deluxe`. Only add new file names. Don't overwrite vanilla
  banks.
- The ACB checks the AWB's MD5. A bank has to be byte-identical to the one the cue sheet was built against.

## What breaks when you repack

Problems we hit, roughly in order of how often:

| Symptom | Cause | Fix |
|---|---|---|
| 3v3 never loads, or a crash in `FAsyncLoadingThread` | retoc round trip of a working container | rebuild from the UE cook, or ship a small override container |
| New Lua/JSON does nothing | packed into IoStore with `to-zen` | put loose files in a legacy `.pak` |
| New JSON file ignored | not in `DB/dblist.txt`, or another pak's dblist won | one shared dblist; add your lines to it |
| Your override doesn't apply | mount priority: same suffix, name sorts the wrong way | give the overriding pak a higher `_N_P` |
| Map fails to load: `Bad name index 896/658` | a package's name map was truncated when it was edited (658 names written, 914 needed) | after editing a package, check that the name map still covers every index the package uses |
| Pak doesn't load | no `.sig` next to it, or no sig bypass ASI | copy any AJ `.sig`; install the bypass |
| Music cue silent | streamed `.awb` inside the pak, or not byte-identical | put the `.awb` loose in `CriWareData/Common` |
| Merging two containers fails | different container versions, or a container header with a culture map or soft package references | build both with the same retoc version and settings |

## Merging many paks into one

Many small pak sets work, but players dislike 150 files in `~mods`. For releases we merge all our sets into one
`zzz_Deluxe_P.{utoc,ucas,pak,sig}`. The tool is a small Rust program on top of retoc's and repak's libraries. What it
does, in case you want to build the same thing:

- IoStore: copy every chunk byte for byte, with its package store entry. No `to-legacy`/`to-zen` conversion, so
  nothing is lost.
- When two inputs hold the same chunk, keep the one the game would have loaded: higher `_N_P` first, then the
  IoStore name rule above. A package's store entry comes from the container whose export chunk won. Print every
  override whose bytes differ, so you can see conflicts.
- Legacy loose files from every `.pak` go into the merged `.pak`, unchanged.
- Refuse inputs it can't carry: a different container version, or container header extras (culture map, soft
  package references).

We tested the merged set against the split set in a 3v3 with several modded fighters: same meshes, same log. We have
not yet checked every feature with it.

## Checklist for a new mod

1. Cook assets in a UE 5.4 project with the right mount paths (`/Game/...` = `HeroGame/Content/...`).
2. `retoc to-zen --version UE5_4` the cook output, once, into `zzz_Name_P.utoc`.
3. Put Lua and DB JSON in a separate legacy pak, `zzz_Nameloose_P.pak`, mount `../../../HeroGame/Content/`.
4. New JSON files: add their paths to the shared `DB/dblist.txt`.
5. Copy an AJ `.sig` next to each `.pak`/`.utoc` set.
6. To override another mod's pak, give yours a higher `_N_P`.
7. Test in a match. A menu that loads is not enough: many problems only show at match load.
