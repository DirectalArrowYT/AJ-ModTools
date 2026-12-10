//! A compiled pixel shader (DXBC SM5, see dxbc.rs) translated to WGSL, instruction by instruction.
//!
//! Registers are kept as raw bits (`vec4<u32>`) and every instruction reads them as the type it computes in
//! (bitcast), so integer and bit tricks survive exactly. Constant buffers are `array<vec4<u32>, N>` uniforms,
//! structured buffers `array<u32>` storage. The fragment entry `fs_main` takes the pixel shader's input registers as
//! `@location(register)` vec4<f32> (flat where the shader declares them constant) and returns SV_Target0.
//!
//! Bindings, all in group 0: cb N at binding N; t N at TEX_BASE + N; s N at SAMPLER_BASE + N.

use crate::dxbc::{op, ot, Index, Ins, Operand, Shader};
use anyhow::{bail, Result};
use std::collections::BTreeMap;
use std::fmt::Write;

pub const TEX_BASE: u32 = 16;
pub const SAMPLER_BASE: u32 = 48;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ResKind {
    Tex2d,
    Tex3d,
    Cube,
    Tex2dArray,
    /// structured buffer, stride in bytes
    Structured(u32),
    Raw,
}

#[derive(Clone, Debug)]
pub struct Translated {
    pub wgsl: String,
    /// constant buffer slot -> rows
    pub cbs: BTreeMap<u32, u32>,
    pub resources: BTreeMap<u32, ResKind>,
    pub samplers: Vec<u32>,
    /// input register -> flat
    pub inputs: BTreeMap<u32, bool>,
    /// the register SV_Position and SV_IsFrontFace come in, if read
    pub position_reg: Option<u32>,
    pub front_face_reg: Option<u32>,
    pub notes: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Ty {
    F,
    I,
    U,
}

impl Ty {
    fn vec(self) -> &'static str {
        match self {
            Ty::F => "vec4<f32>",
            Ty::I => "vec4<i32>",
            Ty::U => "vec4<u32>",
        }
    }
}

const C: [char; 4] = ['x', 'y', 'z', 'w'];

struct Gen<'a> {
    sh: &'a Shader,
    out: String,
    depth: usize,
    icb: Vec<u32>,
    indexable: BTreeMap<u32, u32>,
    temps: u32,
    res: BTreeMap<u32, ResKind>,
    notes: Vec<String>,
}

fn f32_lit(u: u32) -> String {
    format!("0x{u:08x}u")
}

impl<'a> Gen<'a> {
    fn line(&mut self, s: &str) {
        for _ in 0..self.depth + 1 {
            self.out.push_str("    ");
        }
        self.out.push_str(s);
        self.out.push('\n');
    }

    /// scalar u32 expression of an index
    fn index(&self, i: &Index) -> Result<String> {
        Ok(match i {
            Index::Imm(v) => format!("{v}u"),
            Index::Rel(o, v) => {
                let s = self.raw(o)?;
                let c = C[o.swizzle()[0] as usize];
                if *v == 0 {
                    format!("({s}).{c}")
                } else {
                    format!("(({s}).{c} + {v}u)")
                }
            }
        })
    }

    /// the register as vec4<u32>, before swizzle
    fn reg(&self, o: &Operand) -> Result<String> {
        Ok(match o.ty {
            ot::TEMP => format!("r{}", o.reg()),
            ot::INPUT => format!("v{}", o.reg()),
            ot::OUTPUT => format!("o{}", o.reg()),
            ot::INDEXABLE_TEMP => format!("x{}[{}]", o.reg(), self.index(&o.idx[1])?),
            ot::CB => format!("cb{}.d[{}]", o.reg(), self.index(&o.idx[1])?),
            ot::ICB => format!("icb[{}]", self.index(&o.idx[0])?),
            ot::IMM32 => format!("vec4<u32>({})", o.imm.iter().map(|&u| f32_lit(u)).collect::<Vec<_>>().join(", ")),
            t => bail!("operand type {t} as a source"),
        })
    }

    /// raw bits with the source swizzle applied (no modifiers)
    fn raw(&self, o: &Operand) -> Result<String> {
        let r = self.reg(o)?;
        let sw: String = o.swizzle().iter().map(|&k| C[k as usize]).collect();
        Ok(if sw == "xyzw" { r } else { format!("({r}).{sw}") })
    }

    /// a source as a typed vec4, with modifiers
    fn src(&self, o: &Operand, ty: Ty) -> Result<String> {
        let r = self.raw(o)?;
        let mut s = match ty {
            Ty::U => r,
            Ty::F => format!("bitcast<vec4<f32>>({r})"),
            Ty::I => format!("bitcast<vec4<i32>>({r})"),
        };
        if o.abs {
            s = format!("abs({s})");
        }
        if o.neg {
            s = match ty {
                Ty::U => format!("(vec4<u32>(0u) - {s})"),
                _ => format!("(-{s})"),
            };
        }
        Ok(s)
    }

    /// scalar condition (first swizzled component) != 0
    fn cond(&self, o: &Operand, nz: bool) -> Result<String> {
        let r = self.raw(o)?;
        let c = C[o.swizzle()[0] as usize];
        let r = if r.starts_with('(') || r.contains('[') || r.starts_with("vec4") { format!("({r})") } else { r };
        Ok(format!("{r}.{c} {} 0u", if nz { "!=" } else { "==" }))
    }

    /// write a typed vec4 value to a destination operand with its mask (and _sat for floats)
    fn write(&mut self, d: &Operand, value: &str, ty: Ty, sat: bool) -> Result<()> {
        if d.ty == ot::NULL {
            return Ok(());
        }
        let target = match d.ty {
            ot::TEMP => format!("r{}", d.reg()),
            ot::OUTPUT => format!("o{}", d.reg()),
            ot::INDEXABLE_TEMP => format!("x{}[{}]", d.reg(), self.index(&d.idx[1])?),
            t => bail!("operand type {t} as a destination"),
        };
        let v = if sat && ty == Ty::F { format!("clamp({value}, vec4<f32>(0.0), vec4<f32>(1.0))") } else { value.to_string() };
        let bits = match ty {
            Ty::U => v,
            _ => format!("bitcast<vec4<u32>>({v})"),
        };
        let m = d.mask();
        if m == 0xF {
            self.line(&format!("{target} = {bits};"));
        } else {
            self.line(&format!("{{ let t_ = {bits};"));
            for k in 0..4 {
                if m >> k & 1 != 0 {
                    self.line(&format!("    {target}.{} = t_.{};", C[k], C[k]));
                }
            }
            self.line("}");
        }
        Ok(())
    }

    fn tex_dims(&self, t: u32) -> (ResKind, &'static str, usize) {
        match self.res.get(&t).copied().unwrap_or(ResKind::Tex2d) {
            ResKind::Tex3d => (ResKind::Tex3d, "xyz", 3),
            ResKind::Cube => (ResKind::Cube, "xyz", 3),
            ResKind::Tex2dArray => (ResKind::Tex2dArray, "xy", 2),
            k => (k, "xy", 2),
        }
    }

    /// result of a texture op (vec4<f32>/u32 value) through the resource operand's swizzle
    fn res_swizzle(o: &Operand, v: &str) -> String {
        let sw: String = o.swizzle().iter().map(|&k| C[k as usize]).collect();
        if sw == "xyzw" {
            v.to_string()
        } else {
            format!("({v}).{sw}")
        }
    }

    fn offset_arg(&self, i: &Ins, dims: usize) -> String {
        if i.offsets == [0; 3] {
            return String::new();
        }
        match dims {
            2 => format!(", vec2<i32>({}, {})", i.offsets[0], i.offsets[1]),
            _ => format!(", vec3<i32>({}, {}, {})", i.offsets[0], i.offsets[1], i.offsets[2]),
        }
    }

    fn ins(&mut self, i: &Ins) -> Result<()> {
        let o = &i.ops;
        let f = |g: &Self, k: usize| g.src(&o[k], Ty::F);
        let ii = |g: &Self, k: usize| g.src(&o[k], Ty::I);
        let uu = |g: &Self, k: usize| g.src(&o[k], Ty::U);
        let bool_bits = |e: String| format!("select(vec4<u32>(0u), vec4<u32>(0xffffffffu), {e})");
        match i.op {
            op::ADD => { let v = format!("{} + {}", f(self, 1)?, f(self, 2)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::MUL => { let v = format!("{} * {}", f(self, 1)?, f(self, 2)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::MAD => { let v = format!("fma({}, {}, {})", f(self, 1)?, f(self, 2)?, f(self, 3)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::DIV => { let v = format!("{} / {}", f(self, 1)?, f(self, 2)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::MIN => { let v = format!("min({}, {})", f(self, 1)?, f(self, 2)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::MAX => { let v = format!("max({}, {})", f(self, 1)?, f(self, 2)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::DP2 | op::DP3 | op::DP4 => {
                let n = match i.op { op::DP2 => "xy", op::DP3 => "xyz", _ => "xyzw" };
                let v = format!("vec4<f32>(dot(({}).{n}, ({}).{n}))", f(self, 1)?, f(self, 2)?);
                self.write(&o[0], &v, Ty::F, i.sat)?;
            }
            op::MOV => {
                if o[1].neg || o[1].abs || i.sat {
                    let v = f(self, 1)?;
                    self.write(&o[0], &v, Ty::F, i.sat)?;
                } else {
                    let v = self.raw(&o[1])?;
                    self.write(&o[0], &v, Ty::U, false)?;
                }
            }
            op::MOVC => {
                let ty = if o[2].neg || o[2].abs || o[3].neg || o[3].abs || i.sat { Ty::F } else { Ty::U };
                let (a, b) = (self.src(&o[2], ty)?, self.src(&o[3], ty)?);
                let v = format!("select({b}, {a}, {} != vec4<u32>(0u))", self.raw(&o[1])?);
                self.write(&o[0], &v, ty, i.sat)?;
            }
            op::SWAPC => {
                // swapc d0, d1, cond, a, b: d0 = cond ? b : a; d1 = cond ? a : b
                let (c, a, b) = (self.raw(&o[2])?, self.raw(&o[3])?, self.raw(&o[4])?);
                self.line(&format!("{{ let c_ = {c} != vec4<u32>(0u); let a_ = {a}; let b_ = {b};"));
                self.depth += 1;
                self.write(&o[0], "select(a_, b_, c_)", Ty::U, false)?;
                self.write(&o[1], "select(b_, a_, c_)", Ty::U, false)?;
                self.depth -= 1;
                self.line("}");
            }
            op::FRC => { let v = format!("fract({})", f(self, 1)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::ROUND_NE => { let v = format!("round({})", f(self, 1)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::ROUND_NI => { let v = format!("floor({})", f(self, 1)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::ROUND_PI => { let v = format!("ceil({})", f(self, 1)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::ROUND_Z => { let v = format!("trunc({})", f(self, 1)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::SQRT => { let v = format!("sqrt({})", f(self, 1)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::RSQ => { let v = format!("inverseSqrt({})", f(self, 1)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::RCP => { let v = format!("(vec4<f32>(1.0) / {})", f(self, 1)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            // D3D flushes denormals: exp2 of a large negative must give 0, not a denormal
            op::EXP => { let v = format!("dx_flush(exp2({}))", f(self, 1)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::LOG => { let v = format!("log2({})", f(self, 1)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::SINCOS => {
                let a = f(self, 2)?;
                self.write(&o[0], &format!("sin({a})"), Ty::F, i.sat)?;
                self.write(&o[1], &format!("cos({a})"), Ty::F, i.sat)?;
            }
            op::LT | op::GE | op::EQ | op::NE => {
                let c = match i.op { op::LT => "<", op::GE => ">=", op::EQ => "==", _ => "!=" };
                let v = bool_bits(format!("{} {c} {}", f(self, 1)?, f(self, 2)?));
                self.write(&o[0], &v, Ty::U, false)?;
            }
            op::ILT | op::IGE | op::IEQ | op::INE => {
                let c = match i.op { op::ILT => "<", op::IGE => ">=", op::IEQ => "==", _ => "!=" };
                let v = bool_bits(format!("{} {c} {}", ii(self, 1)?, ii(self, 2)?));
                self.write(&o[0], &v, Ty::U, false)?;
            }
            op::ULT | op::UGE => {
                let c = if i.op == op::ULT { "<" } else { ">=" };
                let v = bool_bits(format!("{} {c} {}", uu(self, 1)?, uu(self, 2)?));
                self.write(&o[0], &v, Ty::U, false)?;
            }
            op::IADD => { let v = format!("{} + {}", ii(self, 1)?, ii(self, 2)?); self.write(&o[0], &v, Ty::I, false)?; }
            op::INEG => { let v = format!("-{}", ii(self, 1)?); self.write(&o[0], &v, Ty::I, false)?; }
            op::IMAD => { let v = format!("{} * {} + {}", ii(self, 1)?, ii(self, 2)?, ii(self, 3)?); self.write(&o[0], &v, Ty::I, false)?; }
            op::UMAD => { let v = format!("{} * {} + {}", uu(self, 1)?, uu(self, 2)?, uu(self, 3)?); self.write(&o[0], &v, Ty::U, false)?; }
            op::IMUL | op::UMUL => {
                if o[0].ty != ot::NULL {
                    self.notes.push("imul/umul high half approximated".into());
                    let v = format!("{} * vec4<u32>(0u)", uu(self, 2)?);
                    self.write(&o[0], &v, Ty::U, false)?;
                }
                let v = format!("{} * {}", uu(self, 2)?, uu(self, 3)?);
                self.write(&o[1], &v, Ty::U, false)?;
            }
            op::UDIV => {
                let (a, b) = (uu(self, 2)?, uu(self, 3)?);
                self.write(&o[0], &format!("dx_udiv({a}, {b})"), Ty::U, false)?;
                self.write(&o[1], &format!("dx_umod({a}, {b})"), Ty::U, false)?;
            }
            op::IMIN => { let v = format!("min({}, {})", ii(self, 1)?, ii(self, 2)?); self.write(&o[0], &v, Ty::I, false)?; }
            op::IMAX => { let v = format!("max({}, {})", ii(self, 1)?, ii(self, 2)?); self.write(&o[0], &v, Ty::I, false)?; }
            op::UMIN => { let v = format!("min({}, {})", uu(self, 1)?, uu(self, 2)?); self.write(&o[0], &v, Ty::U, false)?; }
            op::UMAX => { let v = format!("max({}, {})", uu(self, 1)?, uu(self, 2)?); self.write(&o[0], &v, Ty::U, false)?; }
            op::ISHL => { let v = format!("({} << ({} & vec4<u32>(31u)))", uu(self, 1)?, uu(self, 2)?); self.write(&o[0], &v, Ty::U, false)?; }
            op::ISHR => { let v = format!("({} >> ({} & vec4<u32>(31u)))", ii(self, 1)?, uu(self, 2)?); self.write(&o[0], &v, Ty::I, false)?; }
            op::USHR => { let v = format!("({} >> ({} & vec4<u32>(31u)))", uu(self, 1)?, uu(self, 2)?); self.write(&o[0], &v, Ty::U, false)?; }
            op::AND => { let v = format!("({} & {})", uu(self, 1)?, uu(self, 2)?); self.write(&o[0], &v, Ty::U, false)?; }
            op::OR => { let v = format!("({} | {})", uu(self, 1)?, uu(self, 2)?); self.write(&o[0], &v, Ty::U, false)?; }
            op::XOR => { let v = format!("({} ^ {})", uu(self, 1)?, uu(self, 2)?); self.write(&o[0], &v, Ty::U, false)?; }
            op::NOT => { let v = format!("(~{})", uu(self, 1)?); self.write(&o[0], &v, Ty::U, false)?; }
            op::FTOI => { let v = format!("vec4<i32>({})", f(self, 1)?); self.write(&o[0], &v, Ty::I, false)?; }
            op::FTOU => { let v = format!("vec4<u32>({})", f(self, 1)?); self.write(&o[0], &v, Ty::U, false)?; }
            op::ITOF => { let v = format!("vec4<f32>({})", ii(self, 1)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::UTOF => { let v = format!("vec4<f32>({})", uu(self, 1)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::UBFE | op::IBFE => {
                let fun = if i.op == op::UBFE { "dx_ubfe" } else { "dx_ibfe" };
                let v = format!("{fun}({}, {}, {})", uu(self, 1)?, uu(self, 2)?, uu(self, 3)?);
                self.write(&o[0], &v, Ty::U, false)?;
            }
            op::BFI => {
                let v = format!("dx_bfi({}, {}, {}, {})", uu(self, 1)?, uu(self, 2)?, uu(self, 3)?, uu(self, 4)?);
                self.write(&o[0], &v, Ty::U, false)?;
            }
            op::BFREV => { let v = format!("reverseBits({})", uu(self, 1)?); self.write(&o[0], &v, Ty::U, false)?; }
            op::COUNTBITS => { let v = format!("countOneBits({})", uu(self, 1)?); self.write(&o[0], &v, Ty::U, false)?; }
            op::FIRSTBIT_HI => { let v = format!("dx_firstbit_hi({})", uu(self, 1)?); self.write(&o[0], &v, Ty::U, false)?; }
            op::FIRSTBIT_LO => { let v = format!("firstTrailingBit({})", uu(self, 1)?); self.write(&o[0], &v, Ty::U, false)?; }
            op::FIRSTBIT_SHI => { let v = format!("dx_firstbit_shi({})", ii(self, 1)?); self.write(&o[0], &v, Ty::U, false)?; }
            op::F16TOF32 => { let v = format!("dx_f16tof32({})", uu(self, 1)?); self.write(&o[0], &v, Ty::F, false)?; }
            op::F32TOF16 => { let v = format!("dx_f32tof16({})", f(self, 1)?); self.write(&o[0], &v, Ty::U, false)?; }
            op::DERIV_RTX | op::DERIV_RTX_COARSE => { let v = format!("dpdxCoarse({})", f(self, 1)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::DERIV_RTY | op::DERIV_RTY_COARSE => { let v = format!("dpdyCoarse({})", f(self, 1)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::DERIV_RTX_FINE => { let v = format!("dpdxFine({})", f(self, 1)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::DERIV_RTY_FINE => { let v = format!("dpdyFine({})", f(self, 1)?); self.write(&o[0], &v, Ty::F, i.sat)?; }
            op::SAMPLE | op::SAMPLE_L | op::SAMPLE_B | op::SAMPLE_D => {
                let t = o[2].reg();
                let s = o[3].reg();
                let (kind, cc, dims) = self.tex_dims(t);
                let coord = format!("({}).{cc}", f(self, 1)?);
                let off = self.offset_arg(i, dims);
                let arr = if kind == ResKind::Tex2dArray { format!(", i32(({}).z)", f(self, 1)?) } else { String::new() };
                let off = if kind == ResKind::Cube { String::new() } else { off };
                let call = match i.op {
                    op::SAMPLE => format!("textureSample(t{t}, s{s}, {coord}{arr}{off})"),
                    op::SAMPLE_L => format!("textureSampleLevel(t{t}, s{s}, {coord}{arr}, ({}).x{off})", f(self, 4)?),
                    op::SAMPLE_B => format!("textureSampleBias(t{t}, s{s}, {coord}{arr}, clamp(({}).x, -16.0, 15.99){off})", f(self, 4)?),
                    _ => format!("textureSampleGrad(t{t}, s{s}, {coord}{arr}, ({}).{cc}, ({}).{cc}{off})", f(self, 4)?, f(self, 5)?),
                };
                let v = Self::res_swizzle(&o[2], &call);
                self.write(&o[0], &v, Ty::F, i.sat)?;
            }
            op::LD => {
                let t = o[2].reg();
                let (kind, _, _) = self.tex_dims(t);
                let c = ii(self, 1)?;
                let call = match kind {
                    ResKind::Tex3d => format!("textureLoad(t{t}, ({c}).xyz, ({c}).w)"),
                    ResKind::Tex2dArray => format!("textureLoad(t{t}, ({c}).xy, ({c}).z, ({c}).w)"),
                    _ => format!("textureLoad(t{t}, ({c}).xy, ({c}).z)"),
                };
                let v = Self::res_swizzle(&o[2], &call);
                self.write(&o[0], &v, Ty::F, false)?;
            }
            op::RESINFO => {
                // return type in bits 11..12 of the opcode token: 0 float, 1 rcpfloat, 2 uint
                let t = o[2].reg();
                let (kind, _, _) = self.tex_dims(t);
                let mip = format!("({}).x", uu(self, 1)?);
                let dim = match kind {
                    ResKind::Tex3d => format!("vec4<u32>(textureDimensions(t{t}, {mip}), textureNumLevels(t{t}))"),
                    _ => format!("vec4<u32>(textureDimensions(t{t}, {mip}), 1u, textureNumLevels(t{t}))"),
                };
                let mode = i.ctrl & 3;
                let v = match mode {
                    2 => dim,
                    1 => format!("bitcast<vec4<u32>>(vec4<f32>(1.0) / vec4<f32>({dim}))"),
                    _ => format!("bitcast<vec4<u32>>(vec4<f32>({dim}))"),
                };
                let v = Self::res_swizzle(&o[2], &v);
                self.write(&o[0], &v, Ty::U, false)?;
            }
            op::LD_STRUCTURED => {
                let t = o[3].reg();
                let stride = match self.res.get(&t) { Some(ResKind::Structured(s)) => *s, _ => 4 };
                let base = format!("(({}).{} * {}u + ({}).{}) / 4u", self.raw(&o[1])?, C[o[1].swizzle()[0] as usize], stride, self.raw(&o[2])?, C[o[2].swizzle()[0] as usize]);
                let sw = o[3].swizzle();
                let v = format!(
                    "vec4<u32>(ld_t{t}({base} + {}u), ld_t{t}({base} + {}u), ld_t{t}({base} + {}u), ld_t{t}({base} + {}u))",
                    sw[0], sw[1], sw[2], sw[3]
                );
                self.write(&o[0], &v, Ty::U, false)?;
            }
            op::LD_RAW => {
                let t = o[2].reg();
                let base = format!("({}).{} / 4u", self.raw(&o[1])?, C[o[1].swizzle()[0] as usize]);
                let sw = o[2].swizzle();
                let v = format!(
                    "vec4<u32>(ld_t{t}({base} + {}u), ld_t{t}({base} + {}u), ld_t{t}({base} + {}u), ld_t{t}({base} + {}u))",
                    sw[0], sw[1], sw[2], sw[3]
                );
                self.write(&o[0], &v, Ty::U, false)?;
            }
            op::IF => { let c = self.cond(&o[0], i.nz)?; self.line(&format!("if ({c}) {{")); self.depth += 1; }
            op::ELSE => { self.depth -= 1; self.line("} else {"); self.depth += 1; }
            op::ENDIF | op::ENDLOOP => { self.depth -= 1; self.line("}"); }
            op::LOOP => { self.line("loop {"); self.depth += 1; }
            op::BREAK => self.line("break;"),
            op::BREAKC => { let c = self.cond(&o[0], i.nz)?; self.line(&format!("if ({c}) {{ break; }}")); }
            op::CONTINUE => self.line("continue;"),
            op::CONTINUEC => { let c = self.cond(&o[0], i.nz)?; self.line(&format!("if ({c}) {{ continue; }}")); }
            op::DISCARD => { let c = self.cond(&o[0], i.nz)?; self.line(&format!("if ({c}) {{ discard; }}")); }
            op::RET => self.line("return;"),
            op::RETC => { let c = self.cond(&o[0], i.nz)?; self.line(&format!("if ({c}) {{ return; }}")); }
            op::NOP | op::CUSTOMDATA => {}
            op::SWITCH | op::CASE | op::DEFAULT | op::ENDSWITCH => bail!("switch is not translated yet"),
            x if (88..=107).contains(&x) || (143..=162).contains(&x) => {}
            x => bail!("{} is not translated yet", crate::dxbc::op_name(x)),
        }
        Ok(())
    }
}

/// translate a pixel shader
pub fn translate(sh: &Shader) -> Result<Translated> {
    if sh.kind != 0 {
        bail!("not a pixel shader");
    }
    let mut g = Gen { sh, out: String::new(), depth: 0, icb: vec![], indexable: BTreeMap::new(), temps: 0, res: BTreeMap::new(), notes: vec![] };
    let mut cbs = BTreeMap::new();
    let mut samplers = Vec::new();
    let mut inputs: BTreeMap<u32, bool> = BTreeMap::new();
    let mut outputs = Vec::new();
    for i in &sh.ins {
        match i.op {
            op::DCL_TEMPS => g.temps = i.extra.first().copied().unwrap_or(0),
            op::DCL_INDEXABLE_TEMP => {
                if let [reg, size, ..] = i.extra[..] {
                    g.indexable.insert(reg, size);
                }
            }
            op::DCL_CONSTANT_BUFFER => {
                let o = &i.ops[0];
                if let (Some(Index::Imm(slot)), Some(Index::Imm(n))) = (o.idx.first(), o.idx.get(1)) {
                    cbs.insert(*slot, *n);
                }
            }
            op::DCL_SAMPLER => samplers.push(i.ops[0].reg()),
            op::DCL_RESOURCE => {
                let k = match i.ctrl & 0x1F {
                    5 => ResKind::Tex3d,
                    6 => ResKind::Cube,
                    8 => ResKind::Tex2dArray,
                    3 => ResKind::Tex2d,
                    d => bail!("resource dimension {d}"),
                };
                g.res.insert(i.ops[0].reg(), k);
            }
            op::DCL_RESOURCE_STRUCTURED => {
                g.res.insert(i.ops[0].reg(), ResKind::Structured(i.extra.first().copied().unwrap_or(4)));
            }
            op::DCL_RESOURCE_RAW => {
                g.res.insert(i.ops[0].reg(), ResKind::Raw);
            }
            op::DCL_INPUT_PS | op::DCL_INPUT_PS_SIV | op::DCL_INPUT_PS_SGV => {
                let flat = (i.ctrl & 0xF) == 1;
                let e = inputs.entry(i.ops[0].reg()).or_insert(flat);
                *e = *e || flat;
            }
            op::DCL_OUTPUT => outputs.push(i.ops[0].reg()),
            op::CUSTOMDATA if i.ctrl == 3 => g.icb = i.extra.clone(),
            _ => {}
        }
    }
    let position_reg = sh.inputs.iter().find(|e| e.sysval == 1).map(|e| e.register);
    let front_face_reg = sh.inputs.iter().find(|e| e.sysval == 9).map(|e| e.register);
    // every input register the signature declares is passed (unused ones too, so the vertex side is uniform)
    for e in &sh.inputs {
        if Some(e.register) != position_reg && Some(e.register) != front_face_reg {
            inputs.entry(e.register).or_insert(false);
        }
    }
    if let Some(p) = position_reg {
        inputs.remove(&p);
    }
    if inputs.keys().any(|&r| r >= 15) {
        bail!("input register 15 or above");
    }
    if let Some(p) = front_face_reg {
        inputs.remove(&p);
    }
    // integer inputs can't be interpolated: make their register flat
    for e in &sh.inputs {
        if e.comp_type != 3 {
            if let Some(f) = inputs.get_mut(&e.register) {
                *f = true;
            }
        }
    }
    g.depth = 0;
    let body = {
        let ins = sh.ins.clone();
        for i in &ins {
            g.ins(i)?;
        }
        std::mem::take(&mut g.out)
    };

    let mut w = String::new();
    w += "diagnostic(off, derivative_uniformity);\n\n";
    for (slot, n) in &cbs {
        writeln!(w, "struct CB{slot} {{ d: array<vec4<u32>, {n}> }};\n@group(0) @binding({slot}) var<uniform> cb{slot}: CB{slot};").unwrap();
    }
    for (t, k) in &g.res {
        let b = TEX_BASE + t;
        let ty = match k {
            ResKind::Tex2d => "texture_2d<f32>".to_string(),
            ResKind::Tex3d => "texture_3d<f32>".into(),
            ResKind::Cube => "texture_cube<f32>".into(),
            ResKind::Tex2dArray => "texture_2d_array<f32>".into(),
            ResKind::Structured(_) | ResKind::Raw => {
                writeln!(w, "@group(0) @binding({b}) var<storage, read> t{t}: array<u32>;").unwrap();
                writeln!(w, "fn ld_t{t}(i: u32) -> u32 {{ if (i < arrayLength(&t{t})) {{ return t{t}[i]; }} return 0u; }}").unwrap();
                continue;
            }
        };
        writeln!(w, "@group(0) @binding({b}) var t{t}: {ty};").unwrap();
    }
    for s in &samplers {
        writeln!(w, "@group(0) @binding({}) var s{s}: sampler;", SAMPLER_BASE + s).unwrap();
    }
    if !g.icb.is_empty() {
        let rows: Vec<String> = g.icb.chunks(4).map(|c| format!("vec4<u32>({})", (0..4).map(|k| format!("{}u", c.get(k).copied().unwrap_or(0))).collect::<Vec<_>>().join(", "))).collect();
        writeln!(w, "var<private> icb: array<vec4<u32>, {}> = array<vec4<u32>, {}>({});", rows.len(), rows.len(), rows.join(", ")).unwrap();
    }
    w += HELPERS;
    for k in 0..g.temps {
        writeln!(w, "var<private> r{k}: vec4<u32>;").unwrap();
    }
    for (reg, size) in &g.indexable {
        writeln!(w, "var<private> x{reg}: array<vec4<u32>, {size}>;").unwrap();
    }
    for o in &outputs {
        writeln!(w, "var<private> o{o}: vec4<u32>;").unwrap();
    }
    let mut regs: Vec<u32> = inputs.keys().copied().collect();
    regs.extend(position_reg);
    regs.extend(front_face_reg);
    regs.sort();
    regs.dedup();
    for r in &regs {
        writeln!(w, "var<private> v{r}: vec4<u32>;").unwrap();
    }
    w += "\nfn run() {\n";
    w += &body;
    w += "}\n\nstruct FsIn {\n";
    for (r, flat) in &inputs {
        writeln!(w, "    @location({r}){} i{r}: vec4<f32>,", if *flat { " @interpolate(flat)" } else { "" }).unwrap();
    }
    w += "    @location(15) ue_zw: vec4<f32>,\n    @builtin(position) pos: vec4<f32>,\n    @builtin(front_facing) ff: bool,\n};\n\n";
    w += "@fragment fn fs_main(i: FsIn) -> @location(0) vec4<f32> {\n";
    for r in inputs.keys() {
        writeln!(w, "    v{r} = bitcast<vec4<u32>>(i.i{r});").unwrap();
    }
    if let Some(p) = position_reg {
        // SV_Position: pixel xy as the raster gives it; z and w from UE's projection (reversed Z, w = view depth)
        writeln!(w, "    v{p} = bitcast<vec4<u32>>(vec4<f32>(i.pos.xy, i.ue_zw.x / i.ue_zw.y, i.ue_zw.y));").unwrap();
    }
    if let Some(p) = front_face_reg {
        writeln!(w, "    v{p} = vec4<u32>(select(0u, 0xffffffffu, i.ff), 0u, 0u, 0u);").unwrap();
    }
    w += "    run();\n";
    if outputs.contains(&0) {
        w += "    return bitcast<vec4<f32>>(o0);\n}\n";
    } else {
        w += "    return vec4<f32>(0.0);\n}\n";
    }
    let _ = &g.sh;
    Ok(Translated { wgsl: w, cbs, resources: g.res, samplers, inputs, position_reg, front_face_reg, notes: g.notes })
}

const HELPERS: &str = r#"
fn dx_flush(x: vec4<f32>) -> vec4<f32> { return select(x, vec4<f32>(0.0), abs(x) < vec4<f32>(1.17549435e-38)); }
fn dx_udiv(a: vec4<u32>, b: vec4<u32>) -> vec4<u32> { return select(a / max(b, vec4<u32>(1u)), vec4<u32>(0xffffffffu), b == vec4<u32>(0u)); }
fn dx_umod(a: vec4<u32>, b: vec4<u32>) -> vec4<u32> { return select(a % max(b, vec4<u32>(1u)), vec4<u32>(0xffffffffu), b == vec4<u32>(0u)); }
fn dx_ubfe1(w: u32, o: u32, s: u32) -> u32 {
    let width = w & 31u; let off = o & 31u;
    if (width == 0u) { return 0u; }
    if (width + off < 32u) { return (s << (32u - (width + off))) >> (32u - width); }
    return s >> off;
}
fn dx_ibfe1(w: u32, o: u32, s: u32) -> u32 {
    let width = w & 31u; let off = o & 31u;
    if (width == 0u) { return 0u; }
    if (width + off < 32u) { return bitcast<u32>(bitcast<i32>(s << (32u - (width + off))) >> (32u - width)); }
    return bitcast<u32>(bitcast<i32>(s) >> off);
}
fn dx_bfi1(w: u32, o: u32, s: u32, b: u32) -> u32 {
    let width = w & 31u; let off = o & 31u;
    let mask = select(((1u << width) - 1u) << off, 0xffffffffu << off, width == 32u);
    return ((s << off) & mask) | (b & ~mask);
}
fn dx_ubfe(w: vec4<u32>, o: vec4<u32>, s: vec4<u32>) -> vec4<u32> { return vec4<u32>(dx_ubfe1(w.x, o.x, s.x), dx_ubfe1(w.y, o.y, s.y), dx_ubfe1(w.z, o.z, s.z), dx_ubfe1(w.w, o.w, s.w)); }
fn dx_ibfe(w: vec4<u32>, o: vec4<u32>, s: vec4<u32>) -> vec4<u32> { return vec4<u32>(dx_ibfe1(w.x, o.x, s.x), dx_ibfe1(w.y, o.y, s.y), dx_ibfe1(w.z, o.z, s.z), dx_ibfe1(w.w, o.w, s.w)); }
fn dx_bfi(w: vec4<u32>, o: vec4<u32>, s: vec4<u32>, b: vec4<u32>) -> vec4<u32> { return vec4<u32>(dx_bfi1(w.x, o.x, s.x, b.x), dx_bfi1(w.y, o.y, s.y, b.y), dx_bfi1(w.z, o.z, s.z, b.z), dx_bfi1(w.w, o.w, s.w, b.w)); }
fn dx_firstbit_hi(x: vec4<u32>) -> vec4<u32> { let l = firstLeadingBit(x); return select(vec4<u32>(31u) - l, vec4<u32>(0xffffffffu), x == vec4<u32>(0u)); }
fn dx_firstbit_shi(x: vec4<i32>) -> vec4<u32> { let l = firstLeadingBit(x); return select(vec4<u32>(31u) - bitcast<vec4<u32>>(l), vec4<u32>(0xffffffffu), l == vec4<i32>(-1)); }
fn dx_f16tof32(x: vec4<u32>) -> vec4<f32> { return vec4<f32>(unpack2x16float(x.x).x, unpack2x16float(x.y).x, unpack2x16float(x.z).x, unpack2x16float(x.w).x); }
fn dx_f32tof16(x: vec4<f32>) -> vec4<u32> { return vec4<u32>(pack2x16float(vec2<f32>(x.x, 0.0)), pack2x16float(vec2<f32>(x.y, 0.0)), pack2x16float(vec2<f32>(x.z, 0.0)), pack2x16float(vec2<f32>(x.w, 0.0))) & vec4<u32>(0xffffu); }
"#;
