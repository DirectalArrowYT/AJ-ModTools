//! An effect material ready to draw with its own compiled pixel shader: the WGSL (wgsl.rs), the vertex shader that
//! feeds it the Niagara mesh vertex factory's interpolants, the material's uniform buffer from its preshaders, the
//! parameter collections, its textures and sampler states, and the View buffer as AJ lays it out.
//!
//! Slots (the resource table's uniform buffer index is the cb register): cb0 View, cb1 the translucent pass,
//! cb2 NiagaraMeshVF, then the parameter collections, the material buffer last.

use crate::dxbc::{op, Shader};
use crate::import::{self, Fmcli, Image};
use crate::matshader::{self, MaterialChain, ResourceTable};
use crate::wgsl::{self, ResKind, Translated};
use anyhow::{bail, Context, Result};
use glam::{Mat4, Vec3, Vec4};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Blend {
    Translucent,
    Additive,
    Modulate,
    AlphaComposite,
}

#[derive(Clone)]
pub struct TexBind {
    /// game path, or "" for an engine stand-in
    pub path: String,
    pub image: Option<Image>,
    pub srgb: bool,
    /// engine stand-in value when there's no image
    pub fill: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SamplerState {
    pub clamp_u: bool,
    pub clamp_v: bool,
}

#[derive(Clone)]
pub struct FxMaterial {
    pub path: String,
    pub map_from: String,
    pub t: Translated,
    pub vs: String,
    pub blend: Blend,
    pub two_sided: bool,
    /// cb slot -> rows (as u32 bits); the View (0) and NiagaraMeshVF (2) slots are filled per draw
    pub cbs: BTreeMap<u32, Vec<u32>>,
    pub textures: BTreeMap<u32, TexBind>,
    pub samplers: BTreeMap<u32, SamplerState>,
    /// texture register -> the sampler register it is sampled with
    pub tex_sampler: BTreeMap<u32, u32>,
    /// the pixel shader's input signature: (register, mask, semantic name, index)
    pub sig: Vec<(u32, u8, String, u32)>,
    /// what was stood in or guessed
    pub notes: Vec<String>,
    es: Value,
    sv: HashMap<String, f32>,
    vv: HashMap<String, [f32; 4]>,
    sizes: HashMap<i32, [f32; 3]>,
    material_slot: u32,
    /// the instance's numeric parameters with their values (scalars 1 float, vectors 4), as the shader reads them
    pub params: Vec<(String, Vec<f32>)>,
}

impl FxMaterial {
    /// the same material with some parameters changed: the material buffer re-evaluated from its preshaders
    pub fn with_params(&self, over: &[(String, Vec<f32>)]) -> FxMaterial {
        let mut m = self.clone();
        for (n, v) in over {
            if v.len() == 1 {
                m.sv.insert(n.clone(), v[0]);
            } else if v.len() == 4 {
                m.vv.insert(n.clone(), [v[0], v[1], v[2], v[3]]);
            }
            if let Some(p) = m.params.iter_mut().find(|p| &p.0 == n) {
                p.1 = v.clone();
            }
        }
        let sizes = m.sizes.clone();
        let tex_size = |i: i32| sizes.get(&i).copied().unwrap_or([0.0; 3]);
        let mut notes = Vec::new();
        if let Ok(buf) = preshaders(&m.es, &m.sv, &m.vv, &tex_size, &mut notes) {
            if let Some(cb) = m.cbs.get_mut(&m.material_slot) {
                for (k, x) in buf.iter().enumerate().take(cb.len()) {
                    cb[k] = x.to_bits();
                }
            }
        }
        m
    }
}

pub const VIEW_SLOT: u32 = 0;
pub const VF_SLOT: u32 = 2;

fn strip(p: &str) -> String {
    p.rsplit_once('.').map(|x| x.0).unwrap_or(p).to_string()
}

/// parameter overrides up the instance chain: the first that sets a name wins
fn chain_values(mc: &MaterialChain) -> (HashMap<String, f32>, HashMap<String, [f32; 4]>, HashMap<String, String>) {
    let (mut s, mut v, mut t) = (HashMap::new(), HashMap::new(), HashMap::new());
    for (_, p) in &mc.chain {
        for x in p["ScalarParameterValues"].as_array().into_iter().flatten() {
            if let (Some(n), Some(val)) = (x["ParameterInfo"]["Name"].as_str(), x["ParameterValue"].as_f64()) {
                s.entry(n.to_string()).or_insert(val as f32);
            }
        }
        for x in p["VectorParameterValues"].as_array().into_iter().flatten() {
            let c = &x["ParameterValue"];
            if let Some(n) = x["ParameterInfo"]["Name"].as_str() {
                let g = |k: &str| c[k].as_f64().unwrap_or(0.0) as f32;
                v.entry(n.to_string()).or_insert([g("R"), g("G"), g("B"), g("A")]);
            }
        }
        for x in p["TextureParameterValues"].as_array().into_iter().flatten() {
            if let (Some(n), Some(op)) = (x["ParameterInfo"]["Name"].as_str(), x["ParameterValue"]["ObjectPath"].as_str()) {
                t.entry(n.to_string()).or_insert(strip(op));
            }
        }
    }
    (s, v, t)
}

/// evaluate the material uniform buffer's preshaders (UE 5.4 EPreshaderOpcode; AJ uses the stock encoding)
fn preshaders(es: &Value, sv: &HashMap<String, f32>, vv: &HashMap<String, [f32; 4]>, tex_size: &dyn Fn(i32) -> [f32; 3], notes: &mut Vec<String>) -> Result<Vec<f32>> {
    let code = matshader::base64(es["UniformPreshaderData"]["Data"].as_str().unwrap_or(""))?;
    let defaults = matshader::base64(es["DefaultValues"].as_str().unwrap_or(""))?;
    let params: Vec<Vec<f32>> = es["UniformNumericParameters"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            let name = p["ParameterInfo"]["Name"].as_str().unwrap_or("");
            let at = p["DefaultValueOffset"].as_u64().unwrap_or(0) as usize;
            let f = |o: usize| defaults.get(o..o + 4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).unwrap_or(0.0);
            match p["ParameterType"].as_str().unwrap_or("Scalar") {
                "Vector" | "DoubleVector" => vv.get(name).map(|v| v.to_vec()).unwrap_or_else(|| (0..4).map(|k| f(at + 4 * k)).collect()),
                _ => vec![sv.get(name).copied().unwrap_or_else(|| f(at))],
            }
        })
        .collect();
    let rows = es["UniformPreshaderBufferSize"].as_u64().unwrap_or(0) as usize;
    let mut buf = vec![0f32; rows * 4];
    let fields = es["UniformPreshaderFields"].as_array().cloned().unwrap_or_default();
    for prog in es["UniformPreshaders"].as_array().into_iter().flatten() {
        let start = prog["OpcodeOffset"].as_u64().unwrap_or(0) as usize;
        let end = start + prog["OpcodeSize"].as_u64().unwrap_or(0) as usize;
        let r = eval(&code, start, end, &params, tex_size).unwrap_or_else(|e| {
            notes.push(format!("preshader: {e}"));
            vec![0.0]
        });
        let fi = prog["FieldIndex"].as_u64().unwrap_or(0) as usize;
        for k in 0..prog["NumFields"].as_u64().unwrap_or(1) as usize {
            let Some(fld) = fields.get(fi + k) else { continue };
            let n: usize = fld["Type"].as_str().and_then(|t| t.chars().last()).and_then(|c| c.to_digit(10)).unwrap_or(1) as usize;
            let off = fld["BufferOffset"].as_u64().unwrap_or(0) as usize;
            let ci = fld["ComponentIndex"].as_u64().unwrap_or(0) as usize;
            for c in 0..n {
                let v = if r.len() == 1 { r[0] } else { r.get(ci + c).copied().unwrap_or(0.0) };
                if let Some(slot) = buf.get_mut(off + c) {
                    *slot = v;
                }
            }
        }
    }
    Ok(buf)
}

fn eval(code: &[u8], mut at: usize, end: usize, params: &[Vec<f32>], tex_size: &dyn Fn(i32) -> [f32; 3]) -> Result<Vec<f32>> {
    let mut st: Vec<Vec<f32>> = Vec::new();
    let rd = |at: &mut usize, n: usize| -> Result<&[u8]> {
        let b = code.get(*at..*at + n).context("preshader: truncated")?;
        *at += n;
        Ok(b)
    };
    // value type -> (components, bytes per component, is int, is bool)
    let ty = |t: u8| -> Result<(usize, usize, u8)> {
        Ok(match t {
            1..=4 => (t as usize, 4, 0),
            5..=8 => (t as usize - 4, 8, 3),
            9..=12 => (t as usize - 8, 4, 1),
            13..=16 => (t as usize - 12, 1, 2),
            _ => bail!("preshader value type {t}"),
        })
    };
    let pop = |st: &mut Vec<Vec<f32>>| st.pop().context("preshader: stack underflow");
    let bin = |a: Vec<f32>, b: Vec<f32>, f: &dyn Fn(f32, f32) -> f32| -> Vec<f32> {
        let n = a.len().max(b.len());
        let g = |v: &Vec<f32>, i: usize| if v.len() == 1 { v[0] } else { v.get(i).copied().unwrap_or(0.0) };
        (0..n).map(|i| f(g(&a, i), g(&b, i))).collect()
    };
    while at < end {
        let o = rd(&mut at, 1)?[0];
        match o {
            0 => {}
            1 => {
                let t = rd(&mut at, 1)?[0];
                let (n, _, _) = ty(t)?;
                st.push(vec![0.0; n]);
            }
            2 => {
                let t = rd(&mut at, 1)?[0];
                let (n, size, kind) = ty(t)?;
                let mut v = Vec::new();
                for _ in 0..n {
                    let b = rd(&mut at, size)?;
                    v.push(match kind {
                        0 => f32::from_le_bytes(b.try_into().unwrap()),
                        1 => i32::from_le_bytes(b.try_into().unwrap()) as f32,
                        2 => (b[0] != 0) as u8 as f32,
                        _ => f64::from_le_bytes(b.try_into().unwrap()) as f32,
                    });
                }
                st.push(v);
            }
            3 => {
                let i = u16::from_le_bytes(rd(&mut at, 2)?.try_into().unwrap()) as usize;
                st.push(params.get(i).cloned().unwrap_or_else(|| vec![0.0]));
            }
            4..=10 | 18 | 19 | 20 | 50 | 52 | 53 | 54 => {
                let b = pop(&mut st)?;
                let a = pop(&mut st)?;
                let r = match o {
                    4 => bin(a, b, &|x, y| x + y),
                    5 => bin(a, b, &|x, y| x - y),
                    6 => bin(a, b, &|x, y| x * y),
                    7 => bin(a, b, &|x, y| x / y),
                    8 => bin(a, b, &|x, y| x % y),
                    9 => bin(a, b, &|x, y| x.min(y)),
                    10 => bin(a, b, &|x, y| x.max(y)),
                    18 => bin(a, b, &|x, y| x.atan2(y)),
                    19 => vec![a.iter().zip(b.iter().chain(std::iter::repeat(&0.0))).map(|(x, y)| x * y).sum()],
                    20 => {
                        let g = |v: &Vec<f32>, i| v.get(i).copied().unwrap_or(0.0);
                        vec![g(&a, 1) * g(&b, 2) - g(&a, 2) * g(&b, 1), g(&a, 2) * g(&b, 0) - g(&a, 0) * g(&b, 2), g(&a, 0) * g(&b, 1) - g(&a, 1) * g(&b, 0)]
                    }
                    50 => bin(a, b, &|x, y| (x < y) as u8 as f32),
                    52 => bin(a, b, &|x, y| (x > y) as u8 as f32),
                    53 => bin(a, b, &|x, y| (x <= y) as u8 as f32),
                    _ => bin(a, b, &|x, y| (x >= y) as u8 as f32),
                };
                st.push(r);
            }
            11 => {
                let hi = pop(&mut st)?;
                let lo = pop(&mut st)?;
                let x = pop(&mut st)?;
                let r = bin(bin(x, lo, &|a, b| a.max(b)), hi, &|a, b| a.min(b));
                st.push(r);
            }
            12..=17 | 21..=35 | 46 | 55..=57 => {
                let a = pop(&mut st)?;
                let r: Vec<f32> = match o {
                    23 => vec![a.iter().map(|x| x * x).sum::<f32>().sqrt()],
                    24 => {
                        let l = a.iter().map(|x| x * x).sum::<f32>().sqrt();
                        a.iter().map(|x| x / l).collect()
                    }
                    _ => a
                        .iter()
                        .map(|&x| match o {
                            12 => x.sin(),
                            13 => x.cos(),
                            14 => x.tan(),
                            15 => x.asin(),
                            16 => x.acos(),
                            17 => x.atan(),
                            21 => x.sqrt(),
                            22 => 1.0 / x,
                            25 => x.clamp(0.0, 1.0),
                            26 => x.abs(),
                            27 => x.floor(),
                            28 => x.ceil(),
                            29 => x.round(),
                            30 => x.trunc(),
                            31 => x.signum() * (x != 0.0) as u8 as f32,
                            32 => x - x.floor(),
                            33 => x.fract(),
                            34 => x.log2(),
                            35 => x.log10(),
                            46 => -x,
                            55 => x.exp(),
                            56 => x.exp2(),
                            _ => x.ln(),
                        })
                        .collect(),
                };
                st.push(r);
            }
            36 => {
                let n = rd(&mut at, 1)?[0] as usize;
                let idx = rd(&mut at, 4)?.to_vec();
                let a = pop(&mut st)?;
                let r: Vec<f32> = (0..n.min(4)).map(|k| if a.len() == 1 { a[0] } else { a.get(idx[k] as usize).copied().unwrap_or(0.0) }).collect();
                st.push(r);
            }
            37 => {
                let b = pop(&mut st)?;
                let mut a = pop(&mut st)?;
                a.extend(b);
                st.push(a);
            }
            38 | 39 => {
                rd(&mut at, 2 + 4 + 1)?;
                let ti = i32::from_le_bytes(rd(&mut at, 4)?.try_into().unwrap());
                let s = tex_size(ti);
                st.push(if o == 38 { s.to_vec() } else { s.iter().map(|x| if *x > 0.0 { 1.0 / x } else { 0.0 }).collect() });
            }
            47 => {
                let j = i32::from_le_bytes(rd(&mut at, 4)?.try_into().unwrap());
                at = (at as i64 + j as i64) as usize;
            }
            48 => {
                let j = i32::from_le_bytes(rd(&mut at, 4)?.try_into().unwrap());
                let c = pop(&mut st)?;
                if c.first().copied().unwrap_or(0.0) == 0.0 {
                    at = (at as i64 + j as i64) as usize;
                }
            }
            _ => bail!("preshader opcode {o}"),
        }
    }
    st.pop().context("preshader: empty")
}

/// a material parameter collection's default values packed as the shader reads them: scalars in fours, then vectors
fn collection(fm: &Fmcli, state_id: &str, notes: &mut Vec<String>) -> Vec<f32> {
    let idx = fm.cache.join("fx").join("mpc_index.json");
    let mut map: HashMap<String, String> = std::fs::read_to_string(&idx).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    if !map.contains_key(state_id) {
        if let Ok(list) = fm.ls("HeroGame/Content/**/MPC_*.uasset") {
            for p in list {
                let game = format!("/Game{}", p.trim_start_matches("HeroGame/Content").trim_end_matches(".uasset"));
                if map.values().any(|v| v == &game) {
                    continue;
                }
                if let Ok(j) = import::effect_json(fm, &game) {
                    if let Some(id) = std::fs::read_to_string(&j).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).and_then(|v| {
                        v.as_array()?.iter().find_map(|o| o["Properties"]["StateId"].as_str().map(|s| s.to_string()))
                    }) {
                        map.insert(id, game);
                    }
                }
            }
            let _ = std::fs::write(&idx, serde_json::to_string(&map).unwrap_or_default());
        }
    }
    let Some(game) = map.get(state_id) else {
        notes.push(format!("parameter collection {state_id} not found: zeros"));
        return vec![0.0; 4];
    };
    let Some(p) = import::effect_json(fm, game).ok().and_then(|j| std::fs::read_to_string(j).ok()).and_then(|s| serde_json::from_str::<Value>(&s).ok()) else {
        return vec![0.0; 4];
    };
    let p = p.as_array().and_then(|a| a.iter().find(|o| !o["Properties"]["StateId"].is_null())).map(|o| o["Properties"].clone()).unwrap_or_default();
    let mut out: Vec<f32> = p["ScalarParameters"].as_array().into_iter().flatten().map(|x| x["DefaultValue"].as_f64().unwrap_or(0.0) as f32).collect();
    while out.len() % 4 != 0 {
        out.push(0.0);
    }
    for x in p["VectorParameters"].as_array().into_iter().flatten() {
        let v = &x["DefaultValue"];
        for k in ["R", "G", "B", "A"] {
            out.push(v[k].as_f64().unwrap_or(0.0) as f32);
        }
    }
    out
}

fn texture_info(fm: &Fmcli, path: &str) -> (bool, bool, bool, Option<[u32; 2]>) {
    // (srgb, clamp u, clamp v, size)
    let Some(v) = import::effect_json(fm, path).ok().and_then(|j| std::fs::read_to_string(j).ok()).and_then(|s| serde_json::from_str::<Value>(&s).ok()) else {
        return (true, false, false, None);
    };
    let o = v.as_array().and_then(|a| a.iter().find(|o| o["Type"].as_str().is_some_and(|t| t.starts_with("Texture")))).cloned().unwrap_or_default();
    let p = &o["Properties"];
    let clamp = |k: &str| p[k].as_str().is_some_and(|s| s.contains("Clamp"));
    let normal = p["CompressionSettings"].as_str().is_some_and(|s| s.contains("Normal"));
    let srgb = p["SRGB"].as_bool().unwrap_or(!normal);
    let size = o["ImportedSize"].as_object().map(|s| [s["X"].as_u64().unwrap_or(0) as u32, s["Y"].as_u64().unwrap_or(0) as u32]);
    (srgb, clamp("AddressX"), clamp("AddressY"), size)
}

fn load_png(fm: &Fmcli, path: &str) -> Result<Image> {
    let d = import::effect_export(fm, path)?;
    let name = import::slug(path);
    let f = import::find_files(&d, ".png").find(|p| p.file_stem().is_some_and(|s| s.to_string_lossy() == name)).with_context(|| format!("{path}: no png"))?;
    import::read_png(&f)
}

/// which textures each sampler register samples, from the shader's sample instructions
fn sampler_users(sh: &Shader) -> BTreeMap<u32, Vec<u32>> {
    let mut m: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for i in &sh.ins {
        if matches!(i.op, op::SAMPLE | op::SAMPLE_L | op::SAMPLE_B | op::SAMPLE_D | op::SAMPLE_C | op::SAMPLE_C_LZ) && i.ops.len() >= 4 {
            m.entry(i.ops[3].reg()).or_default().push(i.ops[2].reg());
        }
    }
    m
}

/// UE semantic -> what our vertex shader writes for it (an expression over the VS locals), or None if unknown
fn semantic_value(name: &str, index: u32) -> Option<&'static str> {
    Some(match (name, index) {
        ("TEXCOORD", 10) => "vec4<f32>(tx, 0.0)",
        ("TEXCOORD", 11) => "vec4<f32>(nw, 1.0)",
        ("TEXCOORD", 0..=6) => "vec4<f32>(uv, uv)",
        ("TEXCOORD", 7) => "vec4<f32>(0.0, 0.0, 0.0, 1.0)", // vertex fog: no inscatter, full transmittance
        ("TEXCOORD", 8) => "vec4<f32>(1.0)",
        ("TEXCOORD", 9) => "vec4<f32>(tw, 0.0)", // PixelPositionExcludingWPO (translated world)
        ("COLOR", 0) => "vec4<f32>(1.0)",
        ("COLOR", 1) => "inst_color",
        ("COLOR", 2) => "inst_dyn0",
        ("COLOR", 3..=5) => "vec4<f32>(0.0)",
        ("PARTICLE_POSITION", 0) => "vec4<f32>(tp, 0.0)",
        ("PARTICLE_VELOCITY", 0) => "vec4<f32>(0.0)",
        ("PRIMITIVE_ID", 0) => "vec4<f32>(0.0)",
        ("PARTICLE_SIZE", 0) => "vec4<f32>(psize, 0.0, 0.0)",
        _ => return None,
    })
}

/// the vertex shader feeding the pixel shader's input registers
fn vertex_shader(sh: &Shader, t: &Translated, notes: &mut Vec<String>) -> String {
    let mut w = String::new();
    w += "struct VSU { raster: mat4x4<f32>, ue_clip: mat4x4<f32>, pvt: vec4<f32> };\n@group(1) @binding(0) var<uniform> vsu: VSU;\n\n";
    w += "struct VsOut {\n    @builtin(position) clip: vec4<f32>,\n";
    for (r, flat) in &t.inputs {
        writeln!(w, "    @location({r}){} o{r}: vec4<f32>,", if *flat { " @interpolate(flat)" } else { "" }).unwrap();
    }
    w += "    @location(15) ue_zw: vec4<f32>,\n};\n\n";
    w += "@vertex fn vs_main(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>, @location(2) uv: vec2<f32>,\n";
    w += "    @location(3) m0: vec4<f32>, @location(4) m1: vec4<f32>, @location(5) m2: vec4<f32>, @location(6) m3: vec4<f32>,\n";
    w += "    @location(7) inst_color: vec4<f32>, @location(8) inst_dyn0: vec4<f32>) -> VsOut {\n";
    w += "    let m = mat4x4<f32>(m0, m1, m2, m3);\n    let wp = (m * vec4<f32>(p, 1.0)).xyz;\n";
    w += "    let nw = normalize((m * vec4<f32>(n, 0.0)).xyz);\n";
    w += "    var tx = cross(nw, vec3<f32>(0.0, 0.0, 1.0)); if (length(tx) < 0.01) { tx = vec3<f32>(1.0, 0.0, 0.0); } tx = normalize(tx);\n";
    w += "    let tw = wp + vsu.pvt.xyz;\n    let tp = m3.xyz + vsu.pvt.xyz;\n    let psize = vec2<f32>(length(m0.xyz), length(m2.xyz));\n";
    w += "    var o: VsOut;\n    o.clip = vsu.raster * vec4<f32>(wp, 1.0);\n";
    w += "    let ue = vsu.ue_clip * vec4<f32>(tw, 1.0);\n    o.ue_zw = vec4<f32>(ue.z, ue.w, 0.0, 0.0);\n";
    for r in t.inputs.keys() {
        let mut comps = ["0.0".to_string(), "0.0".to_string(), "0.0".to_string(), "0.0".to_string()];
        for e in sh.inputs.iter().filter(|e| e.register == *r) {
            let v = match semantic_value(&e.name, e.index) {
                Some(v) => v.to_string(),
                None => {
                    if e.used != 0 {
                        notes.push(format!("input {}{} not supplied (zero)", e.name, e.index));
                    }
                    "vec4<f32>(0.0)".into()
                }
            };
            let mut k = 0;
            for c in 0..4 {
                if e.mask >> c & 1 != 0 {
                    comps[c] = format!("({v}).{}", ['x', 'y', 'z', 'w'][k]);
                    k += 1;
                }
            }
        }
        writeln!(w, "    o.o{r} = vec4<f32>({});", comps.join(", ")).unwrap();
    }
    w += "    return o;\n}\n";
    w
}

/// load a material for drawing on Niagara mesh particles
pub fn load(fm: &Fmcli, path: &str) -> Result<FxMaterial> {
    let mut notes = Vec::new();
    let mc = matshader::material_chain(fm, path)?;
    let ri = mc
        .resource_index("FNiagaraMeshVertexFactory", "TBasePassPSFNoLightMapPolicy")
        .context("no Niagara mesh base pass pixel shader in the shader map")?;
    let oodle = matshader::oodle_path(fm);
    let (sh, rt): (Shader, ResourceTable) = mc.shader(ri, oodle.as_deref())?;
    let t = wgsl::translate(&sh)?;
    notes.extend(t.notes.iter().cloned());
    let vs = vertex_shader(&sh, &t, &mut notes);
    // validate both now so a bad translation falls back instead of failing in the renderer
    for (src, what) in [(&t.wgsl, "pixel"), (&vs, "vertex")] {
        let m = naga::front::wgsl::parse_str(src).map_err(|e| anyhow::anyhow!("{what} wgsl: {}", e.emit_to_string(src)))?;
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&m)
            .map_err(|e| anyhow::anyhow!("{what} wgsl: {}", e.emit_to_string(src)))?;
    }
    let es = mc.expressions().clone();
    let material_slot = *t.cbs.keys().last().context("no constant buffers")?;
    let props = |k: &str| mc.property("BasePropertyOverrides").and_then(|b| b.get(k).cloned()).filter(|v| !v.is_null()).or_else(|| mc.property(k).cloned());
    let blend = match props("BlendMode").and_then(|v| v.as_str().map(|s| s.to_string())).unwrap_or_default().as_str() {
        "BLEND_Additive" => Blend::Additive,
        "BLEND_Modulate" => Blend::Modulate,
        "BLEND_AlphaComposite" => Blend::AlphaComposite,
        "BLEND_Translucent" => Blend::Translucent,
        b => {
            notes.push(format!("blend mode {b:?} drawn as translucent"));
            Blend::Translucent
        }
    };
    let two_sided = props("TwoSided").and_then(|v| v.as_bool()).unwrap_or(false);

    // textures the material names, in its uniform buffer's resource order (texture, sampler per entry)
    let mut tex_params: Vec<(String, i32, String)> = Vec::new();
    for group in es["UniformTextureParameters"].as_array().into_iter().flatten() {
        for p in group.as_array().into_iter().flatten() {
            tex_params.push((
                p["ParameterInfo"]["Name"].as_str().unwrap_or("None").to_string(),
                p["TextureIndex"].as_i64().unwrap_or(-1) as i32,
                p["SamplerSource"].as_str().unwrap_or("").to_string(),
            ));
        }
    }
    let referenced: Vec<String> = mc
        .chain
        .iter()
        .find_map(|(_, p)| p["ReferencedTextures"].as_array().filter(|a| a.iter().any(|t| t.is_object())).cloned())
        .unwrap_or_default()
        .iter()
        .map(|t| t["ObjectPath"].as_str().map(strip).unwrap_or_default())
        .collect();
    let (_, _, given) = chain_values(&mc);
    let resolve = |name: &str, index: i32| -> String {
        if name == "None" {
            return referenced.iter().find(|t| t.contains("/CA_")).cloned().unwrap_or_default();
        }
        given.get(name).cloned().or_else(|| referenced.get(index.max(0) as usize).cloned().filter(|_| index >= 0)).unwrap_or_default()
    };
    let mut textures = BTreeMap::new();
    let mut tex_source: BTreeMap<u32, (String, bool, bool)> = BTreeMap::new(); // register -> (sampler source, clamp u, clamp v)
    let mut sizes: HashMap<i32, [f32; 3]> = HashMap::new();
    for &(ub, res, reg) in &rt.textures {
        if ub != material_slot || ub == 255 {
            continue;
        }
        let k = (res / 2) as usize;
        let Some((name, index, source)) = tex_params.get(k) else {
            notes.push(format!("t{reg}: material resource {res} has no texture parameter"));
            continue;
        };
        let p = resolve(name, *index);
        let (srgb, cu, cv, size) = if p.is_empty() { (true, false, false, None) } else { texture_info(fm, &p) };
        let image = if p.is_empty() {
            None
        } else {
            match load_png(fm, &p) {
                Ok(i) => Some(i),
                Err(e) => {
                    notes.push(format!("{name}: {e:#}"));
                    None
                }
            }
        };
        if let Some(i) = &image {
            sizes.insert(*index, [i.w as f32, i.h as f32, 1.0]);
        } else if let Some(s) = size {
            sizes.insert(*index, [s[0] as f32, s[1] as f32, 1.0]);
        }
        if image.is_none() {
            notes.push(format!("t{reg} {name}: no texture, reads white"));
        }
        tex_source.insert(reg, (source.clone(), cu, cv));
        textures.insert(reg, TexBind { path: p, image, srgb, fill: [1.0; 4] });
    }
    // engine resources: neutral stand-ins (fog volume clear, scene depth far, the rest zero)
    for (&reg, kind) in &t.resources {
        if textures.contains_key(&reg) {
            continue;
        }
        let fill = match kind {
            ResKind::Tex3d => [0.0, 0.0, 0.0, 1.0],
            _ => [0.0; 4],
        };
        textures.insert(reg, TexBind { path: String::new(), image: None, srgb: false, fill });
    }
    let mut samplers = BTreeMap::new();
    let users = sampler_users(&sh);
    let tex_sampler: BTreeMap<u32, u32> = users.iter().flat_map(|(s, ts)| ts.iter().map(move |t| (*t, *s))).collect();
    let sig = sh.inputs.iter().map(|e| (e.register, e.mask, e.name.clone(), e.index)).collect();
    for &s in &t.samplers {
        let mut st = SamplerState { clamp_u: true, clamp_v: true };
        if let Some(ts) = users.get(&s) {
            if let Some((src, cu, cv)) = ts.iter().find_map(|t| tex_source.get(t)) {
                st = match src.as_str() {
                    "SSM_Clamp_WorldGroupSettings" => SamplerState { clamp_u: true, clamp_v: true },
                    "SSM_Wrap_WorldGroupSettings" => SamplerState { clamp_u: false, clamp_v: false },
                    _ => SamplerState { clamp_u: *cu, clamp_v: *cv },
                };
            }
        }
        samplers.insert(s, st);
    }

    let mut cbs = BTreeMap::new();
    let tex_size = |i: i32| sizes.get(&i).copied().unwrap_or([0.0; 3]);
    let (sv, vv, _) = chain_values(&mc);
    let material = preshaders(&es, &sv, &vv, &tex_size, &mut notes)?;
    let defaults = matshader::base64(es["DefaultValues"].as_str().unwrap_or("")).unwrap_or_default();
    let params: Vec<(String, Vec<f32>)> = es["UniformNumericParameters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let name = p["ParameterInfo"]["Name"].as_str()?.to_string();
            let at = p["DefaultValueOffset"].as_u64().unwrap_or(0) as usize;
            let f = |o: usize| defaults.get(o..o + 4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).unwrap_or(0.0);
            let v = match p["ParameterType"].as_str().unwrap_or("Scalar") {
                "Vector" | "DoubleVector" => vv.get(&name).map(|v| v.to_vec()).unwrap_or_else(|| (0..4).map(|k| f(at + 4 * k)).collect()),
                "Scalar" => vec![sv.get(&name).copied().unwrap_or_else(|| f(at))],
                _ => return None,
            };
            Some((name, v))
        })
        .collect();
    let colls: Vec<String> = es["ParameterCollections"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(|s| s.to_string())).collect();
    for (slot, rows) in &t.cbs {
        let n = *rows as usize * 4;
        let mut v = vec![0u32; n];
        if *slot == material_slot {
            for (k, x) in material.iter().enumerate().take(n) {
                v[k] = x.to_bits();
            }
        }
        cbs.insert(*slot, v);
    }
    for (k, id) in colls.iter().enumerate() {
        let slot = material_slot as i64 - colls.len() as i64 + k as i64;
        if slot <= VF_SLOT as i64 {
            notes.push(format!("parameter collection {id}: no slot"));
            continue;
        }
        let mut vals = collection(fm, id, &mut notes);
        if k + 1 == colls.len() && vals.len() > 4 * 4 {
            // AJ's stage light colour: warm by default; with no stage, white (as the bake tool does)
            for c in 0..4 {
                vals[16 + c] = 1.0;
            }
        }
        if let Some(buf) = cbs.get_mut(&(slot as u32)) {
            for (i, x) in vals.iter().enumerate().take(buf.len()) {
                buf[i] = x.to_bits();
            }
        }
    }
    Ok(FxMaterial {
        path: path.to_string(),
        map_from: mc.chain[mc.map_at].0.clone(),
        t,
        vs,
        blend,
        two_sided,
        cbs,
        textures,
        samplers,
        tex_sampler,
        sig,
        notes,
        es,
        sv,
        vv,
        sizes,
        material_slot,
        params,
    })
}

/// the camera for the View buffer: world -> raster clip (our projection), eye, viewport size
pub struct ViewParams {
    pub raster: Mat4,
    pub size: [f32; 2],
    pub time: f32,
}

const NEAR: f32 = 10.0;

/// UE-convention matrices from our camera. Returns (View cb rows, UE TranslatedWorldToClip as a glam matrix, eye).
/// UE stores matrices for row vectors (v * M): cb row i is our column i.
pub fn view_buffer(v: &ViewParams, rows: usize) -> (Vec<u32>, Mat4, Vec3) {
    let p = v.raster;
    let row = |i: usize| Vec4::new(p.x_axis[i], p.y_axis[i], p.z_axis[i], p.w_axis[i]);
    let (r0, r1, r3) = (row(0), row(1), row(3));
    // the eye is where clip x, y and w are all zero
    let a = glam::Mat3::from_cols(r0.truncate(), r1.truncate(), r3.truncate()).transpose();
    let eye = -(a.inverse() * Vec3::new(r0.w, r1.w, r3.w));
    let fwd = r3.truncate();
    let (fx, fy) = (r0.truncate().length(), r1.truncate().length());
    let right = r0.truncate() / fx;
    let up = r1.truncate() / fy;
    let c = eye;
    // translated world = world - eye (PreViewTranslation = -eye)
    let tw_to_view = Mat4::from_cols(
        Vec4::new(right.x, up.x, fwd.x, 0.0),
        Vec4::new(right.y, up.y, fwd.y, 0.0),
        Vec4::new(right.z, up.z, fwd.z, 0.0),
        Vec4::W,
    );
    // view -> clip: x*fx, y*fy, z = NEAR (reversed infinite), w = view z
    let view_to_clip = Mat4::from_cols(Vec4::new(fx, 0.0, 0.0, 0.0), Vec4::new(0.0, fy, 0.0, 0.0), Vec4::new(0.0, 0.0, 0.0, 1.0), Vec4::new(0.0, 0.0, NEAR, 0.0));
    let tw_to_clip = view_to_clip * tw_to_view;
    let rel_to_clip = tw_to_clip * Mat4::from_translation(-c);
    let (w, h) = (v.size[0].max(1.0), v.size[1].max(1.0));
    // SV_Position (pixels, device z) -> clip
    let sv_to_clip = Mat4::from_cols(Vec4::new(2.0 / w, 0.0, 0.0, 0.0), Vec4::new(0.0, -2.0 / h, 0.0, 0.0), Vec4::Z, Vec4::new(-1.0, 1.0, 0.0, 1.0));
    // (screen.xy * depth, depth, 1) -> clip
    let screen_to_clip = Mat4::from_cols(Vec4::X, Vec4::Y, Vec4::new(0.0, 0.0, 0.0, 1.0), Vec4::new(0.0, 0.0, NEAR, 0.0));
    let clip_to_tw = tw_to_clip.inverse();
    let mut b = vec![0f32; rows * 4];
    let put_m = |b: &mut Vec<f32>, r: usize, m: Mat4| {
        for (i, col) in [m.x_axis, m.y_axis, m.z_axis, m.w_axis].iter().enumerate() {
            if (r + i) * 4 + 4 <= b.len() {
                b[(r + i) * 4..(r + i) * 4 + 4].copy_from_slice(&col.to_array());
            }
        }
    };
    put_m(&mut b, 0, tw_to_clip);
    put_m(&mut b, 4, rel_to_clip);
    put_m(&mut b, 8, rel_to_clip.inverse());
    put_m(&mut b, 12, tw_to_view);
    put_m(&mut b, 16, tw_to_view.inverse());
    put_m(&mut b, 20, tw_to_view);
    put_m(&mut b, 24, tw_to_view.inverse());
    put_m(&mut b, 28, view_to_clip);
    put_m(&mut b, 32, view_to_clip);
    put_m(&mut b, 36, view_to_clip.inverse());
    put_m(&mut b, 40, clip_to_tw);
    put_m(&mut b, 44, clip_to_tw * sv_to_clip);
    put_m(&mut b, 48, Mat4::from_translation(c) * clip_to_tw * screen_to_clip);
    put_m(&mut b, 52, clip_to_tw * screen_to_clip);
    let put = |b: &mut Vec<f32>, r: usize, x: [f32; 4]| {
        if r * 4 + 4 <= b.len() {
            b[r * 4..r * 4 + 4].copy_from_slice(&x);
        }
    };
    put(&mut b, 60, [c.x, c.y, c.z, 0.0]); // ViewOriginHigh
    put(&mut b, 61, [fwd.x, fwd.y, fwd.z, 0.0]);
    put(&mut b, 62, [up.x, up.y, up.z, 0.0]);
    put(&mut b, 63, [right.x, right.y, right.z, 0.0]);
    put(&mut b, 66, [0.0, 0.0, 1.0 / NEAR, 0.0]); // InvDeviceZToWorldZTransform: depth = 1 / (z / NEAR)
    put(&mut b, 67, [0.5, -0.5, 0.5, 0.5]); // ScreenPositionScaleBias
    put(&mut b, 110, [c.x, c.y, c.z, 0.0]); // RelativeWorldCameraOriginTO
    put(&mut b, 111, [c.x, c.y, c.z, 0.0]); // RelativeWorldViewOriginTO
    put(&mut b, 112, [-c.x, -c.y, -c.z, 0.0]); // RelativePreViewTranslationTO
    put(&mut b, 135, [0.0; 4]); // ViewRectMin
    put(&mut b, 136, [w, h, 1.0 / w, 1.0 / h]);
    put(&mut b, 139, [w, h, 1.0 / w, 1.0 / h]);
    put(&mut b, 143, [f32::from_bits(1), 1.0, 1.0, 1.0]); // NumSceneColorMSAASamples (int), thickness, PreExposure, 1/PreExposure
    put(&mut b, 146, [0.0, 0.0, 0.0, 1.0]); // NormalOverrideParameter
    // AJ's View has 3 more floats from row 148 on than stock 5.4: CullingSign at [149].w, NearPlane [150].x,
    // GameTime [150].y, RealTime [150].z, DeltaTime [150].w, MaterialTextureMipBias [151].x, DerivativeMultiply [151].y
    put(&mut b, 149, [0.0, 0.0, 0.0, 1.0]);
    put(&mut b, 150, [NEAR, v.time, v.time, 1.0 / 60.0]);
    put(&mut b, 151, [0.0, 1.0, 0.0, 0.0]);
    let bits: Vec<u32> = b.iter().map(|x| x.to_bits()).collect();
    let mut bits = bits;
    if bits.len() > 143 * 4 {
        bits[143 * 4] = 1; // NumSceneColorMSAASamples is an int
    }
    (bits, tw_to_clip, eye)
}

/// NiagaraMeshVF rows: [25].z the dynamic-parameter valid mask
pub fn vf_buffer(rows: usize, dyn_mask: u32) -> Vec<u32> {
    let mut b = vec![0u32; rows * 4];
    if b.len() > 25 * 4 + 2 {
        b[25 * 4 + 2] = dyn_mask;
    }
    b
}

pub fn summary(m: &FxMaterial) -> String {
    format!(
        "{}: shader from {}, {:?}{}, {} textures, {} notes",
        import::slug(&m.path),
        import::slug(&m.map_from),
        m.blend,
        if m.two_sided { ", two-sided" } else { "" },
        m.textures.values().filter(|t| t.image.is_some()).count(),
        m.notes.len()
    )
}

