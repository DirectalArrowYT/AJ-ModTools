//! Memory helpers: the main module, safe reads, checked patches, and executable memory near the exe.

use std::ffi::c_void;
use std::sync::Mutex;

use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{
    VirtualAlloc, VirtualProtect, VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, MEM_RESERVE,
    PAGE_EXECUTE_READWRITE, PAGE_GUARD, PAGE_NOACCESS, PAGE_PROTECTION_FLAGS,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// The image base a disassembler shows for the exe (IDA / Ghidra / x64dbg without ASLR).
/// An address `VA` from the disassembler is `rva = VA - IMAGE_BASE` at run time.
pub const IMAGE_BASE: usize = 0x1_4000_0000;

/// Base address of the game exe in this process (ASLR moves it on every launch).
pub fn base() -> usize {
    unsafe { GetModuleHandleW(std::ptr::null()) as usize }
}

/// Turn an exe-relative address (RVA) into a live address.
pub fn at(rva: usize) -> usize {
    base() + rva
}

/// Read a value from any address. Use [`readable`] first for pointers you found by scanning.
///
/// # Safety
/// `a` must point to at least `size_of::<T>()` readable bytes.
pub unsafe fn rd<T: Copy>(a: usize) -> T {
    std::ptr::read_unaligned(a as *const T)
}

/// Are `n` bytes at `a` committed and readable? Objects can die between frames, so check before you follow a
/// pointer you did not get from the engine this frame.
pub fn readable(a: usize, n: usize) -> bool {
    if a < 0x10000 {
        return false;
    }
    let end = match a.checked_add(n) {
        Some(e) => e,
        None => return false,
    };
    let mut p = a;
    while p < end {
        let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        let got = unsafe { VirtualQuery(p as *const c_void, &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) };
        if got == 0 || mbi.State != MEM_COMMIT || mbi.Protect & (PAGE_NOACCESS | PAGE_GUARD) != 0 || mbi.Protect == 0 {
            return false;
        }
        p = mbi.BaseAddress as usize + mbi.RegionSize;
    }
    true
}

/// Bytes as `48 8b 05 ...` for the log.
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

/// One section of a loaded PE image.
pub struct Section {
    pub name: String,
    pub start: usize,
    pub size: usize,
    pub executable: bool,
}

/// Sections of the module at `module` (parsed from its in-memory PE headers).
///
/// # Safety
/// `module` must be the base of a loaded PE image.
pub unsafe fn sections(module: usize) -> Vec<Section> {
    let nt = module + rd::<u32>(module + 0x3c) as usize;
    let count = rd::<u16>(nt + 6) as usize;
    let opt_size = rd::<u16>(nt + 20) as usize;
    let first = nt + 24 + opt_size;
    (0..count)
        .map(|i| {
            let s = first + i * 40;
            let raw: [u8; 8] = rd(s);
            let name = String::from_utf8_lossy(&raw).trim_end_matches('\0').to_string();
            let vsize = rd::<u32>(s + 8) as usize;
            let rva = rd::<u32>(s + 12) as usize;
            let flags = rd::<u32>(s + 36);
            Section { name, start: module + rva, size: vsize, executable: flags & 0x2000_0000 != 0 }
        })
        .collect()
}

/// The PE `TimeDateStamp` of the exe. It changes with every game build, so it is a cheap "is this the build I
/// tested?" check. Log it at startup.
pub fn pe_timestamp() -> u32 {
    let b = base();
    unsafe { rd::<u32>(b + rd::<u32>(b + 0x3c) as usize + 8) }
}

/// Size of the exe image in memory (`SizeOfImage`).
pub fn image_size() -> usize {
    let b = base();
    unsafe { rd::<u32>(b + rd::<u32>(b + 0x3c) as usize + 0x18 + 0x38) as usize }
}

/// Write `bytes` at `addr` (code or read-only data): unprotect, copy, restore, flush the instruction cache.
///
/// # Safety
/// Nothing may be executing the bytes you change while you change them. Patch early, or patch an instruction
/// that is written in one aligned store (a rel32 or a pointer).
pub unsafe fn write(addr: usize, bytes: &[u8]) -> Result<(), String> {
    let mut old: PAGE_PROTECTION_FLAGS = 0;
    if VirtualProtect(addr as *const c_void, bytes.len(), PAGE_EXECUTE_READWRITE, &mut old) == 0 {
        return Err(format!("VirtualProtect failed at {addr:#x}"));
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), addr as *mut u8, bytes.len());
    VirtualProtect(addr as *const c_void, bytes.len(), old, &mut old);
    FlushInstructionCache(GetCurrentProcess(), addr as *const c_void, bytes.len());
    Ok(())
}

/// The "fixed address + checked bytes" pattern: patch `new` at `rva` only if the bytes there are `original`.
/// If they differ (a game update moved the code), nothing is written and the error says what was found.
///
/// # Safety
/// See [`write`].
pub unsafe fn patch_checked(rva: usize, original: &[u8], new: &[u8]) -> Result<(), String> {
    let addr = at(rva);
    if !readable(addr, original.len().max(new.len())) {
        return Err(format!("rva {rva:#x} is not readable"));
    }
    let found = std::slice::from_raw_parts(addr as *const u8, original.len());
    if found == new {
        return Err(format!("rva {rva:#x} is already patched (another copy of this mod?)"));
    }
    if found != original {
        return Err(format!("rva {rva:#x}: bytes differ (different exe build?): found {}, want {}", hex(found), hex(original)));
    }
    write(addr, new)
}

/// A bump allocator for small code stubs, inside one page within +-2 GB of the exe, so a `rel32` can reach it.
struct StubPage {
    next: usize,
    end: usize,
}
static STUBS: Mutex<StubPage> = Mutex::new(StubPage { next: 0, end: 0 });

/// Reserve executable memory within +-2 GB of the exe. Returns null if nothing was free.
unsafe fn alloc_near_exe(size: usize) -> *mut u8 {
    const STEP: usize = 0x1_0000; // allocation granularity
    let lo = base();
    let hi = base() + image_size();
    for i in 1..0x7000usize {
        for cand in [lo.wrapping_sub(i * STEP), hi.div_ceil(STEP) * STEP + i * STEP] {
            let p = VirtualAlloc(cand as *const c_void, size, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
            if !p.is_null() {
                return p as *mut u8;
            }
        }
    }
    std::ptr::null_mut()
}

/// Write `code` to the stub page and return its address. Stubs are never freed (they live as long as the game).
pub fn stub(code: &[u8]) -> Result<usize, String> {
    let mut s = STUBS.lock().map_err(|_| "stub lock poisoned".to_string())?;
    let len = (code.len() + 15) & !15;
    if s.next == 0 || s.next + len > s.end {
        let p = unsafe { alloc_near_exe(0x1000) };
        if p.is_null() {
            return Err("no free memory near the exe for a stub".into());
        }
        s.next = p as usize;
        s.end = p as usize + 0x1000;
    }
    let at = s.next;
    unsafe {
        std::ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, code.len());
        FlushInstructionCache(GetCurrentProcess(), at as *const c_void, code.len());
    }
    s.next += len;
    Ok(at)
}

/// A stub that jumps to `target` (anywhere in 64-bit space): `mov rax, target; jmp rax`.
/// RAX is free at a call boundary, so this is safe to put between a `call rel32` and a Rust function.
pub fn jump_stub(target: usize) -> Result<usize, String> {
    let mut c = vec![0x48, 0xb8];
    c.extend_from_slice(&(target as u64).to_le_bytes());
    c.extend_from_slice(&[0xff, 0xe0]);
    stub(&c)
}
