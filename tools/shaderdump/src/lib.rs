//! ajshaderdump.asi: dumps AJ's FShaderParametersMetadata (uniform buffer / parameter struct layouts) to TSV.
//! Read-only. Waits 40 s after load, scans the exe image's writable sections for metadata objects, shader types and
//! vertex factory types (types.rs). Creating `ajshaderdump.go` next to the exe later runs a heap scan for frozen mesh
//! shader maps (which shader types each loaded material holds per vertex factory).
mod types;
use std::ffi::c_void;
use std::io::Write;
use windows_sys::Win32::Foundation::{BOOL, HMODULE, TRUE};
use windows_sys::Win32::System::LibraryLoader::{DisableThreadLibraryCalls, GetModuleHandleW};
use windows_sys::Win32::System::Memory::{VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_GUARD, PAGE_NOACCESS};
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;

#[no_mangle]
pub unsafe extern "system" fn DllMain(m: HMODULE, r: u32, _: *mut c_void) -> BOOL {
    if r == DLL_PROCESS_ATTACH { DisableThreadLibraryCalls(m); std::thread::spawn(run); }
    TRUE
}

pub(crate) fn readable(p: usize, n: usize) -> bool {
    unsafe {
        let mut mbi: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        if VirtualQuery(p as *const c_void, &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) == 0 { return false; }
        if mbi.State != MEM_COMMIT || mbi.Protect & (PAGE_NOACCESS | PAGE_GUARD) != 0 || mbi.Protect == 0 { return false; }
        p + n <= mbi.BaseAddress as usize + mbi.RegionSize
    }
}
pub(crate) fn rd<T: Copy>(p: usize) -> Option<T> { if readable(p, std::mem::size_of::<T>()) { Some(unsafe { std::ptr::read_unaligned(p as *const T) }) } else { None } }
pub(crate) fn wstr(p: usize) -> Option<String> {
    if p == 0 { return None; }
    let mut s = String::new();
    for i in 0..256 {
        let c: u16 = rd(p + i * 2)?;
        if c == 0 { return if s.is_empty() { None } else { Some(s) }; }
        if !(0x20..0x7f).contains(&c) { return None; }
        s.push(c as u8 as char);
    }
    None
}

fn run() {
    std::thread::sleep(std::time::Duration::from_secs(40));
    let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_default();
    let mut log = std::fs::File::create(exe_dir.join("ajshaderdump.log")).unwrap();
    // PE sections
    let lfanew: u32 = rd(base + 0x3c).unwrap();
    let nt = base + lfanew as usize;
    let nsec: u16 = rd(nt + 6).unwrap();
    let optsz: u16 = rd(nt + 20).unwrap();
    let img_size: u32 = rd(nt + 24 + 56).unwrap();
    let (lo, hi) = (base, base + img_size as usize);
    let in_img = |p: usize| p >= lo && p < hi;
    let sec0 = nt + 24 + optsz as usize;
    let mut out = std::fs::File::create(exe_dir.join("ajshaderdump_ub.tsv")).unwrap();
    writeln!(out, "struct\tvar\tstruct_size\tusecase\tmember\tshader_type\tbase_type\tprecision\trows\tcols\telems\toffset\tsubstruct").ok();
    let mut found = 0;
    for i in 0..nsec as usize {
        let s = sec0 + i * 40;
        let name: [u8; 8] = rd(s).unwrap();
        let vsz: u32 = rd(s + 8).unwrap();
        let va: u32 = rd(s + 12).unwrap();
        let ch: u32 = rd(s + 36).unwrap();
        writeln!(log, "section {} va {:#x} size {:#x} ch {:#x}", String::from_utf8_lossy(&name).trim_end_matches('\0'), va, vsz, ch).ok();
        if ch & 0x8000_0000 == 0 { continue; } // writable only
        let (a, b) = (base + va as usize, base + va as usize + vsz as usize);
        let mut p = a;
        while p + 128 <= b {
            if let Some(v) = try_meta(p, &in_img) {
                found += 1;
                for line in v { writeln!(out, "{line}").ok(); }
                p += 88;
                continue;
            }
            p += 8;
        }
    }
    writeln!(log, "done: {found} metadata objects").ok();
    types::run(base, lo, hi, sec0, nsec as usize, &exe_dir, &mut log);
}

/// Metadata layout (UE 5.4 shipping): 0 LayoutName, 8 StructTypeName, 16 ShaderVariableName, 24 StaticSlotName,
/// 32 FHashedName, 40 FileName, 48 FileLine, 52 Size, 56 UseCase, 57 BindingFlags, 64 Layout, 72 Members{ptr,num,max}.
fn try_meta(p: usize, in_img: &dyn Fn(usize) -> bool) -> Option<Vec<String>> {
    let st: usize = rd(p + 8)?;
    if !in_img(st) { return None; }
    let sname = wstr(st)?;
    if !sname.starts_with('F') && !sname.starts_with('T') { return None; }
    let lay: usize = rd(p)?;
    if !in_img(lay) { return None; }
    wstr(lay)?;
    let size: u32 = rd(p + 52)?;
    if size == 0 || size > 1 << 20 { return None; }
    let mptr: usize = rd(p + 72)?;
    let num: i32 = rd(p + 80)?;
    let max: i32 = rd(p + 84)?;
    if num <= 0 || num > 8192 || max < num { return None; }
    if !readable(mptr, num as usize * 48) { return None; }
    let var = rd::<usize>(p + 16).and_then(|v| if in_img(v) { wstr(v) } else { None }).unwrap_or_default();
    let usecase: u8 = rd(p + 56)?;
    let mut v = Vec::new();
    for i in 0..num as usize {
        let m = mptr + i * 48;
        let name = wstr(rd(m)?)?;
        let sty = wstr(rd::<usize>(m + 8)?).unwrap_or_default();
        let off: u32 = rd(m + 20)?;
        let bt: u8 = rd(m + 24)?;
        let pr: u8 = rd(m + 25)?;
        let (r, c, e): (u32, u32, u32) = (rd(m + 28)?, rd(m + 32)?, rd(m + 36)?);
        let sub: usize = rd(m + 40)?;
        let subn = if sub != 0 { rd::<usize>(sub + 8).and_then(wstr).unwrap_or_else(|| "?".into()) } else { String::new() };
        v.push(format!("{sname}\t{var}\t{size}\t{usecase}\t{name}\t{sty}\t{bt}\t{pr}\t{r}\t{c}\t{e}\t{off}\t{subn}"));
    }
    Some(v)
}
