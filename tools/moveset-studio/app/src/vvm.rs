//! A Rust interpreter for UE 5.4's (legacy-format) VectorVM bytecode: the CPU Niagara scripts AJ ships.
//!
//! The encoding follows Engine/Source/Runtime/VectorVM (VectorVMCommon.h op list, VectorVM.cpp kernels):
//! - math ops: `op, srcop, in0.., out` with u16 operands; `srcop` bit k set = operand k is a byte offset into the
//!   constant table instead of a temp register;
//! - `inputdata_*`: `op, dataset, input component, dst`; `outputdata_*`: `op, srcop, dataset, index reg, src, component`;
//! - `acquireindex`: `op, srcop, dataset, keep, dst` (dst = ++counter for kept instances, else -1);
//! - `external_func_call`: `op, u8 function, u16 per input/output` (inputs: bit 15 set = register);
//! - `exec_index`: `op, dst`; `enter_stat_scope`: `op, u16`; `exit_stat_scope`: `op`.
//! Registers hold 32-bit lanes (float or int bits); bools are masks (all bits set = true), as in the game.
//! The constant table is the concatenation of the buffers Niagara binds (see `niagara_sim`), addressed by byte offset.

use anyhow::{bail, Result};

pub const OP_NAMES: [&str; 98] = [
    "done", "add", "sub", "mul", "div", "mad", "lerp", "rcp", "rsq", "sqrt", "neg", "abs", "exp", "exp2", "log", "log2", "sin",
    "cos", "tan", "asin", "acos", "atan", "atan2", "ceil", "floor", "fmod", "frac", "trunc", "clamp", "min", "max", "pow", "round",
    "sign", "step", "random", "noise", "cmplt", "cmple", "cmpgt", "cmpge", "cmpeq", "cmpneq", "select", "addi", "subi", "muli",
    "divi", "clampi", "mini", "maxi", "absi", "negi", "signi", "randomi", "cmplti", "cmplei", "cmpgti", "cmpgei", "cmpeqi",
    "cmpneqi", "bit_and", "bit_or", "bit_xor", "bit_not", "bit_lshift", "bit_rshift", "logic_and", "logic_or", "logic_xor",
    "logic_not", "f2i", "i2f", "f2b", "b2f", "i2b", "b2i", "inputdata_float", "inputdata_int32", "inputdata_half",
    "inputdata_noadvance_float", "inputdata_noadvance_int32", "inputdata_noadvance_half", "outputdata_float", "outputdata_int32",
    "outputdata_half", "acquireindex", "external_func_call", "exec_index", "noise2D", "noise3D", "enter_stat_scope",
    "exit_stat_scope", "update_id", "acquire_id", "half_to_float", "fasi", "iasf",
];

/// inputs of the plain math ops (one output each)
fn math_arity(op: u8) -> Option<usize> {
    Some(match op {
        1..=4 | 22 | 25 | 29..=31 | 34 | 37..=42 | 44..=47 | 49 | 50 | 55..=63 | 65..=69 => 2,
        5 | 6 | 28 | 43 | 48 => 3,
        7..=21 | 23 | 24 | 26 | 27 | 32 | 33 | 35 | 51..=54 | 64 | 70..=76 | 95..=97 => 1,
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Src {
    Reg(u16),
    /// byte offset into the constant table
    Const(u16),
}

#[derive(Clone, Debug)]
pub enum Ins {
    Math { op: u8, a: [Src; 3], n: usize, dst: u16 },
    ExecIndex { dst: u16 },
    /// kind: 0 float, 1 int, 2 half
    Input { kind: u8, advance: bool, ds: u16, comp: u16, dst: u16 },
    Output { kind: u8, ds: u16, index: u16, src: Src, comp: u16 },
    AcquireIndex { ds: u16, keep: Src, dst: u16 },
    Ext { f: u8, ops: Vec<u16> },
    UpdateId { ds: u16, id: u16, index: u16 },
    AcquireId { ds: u16, index: u16, tag: u16 },
    Stat,
}

struct Rd<'a> {
    c: &'a [u8],
    p: usize,
}

impl Rd<'_> {
    fn u8(&mut self) -> Result<u8> {
        let v = *self.c.get(self.p).ok_or_else(|| anyhow::anyhow!("bytecode ends at {}", self.p))?;
        self.p += 1;
        Ok(v)
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(self.u8()? as u16 | (self.u8()? as u16) << 8)
    }
}

fn src(srcop: u8, k: usize, v: u16) -> Src {
    if srcop & (1 << k) != 0 {
        Src::Const(v)
    } else {
        Src::Reg(v)
    }
}

/// Decode a whole script. `ext_ops[f]` = operand count of external function f (inputs + outputs).
pub fn decode(code: &[u8], ext_ops: &[usize]) -> Result<Vec<Ins>> {
    let mut r = Rd { c: code, p: 0 };
    let mut out = Vec::new();
    loop {
        let at = r.p;
        let op = r.u8()?;
        let ins = match op {
            0 => break,
            _ if math_arity(op).is_some() => {
                let n = math_arity(op).unwrap();
                let so = r.u8()?;
                let mut a = [Src::Reg(0); 3];
                for (k, x) in a.iter_mut().enumerate().take(n) {
                    *x = src(so, k, r.u16()?);
                }
                Ins::Math { op, a, n, dst: r.u16()? }
            }
            77..=82 => {
                let (ds, comp, dst) = (r.u16()?, r.u16()?, r.u16()?);
                Ins::Input { kind: (op - 77) % 3, advance: op < 80, ds, comp, dst }
            }
            83..=85 => {
                let so = r.u8()?;
                let (ds, index) = (r.u16()?, r.u16()?);
                let s = src(so, 0, r.u16()?);
                Ins::Output { kind: op - 83, ds, index, src: s, comp: r.u16()? }
            }
            86 => {
                let so = r.u8()?;
                let ds = r.u16()?;
                let keep = src(so, 0, r.u16()?);
                Ins::AcquireIndex { ds, keep, dst: r.u16()? }
            }
            87 => {
                let f = r.u8()?;
                let n = *ext_ops.get(f as usize).ok_or_else(|| anyhow::anyhow!("external function {f} not declared (at {at})"))?;
                let ops = (0..n).map(|_| r.u16()).collect::<Result<Vec<_>>>()?;
                Ins::Ext { f, ops }
            }
            88 => Ins::ExecIndex { dst: r.u16()? },
            91 => {
                r.u16()?;
                Ins::Stat
            }
            92 => Ins::Stat,
            93 => Ins::UpdateId { ds: r.u16()?, id: r.u16()?, index: r.u16()? },
            94 => Ins::AcquireId { ds: r.u16()?, index: r.u16()?, tag: r.u16()? },
            _ => bail!("unsupported VectorVM op {} ({}) at byte {at}", op, OP_NAMES.get(op as usize).unwrap_or(&"?")),
        };
        out.push(ins);
    }
    if r.p != code.len() {
        bail!("{} bytes after `done`", code.len() - r.p);
    }
    Ok(out)
}

pub fn disasm(code: &[Ins]) -> String {
    let s = |x: &Src| match x {
        Src::Reg(r) => format!("r{r}"),
        Src::Const(c) => format!("c{c}"),
    };
    let mut o = String::new();
    for i in code {
        let line = match i {
            Ins::Math { op, a, n, dst } => {
                format!("r{dst} = {}({})", OP_NAMES[*op as usize], a[..*n].iter().map(s).collect::<Vec<_>>().join(", "))
            }
            Ins::ExecIndex { dst } => format!("r{dst} = exec_index"),
            Ins::Input { kind, advance, ds, comp, dst } => {
                format!("r{dst} = input{}{}[ds{ds}].{comp}", ["f", "i", "h"][*kind as usize], if *advance { "" } else { "_noadvance" })
            }
            Ins::Output { kind, ds, index, src, comp } => {
                format!("output{}[ds{ds}].{comp}[r{index}] = {}", ["f", "i", "h"][*kind as usize], s(src))
            }
            Ins::AcquireIndex { ds, keep, dst } => format!("r{dst} = acquireindex(ds{ds}, {})", s(keep)),
            Ins::Ext { f, ops } => format!("ext{f}({:?})", ops),
            Ins::UpdateId { ds, id, index } => format!("update_id(ds{ds}, r{id}, r{index})"),
            Ins::AcquireId { ds, index, tag } => format!("r{index}, r{tag} = acquire_id(ds{ds})"),
            Ins::Stat => continue,
        };
        o += &line;
        o.push('\n');
    }
    o
}

/// a data set buffer: component-major float and int32 columns
#[derive(Clone, Debug, Default)]
pub struct Buf {
    pub f: Vec<Vec<f32>>,
    pub i: Vec<Vec<i32>>,
    pub n: usize,
}

impl Buf {
    pub fn new(floats: usize, ints: usize, n: usize) -> Buf {
        Buf { f: vec![vec![0.0; n]; floats], i: vec![vec![0; n]; ints], n }
    }
    pub fn resize(&mut self, n: usize) {
        self.f.iter_mut().for_each(|c| c.resize(n, 0.0));
        self.i.iter_mut().for_each(|c| c.resize(n, 0));
        self.n = n;
    }
}

/// one data set as a script sees it
pub struct DataSet<'a> {
    pub input: Option<&'a Buf>,
    pub input_offset: usize,
    pub output: Option<&'a mut Buf>,
    pub output_offset: usize,
    /// acquireindex counter (starts at -1); after the run, +1 = instances written
    pub counter: i32,
    /// persistent IDs: id -> index, free ids, and the tag stamped on new ones
    pub id_table: Option<&'a mut Vec<i32>>,
    pub free_ids: Option<&'a mut Vec<i32>>,
    pub id_tag: i32,
}

impl<'a> DataSet<'a> {
    pub fn new(input: Option<&'a Buf>, output: Option<&'a mut Buf>) -> Self {
        DataSet { input, input_offset: 0, output, output_offset: 0, counter: -1, id_table: None, free_ids: None, id_tag: 0 }
    }
}

/// FRandomStream (Core/Public/Math/RandomStream.h)
#[derive(Clone, Copy, Debug)]
pub struct Rand(pub u32);

impl Rand {
    pub fn fraction(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(196314165).wrapping_add(907633515);
        f32::from_bits(0x3F80_0000 | (self.0 >> 9)) - 1.0
    }
}

/// what an external function call sees: inputs per operand (n lanes each), outputs to fill (n lanes each)
pub struct ExtCall<'a> {
    pub func: usize,
    pub n: usize,
    pub inputs: Vec<Vec<u32>>,
    pub outputs: &'a mut [Vec<u32>],
}

pub struct Vm<'a> {
    pub code: &'a [Ins],
    pub num_temp: usize,
    pub consts: &'a [u8],
    /// operand count of each external function's inputs (the rest are outputs)
    pub ext_inputs: &'a [usize],
}

const SMALL: f32 = 1.0e-8;
const T: u32 = u32::MAX;

impl Vm<'_> {
    fn konst(&self, off: u16) -> u32 {
        let o = off as usize;
        self.consts.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0)
    }

    /// Run the script over `n` instances, starting at instance `start` (exec_index).
    pub fn run(
        &self,
        n: usize,
        start: usize,
        sets: &mut [DataSet],
        rand: &mut Rand,
        ext: &mut dyn FnMut(ExtCall) -> Result<()>,
    ) -> Result<()> {
        if n == 0 {
            return Ok(());
        }
        let mut regs = vec![0u32; self.num_temp.max(1) * n];
        let get = |regs: &Vec<u32>, s: Src, k: usize| -> u32 {
            match s {
                Src::Reg(r) => regs[r as usize * n + k],
                Src::Const(c) => self.konst(c),
            }
        };
        for ins in self.code {
            match ins {
                Ins::Math { op, a, n: arity, dst } => {
                    let d = *dst as usize * n;
                    if *op == 35 || *op == 54 {
                        // random / randomi: draw per instance, in instance order
                        for k in 0..n {
                            let x = get(&regs, a[0], k);
                            regs[d + k] = if *op == 35 {
                                (rand.fraction() * f32::from_bits(x)).to_bits()
                            } else {
                                ((rand.fraction() * (x as i32) as f32) as i32) as u32
                            };
                        }
                        continue;
                    }
                    for k in 0..n {
                        let x = get(&regs, a[0], k);
                        let y = if *arity > 1 { get(&regs, a[1], k) } else { 0 };
                        let z = if *arity > 2 { get(&regs, a[2], k) } else { 0 };
                        regs[d + k] = math(*op, x, y, z);
                    }
                }
                Ins::ExecIndex { dst } => {
                    let d = *dst as usize * n;
                    for k in 0..n {
                        regs[d + k] = (start + k) as u32;
                    }
                }
                Ins::Input { kind, advance, ds, comp, dst } => {
                    let s = sets.get(*ds as usize).ok_or_else(|| anyhow::anyhow!("no data set {ds}"))?;
                    let b = s.input.ok_or_else(|| anyhow::anyhow!("data set {ds} has no input"))?;
                    let d = *dst as usize * n;
                    let base = s.input_offset + if *advance { start } else { 0 };
                    for k in 0..n {
                        let at = base + if *advance { k } else { 0 };
                        regs[d + k] = match kind {
                            1 => b.i.get(*comp as usize).and_then(|c| c.get(at)).copied().unwrap_or(0) as u32,
                            _ => b.f.get(*comp as usize).and_then(|c| c.get(at)).copied().unwrap_or(0.0).to_bits(),
                        };
                    }
                }
                Ins::Output { kind, ds, index, src, comp } => {
                    let s = sets.get_mut(*ds as usize).ok_or_else(|| anyhow::anyhow!("no data set {ds}"))?;
                    let off = s.output_offset;
                    let b = s.output.as_deref_mut().ok_or_else(|| anyhow::anyhow!("data set {ds} has no output"))?;
                    for k in 0..n {
                        let idx = regs[*index as usize * n + k] as i32;
                        if idx < 0 {
                            continue;
                        }
                        let v = match src {
                            Src::Reg(r) => regs[*r as usize * n + k],
                            Src::Const(c) => self.konst(*c),
                        };
                        let at = off + idx as usize;
                        if at >= b.n {
                            b.resize(at + 1);
                        }
                        match kind {
                            1 => b.i[*comp as usize][at] = v as i32,
                            _ => b.f[*comp as usize][at] = f32::from_bits(v),
                        }
                    }
                }
                Ins::AcquireIndex { ds, keep, dst } => {
                    for k in 0..n {
                        let kv = get(&regs, *keep, k);
                        let s = &mut sets[*ds as usize];
                        regs[*dst as usize * n + k] = if kv != 0 {
                            s.counter += 1;
                            s.counter as u32
                        } else {
                            u32::MAX
                        };
                    }
                }
                Ins::Ext { f, ops } => {
                    let nin = *self.ext_inputs.get(*f as usize).unwrap_or(&0);
                    let mut inputs = Vec::with_capacity(nin);
                    for &o in &ops[..nin.min(ops.len())] {
                        let v = if o & 0x8000 != 0 {
                            let r = (o & 0x7FFF) as usize;
                            regs[r * n..r * n + n].to_vec()
                        } else {
                            vec![self.konst(o); n]
                        };
                        inputs.push(v);
                    }
                    let outs_ix: Vec<u16> = ops[nin.min(ops.len())..].to_vec();
                    let mut outputs = vec![vec![0u32; n]; outs_ix.len()];
                    ext(ExtCall { func: *f as usize, n, inputs, outputs: &mut outputs })?;
                    for (o, v) in outs_ix.iter().zip(outputs) {
                        let r = (o & 0x7FFF) as usize;
                        if r == 0x7FFF {
                            continue;
                        }
                        regs[r * n..r * n + n].copy_from_slice(&v);
                    }
                }
                Ins::UpdateId { ds, id, index } => {
                    let s = &mut sets[*ds as usize];
                    let off = s.output_offset as i32;
                    let mut freed = Vec::new();
                    if let Some(t) = s.id_table.as_deref_mut() {
                        for k in 0..n {
                            let (i, x) = (regs[*id as usize * n + k] as i32, regs[*index as usize * n + k] as i32);
                            if x < 0 {
                                freed.push(i);
                            } else if i >= 0 {
                                if t.len() <= i as usize {
                                    t.resize(i as usize + 1, -1);
                                }
                                t[i as usize] = x + off;
                            }
                        }
                    }
                    if let Some(f) = s.free_ids.as_deref_mut() {
                        f.extend(freed);
                    }
                }
                Ins::AcquireId { ds, index, tag } => {
                    let s = &mut sets[*ds as usize];
                    for k in 0..n {
                        let id = match s.free_ids.as_deref_mut().and_then(|f| f.pop()) {
                            Some(x) => x,
                            None => {
                                let t = s.id_table.as_deref_mut();
                                match t {
                                    Some(t) => {
                                        t.push(-1);
                                        t.len() as i32 - 1
                                    }
                                    None => k as i32,
                                }
                            }
                        };
                        regs[*index as usize * n + k] = id as u32;
                        regs[*tag as usize * n + k] = s.id_tag as u32;
                    }
                }
                Ins::Stat => {}
            }
        }
        Ok(())
    }
}

fn mask(b: bool) -> u32 {
    if b {
        T
    } else {
        0
    }
}

/// one lane of a math op, with the game's "safe" variants (VectorVM.cpp's Exec switch)
pub fn math(op: u8, x: u32, y: u32, z: u32) -> u32 {
    let (a, b, c) = (f32::from_bits(x), f32::from_bits(y), f32::from_bits(z));
    let (ia, ib, ic) = (x as i32, y as i32, z as i32);
    let f = |v: f32| v.to_bits();
    let i = |v: i32| v as u32;
    match op {
        1 => f(a + b),
        2 => f(a - b),
        3 => f(a * b),
        4 => f(if b.abs() > SMALL { a / b } else { 0.0 }),
        5 => f(a * b + c),
        6 => f(b * c + a * (1.0 - c)),
        7 => f(if a.abs() > SMALL { 1.0 / a } else { 0.0 }),
        8 => f(if a > SMALL { 1.0 / a.sqrt() } else { 0.0 }),
        9 => f(if a > SMALL { a.sqrt() } else { 0.0 }),
        10 => f(-a),
        11 => f(a.abs()),
        12 => f(a.exp()),
        13 => f(a.exp2()),
        14 => f(if a > 0.0 { a.ln() } else { 0.0 }),
        15 => f(a.log2()),
        16 => f(a.sin()),
        17 => f(a.cos()),
        18 => f(a.tan()),
        19 => f(a.asin()),
        20 => f(a.acos()),
        21 => f(a.atan()),
        22 => f(a.atan2(b)),
        23 => f(a.ceil()),
        24 => f(a.floor()),
        25 => f(if b != 0.0 { a - b * (a / b).trunc() } else { 0.0 }),
        26 => f(a - a.trunc()),
        27 => f(a.trunc()),
        28 => f(a.max(b).min(c)),
        29 => f(a.min(b)),
        30 => f(a.max(b)),
        31 => f(if a > SMALL { a.powf(b) } else { 0.0 }),
        32 => {
            let t = a.trunc();
            f(t + ((a - t) * 1.999_999_9).trunc())
        }
        33 => f(if a >= 0.0 { 1.0 } else { -1.0 }),
        34 => f(if b - a >= 0.0 { 1.0 } else { 0.0 }),
        37 => mask(a < b),
        38 => mask(a <= b),
        39 => mask(a > b),
        40 => mask(a >= b),
        41 => mask(a == b),
        42 => mask(a != b),
        43 => (y & x) | (z & !x),
        44 => i(ia.wrapping_add(ib)),
        45 => i(ia.wrapping_sub(ib)),
        46 => i(ia.wrapping_mul(ib)),
        47 => i(if ib == 0 || (ia == i32::MIN && ib == -1) { 0 } else { ia / ib }),
        48 => i(ia.max(ib).min(ic)),
        49 => i(ia.min(ib)),
        50 => i(ia.max(ib)),
        51 => i(ia.wrapping_abs()),
        52 => i(ia.wrapping_neg()),
        53 => i(if ia >= 0 { 1 } else { -1 }),
        55 => mask(ia < ib),
        56 => mask(ia <= ib),
        57 => mask(ia > ib),
        58 => mask(ia >= ib),
        59 => mask(ia == ib),
        60 => mask(ia != ib),
        61 | 67 => x & y,
        62 | 68 => x | y,
        63 | 69 => x ^ y,
        64 | 70 => !x,
        65 => i(ia.wrapping_shl(y)),
        66 => i(ia.wrapping_shr(y)),
        71 => i(a as i32),
        72 => f(ia as f32),
        73 => mask(a > 0.0),
        74 => (1.0f32.to_bits() & x),
        75 => mask(ia > 0),
        76 => 1 & x,
        95 => f(half_to_f32(x as u16)),
        96 | 97 => x,
        _ => 0,
    }
}

pub fn half_to_f32(h: u16) -> f32 {
    let s = ((h >> 15) as u32) << 31;
    let e = ((h >> 10) & 0x1f) as u32;
    let m = (h & 0x3ff) as u32;
    let bits = if e == 0 {
        if m == 0 {
            s
        } else {
            let mut e2 = 127 - 15 + 1;
            let mut m2 = m;
            while m2 & 0x400 == 0 {
                m2 <<= 1;
                e2 -= 1;
            }
            s | (e2 << 23) | ((m2 & 0x3ff) << 13)
        }
    } else if e == 31 {
        s | 0x7f80_0000 | (m << 13)
    } else {
        s | ((e + 127 - 15) << 23) | (m << 13)
    };
    f32::from_bits(bits)
}
