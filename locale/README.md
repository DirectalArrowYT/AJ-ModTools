# English locale for All's Justice scripts and data

All's Justice's Lua scripts and DB json files were written by Japanese developers. Almost every Lua file has Japanese
comments, and most parameter names are Japanese, for example
`Melee.空中[0].追従終了後のホーミング性能.最終速度（垂直）`. This tool adds English to your own export of the game.

The locale files hold no game text:
- `lines.tsv` holds English keyed by a fingerprint of each Japanese comment or value: the first 16 hex digits of the
  SHA-1 of the NFKC-normalised text.
- `terms.tsv` is a glossary of the short terms that make up parameter names (`半径` = Radius).

The Japanese comes from your own export.

## Use

Export `HeroGame/Content/Script` and `HeroGame/Content/DB` with [FModel](https://fmodel.app/) (Lua and json as
they are), then run the tool with Python 3.8 or newer:

```
python ajlocale.py annotate <export>/HeroGame/Content <out>
```

- Each `.lua` file is copied to `<out>` with `-- EN: ...` added to every line that has Japanese: the comment in
  English, and the English name of each Japanese parameter key the line reads.
- Each DB `.json` gets a `.en.json` copy with its keys and Japanese values in English. These copies are for reading
  only. The game reads the Japanese keys, so mods must keep using them.

```
python ajlocale.py lookup "格闘.空中[0].追従.追従終了時 攻撃ヒット済み 慣性減速率"
Melee.Air[0].Tracking.Tracking End (Attack Hit) Inertia Decel Rate
```

## Missing English

`python ajlocale.py missing <export>/HeroGame/Content` lists the Japanese that has no English yet, as
`kind  fingerprint  japanese`. To add English, put a `fingerprint<TAB>english` line in `lines.tsv` (comments and long
values) or a `japanese<TAB>english` line in `terms.tsv` (short terms). Don't put full Japanese comments in
`terms.tsv`.

## Terms

| Japanese | English |
|---|---|
| 覚醒 | Rising (`Awaking` in code) |
| プルスウルトラ | Plus Ultra |
| 個性 | Quirk |
| 連携 | Tag (attack with a partner) |
| 格闘 | Melee |
| 弾 | Projectile |
| 背景当たり | Stage Collision |
| 追従 | Tracking |

The first English pass was machine-assisted and spot-checked. Corrections are welcome.
