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
- [ ] Retime clip notifies (effects, sounds, face changes) (maintainer, 2026-12-05)
  Missing: they live in the AnimSequence. It needs the same retoc/uatool round trip as montages.
- [ ] ActionAttackParam / CustomizeAttackParam panels (maintainer, 2026-12-05)
- [ ] Export without Python (port dbedit and pakbuild into the app) (maintainer, 2026-12-05)
- [ ] Neither export has been loaded in the game yet (maintainer, 2026-12-05)
  Wanted: the first in-game test of a DB pak plus a timing container.

## Done
