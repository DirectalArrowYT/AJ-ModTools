# Commands, attacks and move data in All's Justice

Research notes from the AJ Deluxe Edition mod. For modders who know FModel and UE basics.

A button press goes through four layers:

1. **Command** (`ECommandId`): what the input reader saw (`Unique1`, `PushUnique2`, `Awaking`).
2. **Attack** (`EAttackId`): which move that command starts (`Unique1`, `PlusUltra1`).
3. **Lua action**: `ActionAttack<Name>.lua` runs the move (see `lua.md`).
4. **DB folder**: `DB/Character/Player/PlNN/Attack/<Name>/` holds its numbers.

The attack name is the same string in all three of the last layers. Learn that name and you can find
everything for a move.

## 1. Inputs and names

Players, the game files and our notes all use different names. Pad layout is Xbox.

| Input | Player name | Our short name | Attack / Lua / DB name |
|---|---|---|---|
| X | Melee (combo) | A | `Melee` |
| Y | Quirk 1 | Q1 | `Unique1` |
| B | Quirk 2 | Q2 | `Unique2` |
| stick + Y | Quirk 3 | TQ1 | `ExUnique1` |
| stick + B | Quirk 4 | TQ2 | `ExUnique2` |
| hold Y / hold B | charged Quirk | | `UniqueCharge1`, `UniqueCharge2` |
| RB + Y | Counter attack | CA | `ExMelee` |
| RB + X | Unblockable | UB | `Unguardable` |
| RB + B | Plus Ultra | PU | `PlusUltra1` |
| R3 | Rising | | `Awaking` |
| RB + A while in Rising | Rising action | | `ExtremeAction` |
| Rising escape | | | `DamageEscape` |
| LT / RT | Tag / Sidekick | | `Sidekick1`, `Sidekick2` (commands); `SidekickAttack` |
| A | Jump | | `Jump` |
| RB | Guard | | `Guard` |

Q1 fires when the button is released, or after about 1.06 s if it is held.

"PU2" in our notes means OJ2's `PlusUltra2` hit-confirm cinematic, which we used for Rising PUs. The
three-bar team PU is `SuperPlusUltra` / `ExSuperPlusUltra`. AJ has one script per team leader
(`ExSuperPlusUltraN`). How vanilla maps the player-facing PU levels to bar costs is uncertain; we did
not confirm it.

The PU gauge is 240 per bar, 720 for three bars.

### Other attack names

Folders we saw under `Attack/`:

| Name | Use |
|---|---|
| `Melee`, `ExMelee`, `Unguardable` | Combo, counter attack, unblockable |
| `Unique1`, `Unique2`, `ExUnique1`, `ExUnique2` | Quirks |
| `UniqueCharge1`, `UniqueCharge2` | Held Quirks |
| `PlusUltra1`, `PlusUltra2` | PU, and the OJ2-style hit-confirm PU |
| `SuperPlusUltra`, `ExSuperPlusUltra` | Team PU |
| `BlowDownPlusUltra1` | PU variant (we did not use it) |
| `Awaking`, `ExtremeAction`, `DamageEscape` | Rising, Rising action, Rising escape |
| `GuardCancel` | Guard cancel |
| `TagCombo`, `TagComboConfirm` | Tag combo |
| `CounterAction1`, `CounterAction2` | Counters |
| `Customize1`, `Customize2` | Customize moves |
| `EventAction1`..`3` | Story or event moves |
| `AdditionalAction1`..`9` | Extra moves and variants (Kaminari's Q2 variant, Toga's `AdditionalAction8`, Mirio's `AdditionalAction1`/`2`) |
| `SidekickAttack` | Sidekick assist |

Not every fighter has every folder.

## 2. Numbers we know

Values seen in the engine. Others we did not check.

| `EAttackId` | Value |
|---|---|
| `Unique1` | 4 |
| `Unique2` | 5 |
| `ExUnique1` | 6 |
| `ExUnique2` | 7 |
| `PlusUltra1` | 10 (0x0a) |
| `ExSuperPlusUltra` | 14 (0x0e) |
| `Awaking` | 22 (0x16) |
| `DamageEscape` | 23 (0x17) |
| `ExtremeAction` | 25 |

A fighter in a transformed state cannot start attacks 4..10 or 24..25. What 24 is, we do not know.

| `ECommandId` | Value |
|---|---|
| `PlusUltra1` | 45 (0x2d) |
| `Awaking` | 47 (0x2f) |
| `DamageEscape` | 48 (0x30) |
| (three-bar team PU path) | 65 (0x41), name uncertain |

`Awaking` (command 0x2f) starts `Awaking` (attack 0x16). `DamageEscape` (0x30) starts attack 0x17.

`ECommandId` names we used in Lua and DB:
`Melee`, `PushMelee`, `Unique1`, `Unique2`, `PushUnique1`, `PushUnique2`, `Unique1Trigger`,
`Unique2Trigger`, `Unique1Release`, `Unique2Release`, `ExUnique2`, `Dash`, `DashPress`,
`DashContinue`, `Jump`, `PushJump`, `PressJump`, `JumpEnd`, `Guard`, `GuardTrigger`, `GuardEnd`,
`Sidekick1`, `Sidekick2`, `PressSidekick1`, `PressSidekick2`, `Awaking`, `DamageEscape`.

## 3. DB files

All under `HeroGame/Content/DB/Character/Player/PlNN/`. The files are JSON with Japanese key names.
JsonDB only loads files listed in `DB/dblist.txt` (see `packing.md`). A file replaces the vanilla file
whole; there is no merge.

### Fighter files

| File | Holds |
|---|---|
| `ActionParam.json` | Movement: run (`走り`), jump (`ジャンプ`), air jumps (`空中ジャンプ`), dash (`ダッシュ`), air chase (`空中追従`), dodge (`ドッジ`, with gauge cost `ゲージ消費量` and `チャージ時間`), Sidekick swap and entry (`サイドキック交代`, `サイドキック登場`). |
| `CharacterParam.json` | PU gauge rates, Rising aura on/off (`覚醒オーラ有効`), capsule size (`Radius`, `HalfHeight`), camera, foot IK, Sidekick behaviour (`サイドキック時の行動タイプ`), Rising action type (`エクストリームアクションの種類`, e.g. `EExtremeActionType::LandingAttack`, `EExtremeActionType::CounterStep`). |
| `GaugeParam.json` | Gauges: Health (max and start, e.g. 400), Sidekick, GuardBreak, Armor, ForcedBlow, ComboPower. Uses `EReloadGaugeType` and `EUseRequirements`. |
| `CommandList.json` | Command list data. |
| `EasyInputMode.json` | Easy input: `Mode[0].Ground[...]` lists of `{"Command": "ECommandId::Melee"}`. |
| `AIComboList.json` | CPU combo routes. Also `...Awaking`, `...Transform` and `...Adventure` variants. |
| `2DResources.json` | UI resources. |
| `CustomizedAttackLimitPreference.json` | Limits for Customize moves. |
| `Projectile/Prj*.json` | One file per projectile. |

We saw that `Common/GaugeParam.json` start values were ignored when shipped loose. Uncertain why.

### Attack files: `Attack/<Name>/`

| File | Holds |
|---|---|
| `ActionAttackParam.json` | How the fighter moves per step. |
| `AttackParam.json` | Hitboxes per step. |
| `DamageParam.json` | What a hit does. Rows by name. |
| `CustomizeAttackParam.json` | Customize settings. |

**`ActionAttackParam.json`** is a list of steps under `<Name>.地上[i]` (ground) and `<Name>.空中[i]`
(air). Lua picks a step with `Attack.InitializeActionAttack(i)`. Fields we edited:

| Key | Meaning |
|---|---|
| `旋回` | Turning |
| `追従` | Tracking: `移動時間` (time), `最大速度` (max speed), `最大距離` (max distance), `停止距離` (stop distance), `追従範囲外でも移動はさせる` (move even out of tracking range) |
| `慣性` | Inertia |
| `ホーミング限界角度` | Homing angle limit (`Pitch`) |
| `スーパーアーマー` | Super armor |
| `敵追い越しチェック` | Overshoot check |

A move that can start in the air needs a `空中` list. Our Pl15 air Q3 did nothing until we added one.

**`AttackParam.json`** is keyed by step: `<Name>_Ground_1`, `<Name>_Air_1`, ... (1-based, so step
index 7 is `_Ground_8`). Each has a `コリジョン` list. Each entry has `ダメージ設定` (the
`DamageParam` row name), `ソケット` (bone), `形状` (shape, e.g. `球` sphere), `半径` (radius) and
`相対座標` (offset).

**`DamageParam.json`** rows are named in Japanese, e.g. `地上格闘3` (ground melee 3). Fields:

| Group / key | Meaning |
|---|---|
| `Group_Basic.DamageValue` | Damage |
| `Group_Basic.DamageType` | `AlwaysWeak`, `Strong`, `DirectSticked` (bury), ... |
| `Group_Basic.DamagePower`, `AdditionalFrame` | Knockback and extra hitstun |
| `Group_Basic.ComboPower`, `GravityRate` | Combo scaling, fall speed |
| `Group_Basic.Unguardable`, `GuardBreakValue`, `StunValue` | |
| `Group_HitSlow` | Hit stop |
| `Group_Direction` | Knockback direction |
| `属性`, `連続ヒット`, `ヒットエフェクト種類`, `カメラ振動` | Element, multi-hit, hit effect, camera shake |

New moves need new row names. A clone row with the same name as a base row is ignored.

Customize cameras are in `DB/InGame/Customize/PlNN/CustomizeCamera.json`.

## 4. How it connects

```
pad input
  -> ECommandId (Unique1)                 native input reader
  -> EAttackId  (Unique1)                 native command -> attack map
  -> OnBeginFunction_ActionAttackUnique1  Script/.../PlNN/Battle/Action/Attack/ActionAttackUnique1.lua
       Attack.InitializeActionAttack(0)   DB/.../PlNN/Attack/Unique1/ActionAttackParam.json  地上[0]
                                          DB/.../PlNN/Attack/Unique1/AttackParam.json        Unique1_Ground_1
       hit                                DB/.../PlNN/Attack/Unique1/DamageParam.json        row from ダメージ設定
       Attack.PlayAnimation(...)          DA_AnimTable_PlNN -> AM_* montage (notifies set hit windows)
```

The montage sets when things happen. The DB sets the numbers. Lua ties them together.

Montage notifies that matter:

| Notify | Effect |
|---|---|
| `ANS_AttackMelee` | Hit window for the current `AttackParam` step |
| `ANS_AttackCancelFlag` | Cancel window. `CancelParam` is a list like `{Command: 'ECommandId::Unique1', CancelPattern: 'ECancelPattern::HitCancel'}` |
| `AN_ReserveProjectileGenerate` | Calls the move's `SetReserveProjectileGenerate_...` |
| `AN_ChangeSection` | `Attack.GetChangeSection()` turns true |
| `AN_AnimEnd` | End of the move |
| `ANS_SetCounterState` | Counter window |
| `ANS_VisibleMaterial`, `AN_VisibleMaterial` | Show or hide material slots |
| `ANS_PlayEffect_Niagara` | Effects |

Notifies at exactly 0.0 s never fire.

No DB key holds startup speed or the frame armor starts on. Both come from the montage. We changed
them from Lua (`lua.md`, section 4).

## 5. Cancels

Three ways to open a cancel:

1. A montage `ANS_AttackCancelFlag` window (the game's way).
2. Lua while the move runs: `action.SetHitCustomizeAttackCancel("Unique1", true)` (on hit) or
   `action.SetDefaultCustomizeAttackCancel(...)` (always).
3. For dash: `action.SetHitAttackCancel("CF_Dash", true)`, `action.SetDefaultAttackCancel("CF_Dash", true)`
   and `action.SetEnableActionToShift("EActionId::DashBegin", true)`.

## 6. CPU combos

The CPU picks attacks from `AIComboList.json` (plus the `Awaking`, `Transform` and `Adventure`
variants). Starters have Japanese names, for example `地上ターゲットコンボ` (ground target combo),
`地上ガード不能攻撃` (ground unblockable), `個性技1` (Quirk 1), `地上カウンター攻撃` (ground counter).
We added our own entries with a `DX:` prefix so they are easy to find. A new move the CPU should use
needs an entry here.

## 7. Changing numbers safely

We kept balance changes as a list of `(fighter, file, key path, vanilla value, new value)` and had a
script check each vanilla value before writing. If the game updates and a value moved, the script
stops instead of writing over a new number. Only edit files that are already in `dblist.txt`, or add
the line.

Examples of what we changed and where:

| Change | Where |
|---|---|
| Melee reach | `ActionAttackParam` `追従` (`停止距離`, `最大距離`, `追従範囲外でも移動はさせる`) and hitbox `半径` |
| Combo ender knockback | `DamageParam` `DamageType` (`AlwaysWeak`) and `DamagePower` |
| Bury | `DamageParam` `DamageType` `DirectSticked` |
| Startup, armor start | Lua (no DB key) |
| Health | `GaugeParam.json` |
