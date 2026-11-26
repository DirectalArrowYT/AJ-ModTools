//! Hook helpers. All are plain memory patches; no hooking library.
//!
//! - [`redirect_call`]: rewrite the rel32 of one `E8 call`. Only that one caller changes.
//! - [`retarget_lea`]: rewrite the rel32 of one `lea reg, [rip+X]`, for example where a function pointer is
//!   registered.
//! - [`hook_vtable`]: replace one virtual function pointer. Every object of that class is affected.
//! - [`hook_iat`]: replace one entry in the exe's import table. Several mods can chain on the same import.
//!
//! Each one checks what it overwrites and stores the old target in `orig` BEFORE it writes the patch. The hook
//! may run on another thread the moment the patch lands, so it must never see an empty `orig`.

use std::ffi::CStr;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::mem::{base, hex, jump_stub, rd, readable, write};
use crate::scan::rip_target;

/// Redirect the `call rel32` at `site` to `hook`. The old call target goes into `orig`.
///
/// `expected` is the function the call must point at now. Pass it whenever you can: it is what makes a
/// fixed address safe after a game update. The rel32 can only reach +-2 GB, so the call goes to a small
/// stub near the exe that jumps to `hook`.
///
/// # Safety
/// `hook` must have the exact signature and calling convention of the original target.
pub unsafe fn redirect_call(site: usize, expected: Option<usize>, hook: usize, orig: &AtomicUsize) -> Result<(), String> {
    if !readable(site, 5) {
        return Err(format!("call site {site:#x} is not readable"));
    }
    let b: [u8; 5] = rd(site);
    if b[0] != 0xe8 {
        return Err(format!("call site {site:#x} is not a call: {}", hex(&b)));
    }
    let old = rip_target(site, 1, 5);
    if let Some(want) = expected {
        if old != want {
            return Err(format!("call site {site:#x} calls {old:#x}, expected {want:#x} (different exe build?)"));
        }
    }
    let stub = jump_stub(hook)?;
    orig.store(old, Ordering::SeqCst);
    patch_rel32(site, 1, 5, stub)
}

/// Point the `lea r64, [rip+X]` at `site` at `new` instead. The old target goes into `orig`.
///
/// # Safety
/// Whatever uses the loaded address must be fine with `new` (same function signature, or same data layout).
pub unsafe fn retarget_lea(site: usize, expected: Option<usize>, new: usize, orig: &AtomicUsize) -> Result<(), String> {
    if !readable(site, 7) {
        return Err(format!("lea site {site:#x} is not readable"));
    }
    let b: [u8; 7] = rd(site);
    // REX.W (48 or 4C) + 8D + ModRM with mod=00, rm=101 (rip-relative)
    if !matches!(b[0], 0x48 | 0x4c) || b[1] != 0x8d || b[2] & 0xc7 != 0x05 {
        return Err(format!("lea site {site:#x} is not `lea r64, [rip+X]`: {}", hex(&b)));
    }
    let old = rip_target(site, 3, 7);
    if let Some(want) = expected {
        if old != want {
            return Err(format!("lea site {site:#x} loads {old:#x}, expected {want:#x} (different exe build?)"));
        }
    }
    let stub = jump_stub(new)?;
    orig.store(old, Ordering::SeqCst);
    patch_rel32(site, 3, 7, stub)
}

/// Write a rel32 at `insn + disp_at` so the instruction of length `len` points at `target`.
unsafe fn patch_rel32(insn: usize, disp_at: usize, len: usize, target: usize) -> Result<(), String> {
    let rel = target as isize - (insn + len) as isize;
    let rel = i32::try_from(rel).map_err(|_| format!("stub {target:#x} is out of rel32 range"))?;
    write(insn + disp_at, &rel.to_le_bytes())
}

/// Replace slot `index` of the vtable at `vtable` with `hook`. The old pointer goes into `orig`.
///
/// Get the vtable from a live object (`rd::<usize>(obj)`). All objects of that exact class share it.
/// Subclasses have their own vtables, so hook those too if you need them.
///
/// # Safety
/// `hook` must match the virtual function's signature (`this` comes first, in rcx).
pub unsafe fn hook_vtable(vtable: usize, index: usize, hook: usize, orig: &AtomicUsize) -> Result<(), String> {
    let slot = vtable + index * 8;
    if !readable(slot, 8) {
        return Err(format!("vtable slot {slot:#x} is not readable"));
    }
    let old: usize = rd(slot);
    if old == hook {
        return Err("vtable slot already hooked".into());
    }
    orig.store(old, Ordering::SeqCst);
    write(slot, &(hook as u64).to_le_bytes())
}

/// Replace the exe's import of `func` from `dll` with `hook`. The previous pointer goes into `orig`. It may be
/// another mod's hook: always call it, so the chain stays intact.
///
/// # Safety
/// `hook` must match the imported function's signature.
pub unsafe fn hook_iat(dll: &str, func: &str, hook: usize, orig: &AtomicUsize) -> Result<(), String> {
    let module = base();
    let nt = module + rd::<u32>(module + 0x3c) as usize;
    // PE32+ optional header starts at nt + 0x18; data directory 1 (imports) is at +0x70 + 8
    let imports = rd::<u32>(nt + 0x18 + 0x78) as usize;
    if imports == 0 {
        return Err("exe has no import table".into());
    }
    let mut desc = module + imports;
    loop {
        let (names_rva, dll_rva, iat_rva) = (rd::<u32>(desc) as usize, rd::<u32>(desc + 12) as usize, rd::<u32>(desc + 16) as usize);
        if dll_rva == 0 && iat_rva == 0 {
            return Err(format!("{dll}!{func} is not imported"));
        }
        let name = CStr::from_ptr((module + dll_rva) as *const std::ffi::c_char).to_string_lossy();
        if name.eq_ignore_ascii_case(dll) {
            let lookup = if names_rva != 0 { names_rva } else { iat_rva };
            let mut i = 0;
            loop {
                let entry: u64 = rd(module + lookup + i * 8);
                if entry == 0 {
                    break;
                }
                // top bit set = import by ordinal; otherwise an RVA of (u16 hint, name)
                if entry >> 63 == 0 {
                    let n = CStr::from_ptr((module + entry as usize + 2) as *const std::ffi::c_char);
                    if n.to_bytes() == func.as_bytes() {
                        let slot = module + iat_rva + i * 8;
                        let old: usize = rd(slot);
                        if old == hook {
                            return Err(format!("{dll}!{func} is already hooked by this mod"));
                        }
                        orig.store(old, Ordering::SeqCst);
                        return write(slot, &(hook as u64).to_le_bytes());
                    }
                }
                i += 1;
            }
        }
        desc += 20;
    }
}
