# dxbcdiff

Small Python tools for pulling the inline D3D11/12 SM5 shaders (DXBC) out of cooked UE 5.4 material assets and
comparing them. Used for [experiments/shader-diff-b](../../experiments/shader-diff-b/README.md).

Cooked materials keep their shaders as `{i32 compressed size, bytes, i32 size, u8 frequency}` entries
(frequency 0 = vertex, 3 = pixel), compressed with Oodle. Legacy cooks keep them in the `.uexp`, IoStore
extractions in the `.uasset`. The Oodle library isn't included: set `OODLE_LIB` to the game's own
`liboodle-data-shared.so` or `oo2core_9_win64.dll`.

| Script | Use |
|---|---|
| `ex2.py` | `shaders(path)` → list of (frequency, DXBC bytes). Scans the file for entries. |
| `rawdump.py <asset>` | Prints each entry's header (packed resource counts) and trailing data (bound uniform buffers). |
| `ps_targets.py <assets...>` | Counts pixel shaders by output targets and whether they read particle interpolants. |
| `dxbc.py <file.bin>` | Chunk list, input/output signatures, RDEF if present. |
| `summ.py <dirs...>` | Signatures of every `.bin` in a directory. |
| `dxdis.py <file.bin>` | SM5 disassembler (the opcodes these shaders use). |
| `emu.py`, `vscmp.py a.asm b.asm "o3=o4" [runs]` | float32 emulator. Runs two disassemblies on the same random inputs and compares outputs bit for bit. Needs numpy. |

Run them with `python3 -I` from another directory when the assets come from elsewhere.
