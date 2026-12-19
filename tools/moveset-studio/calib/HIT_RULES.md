# Hit rules: what the game's data and exe say (work in progress)

Goal: the dummy's reaction to any DamageParam row from the game's own rules, not per-row recordings (FEATURE_REQUESTS
"Play like the game", step 1). Fits in `tables/rules.json` stay the check (`--sim-check`).

## Status (2026-12-18, main 4acddf7)

Where the Training stage sim stands. The sections below have the addresses for each rule.

**Parity, Pl02 against 49 AJBot recordings (held out / fitted):**

| | Error |
|---|---|
| Hit frame | 0.5 / 0.7 f |
| Reactions | 46/50 / 82/87 match |
| Dummy position | 32.2 / 25.8 cm |
| Attacker position | 15.6 / 14.9 cm |
| Advantage | 1.0 / 0.9 f |
| Projectile spawn | 0.2 f |

Every other fighter is unchecked: there are no recordings, and the rules come from the exe and data, so they
should carry over.

**From the exe (12-02 build) or the game's data and Lua:**
- **Reactions:** every reaction runs the game's damage Lua, with the damage.* natives read from the exe:
  - the reaction process for a row;
  - the stun length (k = 1/60);
  - the anims and their root-motion scale, PulledUp included;
  - the tech window, the wall bounce and the ground-touch delay (NoDownFrame).
- **Damage:** combo scaling (FC_DamageComboAdjust and the ComboPower gauge), the combo damage cap, chip on guard.
- **Hit stop:** its length in seconds (HitSlowSec*), and the 0.02 time rate while it runs.
- **Knockback:**
  - the velocity scale (= DamagePower);
  - the damage direction's pitch and yaw (sideways knockback);
  - the guard knockback (rate = DamagePower) and the forced air guard;
  - the floor projection of a reaction's direction on landing.
- **Attacker movement:**
  - tracking (SetAttackSpeedHByDistance, CheckTrackingFinish, CheckPrevAttackHit);
  - the distance it uses;
  - inertia: SetUpInertia, and the tracking-end inertia from the fighter's velocity;
  - the Lua speed calls restarting each call;
  - the 3D aim at the target (the facing follows it);
  - turn-end on contact.
- **Cancels:** patterns, CF bits and the check.
- **Hitboxes:** the step's AttackParam entry, or a hit window's own OverwriteAttackIndex.

**Still measured or fitted from the Pl02 recordings (no exe source found):**
- **The push between fighters:** a 76 cm contact gap. The dummy takes all of the push and slides along walls, and
  at a wall it holds the attacker back. The game lets them overlap at walls instead (see "Tried: the corner push").
- **Stage walls:** St809's measured bounds as four planes.
- **The hit stop countdown:** how many frames a timer stays on (dummy.rs `timer_frames`).
- **Projectiles:**
  - who takes a projectile's hit slow (PRJ_SLOW_RATE, per projectile purpose);
  - the spawn wait and collision delay origin (fitted on q1 / q2);
  - a wall-dying projectile's 38 cm pad;
  - launch offsets (q2).
- **Ground moves that lift off:** they stay grounded until AN_SetAirialState and keep their ground rows (Pl02 jab 2).
- **Ours, not measured:**
  - an air move homing on the dummy's centre until AN_DisabledHoming;
  - an attack out of a run or dash fading that speed over 0.2 s;
  - an air start at 300 cm with no gravity;
  - the target point taken as the target's centre (its local offset isn't traced).
- **Not modelled:**
  - projectile flight (projectiles are held where they spawn) and launch angles;
  - the walk, dash and jump tables;
  - when the ComboPower gauge empties after a combo;
  - the reaction picker's other situations (air, wall, down);
  - knockdown stun;
  - the turn rate (the attacker turns at once).

**Remaining Pl02 gaps, largest first:**
1. **chain_guard 140 ho (dummy 163 cm):** a guarding dummy slides out of a stage corner under the push. The
   game's push code isn't found, and three rules tried each broke other recordings.
2. **adv q2 150 hit (dummy 115 cm):** no air tech out of a DamageStrong blow-off. The game starts a reaction with
   tech accepted. Turning that on needs the dummy to take the bot's pad commands after its reaction, because the
   recorded FastFall after the tech is a command transition (0x1457b7e20). That's Play-session work, not exe
   reading.
3. **chain 110 (dummy 93 cm) and chain_guard 110 (dummy 85 cm, attacker 86 cm):** a wall bounce, and the
   attacker's speed against a guard (~0.6x of its Lua speed on jab 4; not found).
4. **ub_guard 130 (dummy 90 cm).**
5. **tech 130 ho (dummy 49 cm).**
6. **jab 3's StrongBound flight lands ~2 frames early:** it costs tech 110 one frame on each jab 4 hit (the
   fitted hit frame 0.61 -> 0.66 f).
7. **Reaction length:** ~41 f mean off on the 27 reactions with a recorded end. Many end on a hit, so this is
   partly the metric.

## Data (DB, read with fmcli `raw`)

`DB/Character/Player/Common/ActionParam.json`, group `ダメージ` (global reaction parameters):

| key | value | meaning |
|---|---|---|
| 重力 | -2000 | gravity in a reaction, cm/s² |
| ガード時のコンボ補正増加倍率 | 0.5 | combo scaling grows half as fast on guard (fit: k 0.0195 hit, 0.0105 guard) |
| 強やられ | インパクト 100, 初期速度 1200, 最終速度 200, 速度変化時間 1 | DamageStrong knockback |
| 直線ぶっ飛び | インパクト 100, 1200 -> 200, 速度維持時間 0.2, 速度変化時間 0.5 | DamageStraight |
| 無重力やられ | インパクト 30, 1200 -> 0, 維持 0.2, 変化 0.5 | zero-gravity reaction |
| 無重力吹っ飛び | 吹っ飛び維持時間 0.05, 無重力維持時間 0.5 | |
| バウンドやられ | バウンド最低保証時間 0.2 | bound: at least 0.2 s |
| 壁バウンド時のAdditionalTimeボーナス | 0.3 | wall bounce adds 0.3 s of stun |
| 受け身 | 許可経過時間 0.5, 1500 -> 10, 上昇速度 1000, 変化 1, 継続 0.5, 無敵 0.5, ReturnToNormal 0.5 | air tech |
| ダウン受け身 | 許可経過時間 0.4, 1800 -> 10, 上昇速度 700, 絶対無敵 0.3, 最大無敵 0.75 | down tech |
| 投げ終わりのダウン時間 | 0.45 | |

Same file, other groups: 着地 (通常行動不許可時間 0.1, ガード不許可時間 0.1), 強制吹っ飛び / ガードブレイク /
スーパーアーマー ヒットスロー加算時間 (hit stop added: 0.1 / 0 / ..), ジャストガード (有効時間 0.192, 攻撃側ヒットスロー時間
0.6, 硬直時間 0.4 ...), カウンター 攻撃側ヒットスロー時間, ダッシュ.地上.ガード可能経過時間 0.15.

Per fighter, `DB/Character/Player/PlNN/ActionParam.json`: 走り (run: 初期速度, 最終速度, 速度変化時間, 身体旋回時間,
移動方向旋回率), 走り終り, ジャンプ (重力, 地上, 空中, レバー操作 ...), 空中ジャンプ 回数, ダッシュ 地上/空中, ドッジ 地上/空中,
空中追従, チャージ時間. The Common movement Lua (ActionRun/Dash/Jump/...) reads these with
`character.GetActionParamAsFloat("ダッシュ.地上.初期速度")`.

Per row, `DamageParam.json` Group_Basic: DamageType, DamagePower, KnockBackTime, KnockBackDistance, AdditionalFrame,
GravityRate, NoDownFrame, ComboPower; Group_Direction: ダメージ方向タイプ, DamageDirectionAdjustPitch/Yaw.

## Exe (Ghidra, 12-02 AJGAME.exe; addresses from the Deluxe plugin sources)

- 0x1458bc570: picks the reaction from the hit's situation (air, guard, wall, down: r8/r9 + 3 stack flags)
- 0x1458a9180: damage component vtable slot 175: reaction -> damage action (Weak -> flinch, Strong -> knock back)
- 0x1458a98b0 / 0x14589bd60: damage apply (health setter 0x1458453b0)
- 0x1458a7190: armor check (slot 157)
- a Lua `state` method registered at 0x145889b34; the 11-18 build's battle registration was 0x14587b050

## Found 2026-12-16 (Ghidra project P_AJGAME_exe = the 12-02 exe, through ghidra-remote; scripts in qwen_scripts:
LuaNatives.java, StrRefs.java, Callers.java)

**The reactions are Lua.** `Script/Character/Player/Common/Battle/Damage/ActionDamage*.lua` (Weak, Strong 29 KB,
GuardBreak, Recover, WallBound, CeilingBound, Stick, ... 27 files) run each reaction as an action:
`BeginDamage_<Type>()` -> `damage.SetAnimationForDamage<Type>()` + `Execute_ActionScript(CoroutineDamage_<Type>)`.
ActionDamageWeak: `damage.TurnToDamageDirection()`, `action.SetMoveDirection(damage.GetDamageDirection())`,
`damage.SetDamageImpact(100.0, 0.2)`, `damage.SetReturnToNormalFromDamage(40)` (40 frames: the AJBot fit says free
at hit stop + AdditionalFrame + 41 f), play to the anim's end, `ExitDamage()`. ActionGuard reads
`damage.GetKnockBackTime()` / `GetKnockBackDistance()` (Lua bindings registered in 0x14588d340).
=> Plan: the dummy runs these through the movement action runner (sim.rs `action:<X>`), with `damage.*` natives:
the row's values (DamageParam), the impact/knockback (SetDamageImpact + KnockBackDistance/Time: read the native),
SetReturnToNormalFromDamage = its free frame, GetDamageGravity (ActionParam ダメージ.重力 x GravityRate?).

**Lua bindings** sit as `lea <name string>` with `lea rax,[impl]` two instructions away (LuaNatives.java prints the
neighbours; the impl is the one at distance 2). Registration functions (12-02): 0x1458875c0 (Attack:
CheckPressCommand impl 0x145800870, SetUpInertia 0x14581e950), 0x14588c1b0 (state: IsHitSlow 0x14586c970),
0x145888a20 (state: PlayActionAnimation 0x145849d80, as the Deluxe plugin has it), 0x14588cf70 (command:
IsEnableCommand 0x1458b2440), 0x14588d340 (damage: GetKnockBackTime ...).

**DamageParam row reader:** 0x145915700 reads "Group_Basic.AdditionalFrame", ".NoDownFrame", ".GravityRate",
".KnockBackTime", ".KnockBackDistance" (decompile it for the struct offsets).

**Reaction picker 0x1458bc570** (this, dmg, situation u8, override u8, f5, f6, f7) -> EDamageProcess:
situation 0/5 -> dmg+0xd4 (the row's process), 1 -> 4 Momi / 5 Roll (dmg+0x34 == 1), 2 -> 9 StrongBound,
3/4 -> 8 ZeroGravity (unless dmg+0x14), 6 -> 0x1f; override 1 -> 0x2c HipDamage, 2 -> 0x2d GuardBreak; with
dmg+0x14 set: f5 -> 0x22, f6 -> 0x23, f7&&f5 -> 0x22. (The clones plugin calls 0x23 "the kneel"; check.)

EDamageProcess (string order = values, tentative): 0 NoAction, 1 Weak, 2 Strong, 3 Straight, 4 Momi, 5 Roll,
6 Grabbed, 7 Capture, 8 ZeroGravity, 9 StrongBound, 10 Freeze, 11 Electric, 12 SoundWave, 13 Burn, 14 BurnBound,
15 BlackOut, 16 PulledUp, 17 Sticked, 18 Sinked, 19 DirectSticked, 20 DirectSinked, 21 FreezeBlowOff,
22 BloodDown, 23 Tornado, 24 Adhesion, 25 DirectAdhesion, 26 Screw, 27 ScrewGround, 28 Compression,
29-31 Mirage*, 32 Catched, 33 Brainwashing, 34 CorpseKick, 35 InvisibleGrabbed, 36 NetCapture,
37 ElectricNetCapture, 38 BombCatch, 39 StrongNoBound, 40 SteelBreak, 41 UnbreakableWeak, 42 Sleep, 43 RollTurn,
44 HipDamage, 45 GuardBreak, 46 Stun, 47 Bound, 48 GrabDownLoop, 49 Strong_ZeroGravity, 50-53 captures,
54 Weak_WhileAction. EDamageType (the row's DamageType) is a separate enum (NoAction, Weak, AlwaysWeak, Strong,
Straight, Momi, Stun, Grab, ... StrongBound, ..., Weak_NoAction, ...).

**damage.* natives (read 2026-12-16).** Bindings in 0x14588d340: `lea rax,[impl]` sits right before the name's
`lea r9` (several impls weren't functions in the analysis: DecompileFunc.java now creates them). The damage
component (Lua `damage`):
- +0x1a0 DamagePower (GetDamagePower 0x1458abff0), +0x1a4 additional time (GetDamageAdditionalTime 0x14167f7d0),
  +0x1b4 GravityRate, +0xa38 KnockBackTime (0x1458ac320), +0xa3c KnockBackDistance (0x1458ac310), +0xa44 gravity.
- GetDamageGravity(ignoreRate) 0x1458abfc0: `(ignoreRate ? 1.0 : max(+0x1b4, 0.1)) * +0xa44`.
- SetDamageImpact(p, t) 0x1458bf670: `p * clamp(DamagePower, 0, 1)` -> 0x14594a860 on the mover: the damage
  direction (+0x4a0), flattened on the ground, normalized; a tween 0x1441572b0 of a DISTANCE: from 0 to that
  value over t, ease 9 = UE ExpoOut; each tick (0x14414c860) its step / dt goes into the velocity (0x14594c7c0).
  Jab: 100 x 0.6 = 60 cm in 0.2 s (the recording jumps ~47 cm in the 2 frames after hit stop).
- A reaction's root motion applies, at about 0.6 of the anim's root (fitted, sim.rs DMG_ROOT_SCALE; cause not
  found: SetAnimationForDamageWeak 0x1458bd4c0 plays with rate 1.0 and a 0.25 s blend). With it the jab's path is
  4 cm off, q1's 18 cm.
- SetAnimationForDamageWeak picks the anim by the hit's direction (+0x530 above/below, +0x531 left/right; air
  variants) and alternates on a repeat (EBattleAnimId 61/63/64/65/66, air 68/116-119).
- SetReturnToNormalFromDamage(frames) 0x1458c1af0 -> 0x1458c18d0: a timer of `+0x1a4 + frames * k - elapsed`
  (k at 0x148401d30 = 0.016666668, read 2026-12-17: 1/60). The result is then raised to the longest of a list of
  status timers (FUN_1457a0b70 on the character's +0xf20 +0x5b0; ids 4, 7, 9-12, 14, 16, 21, 23, 24, 66) and set
  through the action's vtable +0x348. The row reader multiplies AdditionalFrame and NoDownFrame by the same k.
- SetBlowOffState 0x1458be030: state flags only. move.SetSpeedH 0x14594b4e0: (initial, accel, limit), no scaling.
- The mover's tick FUN_14594c7c0 applies no DamagePower to the blow-off either. Its velocity build FUN_14592b3f0:
  horizontal = (SpeedH ramp +0x268, smoothed with +0x280) x CurrentReduceSpeedRate (+0x534) x a status speed rate
  (FUN_1457de750, a component's +0xb0 in some states), along the move direction; plus the vertical ramps and the
  no-motion knockback +0x3e8. +0x534 is a steering slowdown: 1.0 unless SetReduceSpeedRate (0x14594b27a) set a
  rate, then eased by the angle between input and move direction (FUN_14592bf80, log "CurrentReduceSpeedRate").
  The no-motion knockback (FUN_1459540c0) decays at |v| x 10/s: a short hit shove. The damage Lua reads
  GetDamagePower only in ActionDamageFreeze (its impact). So where the finisher's ~3.8x flight comes from is still
  open (next: the GetCommonActionParamAsFloat native, and the SetSpeedH argument path for that row's process).
- KnockBackTime/Distance are written only on one branch of 0x14589c110 (situation 1) and read only by Lua
  (ActionGuard): a guard push, not a hit's. A hit's push is the reaction anim's root motion plus the impact.
- Guard (ActionGuard.lua): on a guarded hit the exe calls OnGuardSuccess_ActionGuard: co051_GuardKnockBack,
  action.SetGuardKnockBack(KnockBackDistance, KnockBackTime) (0x145852b60: distance x a hit field +0x160 through the
  same ExpoOut tween), state.SetKnockBack(true); the guard can't end until KnockBackTime has passed. So the guard
  stun is the row's KnockBackTime: 0.45 s = 27 f + 1, the measured 28 f for jab, q1 and q2 (all 0.45). The guarded
  jab follows ExpoOut over 0.45 s to 45 cm at every frame after hit stop: the +0x160 factor is 0.45 here (sim.rs
  GUARD_KB_RATE; KnockBackDistance x KnockBackTime fits it equally, one recording). Strong rows put the recorded
  guarding dummy in AirGuard (lifted ~110 cm): another native path, not simulated (ground guard only).

**The sim runs the reactions through this Lua** (sim.rs `damage:<process>`, main.rs `run_damage` /
`lua_reaction`, the dummy's ReactFn when a row has no recording). Ours, not read yet: the process = the row's
DamageType (AlwaysWeak -> Weak; matched all 15 recorded ground rows); the damage direction = straight back, pitched
up by DamageDirectionAdjustPitch, the blow-off speeds running along it (fits jab 2: pitch 55 peaks 206 cm vs
195); blow-off speeds x DamagePower when it is over 1 (fitted on one recording, not in the exe's mover or the Lua, see above; the jab 4 finisher, power 3.8:
1200 x 3.8 slowing 1000 x 3.8/s matches its 4140 cm/s and its deceleration; jab 2's 0.7 fits unscaled); the anims
(SetAnimationForDamage* pick natively: ours by name); an air reaction falls at the damage gravity.
`--react-check Pl02`: the first hits' paths are 36 cm off along on average (jab weak 13 cm, 76 f to Idle vs 74;
finisher 111 cm over a 1500 cm flight; q1 weak 29 cm), 0.3 cm in height.

**Tech, wall, invincibility (read 2026-12-16).**
- Tech: 0x1457bb250 starts `BeginDamage_DownRecover` when the down flag (damage +0x53c bit 4, SetDownState) is set,
  `BeginDamage_NearGroundRecover` near the ground (threshold not read), else `BeginDamage_Recover`.
  SetRecoveryAccept (0x1458c1810) is a flag bit (+0x53c bit 8). The sim's tech dummy starts them when the flag is on
  and the past time reaches ActionParam ダメージ.(ダウン)受け身.許可経過時間 (0.4 / 0.5 s), unless the row's 属性
  受け身不可能 / ダウン受け身不可能. Fits the finisher's tech recording: up 23 f after touchdown, peak 128 cm (134).
- Wall: 0x1457bbd70 adds the wall bonus to the additional time (+0x1a4; ActionParam 壁バウンド時のAdditionalTime
  ボーナス 0.3) and calls `BeginDamage_WallBound`. The row's 壁バウンド有効 gates it (DamageParam). Its speed rate
  (GetWallBoundInitialSpeedRate 0x1458adc90 = the damage component's +0x36c = its hit copy at +0x188, offset
  +0x1e4) is the DamageParam row's 壁バウンド時の初期速度倍率, 1.0 when the row has none (row reader 0x145915700,
  default XMM9 = 0x147751c3c; read 2026-12-17). Pl02's finisher has none: 1.0 (the old fit was 0.2); --sim-check
  `chain 110` (the wall bounce) dummy position error 73 cm (107 with the fit). SetWallBoundState: ours, the body stops (the script sleeps 7 f) and the bounce goes back.
- SetDamageInvincible 0x1458bf710: the invincibility timer with 0.2 s absolute, 0.5 s max (the sim takes the max).
  The knockdown loop calls it every frame: the dummy can't be hit from touchdown to 0.5 s into getting up.
- move.SetInertia(rate, time, true) right after ClearAllSpeeds: ours, from the speed before the clear (the
  knockdown slides on: the finisher's recordings slide ~60 cm/f after landing until the wall).

**Movement input (read 2026-12-16).** EActionId = string order (0 None, 1 Idle, 2 Run, 3 RunEnd, 4 JumpBegin,
5 JumpRise, 6 JumpTop, 7 JumpFall, 9 Land, 11 DashBegin, 12 Dash, 13 DashEnd, 14 DashJumpBegin, 17 AirChaseBegin,
20 Dodge, 23 FastFall, 24 Attack, 25 Damage, 26 Guard, 29 AirGuard ...); ECommandId likewise (5 Jump, 6 JumpEnd,
8 Guard, 9 GuardTrigger, 10 GuardEnd, 13 Dash, 14 DashEnd, 16 DashContinue, 17 DashPress, 24 FastFall ...).
- Change action: 0x14584e010(character, id, flag); a queued shift (SetFinishAndShiftAction 0x1457d17c0) is the
  action component's +0x58 id and +0x37 flag, applied by 0x14585a9b0.
- Which shifts are open: the action component's byte array +0x48 (one per EActionId, 164; id 0xa2 = all), set by
  0x1457d08a0 = Lua action.SetEnableActionToShift (JumpRise opens JumpTop after its min time, DashEnd opens Run after
  0.35 s, Dodge, JustGuard ...). action.ReturnToNormal (Land, after 着地.通常行動不許可時間) goes through a virtual.
- The input dispatcher 0x1457b7e20, in order: FastFall (air), Guard 0x1457b9810 (Guard open, or a guard cancel from
  Attack; cmd Guard/GuardTrigger; Guard on the ground, AirGuard in the air), Dodge 0x1457b9520, DashBegin
  0x1457b9040 (DashBegin open, cmd Dash; AirChaseBegin in the air), AirChaseEnd, WallLand, ..., DashJumpBegin
  0x1457b93e0, JumpBegin 0x1457b9b20 (on the ground, JumpBegin open or a jump cancel from Attack, cmd Jump),
  AirDashJumpBegin, AirJumpBegin, JumpTop (JumpTop open, cmd JumpEnd = released), AirRun, Run (Run open, on the
  ground, the lever on), RunEnd (RunEnd open, the lever off), ...
- Native timed rules (installed per action by 0x1457d1f60): Dash 0x1457d41a0 opens DashJump at ダッシュ.ジャンプ可能
  経過時間, Guard at ガード可能経過時間 (Common), Dodge at ドッジ可能経過時間, DashBegin/DashEnd at 最短時間, and shifts to
  DashEnd at 最長時間 unless a flag (+0x110, likely DashContinue = held) is set.
- Landing: the exe calls the action's Lua OnTouchGround_Action<X> (JumpTop, JumpFall -> Land if
  move.IsLandableCondition).
- Default open shifts (read 2026-12-16): each action class's begin (0x1457ba9b0) calls vtable +0x2f8, then +0x300.
  +0x2f8 for every battle action is 0x1457d1750: all closed (0x1457ba670), then Attack, Damage, Guard open. +0x300
  is per class (find a class's vtable with qwen_scripts/ClassVt.java; ShiftDefaults.java lists every +0x300 writer):
  - Idle 0x1457d12b0: + Run, Dodge, JumpBegin, DashBegin (+ parkour ids)
  - Run 0x1457f4000: + RunEnd, JumpBegin, DashBegin, Dodge; RunEnd 0x1457f4040: + Run, JumpBegin, DashBegin, Dodge
  - DashBegin, Dash 0x1457d0ff0: - Guard (the Dash rule opens it at ガード可能経過時間)
  - DashEnd 0x1457d1000: + DashJumpBegin, AirDashJumpBegin, DashBegin, Dodge (Run from its Lua after 0.35 s)
  - JumpBegin 0x1457d1370: + Dodge, AirDodge; - Guard, Attack, AirChaseBegin
  - JumpRise 0x1457d1430: + Dodge, AirDodge; - DashBegin, Guard
  - JumpTop, JumpFall 0x1457d13c0: + AirJumpBegin, Hover, DashBegin, Dodge, AirDodge, FastFall, Guard
  - Land 0x1457d14c0: + Dodge, AirDodge; - Attack (until ReturnToNormal hands over)
  - Guard 0x1457d1200: + JustGuard, DashBegin, Dodge; - Guard
  - AirGuard 0x1457d0cc0: + DashBegin, FastFall, JustGuard, AirDodge; - Guard
  - AirJumpBegin 0x1457d0d70: + DashBegin, Dodge, AirDodge, FastFall; - Guard
  - AirChaseBegin 0x1457d0ac0: - Guard, Attack. AirChase 0x1457d0a10: - Guard, then on 0x145807620(+0x1df8, 1)
    + FastFall, AirDodge, else - FastFall, Attack (the flag isn't read; play.rs takes the first)
  - AirChaseEnd 0x1457d0ae0: + AirJumpBegin, AirChaseBegin, AirDodge, DashBegin
  - DashJumpBegin 0x1457d1040: + Dodge, AirDodge; - Guard, Attack, AirChaseBegin, DashBegin
  - DashJumpRise 0x1457d10b0 (three branches): - DashBegin, Guard; + Dodge, AirDodge, FastFall (+ AirJumpBegin in one)
  - FastFall 0x1457d11a0: - Attack, AirGuard, Guard, JumpBegin, AirJumpBegin, AirDodge
  - Dodge, AirDodge 0x1457d0c60: - Attack, AirChaseBegin, DashBegin, AirJumpBegin, Guard
  - GuardEnd: none
- In the air the dispatcher gives AirGuard for Guard, AirChaseBegin (0x11) for DashBegin when an air dash is left
  (0x1458e0f80: used +0x114 < max +0x11c) or from AirDodge, AirJumpBegin (8) for cmd Jump when AirJumpBegin is open
  and an air jump is left (0x1458e0f90: +0x108 < +0x10c). play.rs takes the maxes from ActionParam 空中ジャンプ.回数
  and ダッシュ.空中.回数 and resets them on landing (ours, not traced).
- Dodge 0x1457b9520 consumes ECommandId::Dodge (23) and gives Dodge (ground: Dodge open) / AirDodge (air: AirDodge
  open), moving the way the command points (0x1458e8140). Vtable +0x2f0 on the character is "on the ground". The
  inputs, from the user (2026-12-16), not read from the exe: Dodge = a right-stick flick, any direction; FastFall
  (24) = jump double-tapped in the air (play.rs: within 15 frames, ours). ECommandId order: 0 None, 1-4 Move, 5 Jump, 6 JumpEnd,
  7 JumpPressReleaseTrigger, 8 Guard, 9 GuardTrigger, 10 GuardEnd, 11 GuardCancel, 12 JustGuard, 13 Dash, 14 DashEnd,
  15 DashCancel, 16 DashContinue, 17 DashPress, 18-22 Hover.., 23 Dodge, 24 FastFall, 25 Recover, ...
  The check is vtable +0x340 (0x1457be010): the array byte, unless a +0x4d5 override says otherwise.
  play.rs default_open holds this table.

## Damage, combo scaling, hit stop, guard knockback (read 2026-12-17, 12-02 exe through a headless query loop)

**DamageParam row layout** (row reader 0x145915700; the hit struct starts with the row, so the same offsets hold on
the hit): +0x10 DamageValue, +0x14 DamageType, +0x18 DamagePower, +0x1c AdditionalFrame (x 1/60), +0x20
NoDownFrame (x 1/60), +0x24 ComboPower, +0x28 ComboPowerMinRate, +0x2c GravityRate, +0x30 DamageKind, +0x35
Unguardable, +0x38 GuardBreakValue, +0x40 StunValue, +0x44 ForcedBlowValue, +0x58 GuardMitigationRate, +0x5c
KnockBackTime, +0x60 KnockBackDistance, +0x90 / +0x94 / +0x98 / +0x9c HitSlowSecAttack / Damage / AttackAtGuard /
DamageAtGuard, +0xa8 / +0xac DamageDirectionAdjustPitch / Yaw.

**The hit** 0x14589c110 (calls the damage apply 0x1458a98b0): damage = damage component vtable +0x518, then the
victim's gauges: not guarded -> ComboPower gauge += ComboPower (vtable +0x540 = 0x1458a1830, the row's +0x24);
guarded -> += ComboPower x the component's +0xa40. +0xa40 and its neighbours are read from the fighter's
ActionParam (over Common's) by 0x1458b3540: +0xa40 ダメージ.ガード時のコンボ補正増加倍率, +0xa44 ダメージ.重力, +0xa94
ダメージ.ダメージ方向への回転時間, +0xaa8 ジャストガード.攻撃側ヒットスロー時間, +0xab8 ガードブレイク.ヒットスロー加算時間,
+0xabc 強制吹っ飛び.ヒットスロー加算時間, +0xab0 敵壁刺さり状態時.ヒットスロー加算時間, +0xab4 ガードダメージ無効.ヒットスロー加算時間.
A guard break (Stun gauge emptied) sets the ComboPower gauge to 0.

**Gauges**: EGaugeName order = index (0 Undef, 1 Health, 2 HealthRecoverable, 3-5 Sidekick*, 6 GuardBreak, 7
ForcedBlow, 8 Stun, 9 PlusUltra, 10 DisableDamageGuard, 11 Armor, 12 AttackArmor, 13 ComboPower, 14
GaugeDecayPower, 15 AwakingStock, 16 Burst). Add 0x1458e8610 clamps to 0..max; set 0x1458e7b30. Every fighter's
GaugeParam has ComboPower: max 150, initial 0, reload type SuperCombo, 4 per 0.1 s after 3 s (Common's GaugeParam
has none). The reload tick (0x1458eddc0 -> 0x1458ed930 -> 0x1458eecd0) is read but not modelled: when the gauge
empties after a combo is still open (the sim starts a new combo when a hit lands after the dummy's free frame).

**Damage** 0x1458a27d0 (vtable +0x518; another class overrides it at 0x145964250 with x +0xb18 / +0xb1c):
`DamageValue x buffs (FUN_1458a11d0, 1 with none) [x 0.5 in two states] [guarded: x clamp(GuardMitigationRate +
attacker bonus FUN_1458050e0, 0, 1) x victim +0x1d4] x vital x combo`, then the combo damage cap.
- combo (vtable +0x520 = 0x1458a1760): `max(min(floor(FC_DamageComboAdjust(clamp(gauge13, 0, 100)) x 1000) x
  0.001, 1), ComboPowerMinRate)`. The curve is the asset /Game/Character/Common/Curve/FC_DamageComboAdjust (the
  component's +0x998, loaded in the constructor 0x145886260): linear keys (-0.1, 1), (19.8, 0.625), (50.1,
  0.25), then (100, 0.05). Its first slope, 0.0188 per ComboPower, is what the old fit k 0.0195 measured; on guard
  the gain x 0.5 gives 0.0094 (fit 0.0105).
- vital: /Game/Character/Common/Curve/FC_DamageVitalAdjust (+0x990) at the victim's health percent; one constant
  key 1.0 in this build, so x 1.
- cap: total combo damage (+0xa34, cleared when the combo count FUN_145726100 is 0) at most 0.9 x max health
  (0x14784685c; 0.8 at 0x14779ae70 when the hit's +0x34f is set); a hit past it does floor(d x 0.02) clamped to
  0.1 .. 1. Skipped when FUN_1448c8f80 (a mode check, not read) or the hit's +0xc2 says so.
The sim (dummy.rs `combo_scale`, `hit_damage`) reads the curves from the game files at run time
(import::damage_rule). Pl02's first jab: 5 x 0.998 = 4.99 (recorded 4.98; the old fit said 5.00).

**Hit stop seconds** (vtable +0x4d0 = 0x1458a2cf0, out: attacker, victim): HitSlowSecAttack / Damage; guarded:
AttackAtGuard / DamageAtGuard, each only when >= 0; just guard (param 2): victim 0, attacker +0xaa8 (0 in one
state); param 6: victim 0, attacker +0xaac; guard break (3, 4): + +0xab8 to both; forced blow-off: + +0xabc to
both; enemy wall-stuck: + +0xab0. The countdown (frames a timer stays > 0) is still the fitted rule.

**Guard knockback**: FUN_1458b6b70 (guarded, param 1) broadcasts the guard success on the character's +0xb98
(FUN_145846160) with the hit's direction and the hit's +0x18 = the row's DamagePower; the Guard action's handler
(vtable +0x320 = 0x1457ce140; action vtables are 0x370 apart) stores it at +0x160, and action.SetGuardKnockBack
0x145852b60 moves KnockBackDistance x that through the ExpoOut tween. Pl02's guarded jab: 100 x 0.6 = 60 cm (the old fit
was 0.45); --sim-check: the guarded jab's dummy position error 18.3 cm (21.3 with the fit), the guarded q2 3/3 hits
(2/3) and 18 cm (157).

## Tracking, reaction root motion, blow-off (read 2026-12-17)

**Tracking** (the Common ActionAttack.lua TrackingProcess loop calls these each frame):
- SetAttackSpeedHByDistance(time, max, stop, min) 0x14581c230: dist = the target distance (the target info at
  character +0x1fe0 -> +0x330, field +0x190 / +0x194 at ground state: filled by copies, the computation not traced)
  less the attacker's capsule radius (+0xf80; 0x14582e5f0 writes it with the capsule size, half height >= radius +
  10, SetCapsuleSize 0x1436a1d30). d = dist - stop. In range (dist <= max): d < 0 with min <= 0 -> returns true and
  leaves the speed; else time' = max(max(d, stop) / max x time, 1/60), speed = max(d, stop) / time' (= max / time
  unless the 1/60 floor bites). Out of range: max / time. Capped by 最大速度（水平）(+0x68); move.SetSpeedH(v, 0, 0)
  every call. Returns d < stop in range. (So the old measured "max distance / time" is the exe's; the no-dummy
  branch's "left / time" was ours.)
- CheckTrackingFinish(cancel cmd, out-of-range ok, speed time left, min time left) 0x145800ba0 logs its end cases:
  1 grab, 2 speed time used up, 3 cancel command, 4 the attack has hit (attack component +0x214), 5 disabled
  homing, 6 the anim's BaseSlot ended, 7 passing the enemy, 8 viewing angle, 9 ground, 10 wall touch, "10"
  beyond 最大距離 (+0x70; x a factor at a wide angle) unless out-of-range is ok. No stop-distance test: the stop is
  reached through SetAttackSpeedHByDistance returning true, which the Lua turns into speed time 0. Done once ended
  and min <= 0 (or the anim condition). On the end 0x14581e7a0: inertia 追従終了時 攻撃ヒット済み / 未達成 慣性減速率
  (<= 1) and 慣性減速時間 by +0x214 (move.SetInertia 0x14594ad50), then SetSpeedH(0) when 速度停止時に速度を停止させる.
- The sim (sim.rs) now does these: cases 2, 4 and max distance; not 1, 3, 5-10. --sim-check: long reaches (jab at
  220/190/170/160) hit on the recorded frame, 2 cm path error (16-19 before); reaches <= 150 hit 2 f early (1 f
  before), 37 cm (19): the exe's Lua order ends tracking one frame after the old stop-distance shortcut did.
- Pl02 jab 2's second hit (ActionAttackMelee_Ground_2) has no tracking: fixed SetAttackSpeedHBySpeed. The open-floor
  chain break (`chain 150`: 2/9 hits in the sim, against a Pl01 dummy too) comes from jab 2's DamageStrong blow-off
  carrying the dummy too far (react-check 42 cm along in 22 f), not from tracking: see blow-off below.

**Reaction root motion** (DMG_ROOT_SCALE 0.6, still fitted). The mover adds the anim root motion delta / dt x
+0x35c (0x14592bc1f in the velocity build). +0x35c = move.SetRootMotionMovementScale (0x14594b2b0). Every damage
native's anim (SetAnimationForDamageWeak 0x1458bd4c0, Strong 0x1458bd2f0, Bound 0x1458bca00, StandUp 0x1458bdbd0)
plays through 0x1458bf0a0 -> 0x1458bef10 with scale 1.0 (0x147751c3c) and a 0.25 s blend (0x147778ed8). Ruled out:
the scale (1.0), DamagePower (below), and weighting the root motion by a linear 0.25 s blend-in (tried: the jab's
weak path 15 cm off, 4 cm at 0.6). Not read: how the engine extracts montage root motion while blending.

**Blow-off x DamagePower** (still fitted for power > 1). The damage component's DamagePower (+0x1a0 = its hit
copy +0x188 + 0x18) is read only by GetDamagePower 0x1458abff0 (Lua: Freeze only) and SetDamageImpact 0x1458bf670
(clamped to 0..1; ExpoOut over 0.2 s, which can't carry a 1 s flight). Also ruled out: ActionDamageStrong.lua (speeds
from ActionParam 強やられ only), move.SetSpeedH (no scaling), the status speed rate FUN_1457de750 (another
component's +0xb0, a buff), the forced blow-off (ActionParam 強制吹っ飛び has only a hit stop addition), and the
attacker's Lua (no victim-speed natives). Next: the damage direction vector's length (GetDamageDirection +0x4a0 is
normalized for the impact, not checked for SetMoveDirection) and the reaction picker's process for that hit.

Still to read: the reaction picker's situations and process ids, the anim choice, the power scaling (where
DamagePower > 1 multiplies the flight), the hit stop countdown.

## Cancels: patterns, the CF bits, the check (read 2026-12-17)
- **ECancelPattern** (reflection table 0x148b8ed08) has three values: DefaultCancel 0, HitCancel 1,
  NotBlockedCancel 2. There is no block-only value. EDLC2CancelPattern (for UANS_DLC2AttackCancelFlag) has the same
  three. NotBlockedCancel is a real montage pattern, not only a Lua call.
- **The montage window** ANS_AttackCancelFlag (vtable 0x148b901f0): begin 0x1457e2400, end 0x1457e6800.
  - Each `CancelParam` entry is 3 bytes: UseCustomAttackCommand, Command (ECommandId), CancelPattern.
  - Begin ORs the command's CF bit into the fighter's Lua action component (fighter +0xc28): pattern 0 into
    +0x1dc, 1 into +0x1e4, 2 into +0x1ec. End clears the same bits.
  - Command -> CF bit is 0x14574d010. With UseCustomAttackCommand set and a customize component (fighter +0x1330),
    the bit comes from the customize slot instead (0x1458fca10).
  - The notify's +0x48 is an ECancelAwakingPattern: Always 0, Awaking 1, FullAwaking 2, BothAwaking 3. Begin works
    out the fighter's awakening state (1 awakened 0x145807620, 2 full 0x145807840) and adds nothing when the window
    asks for a state the fighter isn't in (BothAwaking accepts either).
- **The Lua calls** write the same three masks:
  - action.SetDefaultAttackCancel 0x145850af0 -> +0x1dc;
  - SetHitAttackCancel 0x145852e30 -> +0x1e4;
  - SetNotBlockedAttackCancel 0x1458548c0 -> +0x1ec.

  The `CF_` name -> bit table is 0x1458313b0. The Customize forms (0x145850c30, 0x145852ea0, 0x145854930) take an
  attack command name, map it through the customize slot, and also write +0x1dc / +0x1e4 / +0x1ec.
- **The check** 0x14583cea0 (`can cancel into <CF bit>`), called from the input dispatchers (0x14579d8f0,
  0x1457b6bb0 ..., attack state = 0x1458ac4d0):
  - It returns false outright while the attack state's +0x203 is set.
  - It always allows the Default masks (+0x1dc | +0x1d8).
  - The Hit masks (+0x1e4 | +0x1e0) count once the attack has made contact (state +0x214), except while the
    state's +0x205 is 2 (+0x205 not identified).
  - The NotBlocked masks (+0x1ec | +0x1e8) count once it has made contact and +0x215 is clear.
  - 0x14583e7e0 is the same check for the Dash bit, with extra gauge / state tests.
- **Contact and blocked:**
  - +0x214 is set by 0x1458e85b0 from the attacker's hit callback 0x1458462e0, so it is set on every contact, hit
    or blocked.
  - The attacker's hit-result handler 0x145846d50 sets +0x215 (blocked) when the hit's EGuardResult (+0x30c) is
    Success 1, JustGuard 2, GuardBreak 3 or Parry 6. NoGuard 0, Unguardable 4 and IgnoreGuard 5 leave it clear.
  - A projectile's result reaches its owner through 0x14591c5c0, which copies +0x214 / +0x215 over.
  - So HitCancel = on hit or on block, NotBlockedCancel = on a hit that wasn't guarded (a guard break counts as
    blocked), and DefaultCancel = always.
- **CF bits** (shared by montage and Lua):
  - Jump 0x1, Dash 0x2, Guard 0x4, Dodge 0x8;
  - Melee 0x10, ExMelee 0x20, Unguardable 0x40, Unique1 0x80, Unique2 0x100, ExUnique1 0x200, ExUnique2 0x400,
    UniqueCharge1 0x800, UniqueCharge2 0x1000, PlusUltra1 0x2000, PlusUltra2 0x4000, SuperPlusUltra 0x8000,
    ExtremeAction 0x10000.

  Through ECommandId only (0x14574d010, with ECommandId's value):
  - Awaking (0x2f) 0x20000, DamageEscape (0x30) 0x40000, LongPressMelee (0x4f) 0x80000, DashMelee (0x51) 0x100000;
  - CoopPlusUltra1/2 (0x32/0x33) 0x200000, EnemyAction1-9 (0x57-0x5f) 0x400000, TagCombo (0x34) 0x800000.

  Every other ECommandId maps to 0, so a CancelParam with it opens nothing. That includes GuardCancel 0xb,
  JustGuard, DashCancel, FastFall, Hover*, Recover and the stick / pad / trigger / release commands. A fighter's
  usable targets are therefore Jump, Dash, Guard, Dodge, the attacks above, Awaking and DamageEscape.

## Tracking distance and the previous-hit check (read 2026-12-17)
- **The distance SetAttackSpeedHByDistance uses:** 0x145834510 reads the target info (fighter +0x1fe0 +0x330).
  - It takes +0x194 when the attacker is in the ground state (CharacterState vtable +0x2f0 = +0xdc bit 0, set by
    SetGroundState 0x1458bfef0 -> 0x1458e8500) and the info's +6 is clear; otherwise +0x190. 0x1458344d0 always
    takes +0x194.
  - 0x14581b8b0 fills them each update. The target point (+0x198) is the target's transform applied to a local
    offset (+0x1f8). +0x190 is the 3D distance from the attacker's root component to that point; +0x194 is the same
    with the vertical part removed.
  - The target's radius is never taken off; SetAttackSpeedHByDistance takes off only the attacker's own (+0xf80).
    The sim uses the dummy's centre as the target point.
- **SetAttackSpeedHByDistance's return** (re-read): it returns true ("arrived") when in range and distance − stop <
  stop. It also returns true from the early exit (distance − stop < 0 with no minimum time left).
- **CheckPrevAttackHit** 0x145800940 (thunk 0x1458a7010) is true when all of these hold:
  - the step's 追従.攻撃がヒットしなくても追従する is off (tracking param +0x95, loaded by 0x14580a290);
  - the attack component's +0x20a is clear;
  - the attack count (+0x214) is above 1.

  InitializeActionAttack 0x145805e70 sets +0x20a to the previous attack's contact (CharacterState +0x214, so hit or
  blocked), and forces it on for the first attack and for anim names with Charge or PlusUltra. When the check is
  true, TrackingProcess plays the attack anim and returns without tracking.
- **SetAttackSpeedV** 0x14581c670: acceleration = (last − initial) / time when |time| > 0, then the mover's
  0x14594b5d0 (fields +0x284..+0x2b8, not yet worked out). The game's attacker keeps rising after Pl02 jab 2's
  SetAttackSpeedV(0, ...), and the sim's doesn't (open).

## Lua speed calls, inertia (read 2026-12-17)
- **SetAttackSpeedHBySpeed** 0x14581c580 (initial, last, time): skipped while CharacterState +0xd8 bit 10 is set.
  Otherwise it calls the mover's SetSpeedH 0x14594b4e0 (current = initial, acceleration = (last − initial) / time,
  bounded by initial and last) on every call. There's no same-values guard, so a Lua loop calling it each frame
  holds the initial speed.
- **SetAttackSpeedV** 0x14581c670 (initial, last, g speed, g accel, upper, lower, time) -> mover SetSpeedV 0x14594b5d0:
  - the vertical channel: current = initial (+0x284), acceleration (last − initial) / time (+0x28c), bounded by
    [lower, upper] (+0x294 / +0x290; by initial and last when upper is 0);
  - the gravity channel: g speed (+0x2a0), g accel (+0x2a8), at most 0 (+0x2ac).

  The tick 0x14594c7c0 does speed += dt × acceleration, clamped, per channel, and sums the two (0x1459309c7). The
  sim doesn't model the gravity channel or explicit bounds.
- **SetUpInertia** 0x14581e950 (start):
  - It reads the step's ActionAttackParam 慣性: アクション開始時 (+0x30 rate, +0x34 time, +0x38 Z方向無視) when
    `start`, アクション終了時 (+0x3c..) otherwise. If rate and time are both 0 it does nothing.
  - Otherwise the mover's 0x14594ad50 takes its velocity (+0x368) × rate, with the vertical part dropped when
    Z方向無視. It caps the speed at 4000 cm/s (0x149102118) and eases it linearly to 0 over the time. Then it calls
    SetSpeedH(0).
  - InitializeActionAttack 0x145805e70 calls SetUpInertia(true) for every new step. The Lua's
    Attack.SetUpInertia(false) applies the end values.
- **The mover's direction** (SetMoveDirection 0x145854130 -> 0x1457d17d0 -> 0x14594b020) is normalised.
  GetDamageDirection returns the damage component's +0x4a0.
- **The mover's horizontal rate** (CharacterState +0x198, 0x1458ecf30) is a distance move rate x status multipliers
  (0x1458d6240, 0x1458d5d80); DamagePower isn't one of them.

## Forced air guard, the guard knockback's direction (read 2026-12-17)
- **Forced air guard:** DamageParam Group_Basic.bForceAirGuard is the row's +0x70 (read at 0x145916739). In the
  guard path 0x1458b6b70, when it's set and the guard result isn't Parry (6), a defender whose current action
  (0x145836810) is 0x1a (ground guard) is shifted to action 0x1d (AirGuard) through 0x14584e010.
- **ActionAirGuard's Lua:** Begin calls SetAirialState and keeps 0.3 of the vertical speed; OnGuardSuccess_ActionAirGuard
  sets the vertical speed and gravity to 0 (move.SetSpeedV(0, 0, 0, 0, ...)), then SetGuardKnockBack.
- **The guard knockback** (action.SetGuardKnockBack 0x145852b60): distance × the row's DamagePower (+0x160) along the
  negated damage direction (damage component +0x148), through the mover's 0x14594a860.
  - In the ground state (CharacterState +0xdc bit 0) the direction is flattened onto the floor. Otherwise the 3D
    direction is kept, so an air guard is pushed up.
  - The sim takes that direction as pitched by the row's DamageDirectionAdjustPitch. Where +0x148 is built isn't
    traced. Pl02 jab 2 blocked: 112.7 cm up in the sim, 113 recorded.
- **Ruled out for the blow-off × DamagePower:** the engine's LaunchCharacter / AddImpulse (only engine code uses
  them; the game moves fighters through its own mover). The damage component's +0x1a0 readers found are
  unrelated (0x1457dfe00 is a sidekick check).
- **Not found: the fighters' push against each other.** There's no DB key, and no game collision or push names in
  the exe beyond the engine's. In the recordings a fighter in a hit reaction is pushed along by the attacker,
  while a guarding one blocks it (Pl02 jab 3's dive and jab 4 against a guard). The sim pushes the dummy in both.

## The mover's velocity scale = DamagePower (read 2026-12-17)
- **The scale.** 0x1458b51b0 (on a hit; it then broadcasts to the damage listeners) sets the mover's +0x358 to the
  damage component's +0x1a0, the hit's DamagePower, with no clamp.
- **What it scales.** The mover's velocity build 0x14592b3f0 adds the root motion (delta / dt × +0x35c, all three
  axes; in the world frame out of the ground state), then multiplies the whole velocity by +0x358. That covers the
  Lua's SetSpeedH / SetSpeedV channels and the root motion. Inertia (UpdateInertia) and impacts (UpdateHitImpact)
  are added after it in the tick 0x14594c7c0, unscaled.
- **Resets.** damage.SetGroundState (0x1458bfef0) and damage.SetWallBoundState (0x1458c2210) set it back to 1.0.
  Other writers: a copy constructor (0x1458855f0), spawned hit objects (0x1457facb0), inits to 1.0.
- **This replaces two fits.** It's the fitted reaction root motion ×0.6 (Pl02 jab 1's row has DamagePower 0.6)
  and the fitted "blow-off × power over 1" (the jab 4 finisher's 3.8).
- **Ground state on blow-off.** damage.SetBlowOffState (0x1458be030) clears the ground state (0x1458e6b40) whatever
  its argument. So the reaction's SetDamageImpact (0x1458bf670 -> the mover's knockback 0x14594a860, distance ×
  DamagePower clamped to 0..1, along the damage direction +0x4a0) keeps the direction's pitch.
- **Not it.** Distance slow (CharacterState +0x6c0.. from ActionParam 距離スロー 距離（最近）/距離（最遠）/
  スローレート（最近）, 0x1458e23a0; on with +0xd8 bit 1) has a rate of 1.0 in the common data, so it changes
  nothing. 0x1458d6240 is an angle slow (move direction against facing).

## Open: the attacker's speed on block (Pl02 jab 4), what's ruled out (read 2026-12-17)
- **The recordings.** In the first part of jab 4, the Lua calls SetAttackSpeedHBySpeed(1800, 500, 1) every frame:
  - On hit (chain 150, 130 ho) the attacker moves 29.5 cm/f, then 27.7 after its hits.
  - On block (chain_guard 110) it eases from 26.6 to ~15 while pushing, then holds 18.2 cm/f between hits (0.61x)
    whatever the gap (108-168 cm).
  - Jab 4's hits are 12 frames apart in both, so the animation isn't slowed, only the movement.
- **Not it:**
  - CharacterState +0x198's movement rate (0x1458ecf30):
    - the distance slow 距離スロー (ActionParam; common rate 1.0, no Pl02 override);
    - the angle slow 0x1458d6240;
    - the status multipliers 0x1458d5d80 (debuffs, from the status set +0x5b0);
    - the status 0x1a step 0x1458ecc40.
  - CharacterState +0x1b0, the fighter's time rate: SetAttack* times are divided by it (0x1458db2a0) and the
    movement rate is multiplied by it. Its writers are fighter-specific modes (0x1459e1f80, 0x1459e5c60,
    0x14593f9f0, 0x1459735f0).
  - The attacker's hit-result handler 0x145846d50: no mover calls; 0x1458e8610 is a gauge, 0x1458e9700 a counter.
  - Jab 4's DamageParam row (power 1.0, GuardMitigationRate 0.2).
- **Found on the way:** DamageParam has a group `DamagePowerに移動速度レートを加算` (移動速度の向き as an
  ESpeedRateDirection, 速度レート, 正の移動向きのレート最大値; row +0x1f0..+0x200, loader 0x145918ec8). It adds a rate
  from the attacker's movement to the hit's DamagePower. Pl02's Melee rows don't use it; not modelled.

## The attack's move direction aims at the target in 3D (read 2026-12-17)
- **The direction is live.** character.GetAdjustTargetDirection (0x1458344b0) returns the address of the target
  info's +0x160: the normalised 3D direction from the attacker's root to the target point, which 0x14581b8b0
  refreshes every frame. Attack.SetLastTurnDirection (0x1458c0d80) stores that address, and InitializeActionAttack's
  0x14581eba0 stores it too when it's still empty. So Attack.GetLastTurnDirection (0x1458ac340) is the live 3D
  direction to the target.
- **The vertical part is kept.** Attack.UpdateMoveDirection (0x1458262a0 -> 0x1458269c0 -> 0x14585df80 -> 0x1457d5a60)
  turns the move direction toward it, horizontally at the step's 旋回 rate, keeping the vertical part. The mover's
  speed runs along the normalised 3D direction (0x14594b020). On the ground only the horizontal part moves the
  fighter, so an attack aimed at an airborne target slows by cos(pitch).
  - In the sim: on any frame the Lua calls UpdateMoveDirection, a grounded attacker's Lua speed is × cos(pitch to
    the dummy's centre).
  - Pl02 jab 4's approach to an air-guarding dummy now matches the recording (26.6 / 23.6 / 18.6 cm/f, recorded
    26.9 / 24.5 / 20.0).
- **The turn window.** The step's ActionAttackParam 旋回 sets it, read at InitializeActionAttack (0x14581eba0):
  - +0xe0 敵方向への旋回性能を切り替える角度;
  - +0xe4 / +0xe8 / +0xec: 身体旋回時間 / 移動方向旋回率 / 旋回継続時間, 角度内;
  - +0xf0 / +0xf4 / +0xf8: the same, 角度外.

  The rate is clamped to 0..1 into +0x19c. With 旋回継続時間 > 0 a "TurnDuration" timer is started (0x1457fe6f0),
  and UpdateMoveDirection skips once it has run out (0x1457fff20). With 0, the reset (0x14581b170) leaves a ~1e7 s
  timer, so turning goes on.
- **Open.** After jab 4's first blocked hit the recorded attacker keeps 0.614× (cos of the ~52° pitch it had at
  contact) while the dummy is back on the floor. The sim goes back to full speed. Possibly how 0x1457d5a60 carries
  the vertical part from the current direction (not decoded).

## Turning ends on contact (read 2026-12-17)
- **The end conditions.** Attack.UpdateMoveDirection (0x1458269c0) ends the turn, setting the TurnDuration timer
  finished (0x14581c9e0) so the move direction stays put for the rest of the step, on any of these. The
  ActionAttackParam keys are read by 0x14580a290; the default is in brackets.
  - **Passed the enemy:** 旋回.有効終了条件.敵追い越し (+0xfc) [on].
  - **Contact:** the step's attack made contact, hit or block (CharacterState +0x214), with 旋回.有効終了条件.攻撃ヒット
    (+0xfd) [on] and not 旋回.攻撃がヒットしても旋回を持続する (+0x124) [off].
  - **Previous attack missed:** the CheckPrevAttackHit case, with 旋回.有効終了条件.前回攻撃ヒット (+0xfe) [on].
  - **End flag:** an attack-component flag (+0x208), with 旋回.有効終了条件.終了フラグ (+0xff) [on].

  Other keys: 旋回.追い越し時旋回有効 (+0x100) [off], 追い越し時旋回率, 追い越し時旋回オフセット.
- **The turn itself.** 0x1457d5a60 blends the horizontal direction (slerp) and the vertical part (lerp) toward the given
  direction by alpha = 1 - (1 - rate)^frames (0x144151270), with rate = GetTurnRate (+0x19c, the step's
  移動方向旋回率 clamped to 0..1).
- **In the sim** (studio-exesim4): a grounded attacker's Lua speed is × cos(pitch to the dummy's centre), updated
  only while turning, else kept.
- **What the recordings say.** Pl02 jab 4 after its first hit holds 0.935 (hit) / 0.614 (block), as a frozen
  direction would give. But on hit the recorded approach isn't slowed by the dummy's height (29.5-29.7 cm/f with the
  dummy 40-67 cm up), so the target point isn't the dummy's centre in every state: open.
- **Parity.** It is worse than main because the sim's dummy is too high when jab 4 lands (135 cm, recorded 67), a
  separate gap: hit frame 1.6 / 1.5 f (main 1.0 / 1.1), dummy 59.7 / 62.7 cm (56.4 / 61.0), attacker 34.9 / 55.0 cm
  (29.2 / 55.0).

## Vertical channels, the aim in the air, hit-stop creep (read 2026-12-17)
- **move.GetLastSpeedV** (0x1416d4c20) returns the mover's +0x298: the first vertical channel only. The gravity
  channel (+0x2b4) is GetLastGravitySpeed. A reaction that falls by gravity alone (SetSpeedV(0, 0, 0, Gravity, ...))
  therefore reads 0, and StrongBound's bounce is its 600 cm/s minimum. The sim keeps the two channels for these
  getters; the body still moves by their sum.
- **The aim in the air.** The Lua's horizontal speed runs along the 3D move direction in the air too: its vertical
  share adds to the vertical speed (Pl02 jab 3's dive: 3000 cm/s aimed ~45° down, the recorded dive matches).
- **Hit-stop creep.** During the hit-slow timer the fighter's time rate is 0.02 (0x1458ecf30, 0x147762dac), so a
  reaction creeps during its hit stop instead of holding (Pl02 jab 3: the dummy moves ~25 cm back while stopped,
  recorded 26). The sim interpolates from the hit point toward the reaction's first moving frame.
- **The ground-touch delay.** damage.IsTouchGroundForDamage (0x1458b2fe0) is false while the reaction's past time is
  below the damage component's +0x1a8, then reports the mover touching the ground or the ground state. Where +0x1a8
  comes from isn't traced (NoDownFrame / 60 was tested and changes nothing in parity, so it isn't in the sim).
- **Open.** After jab 3 the recorded dummy bounces up at ~6-8 cm/f, the sim at 10 (600 cm/s), so it's higher when
  jab 4 lands, and the frozen direction is steeper. The open-floor chains miss jab 4's 4th hit.
- **Parity vs main 96a14ba (held out / fitted):**
  - hit frame 1.1 / 1.0 f (1.0 / 1.1);
  - reactions 44/49 / 80/86 (46/50 / 76/81);
  - dummy 58.5 / 53.3 cm (56.4 / 61.0);
  - attacker 33.7 / 47.0 cm (29.2 / 55.0);
  - advantage 1.0 / 0.9 f (1.2 / 0.9).

## The bounce after a pitched blow-off (read 2026-12-17; open)
- **The bounce speed itself is right.** The recordings frame by frame:
  - After Pl02 jab 3 (StrongBound, power 1.0) the dummy bounces at 10.0 cm/f slowing 0.55/f: 600 cm/s under
    -2000, the sim's rule.
  - After jab 2's second hit (StrongBound, power 0.6, pitch -40) it bounces at ~6 cm/f slowing ~0.3/f: 600 and
    gravity, both x the 0.6 velocity scale.
- **The difference.** The sim's dummy is ~21 cm lower when jab 3 lands, because after jab 2's second hit the sim
  still adds the -40 deg pitch's downward share of the horizontal speed during the bounce. It rises at ~2 cm/f,
  recorded 6. In the game that share is gone by the bounce.
- **Read in the exe:**
  - The mover's velocity build (0x14592b3f0): horizontal speed x the 3D move direction (+0x188), plus the two
    vertical channels' blend x the up axis, counted only out of the ground state, plus +0x3d0 x +0x3d8.. (not
    decoded).
  - action.UpdateBlowOffPitch (0x14585b960 -> 0x1457d5840 -> 0x1457d6ae0) sets the body mesh's pitch from the
    mover's velocity (+0x2c0); it doesn't change the move direction.
  - Not found: what drops the pitched share at the landing (a floor projection of +0x188 on touch, or the mover's
    landing setting the ground state).
- **The ground-touch delay.** damage.IsTouchGroundForDamage's +0x1a8: still not traced. No direct writer on the
  damage component; it's filled in bulk. NoDownFrame is not it: tested, no effect.

## The move direction is projected onto the floor (read 2026-12-17)
- **The rule.** The mover's hit handling (0x14594de00, 0x145944120) calls AdjustMoveDirection (0x145929690) with the
  surface normal.
  - When the normal is within the walkable angle (0x1490e8274) of the fighter's up axis, and the fighter isn't in
    the excluded state (0x1458e0640, and action 0x18 with +0x306), it removes from the move direction (+0x188) its
    part along the normal, blended toward up by +0x1fc.
  - The result is not renormalised. A reaction's downward-pitched direction meeting the floor keeps only its
    horizontal share, so the bounce that follows has no downward share.
- **This was the open bounce.** Pl02 jab 2's second hit (pitch -40, power 0.6) now bounces at 600 x 0.6 as recorded.
- **In the sim:** a reaction that meets the floor stops adding its pitched vertical share until it sets a new move
  direction; the horizontal share stays.
- **Effect.** Every chain recording now lands 9 of 9 within 0-2 frames.
- **Parity vs main 3e9cb22 (held out / fitted):**
  - hit frame 0.6 / 0.6 f (1.1 / 1.0);
  - reactions 46/50 / 82/87 (44/49 / 80/86);
  - dummy 57.2 / 50.2 cm (58.5 / 53.3);
  - attacker 30.8 / 42.6 cm (33.7 / 47.0);
  - advantage 1.0 / 0.9 f (same).
- **Still open:** the damage component's +0x1a8 (IsTouchGroundForDamage's minimum time).

## The ground-touch delay is NoDownFrame (read 2026-12-18)
- **The rule.** damage.IsTouchGroundForDamage (0x1458b2fe0) returns false while the action's past time
  (0x1458395d0, the closure behind action.GetPastTimeAfterTick, bound at 0x145888b4e) is below the damage
  component's +0x1a8. After that it reports the mover touching the ground or the ground state.
- **+0x1a8.** The damage component keeps a copy of the hit at +0x188, so +0x1a8 is the hit's +0x20. The row reader
  stores `Group_Basic.NoDownFrame` there (0x145915a51), x 1/60 (0x148401d30). Two other fields confirm the +0x188
  base: DamagePower +0x1a0 (+0x18) and the wall-bounce rate +0x36c (+0x1e4).
- **In the sim:** IsTouchGroundForDamage is false before NoDownFrame / 60 seconds of the reaction.
- **Effect.** None on Pl02's recordings: parity is unchanged. Pl02's rows set 10 to 50 frames, but no recorded
  reaction asks for ground touch inside that window.

## The damage direction's yaw: sideways knockback (read 2026-12-18)
- **The rule.** The damage component builds the hit's direction in 0x145892a10 (called from its vtable methods
  0x1458c66a0 and 0x1458c2b30):
  - It starts from the base direction (the row's ダメージ方向タイプ, AttackedCharacterDirection here), flattened when
    the row's +0xb0 is set.
  - It turns that about the up axis by the row's +0xac, `Group_Direction.DamageDirectionAdjustYaw` (stored by the
    reader at 0x145916c3f), with RotateAngleAxis (0x14117eec0). Positive yaw turns toward the fighter's local +Y,
    its right.
  - It then pitches it by +0xa8 (DamageDirectionAdjustPitch) about dir x up, and normalises.
- **Pl02.** Jab 2's second hit (地上格闘2(2段目)) has yaw 10. In the recordings both fighters drift right by about
  10° from then on: chain 130 ho ends 540 cm to the side over 2990 cm along, chain 150 690 over 4490.
- **In the sim:**
  - The attacker has a horizontal facing. When the Lua aims the move direction at the target (UpdateMoveDirection,
    while turning), the facing follows the direction to the dummy, so the attacker turns after it. The exe turns
    at the step's 旋回 rate; the sim turns at once.
  - Root motion, the hit spheres and projectile spawn offsets turn with the facing. The push between the fighters
    acts along the line between their centres.
  - A reaction runs along the attacker's facing at the hit, turned by the row's yaw.
  - --sim-check still compares positions along the recording's line. The stage walls are still planes across it.
- **Effect.** chain 150's side offset now follows the recording (attacker 371 cm, recorded 373; dummy 503, 691).
  The along error grows where it hid another gap: in jab 2's approach the sim's attacker covers ~10 cm/f less than
  the game (36 against 47 cm/f at frames 34-37), probably the start inertia it inherits from jab 1. Before, the
  missing sideways travel cancelled that.
- **Parity vs c77a621 (held out / fitted):**
  - hit frame 0.6 / 0.6 f (same);
  - reactions 46/50 / 82/87 (same);
  - dummy 52.7 / 51.2 cm (57.2 / 50.2);
  - attacker 31.2 / 43.4 cm (30.8 / 42.6);
  - advantage 1.0 / 0.9 f (same).
- **Still open:**
  - tech 110: the line meets a stage wall at ~75°, and in the game the fight slides along it. The sim's wall is
    square to the line, so the dummy is pinned. This one recording is ~38% of the fitted dummy error and ~50% of
    the attacker's.
  - The turn rate (旋回 移動方向旋回率).
  - The jab 2 approach speed.

## The tracking end's inertia is the fighter's velocity (read 2026-12-18)
- **The rule.** When tracking ends, 0x14581e7a0 sets the inertia with the mover's SetInertia (0x14594ad50), the
  same call SetUpInertia makes. It takes the fighter's velocity x 追従終了時 慣性減速率 (the vertical part dropped
  with Z方向無視), caps it at 4000 cm/s, and eases it to 0 over 慣性減速時間. The keys are 攻撃ヒット済み or
  未達成 by the hit flag.
- **What the sim did.** It took the tracking speed x the rate instead, and set nothing when tracking had set no
  speed. On Pl02 jab 2 tracking arrives at once, so the sim set no speed and no inertia.
- **Effect.** Pl02 jab 2's approach now matches: about 1780 cm/s x 0.8 over 0.2 s. That's the ~10 cm/f the sim was
  missing at frames 34-37 of the open-floor chains.
- **Parity vs main 4928b83 (held out / fitted):**
  - hit frame 0.6 / 0.6 f, reactions 46/50 / 82/87, advantage 1.0 / 0.9 f (all the same);
  - dummy 42.6 / 47.8 cm (57.2 / 50.2);
  - attacker 29.9 / 39.3 cm (30.8 / 42.6).
  - Without the yaw: dummy 52.9 / 47.1 cm, attacker 26.1 / 39.7 cm.
- **Per recording:**
  - Better: chain 150 (dummy 76 -> 44 cm, attacker 60 -> 15), chain 130 ho (dummy 237 -> 144), chain 110.
  - Worse: chain_guard 110 (dummy 79 -> 85, attacker 78 -> 86: the open jab 4 block speed) and q2 300
    (attacker 6 -> 12).
  - The yaw costs chain 130 ho's attacker 21 -> 45 cm. In that recording the dummy reaches the side wall at an angle.

## PulledUp, and a hit window's own AttackParam entry (read 2026-12-18)
- **A window picks its own entry.** An ANS_AttackMelee notify can carry `OverwriteAttackIndex`. The window then
  takes its hit shapes from AttackParam `<X>_<Ground|Air>_<index>` in place of the step's own `<step + 1>`.
  - Example: a modded jab's second window has index 11 and reads `Melee_Ground_11`, whose rows are a PulledUp.
  - The sim used the step's entry for every window, so that window reused the first row. The row had already
    landed, so it never hit. The sim now uses the notify's index.
  - The exe's read of the property wasn't traced (its reflection name is at 0x148b6d920). The data names the
    entries this way.
- **damage.SetAnimationForDamagePulledUp** (closure 0x1458bd040, registered at 0x14588d9a1):
  - It plays EBattleAnimId 0x45, dm012_DmgBackAir (the enum's 62nd..69th entries map dm000..dm012; the Weak
    native's 0x3d..0x42 match the sim's dm000 / dm002 / dm004 / dm006 / dm008), through 0x1458bf0a0 -> 0x1458bef10.
  - 0x1458bef10 writes its 4th argument to the mover's root-motion scale (+0x35c). PulledUp passes the distance
    from the victim to the attacker (+0x480's location, flat in the ground state) / 350 (0x14a12c3c4).
  - Every other damage anim passes 1.0 (0x147751c3c).
  - The Lua (ActionDamageWeak CoroutineDamage_PulledUp) sets no speed, so the anim's root motion is the whole
    pull: it carries the victim in to the attacker from any distance.
- **In the sim:** that native, the scale, and 1.0 on the other damage anims. The hit passes the dummy's distance
  to the attacker.
- **The push stays as it is.** The recordings show the game pushes a standing fighter ahead of an attacker's body
  (Pl02 reach 100: the idle dummy goes 152 -> 378 cm before the hit, at the contact gap; ub_guard 130: a guarding
  one too). So a long lunge carrying the dummy before its hit window opens is game-like.
- **Parity Pl02:** unchanged against main f7e0f7b (no Pl02 row uses either).
## Stage walls at an angle; the tech gate (read 2026-12-18)
- **Walls.** --sim-check now gives the sim the stage's four walls as planes in its own frame, from the same measured
  bounds (fighter centres stay inside them).
  - A centre past a wall is pushed back along the wall's normal, so it slides along the wall. That applies to the
    dummy, the attacker, and the reaction run (its walls are turned into the run's frame along the damage direction).
  - A blown-off reaction meeting a wall still starts the wall bounce on a row with 壁バウンド有効.
  - The reaction curve keeps its sideways part.
  - The old single wall square to the line stays for projectiles and the GUI.
- **Effect.** tech 110 starts with the dummy against a wall at ~75° to the line. In the game the fight slides
  ~4600 cm along it, and the sim now does too: by frame 195 the side offset is 2558 cm (recorded 2604). Per
  recording against main 8fff261:
  - Better: tech 110 dummy 285 -> 25 cm and attacker 320 -> 22; chain 130 ho dummy 144 -> 40; adv jab 120 block
    136 -> 13; air lead 0 80 -> 9; reach 80; adv q1 150 / 200 block.
  - Worse: chain_guard 140 ho dummy 130 -> 163 cm (attacker 140 -> 63 better); tech 130 ho dummy 25 -> 46.
- **What it exposes: tech after a StrongBound bounce.** tech 110 now loses jab 4 onward (6/9 hits).
  - StrongBound accepts tech at its first bounce (SetRecoveryAccept(true)). The script reset the action's past
    time at its start, so the sim's dummy techs at once.
  - The game's dummy doesn't tech in the 9 frames before jab 4, though the bot presses jump every 4 frames.
  - With the dummy pinned at the wall, main hid this: jab 4 still reached it.
- **The tech gate in the exe.** FUN_1458a7020 (the damage component) returns 2 (tech allowed) only when:
  - the accept bit (+0x53c 0x80) is set;
  - the hit's no-tech flag (+0x243, or +0x244 when down) is clear;
  - +0x53c bits 0x40 and 0x4000 are clear;
  - not (CharacterState +0x420 >= 1 and +0xd8 bit 9).
  Then 0x1457b7710 starts the tech (0x1457bb250) when pad command 0x1a is in the command buffer (0x1458b2300).
  Not found: where ダメージ.(ダウン)受け身.許可経過時間 is compared (the UTF-16 keys at 0x1490b22f8 / 0x1490b2318 have
  no code reference), and what +0x420 / +0xd8 bit 9 are (+0x420 is compared in dozens of places).
- **Tried, not committed** (it comes from the recordings, not the exe): measuring the allowed time from the accept
  instead of the action's past time fits both tech recordings. Parity then: hit frame 0.5 / 0.7 f, reactions
  46/50 / 82/87.
- **Parity vs main 8fff261 (held out / fitted):**
  - hit frame 0.6 / 1.4 f (0.6 / 0.6);
  - reactions 46/50 / 78/84 (46/50 / 82/87);
  - dummy 31.8 / 25.9 cm (42.6 / 47.8);
  - attacker 15.8 / 14.8 cm (29.9 / 39.3);
  - advantage 1.0 / 0.9 f (same).

## The tech window (read 2026-12-18)
- **The gate is a window bit, not the accept bit.** The tech gate FUN_1458a7020 needs the damage component's
  +0x53c bit 0x80. SetRecoveryAccept (0x1458c1810) sets 0x100. 0x1458c0400 sets 0x80 only while 0x100 is on.
- **The damage action's tick 0x1457b7710 opens the window:**
  - Down (+0x53c 0x10, SetDownState 0x1458c0040): a timer (+0x17c) counts while down. It opens at +0x174.
  - Blown off (0x8, set by any SetBlowOffState 0x1458be030): it opens once the action's past time (+0x3c) is past
    max(+0x170, the hit's AdditionalTime +0x1a4) and the mover's velocity points down.
  - Neither: no window.
  - The action's loader 0x1457bea70 fills +0x170 with ActionParam ダメージ.受け身.許可経過時間 and +0x174 with
    ダメージ.ダウン受け身.許可経過時間.
  - SetBlowOffState and SetDownState both clear 0x80.
  - The tech starts (0x1457bb250) on a frame the window is open and pad command 0x1a is buffered (0x1458b2300).
- **Effect.** After a StrongBound bounce the victim rises, so the window can't open until it falls. tech 110 keeps
  all 9 hits with the wall planes, as in the game.
- **Parity vs main 9d362d0 (held out / fitted):**
  - hit frame 0.52 / 0.66 f (0.60 / 0.61);
  - reactions 46/50 / 82/87 (same);
  - dummy 32.2 / 25.8 cm (42.6 / 47.8);
  - attacker 15.6 / 14.9 cm (29.9 / 39.3);
  - advantage 1.0 / 0.9 f (same).
- **The one worse number.** The fitted hit frame: tech 110's four jab 4 hits land 1 frame late (f144+1, main
  f143+0). The sim's jab 3 flight lands ~2 frames early (z at frame 128: 48 cm, recorded 62), so the dummy is
  higher when jab 4 arrives. The held-out tech 130 ho's same hits got 1 frame better. The early landing is on main
  too; there the pinned dummy hid it. Open: jab 3's StrongBound flight time.

## Open: guarded chains in a corner, and what follows an air tech (read 2026-12-18)
The two largest remaining errors after the walls and the tech window (main ad06c60):
- **chain_guard 140 ho (dummy 163 cm): a guarding dummy in a stage corner.**
  - The recording ends in the corner of the x-max and y-min walls. The guarding dummy stays exactly there from
    frame 101 (x 2354.6, y -2347.2), and the attacker stays ~40 cm back.
  - In the sim, the attacker's push isn't quite normal to the x-max wall, so the dummy slides along it out of the
    corner (frames 165-185). The attacker overtakes it, and jab 4's AirGuard finisher sends it back out past him
    (~560 cm in 8 frames).
  - The push itself is a measured rule (the exe's push wasn't found), and the recordings don't agree on guarding
    dummies: pushed while free in Guard (ub_guard 130), not pushed in jab 4's guard stun (chain_guard 110). Not
    changed.
- **adv q2 150 hit (dummy 115 cm): no air tech out of a DamageStrong blow-off.** The game's dummy techs
  (DamageRecover) at frame 104.
  - The Strong reaction's Lua never calls SetRecoveryAccept(true). StrongBound starts with
    SetRecoveryAccept(false), and Bound and the recover reactions set it. So in the game the accept bit (0x100) is
    on when a reaction starts. The sim starts it off.
  - Tested: with it on, the sim's dummy techs at frame 105 and the dummy error drops to 79 cm (other recordings
    unchanged). But the advantage runs break (9.1 / 15.5 f), because sim-check takes the dummy free at the
    recover's ReturnToNormal. The game's dummy only reaches Idle after DamageRecover -> FastFall -> Land (frame 166).
  - The exit: action.ExitDamage (0x145832d00 -> 0x1457bc2e0) shifts to EActionId Idle (1) in the ground state or
    Land (9) when touching the floor. In the air it calls the damage action's +0x348 (0x1457d0250), which only
    stores a pending exit (+0x138 / +0x13c). What turns that into the recorded FastFall isn't traced.
  - Not changed: the accept default needs the post-tech fall (a FastFall run carried from the reaction's end
    state, then Land) to land with it. Still to find where the exe sets 0x100 at the start of a reaction.

## Tried: the corner push, and what the air tech needs (read 2026-12-18)
- **How the game's fighters keep apart (recordings, all Pl02 runs, both on the ground).** On open floor the
  centres keep 76 cm. Against a wall they overlap: 23 cm in chain_guard 140 ho's corner, 26-33 cm in tech 130 ho,
  and in chain 110's WallBound. So a blocked pushee neither slides nor holds the attacker back at 76 cm.
- **Tried, none kept** (the exe's push is still not found):
  - No push at all when it would meet a wall: the attackers run through the dummies (dummy 696 / 322 cm).
  - No slide under the push, the attacker held instead: chain_guard 140 ho is fixed (dummy 163 -> 13 cm,
    attacker 63 -> 23), but every recording sliding along a wall breaks. chain 150: 38 -> 396 cm. Those dummies
    run along a side wall and need the push to slide them.
  - Hold only when the push meets two walls at once: no change. The corner push meets only the x-max wall, nearly
    square on (0.96). The dummy leaves the corner by the push's small sideways share.
  - What would separate "slides along a wall it runs beside" from "doesn't slide off a wall it's pushed into"
    would be an angle threshold, which no source gives.
- **The air tech out of a DamageStrong needs the dummy to keep playing after its reaction.**
  - The accept bit is on at a reaction's start in the game (the Lua's pattern; the exe's writer not found).
  - After the tech, the game's dummy goes DamageRecover -> FastFall -> Land -> Idle. FastFall is a command
    transition: the action-transition code 0x1457b7e20 shifts an airborne fighter to EActionId 23 (FastFall)
    when its action allows it and pad command 0x18 is buffered. The bot mashes jump.
  - So the dummy would have to take the bot's pad commands and run the Common actions (FastFall, Land) after
    its reaction, as the Play session does for the player. The sim-check dummy doesn't, so its "free" frame
    comes at the recover's ReturnToNormal (frame 105), not at Idle (frame 166), and the advantage runs break.
  - Next step: run the dummy's post-reaction actions through the session's command / action code.

## DamageDirectionAdjustYaw 180: the damage direction's base and the victim's turn (read 2026-12-19)
- **The base direction.** 0x1458c66a0 gets it from 0x1458a1840, which switches on the row's +0xa1
  (`Group_Direction.ダメージ方向タイプ`, EDamageDirectionType in string-table order):
  - 0 NoChangeDirection, 1 AttackedCharacterDirection, 2 ActorDirection, 3 MovementDirection, 4 ActorToCharacter,
    5 AttackedCharacterToCharacter, 6 AttackedCharacterToCharacter2D, 7 ActorFrontAndBack, 8 ActorBackAndFront,
    9 BgMovSpecifiedDirection, 10 CharacterToAddFowardActorDirection, 11 AttackedCharacterDirectionWithJointRoot,
    12 OwnerActorToCharacter.
  - 1 AttackedCharacterDirection (the Pl02 rows) is the attacking character's forward vector (its root component,
    0x1436d1bb0). It doesn't depend on which side of the attacker the victim stands.
  - Only 7 / 8 pick a side: the hit actor's forward or backward, by the sign of (actor - victim) . forward.
    5 / 6 run from the attacker's position to the victim's.
  - A direction of about zero falls back to the victim's own forward x DAT_147765ad8.
- **The yaw** (0x145892a10, read 2026-12-18) turns that base about the up axis. At 180 the damage direction is the
  attacker's backward, so the victim is sent back at the attacker and past it. Nothing mirrors it by facing or side.
  0x1458c66a0 stores the result at +0x4a0. GetDamageDirection is 0x141777730, which returns +0x4a0.
- **The victim turns.** TurnToDamageDirection (binding at 0x14588d39d -> thunk 0x1458c57f0 -> 0x1458c54a0):
  - It takes the direction at +0x4d0 (0x1458c66a0's second 0x145892a10 result), drops its part along the
    fighter's up vector and negates it, then sets the actor's rotation from that.
  - So the victim faces against the damage direction. At yaw 180 its back is to the attacker, and the reaction's
    backward root motion and SetMoveDirection(GetDamageDirection()) both carry it toward the attacker.
  - +0x239 skips the turn, and +0x23a keeps the direction un-negated. Nothing in 0x145880000..0x1458f0000 writes
    either flag.
- **In the sim:**
  - The reaction already ran along the attacker's facing turned by the yaw (a rigid turn of the Lua run's path).
    That matches the exe for type 1.
  - New: a reaction whose Lua calls TurnToDamageDirection turns the dummy to face against that direction when it
    starts (Reaction::turn, Dummy::face). The viewport draws it that way.
  - Test: dummy.rs yaw_tests runs the same row at yaw 0, 180 and 90.
  - The sim still treats every ダメージ方向タイプ as type 1.
- **Passing through the attacker.** The bodies' push isn't traced (no exe code found; the sim's push is the
  measured 76 cm gap, applied when the attacker moves). The recordings don't show a moving victim being stopped by
  the attacker's body:
  - chain 110 (frames ~248-252): the wall-bounced dummy slides back along the floor through the attacker
    (dummy 800 -> 430 cm, attacker 780 -> 818).
  - tech 130 ho (frames ~242-300) also has them cross.
  - Tried: a block for the dummy moving into the attacker, at the gap or no deeper than it was. It made
    chain_guard 140 ho 163 -> 240 cm and chain 110 93 -> 105 cm, and it pinned tech 130 ho's dummy at the attacker
    while the recording moves away. Not kept.
  - So a yaw-180 victim passing through the attacker is what the sim does, and nothing traced or recorded says the
    game stops it. Settling it for a standing flinch needs a recording of a yaw-180 hit.
- **Parity:** the same as main 3ced3dd (the facing doesn't move anything).

## A reaction knocked into the attacker stops at its body (read 2026-12-19)
- **The game's collision profiles don't stop fighters.** The mover's SetCollisionType (0x145949f40, ECollisionType)
  picks a profile. 1 Normal is the default, 2 AirialOrDamage PawnPassWall, 3 EventSequence PawnOverlapBg,
  4 / 5 the PassMov ones, 6 Permeable, 7 PawnIgnoreWorldDynamic. Its FNames are set up at 0x140e8ec60.
  - The mover tick 0x14594c7c0 sets 1 each frame, 3 when its +0x5b9 is set, and 6 when the fighter's +0x740 is set.
    No damage state switches it.
  - In the game's DefaultEngine.ini, every one of those profiles has the Pawn channel at ECR_Overlap. So UE's
    capsule sweeps never stop one fighter against another, and the 76 cm contact gap (CapsuleSize Radius 38 x 2) is
    the game's own push code. Not found yet: not in the mover's speed / inertia / impact stages, not in the
    extra-velocity setter 0x14594b310 (its callers are the recover and resets), and nothing by name.
- **The recordings (measured):**
  - With the heights overlapping, the fighters are never closer than 70 cm on open floor.
  - Every closer pair is in a wall recording, mostly once the dummy has hit the wall: chain 110 and tech 130 ho
    (DamageWallBound, StrongBound, Straight) and chain_guard 140 ho (AirGuard).
  - In chain 110 (frames 237-252) the attacker presses into the wall-bounced dummy (a 34-42 cm gap) without
    pushing it. Then the dummy slides back past the attacker, 60-67 cm to its side.
- **The rule (Dummy::stop_at_attacker, run after the dummy moves each frame):**
  - It applies to a reaction whose damage direction points at the attacker (k . (dummy - attacker) < 0:
    DamageDirectionAdjustYaw 180 and the like).
  - Such a reaction doesn't get closer to the attacker than the contact gap, or than it already was. It's held on
    the side it came from and keeps its sideways part. The stage walls still hold it.
  - The attacker's own push is unchanged (push_bodies, which it runs when it moves).
  - Reactions running away from the attacker are left alone: a dummy coming back off a wall can overlap and pass,
    as the recordings show.
  - Tried and dropped: the same stop for every reaction. It made chain_guard 140 ho 163 -> 205 / 240 cm and
    chain 110 93 -> 105 cm, because it pinned those wall cases.
- **Result:** Pl02 jab 2 with yaw 180 now stays 76 cm in front of the attacker (it went to 20 cm, and through on
  other moves), and the chain's next hits land. Test: dummy.rs yaw_tests. Parity and the sim-check lines are the
  same as main 74d3eb5 (no Pl02 recording has a reaction knocked into the attacker).
- **The corner guard gap** (chain_guard 140 ho) has the same root cause, the untraced push at a wall. There the
  game lets the bodies overlap and slide instead of pinning. This rule doesn't touch it (a guard's knockback runs
  away from the attacker).

## What moves a hit target, and the attacker's tracking slide (read 2026-12-19)
- **A hit's KnockBackDistance / KnockBackTime don't move a target that's hit.** The hit (0x14589c110) copies
  them to the damage component's +0xa38 / +0xa3c.
  - The only readers are the Lua getters GetKnockBackTime / GetKnockBackDistance (0x1458ac320 / 0x1458ac310)
    and one character's own vtable function (0x1459d1850, which scales +0xa3c).
  - In the Common damage Lua only ActionGuard calls them (the guard push = KnockBackDistance x DamagePower, see
    "guard knockback"). ActionDamageSleep uses KnockBackTime as a time.
  - So on a hit that connects, changing them changes nothing, in the game and in the sim.
- **What does move the target** (all from the row or the reaction Lua, all already in the sim):
  1. The reaction's impact. SetDamageImpact(distance, time) x DamagePower clamped to 0..1, along the damage
     direction. ActionDamageWeak uses 100 cm over 0.2 s, Strong its Impact_Strong.
  2. The reaction anim's root motion and the Lua speeds, x DamagePower (the mover's +0x358, unclamped).
  3. The damage direction (type, yaw, pitch), GravityRate, AdditionalFrame.
  4. The attacker's body. While the attacker tracks into the target, the push carries the target along.
  - Pl02 jab 1 (sim, f30): DamagePower 0.2 / 0.6 / 1.0 puts the dummy at 419 / 488 / 557 cm. KnockBackDistance
    0 / 30 / 300 gives 488 cm each time.
- **The tracking slide** (ActionAttackParam 追従) is SetAttackSpeedHByDistance (0x14581c230) and
  CheckTrackingFinish (0x145800ba0), already in the sim:
  - 停止距離 is compared with the distance to the target's centre less only the attacker's capsule radius. At
    contact that's the target's radius (38 cm for Pl02), so a stop distance under it never arrives.
  - With 最低追従時間 left, or 追従範囲外でも移動はさせる on, it keeps the speed 最大距離 / 移動時間（水平）, or
    the remaining distance per frame. The attacker's body then pushes the target along for the whole minimum time.
  - Pl02 jab 1 with stop 5, max 2000, out of range on and a minimum time of 1 s: the attacker runs at about
    1980 cm/s for 60 frames and carries the dummy about 1900 cm before the hit lands at f66. With stop 50 it's
    about 2900 cm.
  - That's a likely cause of a target "knocked too far" in the game.
- **In Studio:** the damage row's quick fields now list DamagePower ("Knockback power"). KnockBackDistance / Time
  are labelled as the guard push.
