//! A small crash logger: a vectored exception handler that logs access violations with the exe-relative
//! address and a few return addresses from the stack. A crash then points at your hook or a bad offset.
//!
//! It only logs. It never handles the exception, so the game (and its crash reporter) behave as before.

use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Win32::System::Diagnostics::Debug::{AddVectoredExceptionHandler, EXCEPTION_POINTERS};

use crate::mem::{base, image_size, rd, readable};

const EXCEPTION_ACCESS_VIOLATION: i32 = 0xC000_0005_u32 as i32;
const EXCEPTION_CONTINUE_SEARCH: i32 = 0;
const MAX_REPORTS: u32 = 10;

static REPORTS: AtomicU32 = AtomicU32::new(0);

fn where_is(a: usize) -> String {
    let b = base();
    if (b..b + image_size()).contains(&a) {
        format!("exe+{:#x}", a - b)
    } else {
        format!("{a:#x}")
    }
}

unsafe extern "system" fn handler(info: *mut EXCEPTION_POINTERS) -> i32 {
    let rec = (*info).ExceptionRecord;
    if rec.is_null() || (*rec).ExceptionCode != EXCEPTION_ACCESS_VIOLATION {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    if REPORTS.fetch_add(1, Ordering::Relaxed) >= MAX_REPORTS {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    let ctx = (*info).ContextRecord;
    let (rip, rsp) = if ctx.is_null() { (0, 0) } else { ((*ctx).Rip as usize, (*ctx).Rsp as usize) };
    // ExceptionInformation[0] = 0 read / 1 write / 8 execute, [1] = the address
    let (kind, addr) = ((*rec).ExceptionInformation[0], (*rec).ExceptionInformation[1]);
    let mut stack = Vec::new();
    let (lo, hi) = (base(), base() + image_size());
    for k in 0..256 {
        let p = rsp + k * 8;
        if !readable(p, 8) {
            break;
        }
        let v: usize = rd(p);
        if (lo..hi).contains(&v) {
            stack.push(where_is(v));
            if stack.len() >= 8 {
                break;
            }
        }
    }
    let what = match kind { 0 => "read", 1 => "write", 8 => "execute", _ => "access" };
    crate::log::try_line(&format!("crash? access violation at {} ({what} of {addr:#x}); stack: {}", where_is(rip), stack.join(" ")));
    EXCEPTION_CONTINUE_SEARCH
}

/// Install the handler. UE also catches some access violations on purpose, so a logged line is not always
/// a real crash. The last lines before the game closes are the ones that matter.
pub fn install() {
    unsafe {
        AddVectoredExceptionHandler(0, Some(handler));
    }
}
