//! The example feature: log the engine version once, then log the fighters each time a battle starts and
//! say when it ends. Offline, read-only, and it changes nothing in the game.
//!
//! It also shows the "fixed address + checked bytes" hook pattern with a placeholder address.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::log;
use crate::mem::{at, rd, readable};
use crate::ue::{self, FString, Ue, FUNC_RETURN_OFFSET};

// ---------------------------------------------------------------- AJ fighter fields
//
// `ACharacterBattle` is AJ's fighter class. Offsets from research/native-hooks.md; check them after an update.

const FIGHTER_CLASS: &str = "CharacterBattle";
const CH_ID: usize = 0x4C0; // character id (u8): the NN of PlNN
const CH_SIDE: usize = 0x4C9; // 0 = 1P, 1 = 2P
const CH_SLOT: usize = 0x4D5; // team slot (1-3)
const CH_SUB: usize = 0x4D7; // sub-character flag
const CH_DEAD: usize = 0xF60; // IsDead (u8)

/// The fighters we saw last time, as `(object, index)`.
static FIGHTERS: Mutex<Vec<(usize, i32)>> = Mutex::new(Vec::new());

/// Called from `DllMain`: small patches that must be in place before the engine starts.
pub fn early() {
    install_call_hook();
}

/// Called from the init thread once the engine is ready.
pub fn start() {
    crate::tick::run_on_game_thread(log_engine_version);
    crate::tick::every(1000, watch_battle);
}

/// A ProcessEvent call: `KismetSystemLibrary.GetEngineVersion()` on the library's default object.
/// It takes no parameters and returns an FString, so the params buffer is just the return value.
fn log_engine_version() {
    let Some(ue) = ue::get() else { return };
    let (Some(cdo), Some(func)) = (
        ue.find_object("Default__KismetSystemLibrary", None),
        ue.find_function("KismetSystemLibrary", "GetEngineVersion"),
    ) else {
        log!("example: KismetSystemLibrary.GetEngineVersion not found");
        return;
    };
    unsafe {
        let out = ue.call(cdo, func, &[]);
        let ret = rd::<u16>(func + FUNC_RETURN_OFFSET) as usize;
        if out.len() >= ret + 16 {
            // The engine allocated this string. We don't free it (no FMemory::Free here); one small leak is fine.
            let s: FString = std::ptr::read_unaligned(out.as_ptr().add(ret) as *const FString);
            log!("example: engine version {}", s.to_string_lossy());
        }
    }
}

/// Runs once a second on the game thread. A full object walk takes a few milliseconds, so only rescan when
/// the fighters we know about are gone, or nobody is on screen.
fn watch_battle() {
    let Some(ue) = ue::get() else { return };
    let Ok(mut known) = FIGHTERS.try_lock() else { return };
    let still_there = !known.is_empty() && known.iter().all(|&(o, i)| ue.alive(o, i));
    if still_there {
        return;
    }
    let now: Vec<(usize, i32)> = ue
        .instances_of(FIGHTER_CLASS)
        .into_iter()
        .filter(|&(o, _)| readable(o, CH_DEAD + 1))
        .collect();
    match (known.is_empty(), now.is_empty()) {
        (true, false) => {
            log!("example: battle started, {} fighters", now.len());
            for &(o, _) in &now {
                log_fighter(ue, o);
            }
        }
        (false, true) => log!("example: battle ended"),
        (false, false) if now.len() != known.len() => log!("example: fighters changed, now {}", now.len()),
        _ => {}
    }
    *known = now;
}

fn log_fighter(ue: &Ue, o: usize) {
    unsafe {
        log!(
            "example:   Pl{:02} side {}P slot {} {}{} ({})",
            rd::<u8>(o + CH_ID),
            rd::<u8>(o + CH_SIDE) + 1,
            rd::<u8>(o + CH_SLOT),
            if rd::<u8>(o + CH_SUB) != 0 { "sub " } else { "" },
            if rd::<u8>(o + CH_DEAD) != 0 { "dead" } else { "up" },
            ue.obj_name(o),
        );
    }
}

// ---------------------------------------------------------------- fixed address + checked bytes
//
// How a hook at a known address looks. There is NO real address here. Find your own (README: "Finding
// addresses") and fill in the constant. With `None` the hook is skipped and the log says so.

/// One `call rel32` you want to redirect, as RVAs (`VA from the disassembler - 0x140000000`).
pub struct CallSite {
    /// Address of the `E8` byte.
    pub site_rva: usize,
    /// The function it calls in the build you tested. The hook is only applied if the call still goes there.
    pub target_rva: usize,
}

/// PLACEHOLDER: set this to `Some(CallSite { site_rva: 0x..., target_rva: 0x... })` for your build.
const MY_CALL: Option<CallSite> = None;

static MY_CALL_ORIG: AtomicUsize = AtomicUsize::new(0);

/// The replacement. Its signature must match the original function exactly. This one assumes
/// `fn(this, arg) -> u64`; change it to whatever your target takes.
unsafe extern "system" fn my_call_hook(this: usize, arg: usize) -> usize {
    static FIRST: std::sync::Once = std::sync::Once::new();
    FIRST.call_once(|| log!("example: my_call_hook first call: this {this:#x} arg {arg:#x}"));
    let orig: unsafe extern "system" fn(usize, usize) -> usize = std::mem::transmute(MY_CALL_ORIG.load(Ordering::Relaxed));
    orig(this, arg)
}

fn install_call_hook() {
    let Some(c) = MY_CALL else {
        log!("example: call hook not configured (MY_CALL is None)");
        return;
    };
    match unsafe { crate::hook::redirect_call(at(c.site_rva), Some(at(c.target_rva)), my_call_hook as *const () as usize, &MY_CALL_ORIG) } {
        Ok(()) => log!("example: call hook applied at rva {:#x}", c.site_rva),
        Err(e) => log!("example: call hook NOT applied: {e}"),
    }
}
