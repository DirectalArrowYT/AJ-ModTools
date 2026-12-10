//! Compiled D3D shaders (DXBC, shader model 5) as UE cooks them into a material's shader map: unpacking, the
//! container's signatures, and the SHEX token stream as instructions. Follows d3d11TokenizedProgramFormat.hpp.

use anyhow::{bail, Context, Result};

pub const OP_NAMES: &[&str] = &[
    "add", "and", "break", "breakc", "call", "callc", "case", "continue", "continuec", "cut", "default", "deriv_rtx",
    "deriv_rty", "discard", "div", "dp2", "dp3", "dp4", "else", "emit", "emitThenCut", "endif", "endloop", "endswitch",
    "eq", "exp", "frc", "ftoi", "ftou", "ge", "iadd", "if", "ieq", "ige", "ilt", "imad", "imax", "imin", "imul", "ine",
    "ineg", "ishl", "ishr", "itof", "label", "ld", "ld_ms", "log", "loop", "lt", "mad", "min", "max", "customdata",
    "mov", "movc", "mul", "ne", "nop", "not", "or", "resinfo", "ret", "retc", "round_ne", "round_ni", "round_pi",
    "round_z", "rsq", "sample", "sample_c", "sample_c_lz", "sample_l", "sample_d", "sample_b", "sqrt", "switch",
    "sincos", "udiv", "ult", "uge", "umul", "umad", "umax", "umin", "ushr", "utof", "xor", "dcl_resource",
    "dcl_constantbuffer", "dcl_sampler", "dcl_index_range", "dcl_gs_output_topology", "dcl_gs_input_primitive",
    "dcl_max_output_vertex_count", "dcl_input", "dcl_input_sgv", "dcl_input_siv", "dcl_input_ps", "dcl_input_ps_sgv",
    "dcl_input_ps_siv", "dcl_output", "dcl_output_sgv", "dcl_output_siv", "dcl_temps", "dcl_indexableTemp",
    "dcl_globalFlags", "reserved0", "lod", "gather4", "sample_pos", "sample_info", "reserved1", "hs_decls",
    "hs_control_point_phase", "hs_fork_phase", "hs_join_phase", "emit_stream", "cut_stream", "emitThenCut_stream",
    "fcall", "bufinfo", "deriv_rtx_coarse", "deriv_rtx_fine", "deriv_rty_coarse", "deriv_rty_fine", "gather4_c",
    "gather4_po", "gather4_po_c", "rcp", "f32tof16", "f16tof32", "uaddc", "usubb", "countbits", "firstbit_hi",
    "firstbit_lo", "firstbit_shi", "ubfe", "ibfe", "bfi", "bfrev", "swapc", "dcl_stream", "dcl_function_body",
    "dcl_function_table", "dcl_interface", "dcl_input_control_point_count", "dcl_output_control_point_count",
    "dcl_tessellator_domain", "dcl_tessellator_partitioning", "dcl_tessellator_output_primitive",
    "dcl_hs_max_tessfactor", "dcl_hs_fork_phase_instance_count", "dcl_hs_join_phase_instance_count",
    "dcl_thread_group", "dcl_uav_typed", "dcl_uav_raw", "dcl_uav_structured", "dcl_tgsm_raw", "dcl_tgsm_structured",
    "dcl_resource_raw", "dcl_resource_structured", "ld_uav_typed", "store_uav_typed", "ld_raw", "store_raw",
    "ld_structured", "store_structured",
];

pub mod op {
    pub const ADD: u32 = 0;
    pub const AND: u32 = 1;
    pub const BREAK: u32 = 2;
    pub const BREAKC: u32 = 3;
    pub const CASE: u32 = 6;
    pub const CONTINUE: u32 = 7;
    pub const CONTINUEC: u32 = 8;
    pub const DEFAULT: u32 = 10;
    pub const DERIV_RTX: u32 = 11;
    pub const DERIV_RTY: u32 = 12;
    pub const DISCARD: u32 = 13;
    pub const DIV: u32 = 14;
    pub const DP2: u32 = 15;
    pub const DP3: u32 = 16;
    pub const DP4: u32 = 17;
    pub const ELSE: u32 = 18;
    pub const ENDIF: u32 = 21;
    pub const ENDLOOP: u32 = 22;
    pub const ENDSWITCH: u32 = 23;
    pub const EQ: u32 = 24;
    pub const EXP: u32 = 25;
    pub const FRC: u32 = 26;
    pub const FTOI: u32 = 27;
    pub const FTOU: u32 = 28;
    pub const GE: u32 = 29;
    pub const IADD: u32 = 30;
    pub const IF: u32 = 31;
    pub const IEQ: u32 = 32;
    pub const IGE: u32 = 33;
    pub const ILT: u32 = 34;
    pub const IMAD: u32 = 35;
    pub const IMAX: u32 = 36;
    pub const IMIN: u32 = 37;
    pub const IMUL: u32 = 38;
    pub const INE: u32 = 39;
    pub const INEG: u32 = 40;
    pub const ISHL: u32 = 41;
    pub const ISHR: u32 = 42;
    pub const ITOF: u32 = 43;
    pub const LD: u32 = 45;
    pub const LOG: u32 = 47;
    pub const LOOP: u32 = 48;
    pub const LT: u32 = 49;
    pub const MAD: u32 = 50;
    pub const MIN: u32 = 51;
    pub const MAX: u32 = 52;
    pub const CUSTOMDATA: u32 = 53;
    pub const MOV: u32 = 54;
    pub const MOVC: u32 = 55;
    pub const MUL: u32 = 56;
    pub const NE: u32 = 57;
    pub const NOP: u32 = 58;
    pub const NOT: u32 = 59;
    pub const OR: u32 = 60;
    pub const RESINFO: u32 = 61;
    pub const RET: u32 = 62;
    pub const RETC: u32 = 63;
    pub const ROUND_NE: u32 = 64;
    pub const ROUND_NI: u32 = 65;
    pub const ROUND_PI: u32 = 66;
    pub const ROUND_Z: u32 = 67;
    pub const RSQ: u32 = 68;
    pub const SAMPLE: u32 = 69;
    pub const SAMPLE_C: u32 = 70;
    pub const SAMPLE_C_LZ: u32 = 71;
    pub const SAMPLE_L: u32 = 72;
    pub const SAMPLE_D: u32 = 73;
    pub const SAMPLE_B: u32 = 74;
    pub const SQRT: u32 = 75;
    pub const SWITCH: u32 = 76;
    pub const SINCOS: u32 = 77;
    pub const UDIV: u32 = 78;
    pub const ULT: u32 = 79;
    pub const UGE: u32 = 80;
    pub const UMUL: u32 = 81;
    pub const UMAD: u32 = 82;
    pub const UMAX: u32 = 83;
    pub const UMIN: u32 = 84;
    pub const USHR: u32 = 85;
    pub const UTOF: u32 = 86;
    pub const XOR: u32 = 87;
    pub const DCL_RESOURCE: u32 = 88;
    pub const DCL_CONSTANT_BUFFER: u32 = 89;
    pub const DCL_SAMPLER: u32 = 90;
    pub const DCL_INPUT_PS: u32 = 98;
    pub const DCL_INPUT_PS_SGV: u32 = 99;
    pub const DCL_INPUT_PS_SIV: u32 = 100;
    pub const DCL_OUTPUT: u32 = 101;
    pub const DCL_TEMPS: u32 = 104;
    pub const DCL_INDEXABLE_TEMP: u32 = 105;
    pub const DCL_GLOBAL_FLAGS: u32 = 106;
    pub const DERIV_RTX_COARSE: u32 = 122;
    pub const DERIV_RTX_FINE: u32 = 123;
    pub const DERIV_RTY_COARSE: u32 = 124;
    pub const DERIV_RTY_FINE: u32 = 125;
    pub const RCP: u32 = 129;
    pub const F32TOF16: u32 = 130;
    pub const F16TOF32: u32 = 131;
    pub const COUNTBITS: u32 = 134;
    pub const FIRSTBIT_HI: u32 = 135;
    pub const FIRSTBIT_LO: u32 = 136;
    pub const FIRSTBIT_SHI: u32 = 137;
    pub const UBFE: u32 = 138;
    pub const IBFE: u32 = 139;
    pub const BFI: u32 = 140;
    pub const BFREV: u32 = 141;
    pub const SWAPC: u32 = 142;
    pub const DCL_RESOURCE_RAW: u32 = 161;
    pub const DCL_RESOURCE_STRUCTURED: u32 = 162;
    pub const LD_RAW: u32 = 165;
    pub const LD_STRUCTURED: u32 = 167;
}

pub mod ot {
    pub const TEMP: u32 = 0;
    pub const INPUT: u32 = 1;
    pub const OUTPUT: u32 = 2;
    pub const INDEXABLE_TEMP: u32 = 3;
    pub const IMM32: u32 = 4;
    pub const SAMPLER: u32 = 6;
    pub const RESOURCE: u32 = 7;
    pub const CB: u32 = 8;
    pub const ICB: u32 = 9;
    pub const NULL: u32 = 13;
}

#[derive(Clone, Debug)]
pub enum Sel {
    Mask(u8),
    Swizzle([u8; 4]),
    Select(u8),
}

#[derive(Clone, Debug)]
pub enum Index {
    Imm(u32),
    /// register-relative: operand (a scalar select) + immediate
    Rel(Box<Operand>, u32),
}

#[derive(Clone, Debug)]
pub struct Operand {
    pub ty: u32,
    pub ncomp: u32,
    pub sel: Sel,
    pub idx: Vec<Index>,
    pub imm: [u32; 4],
    pub neg: bool,
    pub abs: bool,
}

impl Operand {
    /// the 4 source components (swizzle), as component indices
    pub fn swizzle(&self) -> [u8; 4] {
        match &self.sel {
            Sel::Swizzle(s) => *s,
            Sel::Select(c) => [*c; 4],
            Sel::Mask(_) => [0, 1, 2, 3],
        }
    }

    /// destination write mask (bits xyzw)
    pub fn mask(&self) -> u8 {
        match &self.sel {
            Sel::Mask(m) => {
                if *m == 0 {
                    0xF
                } else {
                    *m
                }
            }
            _ => 0xF,
        }
    }

    pub fn reg(&self) -> u32 {
        match self.idx.first() {
            Some(Index::Imm(i)) => *i,
            _ => 0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Ins {
    pub op: u32,
    /// opcode-specific control bits (11..23 of the opcode token)
    pub ctrl: u32,
    pub sat: bool,
    /// conditional ops: test non-zero (true) or zero
    pub nz: bool,
    pub offsets: [i8; 3],
    pub ops: Vec<Operand>,
    /// extra dwords: dcl_temps count, structured stride, indexable temp (reg, size, comps), icb data
    pub extra: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct SigElem {
    pub name: String,
    pub index: u32,
    pub sysval: u32,
    pub comp_type: u32,
    pub register: u32,
    pub mask: u8,
    pub used: u8,
}

#[derive(Clone, Debug)]
pub struct Shader {
    /// 0 pixel, 1 vertex, ...
    pub kind: u32,
    pub major: u32,
    pub minor: u32,
    pub inputs: Vec<SigElem>,
    pub outputs: Vec<SigElem>,
    pub ins: Vec<Ins>,
}

fn u32_at(b: &[u8], o: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(b.get(o..o + 4).context("dxbc: truncated")?.try_into().unwrap()))
}

fn cstr(b: &[u8], o: usize) -> String {
    let e = b[o.min(b.len())..].iter().position(|&c| c == 0).map(|p| o + p).unwrap_or(b.len());
    String::from_utf8_lossy(&b[o.min(b.len())..e]).into_owned()
}

fn signature(c: &[u8], wide: bool) -> Result<Vec<SigElem>> {
    let n = u32_at(c, 0)? as usize;
    let stride = if wide { 32 } else { 24 };
    let base = if wide { 4 } else { 0 };
    (0..n)
        .map(|i| {
            let o = 8 + i * stride + base;
            Ok(SigElem {
                name: cstr(c, u32_at(c, o)? as usize),
                index: u32_at(c, o + 4)?,
                sysval: u32_at(c, o + 8)?,
                comp_type: u32_at(c, o + 12)?,
                register: u32_at(c, o + 16)?,
                mask: c[o + 20],
                used: c[o + 21],
            })
        })
        .collect()
}

/// parse a DXBC container
pub fn parse(b: &[u8]) -> Result<Shader> {
    if b.get(0..4) != Some(b"DXBC") {
        bail!("not DXBC");
    }
    let n = u32_at(b, 28)? as usize;
    let mut sh = Shader { kind: 0, major: 0, minor: 0, inputs: vec![], outputs: vec![], ins: vec![] };
    let mut code = None;
    for i in 0..n {
        let off = u32_at(b, 32 + i * 4)? as usize;
        let fourcc = &b[off..off + 4];
        let size = u32_at(b, off + 4)? as usize;
        let c = b.get(off + 8..off + 8 + size).context("dxbc chunk")?;
        match fourcc {
            b"ISGN" => sh.inputs = signature(c, false)?,
            b"ISG1" => sh.inputs = signature(c, true)?,
            b"OSGN" => sh.outputs = signature(c, false)?,
            b"OSG1" => sh.outputs = signature(c, true)?,
            b"SHEX" | b"SHDR" => code = Some(c),
            _ => {}
        }
    }
    let c = code.context("dxbc: no SHEX")?;
    let words: Vec<u32> = c.chunks_exact(4).map(|w| u32::from_le_bytes(w.try_into().unwrap())).collect();
    let v = words[0];
    sh.kind = v >> 16;
    sh.major = (v >> 4) & 0xF;
    sh.minor = v & 0xF;
    let len = (words[1] as usize).min(words.len());
    let mut at = 2;
    while at < len {
        let (ins, n) = instruction(&words[at..len]).with_context(|| format!("dxbc: token {at}"))?;
        sh.ins.push(ins);
        at += n.max(1);
    }
    Ok(sh)
}

fn operand(w: &[u32], at: &mut usize) -> Result<Operand> {
    let t = *w.get(*at).context("operand")?;
    *at += 1;
    let ncomp = match t & 3 {
        0 => 0,
        1 => 1,
        2 => 4,
        _ => bail!("N-component operand"),
    };
    let sel = if ncomp == 4 {
        match (t >> 2) & 3 {
            0 => Sel::Mask(((t >> 4) & 0xF) as u8),
            1 => Sel::Swizzle([((t >> 4) & 3) as u8, ((t >> 6) & 3) as u8, ((t >> 8) & 3) as u8, ((t >> 10) & 3) as u8]),
            _ => Sel::Select(((t >> 4) & 3) as u8),
        }
    } else {
        Sel::Select(0)
    };
    let ty = (t >> 12) & 0xFF;
    let dims = (t >> 20) & 3;
    let mut neg = false;
    let mut abs = false;
    let mut ext = t >> 31 != 0;
    while ext {
        let e = *w.get(*at).context("operand ext")?;
        *at += 1;
        if e & 0x3F == 1 {
            let m = (e >> 6) & 0xFF;
            neg = m & 1 != 0;
            abs = m & 2 != 0;
        }
        ext = e >> 31 != 0;
    }
    let mut imm = [0u32; 4];
    if ty == ot::IMM32 {
        for k in 0..ncomp.max(1) as usize {
            imm[k] = *w.get(*at).context("imm")?;
            *at += 1;
        }
        if ncomp == 1 {
            imm = [imm[0]; 4];
        }
    } else if ty == 5 {
        bail!("64-bit immediates");
    }
    let mut idx = Vec::new();
    for d in 0..dims {
        let rep = (t >> (22 + 3 * d)) & 7;
        let i = match rep {
            0 => {
                let v = *w.get(*at).context("index")?;
                *at += 1;
                Index::Imm(v)
            }
            2 => Index::Rel(Box::new(operand(w, at)?), 0),
            3 => {
                let v = *w.get(*at).context("index")?;
                *at += 1;
                Index::Rel(Box::new(operand(w, at)?), v)
            }
            _ => bail!("64-bit index"),
        };
        idx.push(i);
    }
    Ok(Operand { ty, ncomp, sel, idx, imm, neg, abs })
}

fn instruction(w: &[u32]) -> Result<(Ins, usize)> {
    let t = w[0];
    let op = t & 0x7FF;
    if op == op::CUSTOMDATA {
        let len = *w.get(1).context("customdata")? as usize;
        let class = (t >> 11) & 0x1FFFFF;
        let extra = if class == 3 { w.get(2..len).context("icb")?.to_vec() } else { vec![] };
        return Ok((Ins { op, ctrl: class, sat: false, nz: false, offsets: [0; 3], ops: vec![], extra }, len));
    }
    let len = ((t >> 24) & 0x7F) as usize;
    let len = if len == 0 { 1 } else { len };
    let w = w.get(..len).context("instruction length")?;
    let mut ins = Ins {
        op,
        ctrl: (t >> 11) & 0x1FFF,
        sat: (t >> 13) & 1 != 0,
        nz: (t >> 18) & 1 != 0,
        offsets: [0; 3],
        ops: vec![],
        extra: vec![],
    };
    let mut at = 1;
    let mut ext = t >> 31 != 0;
    while ext {
        let e = w[at];
        at += 1;
        if e & 0x3F == 1 {
            let s = |sh: u32| (((e >> sh) & 0xF) as i8) << 4 >> 4;
            ins.offsets = [s(9), s(13), s(17)];
        }
        ext = e >> 31 != 0;
    }
    match op {
        op::DCL_TEMPS | op::DCL_GLOBAL_FLAGS => ins.extra = w[at..].to_vec(),
        op::DCL_INDEXABLE_TEMP => ins.extra = w[at..].to_vec(),
        op::DCL_RESOURCE => {
            ins.ops.push(operand(w, &mut at)?);
            ins.extra = w[at..].to_vec(); // return type token
        }
        op::DCL_RESOURCE_STRUCTURED => {
            ins.ops.push(operand(w, &mut at)?);
            ins.extra = w[at..].to_vec(); // stride
        }
        _ if (88..=107).contains(&op) || (143..=162).contains(&op) => {
            // other declarations: operands only, where any
            while at < len {
                match operand(w, &mut at) {
                    Ok(o) => ins.ops.push(o),
                    Err(_) => {
                        ins.extra = w[at..].to_vec();
                        break;
                    }
                }
            }
        }
        _ => {
            while at < len {
                ins.ops.push(operand(w, &mut at)?);
            }
        }
    }
    Ok((ins, len))
}

pub fn op_name(op: u32) -> &'static str {
    OP_NAMES.get(op as usize).copied().unwrap_or("?")
}

/// UE's shader map code: Oodle (first byte 0x8C) or LZ4 compressed, or stored
pub fn unpack(code: &[u8], size: usize, oodle: Option<&std::path::Path>) -> Result<Vec<u8>> {
    if code.len() == size {
        return Ok(code.to_vec());
    }
    if code.first() == Some(&0x8C) {
        return oodle_decompress(code, size, oodle.context("Oodle-compressed shader and no Oodle library")?);
    }
    lz4(code, size)
}

fn lz4(code: &[u8], size: usize) -> Result<Vec<u8>> {
    let mut out: Vec<u8> = Vec::with_capacity(size);
    let mut at = 0;
    let byte = |at: &mut usize| -> Result<u8> {
        let b = *code.get(*at).context("lz4: truncated")?;
        *at += 1;
        Ok(b)
    };
    while at < code.len() {
        let token = byte(&mut at)?;
        let mut lit = (token >> 4) as usize;
        if lit == 15 {
            loop {
                let e = byte(&mut at)?;
                lit += e as usize;
                if e != 255 {
                    break;
                }
            }
        }
        out.extend_from_slice(code.get(at..at + lit).context("lz4 literals")?);
        at += lit;
        if at >= code.len() {
            break;
        }
        let back = byte(&mut at)? as usize | (byte(&mut at)? as usize) << 8;
        let mut n = (token & 15) as usize;
        if n == 15 {
            loop {
                let e = byte(&mut at)?;
                n += e as usize;
                if e != 255 {
                    break;
                }
            }
        }
        for _ in 0..n + 4 {
            let b = *out.get(out.len().checked_sub(back).context("lz4 offset")?).context("lz4 offset")?;
            out.push(b);
        }
    }
    if out.len() != size {
        bail!("lz4: {} bytes, wanted {size}", out.len());
    }
    Ok(out)
}

#[cfg(windows)]
fn oodle_decompress(code: &[u8], size: usize, lib: &std::path::Path) -> Result<Vec<u8>> {
    type F = unsafe extern "C" fn(
        *const u8, isize, *mut u8, isize, i32, i32, i32, *mut u8, isize, *mut u8, *mut u8, *mut u8, isize, i32,
    ) -> isize;
    static LIB: std::sync::OnceLock<Result<libloading::Library, String>> = std::sync::OnceLock::new();
    let l = LIB
        .get_or_init(|| unsafe { libloading::Library::new(lib) }.map_err(|e| format!("{}: {e}", lib.display())))
        .as_ref()
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let f: libloading::Symbol<F> = unsafe { l.get(b"OodleLZ_Decompress\0")? };
    let mut out = vec![0u8; size];
    let n = unsafe {
        f(
            code.as_ptr(), code.len() as isize, out.as_mut_ptr(), size as isize, 1, 0, 0,
            std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0, 3,
        )
    };
    if n <= 0 {
        bail!("Oodle decompress failed");
    }
    out.truncate(n as usize);
    Ok(out)
}

#[cfg(not(windows))]
fn oodle_decompress(code: &[u8], size: usize, lib: &std::path::Path) -> Result<Vec<u8>> {
    type F = unsafe extern "C" fn(
        *const u8, isize, *mut u8, isize, i32, i32, i32, *mut u8, isize, *mut u8, *mut u8, *mut u8, isize, i32,
    ) -> isize;
    let l = unsafe { libloading::Library::new(lib) }.with_context(|| lib.display().to_string())?;
    let f: libloading::Symbol<F> = unsafe { l.get(b"OodleLZ_Decompress\0")? };
    let mut out = vec![0u8; size];
    let n = unsafe {
        f(
            code.as_ptr(), code.len() as isize, out.as_mut_ptr(), size as isize, 1, 0, 0,
            std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0, 3,
        )
    };
    if n <= 0 {
        bail!("Oodle decompress failed");
    }
    out.truncate(n as usize);
    Ok(out)
}

/// the DXBC blob inside UE's per-shader code (it carries a header and optional data around it)
pub fn find_dxbc(raw: &[u8]) -> Result<&[u8]> {
    let at = raw.windows(4).position(|w| w == b"DXBC").context("no DXBC in shader code")?;
    let size = u32_at(raw, at + 24)? as usize;
    raw.get(at..at + size).context("DXBC truncated")
}

fn reg_name(o: &Operand) -> String {
    let idx = |i: &Index| match i {
        Index::Imm(v) => v.to_string(),
        Index::Rel(r, v) => format!("{} + {v}", reg_name(r)),
    };
    let p = match o.ty {
        ot::TEMP => "r",
        ot::INPUT => "v",
        ot::OUTPUT => "o",
        ot::INDEXABLE_TEMP => "x",
        ot::SAMPLER => "s",
        ot::RESOURCE => "t",
        ot::CB => "cb",
        ot::ICB => "icb",
        ot::NULL => return "null".into(),
        ot::IMM32 => {
            let f = |u: u32| {
                let x = f32::from_bits(u);
                if u == 0 {
                    "0".into()
                } else if x.is_finite() && x.abs() > 1e-30 && x.abs() < 1e30 {
                    format!("{x:?}")
                } else {
                    format!("0x{u:08x}")
                }
            };
            return if o.ncomp == 1 { format!("l({})", f(o.imm[0])) } else { format!("l({})", o.imm.iter().map(|&u| f(u)).collect::<Vec<_>>().join(", ")) };
        }
        t => return format!("op{t}"),
    };
    let mut s = p.to_string();
    match o.idx.len() {
        0 => {}
        1 if matches!(o.ty, ot::TEMP | ot::INPUT | ot::OUTPUT | ot::SAMPLER | ot::RESOURCE) && matches!(o.idx[0], Index::Imm(_)) => s += &idx(&o.idx[0]),
        1 => s += &format!("[{}]", idx(&o.idx[0])),
        _ => {
            s += &idx(&o.idx[0]);
            for i in &o.idx[1..] {
                s += &format!("[{}]", idx(i));
            }
        }
    }
    let c = ['x', 'y', 'z', 'w'];
    match &o.sel {
        Sel::Mask(m) if *m != 0 && *m != 0xF => s += &format!(".{}", (0..4).filter(|k| m >> k & 1 != 0).map(|k| c[k]).collect::<String>()),
        Sel::Swizzle(sw) => s += &format!(".{}", sw.iter().map(|&k| c[k as usize]).collect::<String>()),
        Sel::Select(k) if o.ncomp == 4 => s += &format!(".{}", c[*k as usize]),
        _ => {}
    }
    if o.abs {
        s = format!("|{s}|");
    }
    if o.neg {
        s = format!("-{s}");
    }
    s
}

/// a d3d-like listing, for checks against d3dcompiler's
pub fn disasm(sh: &Shader) -> String {
    let mut out = String::new();
    for i in &sh.ins {
        let mut n = op_name(i.op).to_string();
        if matches!(i.op, op::IF | op::BREAKC | op::CONTINUEC | op::RETC | op::DISCARD) {
            n += if i.nz { "_nz" } else { "_z" };
        }
        if i.sat {
            n += "_sat";
        }
        let ops: Vec<String> = i.ops.iter().map(reg_name).collect();
        out += &format!("{n} {}{}\n", ops.join(", "), if i.extra.is_empty() { String::new() } else { format!(" {:?}", i.extra) });
    }
    out
}
