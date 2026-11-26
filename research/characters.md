# Characters in All's Justice

Research notes from the AJ Deluxe Edition mod. For modders who know FModel and UE basics.

This page covers how the game finds a fighter, where a fighter's files live, how we added new fighters
and clones, and what went wrong on the way. Lua is in `lua.md`. Move ids and DB files are in
`commands-and-attacks.md`. Tables and `dblist.txt` are in `datatables.md` and `packing.md`.

## 1. Fighters are numbers

Every fighter has a numeric id. The game builds almost every path from it with `Pl%02d`
(`Pl02`, `Pl160`). A few GUI paths use `Pl%03d` (`CharaName_Pl015`). The enum is `ECharacterId`,
a uint8, so ids run 0..255.

Ids from the vanilla roster. Names marked "?" are our best guess.

| Id | Fighter | Id | Fighter |
|---|---|---|---|
| 01 | Deku | 32 | Gang Orca |
| 02 | Bakugo | 33 | Fat Gum |
| 03 | Uraraka | 34 | Overhaul (Chisaki) |
| 04 | Todoroki | 36 | Rappa |
| 05 | Iida | 37 | Twice |
| 06 | Tsuyu (Asui) | 38 | Mr. Compress |
| 07 | Kaminari | 39 | Shigaraki |
| 08 | Kirishima | 41 | Deku + Eri (Full Cowl 100%) |
| 09 | Jiro | 43 | Hawks |
| 10 | Yaoyorozu | 44 | Gentle Criminal |
| 11 | Tokoyami | 45 | Hatsume |
| 12 | All Might | 46 | Kendo |
| 13 | Eraser Head (Aizawa) | 47 | Tetsutetsu |
| 14 | Gran Torino | 48 | Nomu |
| 16 | All For One | 57 | Aoyama |
| 17 | Dabi | 58 | Present Mic |
| 18 | Toga | 59 | Mt. Lady |
| 19 | Stain | 60 | Kurogiri |
| 20 | Muscular | 61 | High-End |
| 22 | Inasa Yoarashi | 203 | One For All Deku (final) |
| 23 | Endeavor | 204 | Sero |
| 24 | Mirio | 205 | Ojiro |
| 25 | Nejire | 206 | Sato |
| 26 | Amajiki | 207 | Hagakure |
| 27 | Ashido | 208 | Shoji |
| 28 | Mineta | 209 | Koda |
| 29 | Camie | 211 | Best Jeanist |
| 30 | Shishikura | 212 | Edgeshot |
| 31 | Sir Nighteye | 213 | Mirko |
| | | 214 | Armored All Might |
| | | 215 | Shigaraki (final) |
| | | 216 | All For One (awakened) |
| | | 217 | Dabi (Fire of Destruction) |
| | | 221 | Monoma |
| | | 222 | Lady Nagant |
| | | 224 | Star and Stripe |
| | | 225 | Deku (Overlay) |
| | | 229 | Nana Shimura |
| | | 249 | All For One (Shigaraki) |

Other ids we met:

| Id | What we saw |
|---|---|
| 15 | Shigaraki in the black suit. AJ has a placeholder Pl15; the full fighter exists only in OJ2 data. |
| 21, 42, 200, 202, 250 | Deku variants. 250 is uncertain (one note says half-naked Deku, another a Rising form). |
| 56 | DLC slot, identity unknown. |
| 90 | Fat Gum (thin form). |
| 93 | La Brava (partner character, no full kit). |
| 240 | Kirishima (Unbreakable). |
| 243, 251 | Shigaraki variants. 251 is a boss. |
| 244, 245 | Actors the game swaps in for AFO's rewind. |
| 246 | A Rising form. Uncertain which fighter. |
| 247 | Toya. |
| 248 | Unused slot. |
| 252 | Spinner boss (`ECharacterId::SpinnerScaleMail`). |

Some fighters borrow another fighter's id for parts of their data. Overlay Deku (225), OFA Deku (203)
and 250 reuse Deku's (01) camera and sound folders in places. Final Shigaraki (215) and 249 reuse 39.
Awakened AFO (216) uses 16, and Dabi 217 uses 17. Check FModel before you assume a fighter has its own copy.

## 2. Where a fighter's files live

Replace `NN` with the id.

### Cooked assets (IoStore)

| What | Path under `/Game/` |
|---|---|
| Mesh | `Character/Player/PlNN/Model/PlNN_100/Mesh/SK_plNN_100` (also `_000`) |
| Materials | `Character/Player/PlNN/Model/PlNN_100/Mat/MII_PlNN100_<slot>` |
| Skeleton | `SK_pl00_001_Skeleton` (all fighters share one skeleton) |
| Anim BP | `ABP_PlNN` |
| Animations, montages | `Character/Player/PlNN/Animation/` (`AM_*` montages) |
| Anim table | `Character/Common/AnimTable/DA_AnimTable_PlNN` |
| Rising begin camera | `Sequencer/Player/PlNN/PlNN_sp000_cam` |
| PU camera | `Sequencer/Player/PlNN/PlNN_pu000_cam` |
| Intro / win camera | `Sequencer/Player/PlNN/PlNN_ev010_cam`, `PlNN_ev011_cam` |
| Team (trio) cameras | `Sequencer/Trio/0N/pu60N_cam`, `ev60N_cam` |
| Effects | `Effect/PlNN/Effect/NS_ef_PlNN_*` |
| Rising aura | `Effect/PlNN/Effect/NS_ef_PlNN_Awakening_aura_part_001`, `DT_AwakingAuraParam_PlNN` |
| Voice | `Sound/en/VoPlNN/VoPlNN` and `Sound/ja/VoPlNN/VoPlNN` (cue sheet, then cue assets `VoPlNN<cue>`) |
| SFX | `Sound/SePlNN/SePlNN` |
| Command list (menu) | `DT_CommandListPlNN` |

GUI art paths:

| What | Path under `/Game/GUI/` |
|---|---|
| HUD icons | `T_ui_HUD_icon_Main_L_PlNN`, `T_ui_HUD_icon_Main_R_PlNN` (plus masks) |
| Portrait | `T_ui_com_ui_Chrimg_PlNN` |
| Banner pose | `Common/Texture/BannerPose/T_ui_com_BannerPose_plN_0012` |
| Select icon | `T_ui_ingame_VsCharSelect_CharaIcon_PlN` |
| Select name | `Ingame/VsCharSelect/Texture/CharName/T_ui_ingame_VsCharSelect_CharaName_Pl%03d` |
| HUD name | `Ingame/Hud2/Texture/name/PlN/T_ui_hud_ui_Chrname_PlN` |

The game builds material names by swapping `Pl<id>100` into the name. Mirio's slots are lower case
(`MII_pl…`), so a rename that assumes upper case misses them.

### Lua and JsonDB (loose, legacy pak)

| What | Path under `HeroGame/Content/` |
|---|---|
| Battle entry script | `Script/Character/Player/PlNN/Battle/Initial.lua` |
| Per-fighter settings | `Script/Character/Player/PlNN/Battle/BattleSetting.lua` |
| Attack scripts | `Script/Character/Player/PlNN/Battle/Action/Attack/ActionAttack<Name>.lua` |
| Shared actions | `Script/Character/Player/Common/Battle/...` |
| Fighter data | `DB/Character/Player/PlNN/*.json` |
| Attack data | `DB/Character/Player/PlNN/Attack/<Name>/*.json` |
| Customize camera | `DB/InGame/Customize/PlNN/CustomizeCamera.json` |

The game reads Lua and DB files only from a legacy `.pak`. Cooked assets must be IoStore
(`.utoc`/`.ucas`). See `packing.md`.

### DataTables that list fighters

| Table | Role |
|---|---|
| `DT_VsCharSelect` | Character select grid. One row per cell. Vanilla rows are `0`..`71`. The grid follows row order. Row fields include the name label, `ECharacterId` and `EVsCharCategory`. |
| `DT_CharacterIdleRelax` | Idle poses. |
| `DB/Item/DT_01`, `DT_06`, `DT_07`, `DT_12`..`DT_17` | Poses, costumes, banner poses, voices. A fighter with no rows has nothing to pick in Customize. |

## 3. How a fighter loads

1. The select row gives an `ECharacterId`.
2. The game spawns the pawn class for that id (`APlNN<Name>`, e.g. `APl02Bakugo`). Many fighters have
   native code in that class (Bakugo's gadgets, Mirio's permeation, Hawks' feathers, Monoma's copy).
3. Lua runs `Script/Character/Player/PlNN/Battle/Initial.lua`. Each fighter gets its own Lua state.
4. JsonDB reads `DB/Character/Player/PlNN/...`, but only files listed in `DB/dblist.txt`.
5. Assets load by the paths above. Montages are found through `DA_AnimTable_PlNN`.

## 4. Adding fighters

We used three methods.

### 4a. Fill an empty or placeholder slot (Pl15 black-suit Shigaraki)

AJ ships a placeholder Pl15. OJ2 data has the full fighter. We brought it in as its own pak:

- Mesh, materials, montages and cameras from OJ2, cooked for UE 5.4, as a separate IoStore pak.
  We did not rebuild the main pak.
- Lua and DB under `Pl15`, plus every new DB file listed in `dblist.txt`.
- Rising action: set `エクストリームアクションの種類` in `CharacterParam.json` to
  `EExtremeActionType::CounterStep` and copied Pl39's `ExtremeAction` DB folder and Lua.
- Missing voice cues: we made stand-in cue assets. The voice pak needed a `_2` suffix to mount above
  the base one. When you edit an ACB, update the bulk data size and offset too.
- Costumes 100 and 1300 had no mesh, so those fell back to another costume.

### 4b. Clones: a new id on top of an existing fighter

A clone gets its own id and borrows everything else from a base fighter. This needs a native plugin.
Ours reads `clones.txt`:

```
# <clone id> <base id> [EnumName]  # comment
160 2   ClusterBakugo
166 24  TechMirio
```

Clone ids must be 100..254 and not used by the game. Every lookup tries the clone's path first and
falls back to the base. So a clone ships only the files it changes. The plugin redirects:

| Lookup | Behaviour |
|---|---|
| Lua (`LoadFileToString`) | `PlCLONE/...` first, then `PlBASE/...` |
| JsonDB files | Same, and the clone's lines are merged into `dblist.txt` |
| Assets (`StaticLoadObject`) | Clone path first, then base |
| Pawn class | The base's `APlNN` class (falls back to Deku if missing) |
| Anim enum | The base's `EPlNN<Name>AnimationId` |
| `ECharacterId` | Clone names added so DataTables accept them |
| Select icon, GUI art, name text | Clone first, then base |
| Default costume | The base's `_100` mesh group (not `_000`) |
| Costume materials | Renamed to the clone's `Pl<id>100` |
| Customize items | Ownership and item sets copied from the base |
| Sequencer cameras | Built with Printf, not `StaticLoadObject`, so they are redirected separately |

Without a `clones.txt` line the roster row does nothing.

Clones only work when both players run the mod. A vanilla game cannot spawn a clone id.

Clones we shipped:

| Clone | Base | Notes |
|---|---|---|
| 160 Cluster Bakugo | 02 Bakugo | Was on unused slot 248 first. That host had stubbed Bakugo natives, so gadget code failed. Moving onto a real `APl02Bakugo` fixed it. |
| 161 Copy Monoma | 221 Monoma | Twin system and quirk copy. See below. |
| 162 Spinner | 252 Spinner boss | Stain's moves on the boss model. |
| 163 Re-Destro | 16 AFO | New model. |
| 166 Tech Mirio | 24 Mirio | Ultra Rumble moves. |
| 164 OFA Bakugo, 167 Ibara | 02, 06 | Unfinished. |

### 4c. The shared roster

Several mods add cells to `DT_VsCharSelect`. Only one pak can ship that table (two paks with the same
file do not merge; the later one wins). So each mod ships a small `roster_add.json` and one tool builds
the shared table:

```json
{"mod": "ClusterBakugo",
 "rows": [{"row": "160", "id": "ClusterBakugo", "after": "1", "label": "Cluster Bakugo"}]}
```

`after` places the cell after an existing row. `category` is optional. Item rows use the same idea
(`items_add.json`). Never ship `DT_VsCharSelect` in your own pak.

## 5. Notes per fighter

**Tech Mirio (166 on 24).** Moves are Ultra Rumble clips. We took AJ montages as templates (they keep
notifies, hitboxes and cancels) and swapped in the UR clips. New moves use spare anim keys (see
section 6). We shipped Pl24's full DB under Pl166. Without the `dblist.txt` lines his Q2 fired nothing.
Super armor came from Lua `state.SetSuperArmorForAttack(-1.0)`, capsule size from
`character.ChangeCharacterCapsuleSize`. Cascade emitters with `DetailModeBitmask` 7 did not show on
Epic quality; adding bit 8 fixed it. Looping UR effects needed lifetime caps.

**Cluster Bakugo (160 on 02).** Full DB under Pl160. Projectile rows that borrowed a Niagara donor
crashed with Cascade systems, so use a donor of the same type. His HUD counter uses the special move
count field (see `lua.md`).

**Spinner (162 on 252).** The boss had no select icons, so his cell showed a random fighter until we
added them. He had no Customize items either. Lua can only play `EBattleAnimId` and the base's own
anim enum, so his moves went on spare keys. Stain's bleed needs Stain's native class, so Spinner
cannot have it.

**Re-Destro (163 on 16).** Model work only. Outline width is vertex colour R: 127 is full width, 0 is
none, 255 is too thick. Keep bone and material names when you re-export. Textures are named
`T_pl163_100_*`.

**Copy Monoma (161 on 221).** Twins use the transform system Toga uses (`CharacterTransformComponent`).
The quirk copy converts other fighters' Lua and DB into Pl161 at build time. DB rows are renamed
`Copy <Pl> <name>` and projectiles `PrjCopy_<Pl>_*`. Each copied kit runs in its own Lua environment.
Copied moves that call another fighter's natives are stubbed. A watchdog ends any copied move after
600 frames. La Brava (93) crashes when copied. Hatsume and Armored All Might have no quirk to copy.

**OFA Bakugo (164 on 02).** Hand-built model, Rising materials from Deku. Effect paths
`/Game/Effect/Pl164/Effect/...` work because the clone loader tries the clone's aura path first.

**OFA Deku Fa Jin (203, not a clone).** New moves on Pl203's `ExMelee`, `ExUnique1` and `Unique2`
scripts. New damage rows (`地上特殊格闘(発勁)`, `地上個性3(発勁)`). A row for the spare parkour key `pc090`
(already in the native enum) was added to `DA_AnimTable_Pl203`, pointing at a new montage. A row
works when its key is in the enum; a new key name does not.

## 6. Pitfalls

- **Anim keys are native.** The `EPlNN<Name>AnimationId` and `EBattleAnimId` enums are compiled in.
  A key you add to `DA_AnimTable` never reaches the game. Reuse keys that exist in the enum but are
  unused: parkour keys `pc014`..`pc072` (only adventure mode plays them), unused `sa060`..`sa067`,
  `sp010`, or the fighter's own enum keys that are missing from its table.
- **Montages are found by object name.** Spinner got a copy of Stain's montage with the same name and
  froze. Rename copies.
- **Notifies at 0.0 s never fire.** Put them at 0.02 s or later.
- **Missing `AN_ChangeSection`.** Pl15's air Q2 waited for a section change the OJ2 montage did not
  have, and soft-locked. We added a 20-frame fallback in Lua.
- **`dblist.txt`.** A new DB file is ignored unless listed. A listed file that is missing costs about a
  second at boot and logs errors. Only one pak can override `dblist.txt`, so all mods share one copy.
- **JsonDB reads nodes whole.** If a clone ships part of `Projectile`, the rest is gone. Ship the base's
  full DB set for any node you touch.
- **Clone DB rows named like the base's are ignored.** Use new names.
- **Unused bones.** Pl15's corrective bones were not driven by the anim BP and stayed at 0.05 scale,
  which made spikes. Check every bone in the mesh is driven or weighted to zero.
- **Patch paks for meshes.** Mount order and AnimInstance problems came from patch paks. Test the
  fighter alone with only your pak.
- **Some paks must not be round-tripped** through retoc's legacy and zen formats. It broke an anim BP
  load and 3v3 loading for us. Rebuild from the editor instead.
- **`ParkourEffect.CreateAttachEffect` from `Initial.lua`** does not attach. The effect sits at the world
  origin. Call it from an action.
- **Effects from `ParkourEffect.CreateEffect`** stay in the world until you destroy them.
- **Voice cue names.** Copied moves look up `VoPl%02d%s` from the fighter id, so a clone needs cue
  assets under its own id or a fallback.
- **Online.** Changed DB values and Lua desync against a player without the same files.
