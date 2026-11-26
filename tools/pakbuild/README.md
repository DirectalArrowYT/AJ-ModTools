# pakbuild

Builds the legacy `.pak` that *MY HERO ACADEMIA: All's Justice* (AJ) reads loose files from: Lua scripts, DB JSON and
`DB/dblist.txt`. It also lists and extracts paks it can read. Python 3.8 or newer, standard library only.

AJ reads Lua and DB JSON only from legacy paks. Cooked assets (`.uasset`) go in IoStore containers instead, built
with [retoc](https://github.com/trumank/retoc). See [packing.md](../../research/packing.md).

## Build

Lay your files out at their game path:

```
mymod/HeroGame/Content/Script/Character/Player/Pl01/...lua
mymod/HeroGame/Content/DB/Character/Player/Pl01/GaugeParam.json
```

Then:

```
python3 pakbuild.py build mymod out/zzz_MyModloose_P.pak
```

This writes `out/zzz_MyModloose_P.pak` and an empty `out/zzz_MyModloose_P.sig`.
Copy both to `HeroGame/Content/Paks/~mods/`.

Options:

| Option | What it does |
|---|---|
| `--dblist FILE` | Your own vanilla `DB/dblist.txt`. New DB JSON files in the tree are added to it, and the merged list goes in the pak. |
| `--dblist-add FILE` | More entries to add, one per line, relative to `DB/` (`#` lines are skipped). Repeatable. |
| `--write-dblist FILE` | Also save the merged list, so you can review it. |
| `--sig-from FILE` | Copy this file as the `.sig` instead of writing an empty one. |
| `--no-sig` | Don't write a `.sig`. |
| `--crlf` | Convert `.lua`, `.json` and `.txt` line endings to CRLF, like AJ's own files. |
| `--mount M` | Mount point. Default `../../../HeroGame/Content/`. `../../../` also works. The tool packs the files under the matching folder of the tree. |

## DB/dblist.txt

AJ only loads the DB JSON files named in `DB/dblist.txt`.

- Replacing a vanilla file needs no dblist change. Don't pass `--dblist`, and the pak holds no dblist.
- Adding a new file needs a dblist entry. Pass `--dblist` with the `dblist.txt` from your own game export. Each new
  line goes after the last line from the same folder. CRLF line endings are kept. If every file is already listed,
  no dblist goes in the pak.
- Only one pak's `dblist.txt` wins in game. If you make several paks that add files, give one of them the list and
  pass the other paks' entries with `--dblist-add`.
- Never share a `dblist.txt` file in your release folder or repo. It is a game file. Players' mods only need the pak.

Get the vanilla list from `HeroGame-Windows.pak` with FModel or UnrealPak (this needs the game's AES key; this tool
does not).

## Names and load order

- End the name in `_P` (`zzz_MyMod_P.pak`). `_P` paks load over the base game.
- A number before `_P` raises priority: `_P` < `_2_P` < `_3_P`. Use `zzz_MyMod_2_P.pak` to override another mod's
  files. This is the reliable way to stack mods.
- `zzz_` is a convention so mod paks sort after the vanilla paks. It does not order mods against each other.
- Don't rely on name order between paks with the same suffix. Use the number.
- A common pattern is two pak sets per mod: `zzz_MyMod_P.{utoc,ucas,pak,sig}` for assets and
  `zzz_MyModloose_P.{pak,sig}` for Lua and JSON.

## The .sig file

AJ checks pak signatures. Mod paks need an ASI loader and a signature-bypass ASI in `HeroGame/Binaries/Win64/`. With
those in place, the game only checks that a `.sig` with the same base name exists, not what is in it. Modders usually
copy any `.sig` from the game. If an empty `.sig` does not load for you, use `--sig-from` with a copy of one of the
game's `.sig` files.

## List and extract

```
python3 pakbuild.py list out/zzz_MyModloose_P.pak
python3 pakbuild.py extract out/zzz_MyModloose_P.pak unpacked/
```

`list` prints every file and checks the index hashes, the path hash index and each file's SHA-1. It exits with 1 if
something is wrong. Use it after a build as a round-trip check. `extract` writes the files, relative to the mount
point.

## Limits

- Pak version 11 only (UE 5.x, which is what AJ uses).
- Writes uncompressed and unencrypted paks. AJ loads those. Lua and JSON are small, so compression doesn't matter.
- Reads only unencrypted indexes, so it cannot open the vanilla `HeroGame-Windows.pak`. It lists compressed entries
  but does not extract them.
- No AES key is used or needed.

## Test

```
python3 test_pakbuild.py
```

The test builds a pak from tiny synthetic files and reads it back.

## License

MIT. See [LICENSE](LICENSE).
