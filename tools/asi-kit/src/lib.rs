//! example.asi: a starter kit for native mods for MY HERO ACADEMIA All's Justice (UE 5.4, Win64).
//!
//! Load order:
//! 1. The ASI loader (`dsound.dll`, a static import of the exe) loads this DLL before the engine starts.
//! 2. `DllMain` runs under the Windows loader lock. It only does light work: open the log, install the crash
//!    logger, apply small byte patches, swap one import, and start the init thread.
//! 3. The init thread scans for the engine globals and waits until UObjects exist.
//! 4. From then on the example runs on the game thread, through the `PeekMessageW` hook (`tick.rs`).

pub mod crash;
pub mod example;
pub mod hook;
pub mod log;
pub mod lua_channel;
pub mod mem;
pub mod scan;
pub mod tick;
pub mod ue;

use std::ffi::c_void;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{BOOL, HMODULE, TRUE};
use windows_sys::Win32::System::LibraryLoader::DisableThreadLibraryCalls;
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;

/// If this file exists next to the exe, the mod does nothing. Handy for testing with and without it.
const OFF_SWITCH: &str = "example.off";

/// How long the init thread waits for the engine to create its objects.
const ENGINE_WAIT: Duration = Duration::from_secs(180);

/// The DLL entry point. Windows calls it with the loader lock held.
///
/// # Safety
/// Only Windows calls this.
#[no_mangle]
pub unsafe extern "system" fn DllMain(module: HMODULE, reason: u32, _reserved: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        DisableThreadLibraryCalls(module);
        attach();
    }
    TRUE
}

/// Everything `DllMain` does. Keep it short: the loader lock is held, so no waiting, no joining threads,
/// no `LoadLibrary`, no engine calls.
fn attach() {
    if log::exe_dir().join(OFF_SWITCH).exists() {
        return;
    }
    tick::set_game_thread();
    log::open();
    log!("example {} loaded; exe timestamp {:#010x}", env!("CARGO_PKG_VERSION"), mem::pe_timestamp());
    crash::install();

    // Byte patches that must land before the engine runs the code (placeholders; see the README).
    example::early();
    lua_channel::install();

    match tick::install() {
        Ok(()) => log!("game-thread tick: PeekMessageW hooked"),
        Err(e) => log!("game-thread tick NOT installed: {e}"),
    }

    // Slow work goes to a thread. It starts running once DllMain returns and the loader lock is free.
    std::thread::spawn(init_thread);
}

fn init_thread() {
    let t = Instant::now();
    let ue = match ue::locate() {
        Ok(u) => u,
        Err(e) => {
            log!("UE globals not found, reflection features off: {e}");
            return;
        }
    };
    log!(
        "UE globals found in {} ms: GUObjectArray exe+{:#x}, FNamePool exe+{:#x}, ProcessEvent exe+{:#x}",
        t.elapsed().as_millis(),
        ue.objects - mem::base(),
        ue.names - mem::base(),
        ue.process_event - mem::base()
    );
    // At this point the engine has not built its objects yet. Poll until it has.
    let t = Instant::now();
    while !ue.ready() {
        if t.elapsed() > ENGINE_WAIT {
            log!("engine objects never showed up (layout changed?); reflection features off");
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    log!("engine ready after {} ms: {} object slots", t.elapsed().as_millis(), ue.num_objects());
    ue::init(ue);
    example::start();
}
