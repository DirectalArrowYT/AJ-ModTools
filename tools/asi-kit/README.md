# ASI starter kit for MY HERO ACADEMIA: All's Justice

A small Rust template for native mods. It builds `example.asi`, a Windows DLL that the game loads through an
ASI loader. It shows the pieces most native mods need:

- safe loading (`DllMain` does little, slow work runs on a thread),
- a log file next to the game exe,
- hooks at fixed addresses that check the original bytes first,
- a byte-pattern (signature) scanner,
- call-site, `lea`, vtable and import-table hooks,
- UE reflection without an SDK: walk all objects, read names, find classes and functions, call `ProcessEvent`,
- running code on the game thread,
- a Lua to native channel,
- a crash logger.

The example feature is harmless and offline. It logs the engine version once. Then it logs the fighters when a
battle starts, and a line when the battle ends. It changes nothing in the game.

The kit is written for AJ (Unreal Engine 5.4, Windows x64). On Linux the game runs under Proton, and the ASI
works there too.

Read [`../../research/native-hooks.md`](../../research/native-hooks.md) first. It explains the design and lists
the struct offsets this kit uses.

**Not tested in game.** The kit builds, and its three signatures matched the exe build we checked. Nobody has run
this exact DLL in the game yet. Read your log on the first run.

## Files

| File | What it does |
|---|---|
| `src/lib.rs` | `DllMain`, the init thread, the order things start in. |
| `src/log.rs` | `example.log` next to the exe. The `log!` macro. |
| `src/mem.rs` | The main module, safe reads, checked patches, code stubs near the exe. |
| `src/scan.rs` | Signature scanner, rip-relative operand helper, voting. |
| `src/hook.rs` | `redirect_call`, `retarget_lea`, `hook_vtable`, `hook_iat`. |
| `src/ue.rs` | GUObjectArray, FName to string, find object / class / function, `ProcessEvent`. |
| `src/tick.rs` | The game-thread tick (`PeekMessageW` import hook), timers, one-shot jobs. |
| `src/example.rs` | The example feature, and a placeholder fixed-address hook. |
| `src/lua_channel.rs` | The Lua to native channel, with a placeholder address. |
| `src/crash.rs` | Logs access violations with exe-relative addresses. |

## Build

You need Rust (<https://rustup.rs>).

On Windows:

```sh
rustup target add x86_64-pc-windows-gnu    # or use the default MSVC target
cargo build --release
```

On Linux (cross-compile):

```sh
rustup target add x86_64-pc-windows-gnu
# Arch: sudo pacman -S mingw-w64-gcc    Debian/Ubuntu: sudo apt install gcc-mingw-w64-x86-64
cargo build --release --target x86_64-pc-windows-gnu
```

The DLL is `target/x86_64-pc-windows-gnu/release/example.dll` (or `target/release/example.dll` on Windows with
the default target). Rename it to `example.asi`.

To build somewhere else, set `CARGO_TARGET_DIR`. Rename the crate in `Cargo.toml` and `LOG_NAME` in `src/log.rs`
when you make your own mod.

## Install

1. Get Ultimate ASI Loader (x64). Put its DLL in `HeroGame/Binaries/Win64/` as `dsound.dll`. Many AJ ASI
   mods already use it. If you have one installed, skip this step.
2. Copy `example.asi` into the same `HeroGame/Binaries/Win64/` folder.
3. Linux / Steam Deck only: in Steam, set the game's launch options to
   `WINEDLLOVERRIDES="dsound=n,b" %command%`. If another mod tells you to add more DLLs, list them all, for
   example `dsound,dwmapi=n,b`.
4. Start the game. Look at `HeroGame/Binaries/Win64/example.log`.

To turn the mod off without removing it, create an empty file `example.off` in the same folder.

Play offline while you test native mods. Don't take a modified game into online or ranked matches.

## What the log should show

```
[    0.000] example 0.1.0 loaded; exe timestamp 0x........
[    0.001] example: call hook not configured (MY_CALL is None)
[    0.001] lua channel: not configured (BINDING is None)
[    0.001] game-thread tick: PeekMessageW hooked
[    0.350] UE globals found in 340 ms: GUObjectArray exe+0x..., FNamePool exe+0x..., ProcessEvent exe+0x...
[    2.100] engine ready after 1700 ms: 123456 object slots
[    2.300] example: engine version 5.4.x-...
[   61.000] example: battle started, 6 fighters
[   61.000] example:   Pl01 side 1P slot 1 up (BP_...)
...
[  190.000] example: battle ended
```

If a line says "NOT applied" or "not found", that piece is switched off. The game keeps running.

## How it starts

`DllMain` runs while Windows holds the loader lock. Anything slow or anything that waits can deadlock the game
there. So `DllMain` only:

- opens the log,
- installs the crash logger,
- applies small byte patches that must land before the engine runs that code,
- swaps the `PeekMessageW` import (one pointer),
- starts the init thread.

The ASI loader is a static import of the exe, so this all happens before the engine starts. That is early enough
to patch static data or stage files the engine reads at startup.

The init thread scans for the engine globals. Then it waits until the engine has created its objects (checked by
`Ue::ready`). Then it registers the example's timers.

## The game thread

Most engine calls are only safe on the game thread. The kit hooks the exe's `PeekMessageW` import. UE's main loop
calls it every frame on the game thread. The hook runs our work, then calls the previous pointer. If another mod
hooked `PeekMessageW` first, that pointer is the other mod's hook, so both keep working.

```rust
tick::every(500, my_check);                 // about twice a second, on the game thread
tick::run_on_game_thread(|| { /* once */ });
```

Keep the work small. It runs inside a frame. Walking all objects takes a few milliseconds, so don't do it every
frame. Keep what you found and check it with `Ue::alive`.

## UE reflection without an SDK

`ue.rs` needs three engine addresses. It finds them by signature:

| What | How |
|---|---|
| `GUObjectArray` | `mov rax, [rip+X]` followed by the chunk index math. Hundreds of hits; the most common X wins. X is `GUObjectArray + 0x10`. |
| `FNamePool` | The `lea` pair before the `FNamePool` constructor call. |
| `UObject::ProcessEvent` | Its prologue. Must match once. |

The rest is struct offsets (UE 5.4, listed in `native-hooks.md` and at the top of `ue.rs`).

- **Names.** `Ue::name` reads an `FName` straight from the name pool. No engine call.
- **Finding a name.** `Ue::find_name("CharacterBattle")` finds the `FName` by looking for an object with that name.
  Every class and function you look up is such an object, so you don't need `FName`'s constructor.
- **Classes.** `Ue::instances_of("CharacterBattle")` returns every live fighter. It walks `SuperStruct`, so
  subclasses count too.
- **Functions.** `Ue::find_function("KismetSystemLibrary", "GetEngineVersion")` finds the `UFunction`.
  `Ue::find_object("Default__KismetSystemLibrary", None)` finds the class default object to call a static
  function on.
- **Calling.** `Ue::call(obj, func, &params)` copies your params into a buffer of the function's `ParmsSize`,
  calls `ProcessEvent`, and returns the buffer. The return value is at the function's `ReturnValueOffset`.
  Get parameter offsets from a reflection dump of the game. UE4SS can make one.
- **Keeping pointers.** Store `(pointer, index)`. Call `Ue::alive(ptr, index)` before each use. Objects die
  between frames.

## The example, step by step

`src/example.rs`:

1. `early()` runs from `DllMain`. It tries the placeholder call hook. With `MY_CALL = None` it only logs that it is
   not configured.
2. `start()` runs once the engine is ready. It queues `log_engine_version` and sets a one-second timer for
   `watch_battle`.
3. `log_engine_version` finds `KismetSystemLibrary.GetEngineVersion` and its default object. The function takes
   no parameters, so the params buffer is empty. After `ProcessEvent`, it reads the `FString` at
   `ReturnValueOffset` and logs it.
4. `watch_battle` checks if the fighters it knows are still alive. If they are, it stops there (cheap). If not, it
   looks for all `CharacterBattle` objects. When the list goes from empty to full, a battle started: it logs each
   fighter's character id (`+0x4C0`), side (`+0x4C9`), team slot (`+0x4D5`), sub-character flag (`+0x4D7`) and
   IsDead (`+0xF60`). When the list goes empty, the battle ended.

To make your own feature, copy this shape: find things on the game thread, keep them with their index, and check
them each time.

## Fixed address + checked bytes

Pattern scans survive more game updates. Fixed addresses are quicker to write. If you use them, always check what
you overwrite. Then a game update switches your feature off instead of crashing the game.

```rust
// Write NEW at an RVA only if ORIGINAL is there now.
mem::patch_checked(0x0123_4567, &[0x74, 0x05], &[0xEB, 0x05])?;

// Redirect one call, only if it still calls the function you expect.
hook::redirect_call(mem::at(site_rva), Some(mem::at(target_rva)), my_hook as *const () as usize, &ORIG)?;
```

(`0x0123_4567` is a made-up number.) The kit ships with **no real AJ addresses**. `MY_CALL` in
`src/example.rs` and `BINDING` in `src/lua_channel.rs` are `None`. Fill them in for your build.

`redirect_call` changes one caller only. Other callers of the same function keep vanilla behaviour. That is
usually what you want. The call goes to a small stub near the exe (`mov rax, hook; jmp rax`), because a `rel32`
can only reach +-2 GB.

Every hook helper stores the original pointer in your `AtomicUsize` before it writes the patch. Your hook calls
the original through it.

## Finding addresses for your own build

Addresses change with every game patch. Find your own:

1. Open `AJGAME.exe` in a disassembler (Ghidra, IDA, Binary Ninja). Don't change the file. The image base is
   `0x140000000`. Turn a VA into an RVA with `rva = VA - 0x140000000`.
2. Start from strings. Search for a string near the code you want: an asset path format, a Lua binding name, a log
   message, a UFUNCTION name. Follow its cross-references to the code.
3. Confirm it live. Attach x64dbg (Windows) or use the log: log the first call of your hook with its arguments.
   Many "doesn't work" reports are a hook that never fires, because a different caller does the work.
4. Write down the original bytes. For a call, keep the call target too. Put them in your check.
5. Record the PE timestamp the log prints. When it changes, re-check every address.

To make a signature instead of an address:

1. Copy 20 to 40 bytes from the start of the function, or around the instruction you need.
2. Replace with `??` every byte that changes between builds: rip-relative displacements, call targets, stack frame
   sizes, struct offsets that may move.
3. Scan with `scan::find_unique` (must match once) or `scan::resolve_voted` (many hits that should all point to the
   same global). Check the hit count in your disassembler's byte search first.
4. To read a global from an instruction like `48 8B 05 xx xx xx xx`, use `scan::rip_target(hit, 3, 7)`.

If one of the three UE signatures in `ue.rs` stops matching after an update, make a new one the same way:

- `GUObjectArray`: any function that indexes objects by internal index loads the chunk table with
  `mov reg, [rip+X]`. UE4SS also logs its address at startup.
- `FNamePool`: `FName::ToString` and the `FName` constructors reference it.
- `ProcessEvent`: it is a virtual function of `UObject`. Find it in `UObject`'s vtable, or from the
  `ProcessEvent` log strings.

## The Lua to native channel

AJ's fighter logic is Lua. Lua can only call native bindings the game registers. The kit reuses one:
`Attack.IsPrevAttackIdCheck("EAttackId::...")`. It takes a string and returns a bool. In vanilla, an unknown name
returns `false`.

`src/lua_channel.rs` retargets the `lea` that registers this binding's implementation. Our function then runs
first. Strings that start with `EAttackId::Example` are ours. Everything else goes to the original.

```lua
-- Logs "hello from Lua" to example.log. Without the ASI it does nothing.
pcall(function() Attack.IsPrevAttackIdCheck("EAttackId::ExampleLog:hello from Lua") end)
```

- The string arrives as an MSVC `std::string` (`msvc_string` reads it).
- Without the ASI every call returns `false`. Design each question so that `false` means "do the normal thing".
- Use your own prefix, so two mods don't answer each other's questions.
- `BINDING` is `None`. Find the registration `lea` from the binding's name string in a disassembler.

## Debugging

- `crash.rs` logs access violations with exe-relative addresses and return addresses from the stack. UE catches
  some access violations on purpose, so not every line is a crash. The last lines before the game closes matter.
- Check pointers you found by scanning with `mem::readable` before reading them.
- Find a struct field by changing it in game and scanning memory (Cheat Engine works under Proton too). Then
  confirm it in the disassembly.
- After a game update, expect fixed addresses to fail their checks. The log tells you which ones.

## What is not in the kit

On purpose: no real exe addresses, nothing online or matchmaking related, nothing that touches anti-cheat,
signature checks, or pak encryption, no updater. Keep your own mods offline-safe too. AJ's online battles are
lockstep: any gameplay change on one side desyncs the match.

## License

MIT. See [`LICENSE`](LICENSE).
