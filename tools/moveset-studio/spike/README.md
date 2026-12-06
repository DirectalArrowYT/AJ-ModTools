# Moveset Studio phase 0 spikes

Throwaway Python (standard library only) that checks the data joins up before the app is built.
Both read your own game through `fmcli` (FModel's headless CLI). No game files are written here.

| Script | What it does |
|---|---|
| `move_timeline.py Pl02 Melee` | One move's whole timeline: Lua steps and anim ids per function, each montage's sections and notifies in seconds and game frames (after `ANS_AnimSpeed`), AttackParam hitboxes per step, DamageParam rows |
| `fx_census.py --list ls.txt` | Counts what AJ's effects use: Niagara vs Cascade, CPU vs GPU emitters, renderers, data interfaces, VM external functions, Cascade modules |

Set `FMCLI` or pass `--fmcli`. On Linux both run fmcli under `systemd-run --user --scope -p MemoryMax=6G`.
Results are in `../DESIGN.md`, "Phase 0 results".
