//! Shader type / vertex factory type tables, plus an on-demand heap scan for frozen mesh shader maps.
//!
//! Both type classes are static objects in the exe's writable sections, found by their string-pointer pattern:
//! - FShaderType (5.4): 0 kind u32, 8 TypeLayout, 16 Name, 24 FName, 32 HashedName, 40 HashedSourceFilename,
//!   48 SourceFilename, 56 FunctionName, 64 Frequency, ... The scan anchors on SourceFilename + FunctionName and finds
//!   Name by trying nearby slots, so a shifted layout still dumps (the log records which offsets matched).
//! - FVertexFactoryType (5.4): 0 Name, 8 ShaderFilename, 16 FName, 24 HashedName, 32 Flags.
//!
//! Heap scan: a frozen FMeshMaterialShaderMap ends with `VertexFactoryTypeName` (an FHashedName) and holds a frozen
//! `ShaderTypes` array (FHashedName per shader) a little before it. For every VF hash found in private RW memory we look
//! back for an array header whose elements are all known shader-type hashes, and record that set.
use crate::{rd, readable, wstr};
use std::collections::{BTreeMap, HashMap};
use std::ffi::c_void;
use std::io::Write;
use std::path::Path;
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Memory::{VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, MEM_PRIVATE, PAGE_READWRITE};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

struct St { name: String, kind: u32, src: String, func: String, raw: [u32; 6], hash: u64, name_off: i64 }
struct Vf { name: String, file: String, hash: u64, flags: u64, raw: [u64; 4] }

fn is_ident(s: &str) -> bool { !s.is_empty() && s.len() < 80 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') }
fn is_shader_file(s: &str) -> bool { s.starts_with('/') && (s.ends_with(".usf") || s.ends_with(".ush")) }

const KINDS: [&str; 6] = ["Global", "Material", "MeshMaterial", "Niagara", "OCIO", "ComputeKernel"];
const FREQS: [&str; 13] = ["Vertex", "Mesh", "Amplification", "Pixel", "Geometry", "Compute", "RayGen", "RayMiss",
    "RayHitGroup", "RayCallable", "WorkGraphRoot", "WorkGraphComputeNode", "?"];

pub fn run(base: usize, lo: usize, hi: usize, sec0: usize, nsec: usize, dir: &Path, log: &mut std::fs::File) {
    let in_img = |p: usize| p >= lo && p < hi;
    let mut sts: Vec<St> = Vec::new();
    let mut vfs: Vec<Vf> = Vec::new();
    let mut name_offs: BTreeMap<i64, u32> = BTreeMap::new();
    let mut raw_logged = 0;
    for i in 0..nsec {
        let s = sec0 + i * 40;
        let vsz: u32 = rd(s + 8).unwrap();
        let va: u32 = rd(s + 12).unwrap();
        let ch: u32 = rd(s + 36).unwrap();
        if ch & 0x8000_0000 == 0 { continue; }
        let (a, b) = (base + va as usize, base + va as usize + vsz as usize);
        let mut q = a + 64;
        while q + 64 <= b {
            let p0: usize = rd(q).unwrap_or(0);
            let p1: usize = rd(q + 8).unwrap_or(0);
            if !in_img(p0) || !in_img(p1) { q += 8; continue; }
            let (s0, s1) = (wstr(p0), wstr(p1));
            // vertex factory: Name, ShaderFilename
            if let (Some(n), Some(f)) = (&s0, &s1) {
                if n.contains("VertexFactory") && is_ident(n) && is_shader_file(f) {
                    let r: [u64; 4] = [rd(q + 16).unwrap_or(0), rd(q + 24).unwrap_or(0), rd(q + 32).unwrap_or(0), rd(q + 40).unwrap_or(0)];
                    vfs.push(Vf { name: n.clone(), file: f.clone(), hash: r[1], flags: r[2], raw: r });
                    q += 8; continue;
                }
            }
            // shader type: SourceFilename, FunctionName; Name a few slots before
            if let (Some(src), Some(func)) = (&s0, &s1) {
                if is_shader_file(src) && is_ident(func) {
                    let mut hit = None;
                    for off in [-32i64, -24, -40, -16, -48] {
                        let np = (q as i64 + off) as usize;
                        if let Some(n) = rd::<usize>(np).filter(|&p| in_img(p)).and_then(wstr) {
                            if is_ident(&n) && n != *func { hit = Some((off, n)); break; }
                        }
                    }
                    if let Some((off, name)) = hit {
                        let obj = (q as i64 + off - 16) as usize; // object start if Name is at +16
                        let kind: u32 = rd(obj).unwrap_or(99);
                        let mut raw = [0u32; 6];
                        for k in 0..6 { raw[k] = rd(q + 16 + k * 4).unwrap_or(0); }
                        let hash: u64 = rd((q as i64 + off + 16) as usize).unwrap_or(0);
                        *name_offs.entry(off).or_default() += 1;
                        if raw_logged < 3 {
                            raw_logged += 1;
                            let mut h = String::new();
                            for k in 0..20 { h += &format!("{:016x} ", rd::<u64>(obj + k * 8).unwrap_or(0)); }
                            writeln!(log, "raw shadertype {name} @+{:#x}: {h}", obj - base).ok();
                        }
                        sts.push(St { name, kind, src: src.clone(), func: func.clone(), raw, hash, name_off: off });
                    }
                }
            }
            q += 8;
        }
    }
    writeln!(log, "shader types: {} (name slot offsets from SourceFilename: {:?}), vertex factories: {}", sts.len(), name_offs, vfs.len()).ok();
    for v in vfs.iter().take(2) {
        writeln!(log, "raw vf {}: {:016x} {:016x} {:016x} {:016x}", v.name, v.raw[0], v.raw[1], v.raw[2], v.raw[3]).ok();
    }
    if let Ok(mut o) = std::fs::File::create(dir.join("ajshaderdump_shadertypes.tsv")) {
        writeln!(o, "type_name\tkind\tsource_file\tfunction_name\tfrequency\tkind_raw\thashed_name\tu32_after_func[6]").ok();
        for s in &sts {
            let k = KINDS.get(s.kind as usize).copied().unwrap_or("?");
            let f = FREQS.get(s.raw[0] as usize).copied().unwrap_or("?");
            let raw: Vec<String> = s.raw.iter().map(|x| x.to_string()).collect();
            writeln!(o, "{}\t{k}\t{}\t{}\t{f}\t{}\t{:016x}\t{}", s.name, s.src, s.func, s.kind, s.hash, raw.join(",")).ok();
        }
    }
    if let Ok(mut o) = std::fs::File::create(dir.join("ajshaderdump_vf.tsv")) {
        writeln!(o, "vf_name\tshader_file\thashed_name\tflags").ok();
        for v in &vfs { writeln!(o, "{}\t{}\t{:016x}\t{:#x}", v.name, v.file, v.hash, v.flags).ok(); }
    }
    log.flush().ok();

    // On-demand heap scan.
    let go = dir.join("ajshaderdump.go");
    let st_by_hash: HashMap<u64, &str> = sts.iter().filter(|s| s.hash != 0).map(|s| (s.hash, s.name.as_str())).collect();
    let vf_by_hash: HashMap<u64, &str> = vfs.iter().filter(|v| v.hash != 0).map(|v| (v.hash, v.name.as_str())).collect();
    let mut round = 0;
    loop {
        std::thread::sleep(std::time::Duration::from_secs(2));
        if !go.exists() { continue; }
        std::fs::remove_file(&go).ok();
        round += 1;
        let t = std::time::Instant::now();
        let (n, groups) = heap_scan(&vf_by_hash, &st_by_hash, lo, hi, log);
        writeln!(log, "heap scan {round}: {n} VF-hash hits, {} distinct (vf, shader types) sets, {:?}", groups.len(), t.elapsed()).ok();
        if let Ok(mut o) = std::fs::File::create(dir.join(format!("ajshaderdump_meshmaps_{round}.tsv"))) {
            writeln!(o, "vf_name\tcount\tnum_types\tshader_types\texample_addr").ok();
            for ((vf, types), (c, a)) in &groups { writeln!(o, "{vf}\t{c}\t{}\t{}\t{a:#x}", types.len(), types.join(",")).ok(); }
        }
        log.flush().ok();
    }
}

fn read_into(addr: usize, buf: &mut [u8]) -> bool {
    let mut got = 0usize;
    unsafe { ReadProcessMemory(GetCurrentProcess(), addr as *const c_void, buf.as_mut_ptr() as *mut c_void, buf.len(), &mut got) != 0 && got == buf.len() }
}

type Groups = BTreeMap<(String, Vec<String>), (u32, usize)>;

fn heap_scan(vfh: &HashMap<u64, &str>, sth: &HashMap<u64, &str>, lo: usize, hi: usize, log: &mut std::fs::File) -> (usize, Groups) {
    let mut groups: Groups = BTreeMap::new();
    let mut hits = 0usize;
    let mut decodes: BTreeMap<&'static str, u32> = BTreeMap::new();
    let mut per_vf: BTreeMap<&str, (u32, u32)> = BTreeMap::new(); // hits, hex-dumped
    let mut addr = 0x10000usize;
    let mut buf = vec![0u8; 1 << 20];
    while addr < 0x7fff_ffff_0000 {
        let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { VirtualQuery(addr as *const c_void, &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 { break; }
        let (rb, rs) = (mbi.BaseAddress as usize, mbi.RegionSize);
        addr = rb + rs;
        if mbi.State != MEM_COMMIT || mbi.Type != MEM_PRIVATE || mbi.Protect != PAGE_READWRITE { continue; }
        if rb >= lo && rb < hi { continue; }
        let mut c = rb;
        while c < rb + rs {
            let n = (rb + rs - c).min(buf.len());
            if !read_into(c, &mut buf[..n]) { c += n; continue; }
            for i in (0..n - 7).step_by(8) {
                let v = u64::from_le_bytes(buf[i..i + 8].try_into().unwrap());
                if let Some(vf) = vfh.get(&v) {
                    hits += 1;
                    if hits > 200_000 { continue; }
                    let h = c + i;
                    let e = per_vf.entry(vf).or_default();
                    e.0 += 1;
                    if e.1 < 1 && vf.contains("ParticleSprite") {
                        e.1 += 1;
                        hexdump(h, vf, sth, log);
                    }
                    if let Some((types, how)) = shader_types_before(h, sth, vfh) {
                        *decodes.entry(how).or_default() += 1;
                        let e = groups.entry((vf.to_string(), types)).or_insert((0, h));
                        e.0 += 1;
                    }
                }
            }
            c += n;
        }
    }
    writeln!(log, "array decodes used: {decodes:?}").ok();
    writeln!(log, "hits per VF: {per_vf:?}").ok();
    (hits, groups)
}

/// Look back up to 512 bytes from the VF hash for a frozen array header {ptr-ish i64, i32 num, i32 max} whose
/// elements are all known shader-type hashes. Tries a few frozen-pointer encodings.
fn shader_types_before(h: usize, sth: &HashMap<u64, &str>, vfh: &HashMap<u64, &str>) -> Option<(Vec<String>, &'static str)> {
    let mut win = [0u8; 512];
    if !read_into(h - 512, &mut win) { return None; }
    let vfs_seen = |b: &[u8]| vfh.contains_key(&u64::from_le_bytes(b.try_into().unwrap()));
    for k in (0..512 - 15).step_by(8).rev() {
        let slot = h - 512 + k;
        let v = i64::from_le_bytes(win[k..k + 8].try_into().unwrap());
        if vfs_seen(&win[k..k + 8]) { break; } // reached the previous mesh shader map
        let num = i32::from_le_bytes(win[k + 8..k + 12].try_into().unwrap());
        let max = i32::from_le_bytes(win[k + 12..k + 16].try_into().unwrap());
        if num <= 0 || num > 4096 || max < num { continue; }
        // Frozen TMemoryImagePtr: bit 0 IsFrozen, bits 1..23 TypeIndex, bits 24..63 signed offset from the field.
        let cands: [(&'static str, i64); 2] = [
            ("frozen_shr24", if v & 1 == 1 { slot as i64 + (v >> 24) } else { 0 }),
            ("abs", v),
        ];
        for (how, d) in cands {
            if d <= 0 || !readable(d as usize, num as usize * 8) { continue; }
            let mut names = Vec::with_capacity(num as usize);
            let mut ok = true;
            for j in 0..num as usize {
                match rd::<u64>(d as usize + j * 8).and_then(|x| sth.get(&x)) {
                    Some(n) => names.push(n.to_string()),
                    None => { ok = false; break; }
                }
            }
            if ok { names.sort(); names.dedup(); return Some((names, how)); }
        }
    }
    None
}

/// Debug: 1 KB before and 256 B after a VF-hash hit, 16 B per row; known shader-type hashes annotated.
fn hexdump(h: usize, vf: &str, sth: &HashMap<u64, &str>, log: &mut std::fs::File) {
    let mut w = [0u8; 1280];
    if !read_into(h - 1024, &mut w) { return; }
    writeln!(log, "--- {vf} hash at {h:#x}").ok();
    for r in (0..1280).step_by(16) {
        let a = u64::from_le_bytes(w[r..r + 8].try_into().unwrap());
        let b = u64::from_le_bytes(w[r + 8..r + 16].try_into().unwrap());
        let ann: Vec<&str> = [a, b].iter().filter_map(|x| sth.get(x).copied()).collect();
        writeln!(log, "{:+05} {a:016x} {b:016x} {}", r as i64 - 1024, ann.join(" ")).ok();
    }
}
