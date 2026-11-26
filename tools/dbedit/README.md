# dbedit

Applies number and value changes to *MY HERO ACADEMIA: All's Justice* (AJ) DB JSON files from a plain text list.
Each change names the vanilla value it expects. If your export holds a different value (for example after a game
patch), the tool stops and writes nothing. Python 3.8 or newer, standard library only.

The output is a folder ready for [pakbuild](../pakbuild/), and a list of the changes.

## Use

1. Export `HeroGame/Content/DB` from your own game with FModel (JSON as it is).
2. Write an edit file (below).
3. Run:

```
python3 dbedit.py apply edits.txt --db export/HeroGame/Content/DB --out build/
python3 ../pakbuild/pakbuild.py build build/ out/zzz_MyBalance_P.pak
```

`--db` takes the `DB` folder, or a folder that holds `HeroGame/Content/DB`. Edited files go to
`build/HeroGame/Content/DB/...`. Only edited files are written.

Options:

| Option | What it does |
|---|---|
| `--check` | Check every old value and print the changes. Write nothing. `--out` is not needed. |
| `--changes FILE` | Also save the changes list to a file. |
| `--locale DIR` | Folder with `ajlocale.py`, for English key names. By default it uses `../../locale` next to this tool, if it is there. |

To look up values while you write edits:

```
python3 dbedit.py show Character/Player/Pl01/GaugeParam.json "Health" --db export/HeroGame/Content/DB
```

## Edit file

One change per line: `[FILE] PATH OLD -> NEW`.

```
# Lines starting with # are comments.
== Izuku Midoriya (Pl01)
* Lines starting with * are notes. They go in the changes list as they are.

# A file for the lines below it. Paths are relative to DB/.
@ Character/Player/Pl01/GaugeParam.json
Health.ゲージ最大量  300 -> 320

# Or put the file at the start of the line.
Character/Player/Pl01/Attack/Melee/DamageParam.json  地上格闘1.Group_Basic.DamageValue  7 -> 8
```

- `FILE` is relative to `DB/`. A leading `DB/` or `HeroGame/Content/DB/` is fine too.
- `PATH` walks into the JSON. `.` goes into an object, `[N]` into a list (`格闘.地上[0].ダメージ`).
- Keys may hold spaces: `地上個性2 フィニッシュ.Group_Basic.DamageValue 30 -> 36`.
- Several keys at once: `{地上格闘1,地上格闘2}.Group_Basic.DamageValue 7 -> 8`.
- Several list entries: `[0,2]`, or `[*]` for all. Every match must hold the old value.
- Put a key in `"..."` if it holds `.`, `[` or `{`.
- `OLD` and `NEW` are single words. Put a value with spaces in `"..."`.
- `==` lines start a section in the changes list.

Values:

- Most AJ values are text, like `"250"` or `"False"`. Write them without quotes: `250 -> 280`, `False -> True`.
  The new value stays text.
- If the value is a JSON number or `true`/`false`, the new value is written as the same type.
- Full-width and half-width forms match, so `（垂直）` and `(垂直)` find the same key.

English key names work if the locale is found. Each English segment is matched against the English name of the keys
in the file:

```
Character/Player/Pl01/AttackParam.json  Melee.Ground[0].Damage  120 -> 100
```

The changes list shows the Japanese path, with the English next to it when the locale is loaded. If an English name
matches more than one key, use the Japanese one.

## Errors

All problems are listed at the end, with the line number. Nothing is written if there is any problem:

- the old value does not match your export;
- a file or key does not exist;
- the same value is edited twice;
- a file has duplicate keys (rewriting it would lose data);
- the new value does not fit the type (text in a number field).

## Limits

- It edits values that exist. It does not add or remove keys or list entries.
- A file is rewritten whole. Its BOM, line endings and indent are kept, but spacing on one-line objects changes,
  and JSON numbers may be written in Python's style (`1e-05`). Values stay the same.
- A file in your output replaces the vanilla file whole in game. If two mods ship the same file, only one wins.
  See [packing.md](../../research/packing.md).
- New DB files need a `DB/dblist.txt` entry. Use pakbuild's `--dblist` for that. Edited vanilla files don't.

## Test

```
python3 test_dbedit.py
```

The test runs on tiny synthetic files, with Japanese keys and a wrong old value on purpose.

## License

MIT. See [LICENSE](LICENSE).
