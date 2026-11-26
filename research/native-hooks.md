# Native (ASI) modding in All's Justice

How the AJ Deluxe Edition native plugin (`ajdeluxe.asi`) works, and what we learned about AJ's runtime while
building it. It is written for modders who know FModel and UE basics and can read some x64 assembly.

AJ is Unreal Engine 5.4. A lot of the battle logic is in Lua scripts and JSON data, so start there. Go native
only for what Lua and data can't reach: new enum values, engine calls, menus, cameras, music, staging files.

All code addresses we use are for **one exe build**. They are not listed here. They change with every game patch.
The structure field offsets below have held across the builds we used, but check them again after a patch.

## Loading

- **ASI loader.** Ultimate ASI Loader, installed as `dsound.dll` in `HeroGame/Binaries/Win64/`, loads every `*.asi`
  in that folder. On Proton, add the DLL override to the launch options:
  `WINEDLLOVERRIDES="dsound,dwmapi=n,b" %command%`.
- **Early.** `dsound` is a static import of the exe, so ASIs run their `DllMain` before the engine starts. That is
  early enough to change files the engine reads at startup. We stage paks (hard links into `Content/Paks/~deluxe_mods`)
  and CriWare `.awb` banks there, and patch static data such as `UEnum` constructor parameters before
  UObject init runs.
- **Language.** Ours is Rust: a `cdylib` built for `x86_64-pc-windows-gnu`, with `windows-sys` for Win32. The
  release profile uses `panic = "abort"` and LTO. Any language that makes a Windows DLL works.
- **One ASI, many modules.** Each feature (game modes, accessories, character clones, ...) is its own crate. Each crate
  builds as its own `.asi` (with a `standalone` feature that exports `DllMain`) and also as an `rlib`. The main ASI
  depends on them with `default-features = false` and calls each one's `attach()` from its own `DllMain`. If a
  separate `.asi` for a module exists in `Win64`, the main ASI skips its built-in copy, so a dev build can replace
  one module without hooking twice.
- **Launch switch.** The ASI reads `GetCommandLineW()` and does nothing but cleanup unless `-deluxe` is on the
  command line. One install then gives both the normal game and the modded one.
- **Logs.** Every module writes its own log file next to its config. Log every patch result, including "NOT
  applied" with the bytes found. When a game update moves code, you see it in the log at once.
- **Do slow work off the loader thread.** `DllMain` runs under the loader lock. Long work (network checks, waiting
  for a structure to be filled) goes in a spawned thread.

## Finding code: fixed addresses, checked bytes

We don't use pattern scanning. Each hook site is a fixed virtual address for the current exe (image base
`0x140000000`, so `site = module_base + (VA - 0x140000000)`). Before patching, the ASI checks:

- the original bytes at the site (for a call: the `E8` opcode, and that the call target is the function we expect),
- for data patches, that the data looks as expected (for example an enum has its vanilla count and last name), and
  sometimes the PE `TimeDateStamp`.

If anything differs, that hook is skipped and logged. A game update then switches features off. It does not crash
the game. Pattern scans would survive more updates. Fixed addresses with checks were faster to write and are safe.

We found the sites in a disassembler, starting from string references (asset path format strings such as
`/Game/Sequencer/Player/Common/testEnterDemo_cam`, Lua binding names, log strings) and UE's reflection names.

## Hook types we use

All are plain memory patches with `VirtualProtect` + `FlushInstructionCache`. No hooking library.

| Kind | How | Used for |
|---|---|---|
| Call-site redirect | Rewrite the `rel32` of one `E8 call`. It points at a small stub, allocated within ±2 GB of the exe, that does `mov rax, hook; jmp rax`. Keep the old target and call it from the hook. | Most hooks. It touches one caller only, so other callers of the same function keep vanilla behaviour. |
| Jump to a hand-written stub | 5-byte `jmp` over a few instructions. The stub saves registers, calls a Rust function, redoes the replaced instructions, and jumps back. | Swapping an asset path right before `FString::Printf` builds it. |
| `lea` retarget | Change the displacement of a `lea rdx, [rip+X]` so it loads our string or our function. | Swapping a format string; swapping the implementation pointer a Lua binding is registered with. |
| vtable slot | Overwrite a virtual function pointer in the class's vtable. | Hooking a virtual method on every instance. |
| Import (IAT) swap | Replace an entry in the exe's import table: `GetCommandLineW`, `PeekMessageW`, `XInputGetState`. Keep the old pointer and chain to it. | Command-line additions, a game-thread tick, pad input. Chaining lets several mods share the hook. |
| In-place code fix | Rewrite a short instruction run in place. | A vanilla null-pointer crash (one fighter's Rising field destroyed twice). |

Patterns that saved us:

- **Redirect the caller, not the function.** Most of the time you want to change one use of a function. For example,
  the battle-music function calls one inner "load and play cue by name" function. Redirecting that single call lets
  us swap the name without touching the many other places that play sound.
- **Remember what you wrote and undo it.** The game-mode module stores `(address, old value, new value)` for every
  field it changes at match start. Before the next match it restores each field that still holds our value. A rematch
  never stacks the change.
- **Check pointers before reading.** `VirtualQuery` before dereferencing anything found by scanning. Objects die
  between frames.

## The game thread

Many engine calls are only safe on the game thread. Our ASI has no engine tick of its own, so it hooks
`PeekMessageW` through the import table. The game's main loop pumps messages every frame on the game thread, so
the hook runs once per frame there. Modules chain onto each other's hook. Throttle the work (most checks run every
50-500 ms). The same hook can filter input: we turn keys we consume into `WM_NULL` so the game never sees them.

Pad input: an `XInputGetState` import hook. It can read the pad and also hide buttons from the game while a custom
menu row has focus.

## UE reflection without an SDK

We don't use a generated SDK. A few engine functions are enough:

- `FName::FName(const TCHAR*, EFindName)`: build a name to compare against. Store an `FName` as a `u64`
  (comparison index + number).
- `FName::ToString`: for logging only.
- `UObject::ProcessEvent(obj, func, parms)`: call any reflected (`UFUNCTION`) function.
- `GUObjectArray`: every live object.

UE 5.4 layouts in this build:

| Structure | Offset | Field |
|---|---|---|
| `UObject` | `+0x08` | ObjectFlags (u32) |
| | `+0x0C` | InternalIndex (i32) |
| | `+0x10` | ClassPrivate |
| | `+0x18` | NamePrivate (FName, 8 bytes) |
| | `+0x20` | OuterPrivate |
| `UStruct` | `+0x40` | SuperStruct |
| `UFunction` | `+0xB6` | ParmsSize (u16) |
| | `+0xB8` | ReturnValueOffset (u16) |
| `FUObjectArray` | `+0x10` | object chunks: pointer to an array of chunk pointers |
| | `+0x24` | NumElements (i32) (`+0x14` from the chunk field) |
| `FUObjectItem` | size `0x18` | `+0x00` object, `+0x08` flags; 65,536 items per chunk |
| `USceneComponent` | `+0x1D0` / `+0x1F0` | ComponentToWorld rotation quat / translation (doubles) |
| `AActor` | `+0x1A0` | RootComponent |
| `FGeometry` | `+0x1C` | AccumulatedRenderTransform |

How we use it:

- **Walk all objects.** Go through the chunks. Skip null objects, items flagged Garbage / Unreachable / Async /
  PendingConstruction, and objects flagged ClassDefaultObject / ArchetypeObject / BeginDestroyed / FinishDestroyed.
- **Find a class's instances.** Compare `Class->Name` against an FName, walking `SuperStruct` up for subclasses. That
  is how the music module finds every `CharacterBattle` and the `RoundManagementComponent`.
- **Find a UFunction.** Look for an object named `SetText` whose Outer is named `TextBlock`. Find CDOs by name
  (`Default__GameplayStatics`, `Default__WidgetBlueprintLibrary`, `Default__KismetTextLibrary`) to call static
  functions on.
- **Call it.** Allocate a buffer of at least `ParmsSize` bytes, write the parameters at their offsets, call
  `ProcessEvent`, and read the return value at `ReturnValueOffset`. Get parameter offsets and struct layouts from a
  reflection dump of the game. We used UE4SS.
- **Keep object pointers safe.** Store `(pointer, InternalIndex)`. Before using a pointer again, check that the
  array slot at that index still holds the same pointer and is not flagged for destruction.

With this we built real UI: the custom rule rows on Free Battle's RULE SELECT screen are new instances of the
screen's own row widget class, made with `WidgetBlueprintLibrary.Create` and added with
`VerticalBox.AddChildToVerticalBox`, with text set through `KismetTextLibrary.Conv_StringToText` +
`RichTextBlock.SetText`. Mouse hit-testing uses `Widget.GetCachedGeometry`.

## Talking to Lua

AJ's fighter logic is Lua (`Script/Character/Player/PlNN/...`), run through native bindings. Our cleanest
Lua-to-native channel reuses an existing binding:

- `Attack.IsPrevAttackIdCheck("EAttackId::Something")` takes a string and returns a bool. In vanilla, a name that is
  not a real `EAttackId` returns `false`.
- The ASI retargets the `lea` that registers this binding's implementation, so our function runs first. If the
  string starts with `EAttackId::Deluxe`, the ASI handles it and returns its own answer. Anything else goes to the
  original.
- The string arrives as an MSVC `std::string`: data inline at `+0x00` when capacity (`+0x18`) is 15 or less,
  otherwise a pointer at `+0x00`; length at `+0x10`.
- Lua then sends commands and asks questions with plain calls, wrapped in `pcall`:
  - `"EAttackId::DeluxeLog:<text>"` writes `<text>` to our log, which makes Lua debugging much easier.
  - `"EAttackId::DeluxeCineBegin"` / `"...CineEnd"` bracket a cinematic.
  - `"EAttackId::DeluxeTeamJoin"` asks whether this fighter should join a team attack.
- **Without the ASI, every one of these calls returns `false`, so the Lua still runs as vanilla.** Design every
  question so that `false` means "do the normal thing".
- The binding receives the fighter's attack component, not the fighter. We map it back through the fighter's
  `+0xC28` pointer (see the table below), using a list of fighters seen this match.

## Battle structures

Offsets in AJ's own classes, found by reversing and checked in matches.

### `UBattleSettingWork` (the match setup)

The game fills this before a battle. The game-mode module hooks the call where the battle game mode's init sets
the work's status to 2. Both players' games make that call, so edits there apply on both sides of an online match.
The module edits the fields right after the original call returns.

| Offset | Field |
|---|---|
| `+0x32` | EBattleMatchType (u8): 0 local, 1 casual/LAN, 2 ranked, 3 room |
| `+0x3D` | stage id (u8, EStageId) |
| `+0x50` | player entries (pointer); count at `+0x58` |

Player entry `p` = `entries + p * 0x590`. Character block `i` (team slot 0-2) = `entry + i * 0x1A0`.

| Offset in block | Field |
|---|---|
| `+0x00` | character id (u8, the `PlNN` number). 0 = empty slot |
| `+0x40` | HealthRate (f32) |
| `+0x78` | LowHealthGear1 |
| `+0x94` | PlusGaugeRate (f32) |
| `+0x98` | BeginAwakeningFlag (u8): start in Rising |
| `+0x9C` | BeginAwakeningGauge (f32): starting Rising gauge (100 = full) |
| `+0xA0` | a Rising gauge rate. We multiply it to refill Rising faster. Exact name not confirmed |
| `+0xA4` | AwakeningCostRate (f32): Rising drain |

The block's status fields follow the row order of `DT_BattleStatusParameter`, so you can name more of them from
that table.

Entry `+0x4E2` holds two bytes that differed between human (`00 02`) and CPU (`01 04`) players in our tests. We have
not used it beyond that.

Recipes:

- **True 1v1:** write character id 0 into blocks 1 and 2 of both entries. The tag slots show empty and one KO ends the
  match.
- **Permanent Rising:** gauge 100 plus a near-zero AwakeningCostRate works offline. Online it caused rare input
  freezes. Setting BeginAwakeningFlag (starting already in Rising) was the cause, so we don't set it. What we ship:
  start with a full gauge and a 10x refill rate, and leave each Rising its normal length.
- **More health / faster Plus Ultra:** multiply HealthRate or PlusGaugeRate.

A first attempt used one wrong extra offset. It wrote a float into a pointer field and crashed match load. Check
your writes against live values (they should look like `1.0`) before you ship.

### `ACharacterBattle` (a fighter)

| Offset | Field |
|---|---|
| `+0x4C0` | character id (u8) |
| `+0x4C9` | side (u8): 0 = 1P, 1 = 2P. Same numbering as the online player number |
| `+0x4D5` | team slot (u8, 1-3) |
| `+0x4D7` | sub-character flag (u8, for example Kirishima Unbreakable) |
| `+0xC28` | battle controller / attack component |
| `+0xE40` | Plus Chain component (tag follow-up Plus Ultra) |
| `+0xF18` | status component |
| `+0xF60` | IsDead (u8) |

Status component: a TArray of `0xF0`-byte entries at `+0xB0` (count `+0xB8`). Byte 0 of an entry is its key
(1 = health). The entry holds max at `+0x54` and current at `+0x5C`. Our notes on the tag/sidekick gauge entry:
refill timer `+0x7C`, refill period `+0x6C` (25 s), gauge `+0x80`. Plus Ultra gauge: 240 per bar (720 = 3 bars),
float at `+0x54` of its gauge entry.

### Others

| Class | Offset | Field |
|---|---|---|
| `URoundManagementComponent` | `+0xB8` | seconds left on the round clock (f32). Infinite-time matches never count down |
| `UBattleSoundWork` | `+0x70` / `+0x80` / `+0x90` | BattleBGM / PrioritizeBGM / PlayingBGM (FString) |
| `AGameStateBattle` | `+0x558` | last battle winner (`ACharacterBattle*`) |
| `ABgMov` (breakable stage prop) | `+0x11F0` | FMovDestructParam: one bool per break cause |
| | `+0x1298` | FMovDamageParam: whether the prop hurts fighters |
| `UWidgetRuleSelect` | `+0x630` / `+0x634` | selected row / selected choice |

## Online: keep both sides the same

AJ's online battles are lockstep: both games simulate the whole match from inputs. Any gameplay difference between
the two games desyncs the match.

- Anything that changes gameplay must be computed the same way on both sides. Our online game mode is not read from a
  local config file. It is picked from a hash of both teams' sorted fighter ids plus the stage id, so both games
  get the same pick. In rooms (still in testing), the player who picks the stage also picks the rules, and the pick is
  sent to the other side.
- Purely visual changes (lighting, hiding walls, cameras, music) can differ per player.
- Breakable-prop toggles change gameplay, so they stay at the default online.
- Test online changes with two game copies on a LAN and compare per-frame state.
- Deluxe uses its own matchmaking and blocks Ranked.

## Features and how they are done

### Custom game modes

Config file plus RULE SELECT rows. At match start the hook reads the settings and edits `UBattleSettingWork` as
above. Tag-swap-free "OJ2 assist" mode hooks the character controller's ChangeCharacter virtual (vtable slot): a
manual swap becomes a one-attack assist, and the partner's sidekick gauge is emptied, so it refills on the game's
own 25 s timer and both sides agree.

### Adding stages

Two runtime patches, no exe file change:

1. **New `EStageId` values.** The enum is built at UObject init from a static `FEnumParams` in the exe's `.data`. Before
   init (in `DllMain`), point its enumerator array at a bigger copy (vanilla entries plus ours, for example
   `EStageId::OJ2_St103_Bar = 25`) and raise the count. Do the patch only if the vanilla count and last name
   (`EStageId::Max`) match.
2. **Stage id to level.** A native `TMap<EStageId, FString>` maps each id to a stage key. Key `804_d` loads
   `/Game/Stage/St804/St804_d`. The stage select art uses the first three characters (`804`), so a variant map shares
   its base's art. A static initializer fills the map. Wait for it to fill, then rebuild it with the game's own
   `TMap(initializer_list)` constructor, using the vanilla pairs plus ours.

The levels themselves and the stage-select data and art ship in paks. See `stages.md`.

### Cameras and cinematics

AJ builds level-sequence paths with `FString::Printf`, for example the generic intro camera. Redirect that one call
and return your own path per character (`/Game/Sequencer/Player/PlNN/PlNN_ev010_cam`). The rest of the game loads
it as usual. Camera loads go through a queue on a loader component (a TArray of 8-byte requests; byte 4 is the
sequence id). To play an extra camera, copy a queued request and change its id.

OJ2 cameras store their field of view for a 36 mm filmback. AJ's camera default is 23.76 mm, so OJ2 cameras look
about 1.5x zoomed until they are rebuilt with a 36 mm filmback.

### Music

The battle-music function picks a name (PrioritizeBGM, else BattleBGM, else the stage's BGM), stores it in
PlayingBGM, and calls an inner function that loads `/Game/Sound/Bgm/<name>` and plays it. We redirect that one
call and sometimes swap the name for one of our cues. PlayingBGM keeps the original name, so the game's own "already
playing" check still works. For a mid-match switch (our "climax" track when the last fighter is low or the clock
reaches 30 s), the game-thread tick clears PlayingBGM and calls the music function again. The new cue sheet ships
in a pak; its streamed `.awb` has to be loose (see `packing.md`).

### CPU combo routes (data only)

No native code. The CPU picks attacks from `DB/Character/Player/PlNN/AIComboList.json`. We add longer routes two
ways:

- `DX:<route>`: a new starter entry the CPU can pick by itself.
- `DX+:<route>`: the rest of a route, added as a follow-up to the vanilla starter it begins with (the AAA string,
  the unblockable, ...). The CPU uses basic starters much more than any single new entry, so most of our routes
  play through these links.

Each step copies the timing and range fields of vanilla's own entry for that command, and only runs if the
previous attack hit. A dropped route stops early. Routes came from combos landed in recorded matches. These files
replace vanilla ones, so `dblist.txt` doesn't change.

### Balance edits

Two layers:

- **Data:** damage, health, tracking and similar values are DB JSON under `DB/Character/Player/PlNN/` (for example
  `ActionParam.json`, `GaugeParam.json`, `Attack/<Move>/DamageParam.json`, `ActionAttackParam.json`). Our build
  script holds a spec of `(file, key path, vanilla value, new value)` and stops if a vanilla value no longer matches,
  which catches official patches. Keep the files' BOM and CRLF.
- **Lua, for what no key controls:** startup and armor timing, cancel routes. A loader added to the Common
  `Battle/Initial.lua` wraps each fighter's move functions. "N frames later" plays the first 2N frames at half speed,
  "armor from frame F" turns super armor off until frame F, and extra cancels use
  `action.SetHitCustomizeAttackCancel` after a clean hit. This is all Lua, so it is deterministic online as long as
  both players have the same files.

### Character clones (summary)

A clone is a new character id (100-254) that falls back to a base character for every file it doesn't ship. The
game builds every lookup from the id (`Pl%02d` gives `Pl160`). The clone module hooks the lookups:
`FFileHelper::LoadFileToString` (Lua, DB JSON, `dblist.txt`), `StaticLoadObject` (assets), the JsonDB field getter,
the pawn class lookup, sequence path `Printf` calls, and more. Each lookup first tries the clone's own path quietly
(`LOAD_Quiet | LOAD_NoWarn`), then retries with the base id. It also adds `ECharacterId::<Name>` values the same way
as the stage enum, so DataTables can name the new id.

## Debugging tips

- Add a vectored exception handler that logs the exception code, the exe-relative address, and return addresses from
  the stack. A crash then points straight at your hook or at a bad struct offset.
- Log the first call of every hook with its arguments. Most "doesn't work" reports are a hook that never fires,
  because a different caller does the work. One example: of nine call sites of a command-to-attack function, only
  one per-frame site handled the Plus Ultra press.
- Find a struct field by changing it in game and scanning memory (the round clock was found this way), then confirm
  it in the disassembly.
- After a game patch, expect every fixed address to fail its byte check. Re-find the sites before you ship.
