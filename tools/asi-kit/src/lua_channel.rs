//! A Lua -> native channel through an existing Lua binding (the pattern from research/native-hooks.md).
//!
//! AJ's fighter Lua can call `Attack.IsPrevAttackIdCheck("EAttackId::...")`. It takes a string and returns a
//! bool. In vanilla, a name that is not a real `EAttackId` returns `false`. If we run first, Lua can send us
//! any string, and our answer comes back as the bool:
//!
//! ```lua
//! -- in your fighter Lua (the pcall keeps it safe without the ASI too)
//! pcall(function() Attack.IsPrevAttackIdCheck("EAttackId::ExampleLog:hello from Lua") end)
//! ```
//!
//! Without the ASI every such call returns `false`, so design each question so that `false` means "do the
//! normal thing".
//!
//! To run first, retarget the `lea reg, [rip+impl]` that registers the binding's implementation. Find it from
//! the binding's name string in a disassembler. There is no real address here: fill in [`BINDING`].

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::log;
use crate::mem::{at, rd, readable};

/// The registration `lea` and the implementation it loads in the build you tested, as RVAs.
pub struct LeaSite {
    pub lea_rva: usize,
    pub impl_rva: usize,
}

/// PLACEHOLDER: set to `Some(LeaSite { lea_rva: 0x..., impl_rva: 0x... })` for your build.
const BINDING: Option<LeaSite> = None;

/// Our strings start with this. Pick your own prefix so mods don't answer each other's questions.
const PREFIX: &[u8] = b"EAttackId::Example";

static ORIG: AtomicUsize = AtomicUsize::new(0);

/// The binding's implementation gets the fighter's attack component and an MSVC `std::string`.
type Impl = unsafe extern "system" fn(usize, usize) -> bool;

/// Read an MSVC x64 `std::string`: data inline at +0x00 when capacity (+0x18) is 15 or less, else a pointer at
/// +0x00; length at +0x10.
unsafe fn msvc_string<'a>(s: usize) -> Option<&'a [u8]> {
    if !readable(s, 0x20) {
        return None;
    }
    let len: usize = rd(s + 0x10);
    let data = if rd::<usize>(s + 0x18) > 15 { rd::<usize>(s) } else { s };
    (len < 4096 && readable(data, len)).then(|| std::slice::from_raw_parts(data as *const u8, len))
}

unsafe extern "system" fn binding_hook(comp: usize, s: usize) -> bool {
    if let Some(text) = msvc_string(s) {
        if let Some(cmd) = text.strip_prefix(PREFIX) {
            return handle(comp, cmd);
        }
    }
    let orig: Impl = std::mem::transmute(ORIG.load(Ordering::Relaxed));
    orig(comp, s)
}

/// Our commands. `cmd` is the text after the prefix.
fn handle(_comp: usize, cmd: &[u8]) -> bool {
    if let Some(msg) = cmd.strip_prefix(b"Log:") {
        log!("lua: {}", String::from_utf8_lossy(msg));
        return false;
    }
    // Add questions here. Return true only when Lua should do something different from vanilla.
    false
}

/// Call once at startup.
pub fn install() {
    let Some(b) = BINDING else {
        log!("lua channel: not configured (BINDING is None)");
        return;
    };
    match unsafe { crate::hook::retarget_lea(at(b.lea_rva), Some(at(b.impl_rva)), binding_hook as *const () as usize, &ORIG) } {
        Ok(()) => log!("lua channel: hooked at rva {:#x}", b.lea_rva),
        Err(e) => log!("lua channel: NOT hooked: {e}"),
    }
}
