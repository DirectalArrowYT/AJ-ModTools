# Lua in All's Justice

Research notes from the AJ Deluxe Edition mod. For modders who know FModel and UE basics.

AJ drives fighter moves from Lua. The Lua decides which animation plays, when the hitbox data switches,
how the fighter moves and what can cancel into what. Numbers (damage, speed, armor) come from JsonDB
files. This page covers the layout, the engine functions we used and how we hooked scripts. The move
ids and DB files are in `commands-and-attacks.md`.

All code on this page is ours, not copied from the game.

## 1. Where the scripts are

Everything is under `HeroGame/Content/Script/`. The game reads it from a legacy `.pak` only (loose
files), not from IoStore. See `packing.md`.

```
Script/Character/Player/
  Common/Battle/
    Initial.lua                 loaded for every fighter
    Action/ActionCommon.lua     shared helpers (Sleep, Execute_ActionScript, ...)
    Action/ActionAttack.lua     shared attack helpers
    Action/ActionGuard.lua, ActionIdle.lua, ActionJump.lua, ActionDash.lua, ActionDodge.lua,
    ActionSidekick.lua, ActionDemo.lua, parkour and air-mode actions
    Damage/ActionDamageWeak.lua, ...Strong, ...Stick, ...GuardBreak, ...Grabbed, ...Freeze, ...
  PlNN/Battle/
    Initial.lua                 the fighter's entry script
    BattleSetting.lua           per-fighter settings
    Action/Attack/ActionAttack<Name>.lua   one file per move (Melee, Unique1, PlusUltra1, ...)
```

A fighter's `Initial.lua`:

1. sets `package.path` from `core.GetContentRoot()`,
2. runs `BattleSetting` through `doscript(characterbase.GetCharaScriptPath() .. "Battle.BattleSetting")`,
3. runs each `Battle.Action.Attack.ActionAttack<Name>` the same way,
4. ends with `UseAttack.CallBattleSetting()`.

Module names use dots, not slashes. `characterbase.GetCharaScriptPath()` returns the fighter's own
script root, and `characterbase.GetCommonScriptPath()` the Common one.

Each fighter runs in its own Lua state. Globals in one fighter's scripts are not visible to the other
fighters.

## 2. How a move script is shaped

Each move file defines globals with a fixed naming pattern. `X` is the move name (`Melee`,
`Unique1`, `PlusUltra1`, ...).

| Global | Called when |
|---|---|
| `OnBattleSetting_ActionAttackX()` | At load, from `UseAttack.CallBattleSetting()`. Registers the move with `UseAttack.UseAttackSetting(...)`. |
| `LoadJsonParam_ActionAttackX()` | At load. Reads DB values into locals. |
| `OnBeginFunction_ActionAttackX()` | The move starts. Usually just `Execute_ActionScript(Coroutine_ActionAttackX)`. |
| `Coroutine_ActionAttackX()` | The move body. Runs as a coroutine, one step per frame. |
| `OnEndFunction_ActionAttackX()` | The move ends or is interrupted. Clean-up goes here. |
| `SetReserveProjectileGenerate_ActionAttackX()` | An `AN_ReserveProjectileGenerate` notify fires. Calls `Projectile.ReserveProjectileGenerate(i)`. |
| `OnCounterSuccess_...`, `OnReflectSuccess_...` | Counter and reflect callbacks on moves that have them. |

`Sleep(n)` in `ActionCommon.lua` is `coroutine.yield(n)`. `Sleep(1)` waits one frame.

A move body we wrote, in the same shape as the game's. This is a held-button charge then a fire:

```lua
function DeluxeChargeShot()
  Attack.SetInitialTurnDirection(character.GetAdjustTargetDirection())
  move.ClearSpeed()

  Attack.InitializeActionAttack(3)          -- use the DB step [3] (hitboxes, tracking, armor)
  Attack.PlayAnimation("EPl26AmajikiAnimationId::pu020_AttackPlusUltra2Begin")
  local t = 0
  repeat
    Sleep(1)
    t = t + 1
  until (t >= 20 and Attack.IsReleaseLawButton("ECommandId::PushUnique2")) or t >= 75

  Attack.InitializeActionAttack(4)
  Attack.PlayAnimation("EPl26AmajikiAnimationId::pu021_AttackPlusUltra2_0")
  local blow = false
  repeat
    Sleep(1)
    if not blow and Attack.GetChangeSection() then   -- AN_ChangeSection notify
      blow = true
      Attack.InitializeActionAttack(5)               -- switch to the blow-off hit
    end
  until animation.IsFinished()
  action.SetFinishAndShiftAction("EActionId::Idle")
end
```

Animations are named by enum string: `"EBattleAnimId::OraOraBattleLoop"` for shared ones and
`"EPlNN<Name>AnimationId::<key>"` for the fighter's own. Only keys in those native enums work. See
`characters.md`, section 6.

## 3. Engine functions we used

Grouped by table. Most of these are used by the game's own scripts too. Behaviour notes are what we
observed.

### `Attack`

| Function | Notes |
|---|---|
| `InitializeActionAttack(i)` | Loads DB step `i` of the current move (hitboxes, tracking, armor). Called once per hit of a string. Re-applies DB armor. |
| `PlayAnimation(id)` | Plays a montage by anim id string. |
| `SetAttack("EAttackId::X")` | Switches to another attack. We used it to start a different move from inside one (Rising PU, an air Q3). |
| `GetAttackParamAsFloat(path)`, `GetAttackParamAsInt(path)` | Reads the move's DB, e.g. `"PlusUltra1.地上[1].ループ回数"`. |
| `GetBeginOnGround()` | True if the move started on the ground. |
| `GetChangeSection()` | True when the montage hit `AN_ChangeSection`. |
| `UpdateMoveDirection(dir, rate)`, `GetTurnRate()`, `GetLastTurnDirection()` | Turning while a move runs. |
| `SetInitialTurnDirection(d)`, `SetLastTurnDirection(d)` | Face a direction. |
| `SetUpInertia(...)` | Carry speed into the move. |
| `SetAttackSpeedHBySpeed`, `SetAttackSpeedHByDistance`, `SetAttackSpeedV` | Move the fighter during the attack. |
| `SetAnimPlayRate(r)` | Montage play rate. |
| `SetDisabledHoming(b)` | Turns off tracking for this attack. |
| `IsReleaseHold()` | Unreliable: reports "held" on some montages even after release. |
| `IsReleaseLawButton("ECommandId::PushUnique2")` | Raw button state. Use this for tap/hold moves. |
| `IsPrevAttackIdCheck("EAttackId::X")` | Checks the previous attack. See section 5 for our other use. |

### `action`

| Function | Notes |
|---|---|
| `SetFinishAndShiftAction("EActionId::Idle")` | End the move and go to another action. |
| `UpdateTurnToDirection(d)`, `GetMoveDirection()` | Turn the model. |
| `SetHitAttackCancel(name, b)`, `SetDefaultAttackCancel(name, b)` | Open a cancel on hit / always. Names like `"CF_Dash"`. |
| `SetHitCustomizeAttackCancel(move, b)`, `SetDefaultCustomizeAttackCancel(move, b)` | Allow a cancel into a move, e.g. `"Unique1"`. |
| `SetEnableActionToShift("EActionId::DashBegin", b)` | Allow a shift to another action. |
| `LogPrint(...)` | Engine log. |

### `state`

| Function | Notes |
|---|---|
| `SetSuperArmorForAttack(v)` | `-1.0` turns armor on, `0.0` off. |
| `SetInvincible(b)`, `SetCounterState(...)`, `SetIgnorOverlap(b)` | (the spelling is the game's) |
| `IsHitMyAttack()`, `IsBlockedMyAttack()` | Did my attack hit or get blocked. Does not see projectile hits. |
| `IsOnGround()`, `GetAttackLevel()` | |
| `IsValidAbnormalStatus("EAbnormalStatusId::Erase")` | Status checks (Erase is Aizawa's). |
| `AppendGrabDataByCharacter`, `SetGrabData`, `IsGrab`, `EndGrab` | Grabs. |

### `character`, `move`, `animation`, `command`, `Awaking`

| Function | Notes |
|---|---|
| `character.GetAdjustTargetDirection()`, `GetTargetDirection()`, `GetTargetDistance()` | Where the opponent is. |
| `character.GetHealthRate()` | 0..1. |
| `character.AddSpecialMoveCount`, `ResetSpecialMoveCount` | A per-fighter counter. |
| `character.GetAnotherTypeID()` | A per-fighter variant number. |
| `character.ChangeCharacterCapsuleSize(...)` | Resize the collision capsule. |
| `move.IsTouchGround()`, `ClearSpeed()`, `SetSpeedH(...)`, `GetLastSpeedH()` | |
| `animation.IsFinished()`, `SetAnimationSpeed(s)`, `PlaySimple(...)` | `IsFinished` never turns true on some looping montages. Add a frame cap. |
| `command.IsEnableCommand(...)`, `IsEnableCustomizeCommand(...)`, `GetLeverDirection()` | Input. `IsEnableCustomizeCommand("Push")` only fires on the press. |
| `Awaking.IsAwaking()`, `StartAwaking()`, `IsStrongerUniqueAttack()` | Rising. |
| `ParkourEffect.CreateEffect(path)`, `CreateAttachEffect(...)`, `DestroyEffect(...)` | Spawn Niagara effects from Lua. Destroy what you create. |
| `Projectile.ReserveProjectileGenerate(i)` | Fire projectile row `i`. |

Fighters with native code also expose a table named after their class, for example
`Pl24Mirio.BeginPermeableState`, `Pl02Bakugo.PlayGadgetAnimation`, `Pl43Hawks.IsHitPlusShot`,
`Pl221Monoma.SetImpact`. These only work on a pawn of that class.

`printf` and `action.LogPrint` write to the game log.

## 4. Hooking scripts

We never edited a fighter's attack files when a hook would do. Lua globals can be replaced at any
time, so the pattern is: load your file, wait until the game's files are loaded, then wrap.

### Where to load your file

Add a `doscript` line to an `Initial.lua`. For every fighter, use
`Script/Character/Player/Common/Battle/Initial.lua`. For one fighter, use `PlNN/Battle/Initial.lua`,
after its attack scripts. Our Common `Initial.lua` loads our files before `ActionAttack` (so they can
install a hook on `UseAttack.CallBattleSetting`) and a few after it (to wrap functions it defines).

A `doscript` of a missing file shows an engine "failed to load" dialog. `pcall` does not stop it.
Ship every file you load.

### Wait for all attack scripts

The fighter's attack scripts load after Common. Wrap `UseAttack.CallBattleSetting`, which runs last:

```lua
local function Install()
  -- every OnBeginFunction_ActionAttack* exists now
end

if UseAttack ~= nil and UseAttack.CallBattleSetting ~= nil then
  local orig = UseAttack.CallBattleSetting
  UseAttack.CallBattleSetting = function(...)
    orig(...)
    pcall(Install)
  end
end
```

### Know which fighter you are

```lua
local myId = characterbase.GetCharaScriptPath():match("Pl(%d+)")   -- "02", "160", ...
```

### Wrap a move's begin or end

```lua
for _, a in ipairs({"Melee", "Unique1", "Unique2", "PlusUltra1"}) do
  local name = "OnBeginFunction_ActionAttack" .. a
  local orig = _G[name]
  if orig ~= nil then
    _G[name] = function(...)
      if IsErased() then                 -- our check for Aizawa's Erase
        Execute_ActionScript(DropMove)   -- run our own coroutine instead
        return
      end
      return orig(...)
    end
  end
end
```

`OnEndFunction_ActionAttack<X>` runs when the move ends or is interrupted. Clean up there (armor,
props, anim speed).

### A per-frame tick inside any move

Every move body calls `Sleep`. Wrap it to run code once per frame:

```lua
local origSleep = Sleep
Sleep = function(count)
  Step(count)          -- our per-frame code
  return origSleep(count)
end
```

The k-th `Sleep` closes frame k, so what you set in `Step` applies from frame k + 1.

We used this to change move timing. No DB key holds startup or armor timing, so we slow the
animation for the first frames and move the armor start:

```lua
-- delay a move by N frames: half speed for the first 2N frames
pcall(animation.SetAnimationSpeed, 0.5)
-- ... after 2N ticks:
pcall(animation.SetAnimationSpeed, 1.0)

-- armor from frame F instead of frame 1
pcall(state.SetSuperArmorForAttack, 0.0)   -- at the start
pcall(state.SetSuperArmorForAttack, -1.0)  -- on frame F
```

`Attack.InitializeActionAttack` re-applies the DB armor on every hit of a string, so wrap it too if
you change armor.

### Wrap an engine function

Engine tables are ordinary Lua tables, so their functions can be wrapped as well. This freezes the
direction a fighter's scripts read while a flag is set:

```lua
local orig = character.GetAdjustTargetDirection
local frozen = nil
character.GetAdjustTargetDirection = function(...)
  if FoeHidden() then
    if frozen == nil then frozen = orig(...) end
    return frozen
  end
  frozen = nil
  return orig(...)
end
```

### Replace a move body

Define `Coroutine_ActionAttackX` (or a helper it calls) again after the vanilla file loads. The last
definition wins. Keep the vanilla function in a local if you want to fall back to it:

```lua
local vanilla = Coroutine_ActionAttackUnique2_Ground
Coroutine_ActionAttackUnique2_Ground = function(...)
  if HeldFor(8) then return DeluxeChargeShot() end
  return vanilla(...)
end
```

### Branch a move on Rising

```lua
if Awaking.IsAwaking() and Attack.GetBeginOnGround() then
  Attack.SetAttack("EAttackId::PlusUltra2")
end
```

The game must have DB data and an anim for the attack you switch to.

### Open extra cancels

```lua
action.SetHitCustomizeAttackCancel("Unique1", true)   -- on hit, Q1 may cancel this move
action.SetHitAttackCancel("CF_Dash", true)
action.SetDefaultAttackCancel("CF_Dash", true)
action.SetEnableActionToShift("EActionId::DashBegin", true)
```

Call these while the move runs, after the frame you want the cancel to open.

### Patching a Common file

Some fixes need the Common files themselves. For example a fighter stuck in a bury (stick) state
only popped out after we added a health-drop check to `Common/Battle/Damage/ActionDamageStick.lua`.
When you replace a Common file you replace it for every fighter, and only one pak can ship it.

## 5. Talking to native code

Lua has no direct way to call your own native code. We found two channels.

**`Attack.IsPrevAttackIdCheck`.** In vanilla it returns false for an `EAttackId` name it does not know.
Our native plugin hooks this binding and answers custom strings. Lua sends a message and gets a bool:

```lua
function DeluxeLog(msg)
  pcall(function() Attack.IsPrevAttackIdCheck("EAttackId::DeluxeLog:" .. msg) end)
end
```

Without the plugin every such call returns false, so the Lua still runs on a plain game. We used it
for logging, cameras, team PU checks, attaching props (see `accessories.md`, section 9) and a
"cloaked" flag.

**Special move count and another-type id.** `character.AddSpecialMoveCount` writes a per-fighter field
the HUD can show. We wrote `100 + count` there for a HUD counter. `character.GetAnotherTypeID()` reads
another field. The engine reads that one only at spawn (to choose `_AnotherNNN` param files), so
later writes are free for your own use.

## 6. Pitfalls

- **Always `pcall` engine calls in hooks.** An error inside a coroutine ends the move in odd ways.
- **The 200-local limit.** Lua allows 200 locals per function. Big generated scripts hit it. Put data
  in tables.
- **Moves that never end.** `animation.IsFinished()` may never turn true (looping montages, or a montage
  missing `AN_AnimEnd`). Add a frame cap to every loop.
- **Waiting on a notify the montage lacks.** A loop on `Attack.GetChangeSection()` hangs forever if the
  montage has no `AN_ChangeSection`. Add a fallback after N frames.
- **`state.IsHitMyAttack()` does not see projectile hits.**
- **Held buttons.** `Attack.IsReleaseHold()` can report held after release. `IsEnableCustomizeCommand("Push")`
  fires only on press. Use `Attack.IsReleaseLawButton(...)` for tap/hold.
- **Effects.** `ParkourEffect.CreateEffect` leaves the effect in the world. `CreateAttachEffect` called
  from `Initial.lua` spawns at the world origin. Call both from a running action.
- **Lua cannot add anim keys.** It can only play keys from the native enums.
- **Lua cannot do everything.** AFO's Rewind swaps actors natively (Pl216, 244, 245). We could not
  rebuild it in Lua.
- **Online.** Changed Lua desyncs against a player without the same files.
