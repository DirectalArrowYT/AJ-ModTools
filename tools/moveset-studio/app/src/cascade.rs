//! Cascade systems (legacy `ParticleSystem`, the game's `P_ef_*`): read from fmcli json and simulated on the CPU as
//! UE 5.4's `FParticleEmitterInstance` / `FParticleMeshEmitterInstance` tick them (time setup, loops and delay, kill,
//! reset, module update, spawn by rate and bursts, integrate), with the modules' own Spawn/Update code ported. Values
//! come from the cooked distributions (`FRawDistribution` lookup tables, else the distribution objects).
//!
//! Drawn per notify like the Niagara runs (fx.rs): stepped at 1/60 s from the notify's start and kept per frame.
//! Sprites are camera-facing quads (render.rs `Sprite`), mesh emitters go through the mesh particle path.
//! Ours, not the game's: the random streams (UE seeds them per run), GPU emitters run on the CPU, and what each
//! emitter's notes list as not simulated.

use crate::fx::{self, Attach, FxAssets, FPS};
use crate::import::{self, Fmcli};
use crate::render::{self, Facing, FxDraw, FxInstance, Sprite};
use anyhow::{bail, Context, Result};
use glam::{Mat4, Quat, Vec3, Vec4};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// longest run kept per notify (as fx.rs)
const MAX_FRAMES: usize = 600;
/// FXConsoleVariables::MaxCPUParticlesPerEmitter
const MAX_PARTICLES: usize = 1000;

/// UE's FRandomStream (same generator; the seed is ours)
#[derive(Clone)]
struct Rng(u32);

impl Rng {
    fn frand(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(196314165).wrapping_add(907633515);
        f32::from_bits(0x3F80_0000 | (self.0 >> 9)) - 1.0
    }
    fn helper(&mut self, a: i32) -> i32 {
        if a > 0 {
            ((self.frand() * a as f32) as i32).min(a - 1)
        } else {
            0
        }
    }
}

/// one key of an FInterpCurve (float, vector, or two vectors for the uniform curves)
#[derive(Clone, Debug)]
struct Key {
    t: f32,
    out: [f32; 6],
    arrive: [f32; 6],
    leave: [f32; 6],
    /// 0 linear, 1 constant, 2 cubic
    mode: u8,
}

/// a raw distribution: the cooked lookup table when there is one, else the distribution object
#[derive(Clone, Debug, Default)]
enum Dist {
    #[default]
    Zero,
    /// FDistributionLookupTable; op: 1 none, 2 random, 3 extreme
    Table { scale: f32, bias: f32, op: u8, count: usize, stride: usize, sub: usize, lock: u8, values: Vec<f32> },
    Const([f32; 3]),
    Uniform { min: [f32; 3], max: [f32; 3], lock: u8 },
    /// ConstantCurve; uniform curves hold max in out[0..3] and min in out[3..6]
    Curve { keys: Vec<Key>, uniform: bool },
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// random numbers per axis with UE's locked-axis flags (EDVLF_XY, XZ, YZ, XYZ)
fn rands(rng: &mut Rng, lock: u8) -> [f32; 3] {
    let mut r = [rng.frand(), rng.frand(), rng.frand()];
    match lock {
        1 => r[1] = r[0],
        2 => r[2] = r[0],
        3 => r[2] = r[1],
        4 => {
            r[1] = r[0];
            r[2] = r[0]
        }
        _ => {}
    }
    r
}

impl Dist {
    /// GetValue at time t; `n` components (1 float, 3 vector)
    fn get(&self, t: f32, rng: &mut Rng, n: usize) -> [f32; 3] {
        let mut o = [0.0; 3];
        match self {
            Dist::Zero => {}
            Dist::Const(c) => o = *c,
            Dist::Uniform { min, max, lock } => {
                let r = if n == 1 { [rng.frand(); 3] } else { rands(rng, *lock) };
                for k in 0..n {
                    o[k] = lerp(min[k], max[k], r[k]);
                }
            }
            Dist::Table { scale, bias, op, count, stride, sub, lock, values } => {
                let tt = ((t - bias) * scale).max(0.0);
                let a = tt.fract();
                let i = tt as usize;
                let (c, s) = ((*count).max(1), (*stride).max(1));
                let (i1, i2) = (i.min(c - 1) * s, (i + 1).min(c - 1) * s);
                let e = |k: usize| lerp(values.get(i1 + k).copied().unwrap_or(0.0), values.get(i2 + k).copied().unwrap_or(0.0), a);
                match op {
                    2 => {
                        let r = if n == 1 { [rng.frand(); 3] } else { rands(rng, *lock) };
                        for k in 0..n {
                            o[k] = lerp(e(k), e(sub + k), r[k]);
                        }
                    }
                    3 => {
                        let off = if rng.frand() > 0.5 { *sub } else { 0 };
                        for (k, x) in o.iter_mut().enumerate().take(n) {
                            *x = e(off + k);
                        }
                    }
                    _ => {
                        for (k, x) in o.iter_mut().enumerate().take(n) {
                            *x = e(k);
                        }
                    }
                }
            }
            Dist::Curve { keys, uniform } => {
                let v = eval_curve(keys, t);
                if *uniform {
                    let r = if n == 1 { [rng.frand(); 3] } else { rands(rng, 0) };
                    for k in 0..n {
                        o[k] = lerp(v[3 + k], v[k], r[k]);
                    }
                } else {
                    o.copy_from_slice(&v[..3]);
                }
            }
        }
        o
    }

    fn f(&self, t: f32, rng: &mut Rng) -> f32 {
        self.get(t, rng, 1)[0]
    }

    fn v(&self, t: f32, rng: &mut Rng) -> Vec3 {
        Vec3::from(self.get(t, rng, 3))
    }

    /// any non-zero value the distribution can give (UE's GetRange min/max test)
    fn nonzero(&self) -> bool {
        match self {
            Dist::Zero => false,
            Dist::Const(c) => c.iter().any(|x| *x != 0.0),
            Dist::Uniform { min, max, .. } => min.iter().chain(max).any(|x| *x != 0.0),
            Dist::Table { values, .. } => values.iter().any(|x| *x != 0.0),
            Dist::Curve { keys, .. } => keys.iter().any(|k| k.out.iter().any(|x| *x != 0.0)),
        }
    }
}

/// FInterpCurve::Eval (clamped at the ends; looping curves are not looped)
fn eval_curve(keys: &[Key], t: f32) -> [f32; 6] {
    let Some(first) = keys.first() else { return [0.0; 6] };
    if keys.len() == 1 || t <= first.t {
        return first.out;
    }
    let last = keys.last().unwrap();
    if t >= last.t {
        return last.out;
    }
    let i = keys.windows(2).position(|w| t < w[1].t).unwrap_or(0);
    let (p0, p1) = (&keys[i], &keys[i + 1]);
    let diff = p1.t - p0.t;
    let mut o = [0.0; 6];
    if diff <= 0.0 || p0.mode == 1 {
        return p0.out;
    }
    let a = (t - p0.t) / diff;
    for k in 0..6 {
        o[k] = if p0.mode == 0 {
            lerp(p0.out[k], p1.out[k], a)
        } else {
            let (a2, a3) = (a * a, a * a * a);
            (2.0 * a3 - 3.0 * a2 + 1.0) * p0.out[k] + (a3 - 2.0 * a2 + a) * p0.leave[k] * diff + (a3 - a2) * p1.arrive[k] * diff + (-2.0 * a3 + 3.0 * a2) * p1.out[k]
        };
    }
    o
}

fn num(v: &Value) -> f32 {
    v.as_f64().unwrap_or(0.0) as f32
}

/// a json value as up to 6 floats: a number, {X,Y,Z}, or {v1:{..}, v2:{..}} (FTwoVectors)
fn floats(v: &Value) -> [f32; 6] {
    let mut o = [0.0; 6];
    if let Some(x) = v.as_f64() {
        o[0] = x as f32;
    } else if v.get("v1").is_some() {
        for (k, c) in ["X", "Y", "Z"].iter().enumerate() {
            o[k] = num(&v["v1"][c]);
            o[3 + k] = num(&v["v2"][c]);
        }
    } else if v.get("X").is_some() {
        for (k, c) in ["X", "Y", "Z"].iter().enumerate() {
            o[k] = num(&v[c]);
        }
    }
    o
}

fn v3(v: &Value, d: f32) -> [f32; 3] {
    let g = |k: &str| v[k].as_f64().map(|x| x as f32).unwrap_or(d);
    [g("X"), g("Y"), g("Z")]
}

fn lock_flag(s: &str) -> u8 {
    match s {
        "EDVLF_XY" => 1,
        "EDVLF_XZ" => 2,
        "EDVLF_YZ" => 3,
        "EDVLF_XYZ" => 4,
        _ => 0,
    }
}

/// the export an in-package object path points at (`/Game/.../P_x.12` -> export 12)
fn export<'a>(ex: &'a [Value], path: &Value) -> Option<&'a Value> {
    let p = path["ObjectPath"].as_str()?;
    ex.get(p.rsplit_once('.')?.1.parse::<usize>().ok()?)
}

/// a property holding a raw distribution (`{Table:{..}, Distribution:{ObjectPath}}`)
fn dist(ex: &[Value], v: &Value, notes: &mut Vec<String>) -> Dist {
    let t = &v["Table"];
    if let Some(vals) = t["Values"].as_array().filter(|a| !a.is_empty()) {
        return Dist::Table {
            scale: num(&t["TimeScale"]),
            bias: num(&t["TimeBias"]),
            op: t["Op"].as_u64().unwrap_or(1) as u8,
            count: t["EntryCount"].as_u64().unwrap_or(1) as usize,
            stride: t["EntryStride"].as_u64().unwrap_or(1) as usize,
            sub: t["SubEntryStride"].as_u64().unwrap_or(0) as usize,
            lock: t["LockFlag"].as_u64().unwrap_or(0) as u8,
            values: vals.iter().map(num).collect(),
        };
    }
    let Some(o) = export(ex, &v["Distribution"]) else { return Dist::Zero };
    let ty = o["Type"].as_str().unwrap_or("");
    let p = &o["Properties"];
    match ty {
        "DistributionFloatConstant" | "DistributionFloatParticleParameter" | "DistributionFloatParameterBase" => Dist::Const([num(&p["Constant"]), 0.0, 0.0]),
        "DistributionVectorConstant" | "DistributionVectorParticleParameter" | "DistributionVectorParameterBase" => Dist::Const(v3(&p["Constant"], 0.0)),
        "DistributionFloatUniform" => Dist::Uniform { min: [num(&p["Min"]), 0.0, 0.0], max: [num(&p["Max"]), 0.0, 0.0], lock: 0 },
        "DistributionVectorUniform" => Dist::Uniform {
            min: v3(&p["Min"], 0.0),
            max: v3(&p["Max"], 0.0),
            lock: if p["bLockAxes"].as_bool().unwrap_or(false) { lock_flag(p["LockedAxes"].as_str().unwrap_or("")) } else { 0 },
        },
        "DistributionFloatConstantCurve" | "DistributionVectorConstantCurve" | "DistributionFloatUniformCurve" | "DistributionVectorUniformCurve" => {
            let keys = p["ConstantCurve"]["Points"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|k| {
                    let mut out = floats(&k["OutVal"]);
                    let (mut arrive, mut leave) = (floats(&k["ArriveTangent"]), floats(&k["LeaveTangent"]));
                    // FVector2D out (float uniform curve): X min, Y max -> max first, min second as the vector form
                    if ty == "DistributionFloatUniformCurve" {
                        let f = |a: &Value| [num(&a["Y"]), 0.0, 0.0, num(&a["X"]), 0.0, 0.0];
                        out = f(&k["OutVal"]);
                        arrive = f(&k["ArriveTangent"]);
                        leave = f(&k["LeaveTangent"]);
                    }
                    let mode = match k["InterpMode"].as_str().unwrap_or("CIM_Linear") {
                        "CIM_Linear" => 0,
                        "CIM_Constant" => 1,
                        _ => 2,
                    };
                    Key { t: num(&k["InVal"]), out, arrive, leave, mode }
                })
                .collect();
            Dist::Curve { keys, uniform: ty.contains("Uniform") }
        }
        other => {
            notes.push(format!("{other}: read as 0"));
            Dist::Zero
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    Square,
    Rectangle,
    Velocity,
    FacingCameraPosition,
    /// PSA_TypeSpecific, PSA_AwayFromCenter, ...: drawn camera-facing
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SubUv {
    None,
    Linear,
    LinearBlend,
    Random,
    RandomBlend,
}

/// what an emitter draws as
#[derive(Clone, Debug)]
pub enum Kind {
    Sprite,
    Mesh { mesh: String, override_material: bool, rpy: Dist_ },
    /// beams, ribbons, trails: simulated nowhere yet
    NotDrawn(String),
}

/// a distribution kept opaque outside this module
#[derive(Clone, Debug, Default)]
pub struct Dist_(Dist);

#[derive(Clone, Debug)]
enum Module {
    Lifetime(Dist),
    Size(Dist),
    SizeMultiplyLife { d: Dist, axes: [bool; 3] },
    SizeScale { d: Dist, axes: [bool; 3] },
    Velocity { d: Dist, radial: Dist, world: bool, owner_scale: bool },
    VelocityOverLife { d: Dist, absolute: bool, world: bool },
    InitialColor { c: Dist, a: Dist },
    ColorOverLife { c: Dist, a: Dist },
    ColorScaleOverLife { c: Dist, a: Dist, emitter_time: bool },
    Rotation(Dist),
    RotationRate(Dist),
    RotationOverLife { d: Dist, scale: bool },
    RotationRateMultiplyLife(Dist),
    SubUv(Dist),
    Drag(Dist),
    Accel { d: Dist, world: bool, owner_scale: bool },
    AccelConst { a: Vec3, world: bool },
    AccelOverLife { d: Dist, world: bool },
    Location(Dist),
    Sphere { start: Dist, radius: Dist, axes: [[bool; 2]; 3], surface: bool, velocity: bool, vscale: Dist },
    Cylinder { start: Dist, radius: Dist, height: Dist, axis: usize, axes: [[bool; 2]; 3], surface: bool, velocity: bool, radial: bool, vscale: Dist },
    MeshRotation(Dist),
    MeshRotationRate(Dist),
    MeshRotationRateMultiplyLife(Dist),
    /// up to 4 params: (value, emitter time, spawn time only, method: 0 user set, 1 auto, 2-5 velocity x/y/z/mag, scale by value)
    Dynamic(Vec<(Dist, bool, bool, u8, bool)>),
}

#[derive(Clone, Debug)]
pub struct Emitter {
    pub name: String,
    pub kind: Kind,
    /// TypeDataGpu: the game runs it on the GPU (same module data); here on the CPU
    pub gpu: bool,
    pub enabled: bool,
    pub material: String,
    pub cutout: String,
    pub local: bool,
    pub align: Align,
    /// ParticleModuleOrientationAxisLock (EPAL_*: 0 none, 1-3 X/Y/Z, 4-6 negative, 7-9 rotate X/Y/Z)
    pub axis_lock: u8,
    /// Required SortMode: how its particles are ordered when drawn
    pub sort: render::SortMode,
    pub sub_h: u32,
    pub sub_v: u32,
    pub interp: SubUv,
    random_image_time: f32,
    random_image_changes: bool,
    legacy_time: bool,
    legacy_spawn: bool,
    duration: f32,
    duration_low: f32,
    duration_range: bool,
    delay: f32,
    delay_low: f32,
    delay_range: bool,
    delay_first_only: bool,
    pub loops: u32,
    origin: Vec3,
    rotation: Quat,
    rate: Dist,
    rate_scale: Dist,
    bursts: Vec<(i32, i32, f32)>,
    burst_scale: Dist,
    modules: Vec<Module>,
    mesh_rot_active: bool,
    pub has_dynamic: bool,
    /// module class names, with whether they are simulated
    pub module_list: Vec<(String, bool)>,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct System {
    pub path: String,
    pub emitters: Vec<Emitter>,
    pub delay: f32,
    pub notes: Vec<String>,
}

impl Dist {
    /// every rgb triple the distribution holds, through `f` (a curve's tangents follow their key's change)
    fn map_rgb(&mut self, f: &dyn Fn([f32; 3]) -> [f32; 3]) {
        match self {
            Dist::Zero => {}
            Dist::Const(c) => *c = f(*c),
            Dist::Uniform { min, max, .. } => {
                *min = f(*min);
                *max = f(*max);
            }
            Dist::Table { op, stride, sub, values, .. } => {
                let s = (*stride).max(1);
                let offs: Vec<usize> = if *op == 2 || *op == 3 { vec![0, *sub] } else { vec![0] };
                for e in values.chunks_mut(s) {
                    for &o in &offs {
                        if e.len() >= o + 3 {
                            let c = f([e[o], e[o + 1], e[o + 2]]);
                            e[o..o + 3].copy_from_slice(&c);
                        }
                    }
                }
            }
            Dist::Curve { keys, uniform } => {
                let halves: &[usize] = if *uniform { &[0, 3] } else { &[0] };
                for k in keys.iter_mut() {
                    for &h in halves {
                        let out = [k.out[h], k.out[h + 1], k.out[h + 2]];
                        let new = f(out);
                        for tan in [&mut k.arrive, &mut k.leave] {
                            let t = [tan[h], tan[h + 1], tan[h + 2]];
                            let moved = f([out[0] + t[0], out[1] + t[1], out[2] + t[2]]);
                            for i in 0..3 {
                                tan[h + i] = moved[i] - new[i];
                            }
                        }
                        k.out[h..h + 3].copy_from_slice(&new);
                    }
                }
            }
        }
    }
}

impl System {
    /// the colour modules' (initial colour, colour over life) distributions; colour scales are left alone
    fn color_dists(&mut self) -> Vec<&mut Dist> {
        let mut v = Vec::new();
        for e in self.emitters.iter_mut() {
            for m in e.modules.iter_mut() {
                if let Module::InitialColor { c, .. } | Module::ColorOverLife { c, .. } = m {
                    v.push(c);
                }
            }
        }
        v
    }

    /// every colour the colour modules hold, as rgba (a = 1) samples, for fxedit::curve_main
    pub fn color_samples(&self) -> Vec<f32> {
        let mut s = self.clone();
        let out = std::cell::RefCell::new(Vec::new());
        for d in s.color_dists() {
            d.map_rgb(&|c| {
                out.borrow_mut().extend_from_slice(&[c[0], c[1], c[2], 1.0]);
                c
            });
        }
        out.into_inner()
    }

    /// a copy with every colour module's colours through fxedit::recolor (`v`: hue, sat, val, r, g, b)
    pub fn tinted(&self, v: &[f32]) -> System {
        let mut s = self.clone();
        for d in s.color_dists() {
            d.map_rgb(&|c| crate::fxedit::recolor(c, v));
        }
        s
    }
}

/// a json export list that holds a Cascade system
pub fn is_cascade(json: &Path) -> bool {
    std::fs::read_to_string(json).is_ok_and(|s| s.contains("\"Type\": \"ParticleSystem\"") || s.contains("\"Type\":\"ParticleSystem\""))
}

fn strip(p: &str) -> String {
    p.rsplit_once('.').map(|x| x.0).unwrap_or(p).to_string()
}

fn axes(p: &Value) -> [[bool; 2]; 3] {
    let b = |k: &str| p[k].as_bool().unwrap_or(true);
    [[b("Positive_X"), b("Negative_X")], [b("Positive_Y"), b("Negative_Y")], [b("Positive_Z"), b("Negative_Z")]]
}

pub fn load(json: &Path, game_path: &str) -> Result<System> {
    // the first copy only (fmcli writes every pak's copy into one file)
    let all = crate::data::load_json_any(json)?;
    let ex: Vec<Value> = all.into_iter().next().and_then(|v| v.as_array().cloned()).context("no export list")?;
    let Some(ps) = ex.iter().find(|o| o["Type"] == "ParticleSystem") else { bail!("{game_path}: not a Cascade ParticleSystem") };
    let pp = &ps["Properties"];
    let mut sys = System { path: game_path.to_string(), emitters: Vec::new(), delay: num(&pp["Delay"]), notes: Vec::new() };
    if pp["bUseDelayRange"].as_bool().unwrap_or(false) {
        sys.notes.push("system delay range: the upper delay is used".into());
    }
    for er in pp["Emitters"].as_array().into_iter().flatten() {
        let Some(eo) = export(&ex, er) else { continue };
        let ep = &eo["Properties"];
        let name = ep["EmitterName"].as_str().unwrap_or("Particle Emitter").to_string();
        let Some(lod) = ep["LODLevels"].as_array().and_then(|a| a.first()).and_then(|l| export(&ex, l)) else {
            sys.notes.push(format!("{name}: no LOD level"));
            continue;
        };
        let lp = &lod["Properties"];
        let mut notes = Vec::new();
        let req = export(&ex, &lp["RequiredModule"]).map(|o| o["Properties"].clone()).unwrap_or_default();
        let spawn = export(&ex, &lp["SpawnModule"]).map(|o| o["Properties"].clone()).unwrap_or_default();
        let td = export(&ex, &lp["TypeDataModule"]);
        let td_ty = td.and_then(|o| o["Type"].as_str()).unwrap_or("");
        let mut gpu = false;
        let kind = match td_ty {
            "" => Kind::Sprite,
            "ParticleModuleTypeDataGpu" => {
                gpu = true;
                notes.push("GPU emitter: simulated on the CPU from the same modules (ours)".into());
                Kind::Sprite
            }
            "ParticleModuleTypeDataMesh" => {
                let tp = &td.unwrap()["Properties"];
                if tp["bCameraFacing"].as_bool().unwrap_or(false) {
                    notes.push("camera-facing mesh: drawn without the camera facing".into());
                }
                if tp["AxisLockOption"].as_str().is_some_and(|s| s != "EPAL_NONE") {
                    notes.push("mesh axis lock not applied".into());
                }
                Kind::Mesh {
                    mesh: tp["Mesh"]["ObjectPath"].as_str().map(strip).unwrap_or_default(),
                    override_material: tp["bOverrideMaterial"].as_bool().unwrap_or(false),
                    rpy: Dist_(dist(&ex, &tp["RollPitchYawRange"], &mut notes)),
                }
            }
            other => {
                notes.push(format!("{}: not drawn yet", other.trim_start_matches("ParticleModuleTypeData")));
                Kind::NotDrawn(other.to_string())
            }
        };
        let s = |k: &str| req[k].as_str().unwrap_or("").to_string();
        let f = |k: &str, d: f32| req[k].as_f64().map(|x| x as f32).unwrap_or(d);
        let b = |k: &str, d: bool| req[k].as_bool().unwrap_or(d);
        let align = match s("ScreenAlignment").as_str() {
            "" | "PSA_Square" => Align::Square,
            "PSA_Rectangle" => Align::Rectangle,
            "PSA_Velocity" => Align::Velocity,
            "PSA_FacingCameraPosition" | "PSA_FacingCameraDistanceBlend" => Align::FacingCameraPosition,
            a => {
                notes.push(format!("{a}: drawn camera-facing"));
                Align::Other
            }
        };
        let interp = match s("InterpolationMethod").as_str() {
            "PSUVIM_Linear" => SubUv::Linear,
            "PSUVIM_Linear_Blend" => SubUv::LinearBlend,
            "PSUVIM_Random" => SubUv::Random,
            "PSUVIM_Random_Blend" => SubUv::RandomBlend,
            _ => SubUv::None,
        };
        let er = v3(&req["EmitterRotation"], 0.0);
        let mut e = Emitter {
            name: name.clone(),
            kind,
            gpu,
            enabled: lp["bEnabled"].as_bool().unwrap_or(true),
            material: req["Material"]["ObjectPath"].as_str().map(strip).unwrap_or_default(),
            cutout: req["CutoutTexture"]["ObjectPath"].as_str().map(strip).unwrap_or_default(),
            local: b("bUseLocalSpace", false),
            align,
            axis_lock: 0,
            sort: render::SortMode::parse(&s("SortMode")),
            sub_h: (f("SubImages_Horizontal", 1.0) as u32).max(1),
            sub_v: (f("SubImages_Vertical", 1.0) as u32).max(1),
            interp,
            random_image_time: f("RandomImageTime", 0.0),
            random_image_changes: req["RandomImageChanges"].as_u64().unwrap_or(0) != 0,
            legacy_time: b("bUseLegacyEmitterTime", true),
            legacy_spawn: ep["bUseLegacySpawningBehavior"].as_bool().unwrap_or(false),
            duration: f("EmitterDuration", 1.0),
            duration_low: f("EmitterDurationLow", 0.0),
            duration_range: b("bEmitterDurationUseRange", false),
            delay: f("EmitterDelay", 0.0),
            delay_low: f("EmitterDelayLow", 0.0),
            delay_range: b("bEmitterDelayUseRange", false),
            delay_first_only: b("bDelayFirstLoopOnly", false),
            loops: req["EmitterLoops"].as_u64().unwrap_or(0) as u32,
            origin: Vec3::from(v3(&req["EmitterOrigin"], 0.0)),
            rotation: fx::rotator(er[0], er[1], er[2]),
            rate: dist(&ex, &spawn["Rate"], &mut notes),
            rate_scale: if spawn.get("RateScale").is_some() { dist(&ex, &spawn["RateScale"], &mut notes) } else { Dist::Const([1.0; 3]) },
            bursts: spawn["BurstList"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|x| (x["Count"].as_i64().unwrap_or(0) as i32, x["CountLow"].as_i64().unwrap_or(-1) as i32, num(&x["Time"])))
                .collect(),
            burst_scale: if spawn.get("BurstScale").is_some() { dist(&ex, &spawn["BurstScale"], &mut notes) } else { Dist::Const([1.0; 3]) },
            modules: Vec::new(),
            mesh_rot_active: false,
            has_dynamic: false,
            module_list: Vec::new(),
            notes: Vec::new(),
        };
        if req["EmitterRotation"].is_object() {
            // FRotationTranslationMatrix(EmitterRotation, EmitterOrigin) takes a rotator (pitch, yaw, roll)
            let r = &req["EmitterRotation"];
            e.rotation = fx::rotator(num(&r["Pitch"]), num(&r["Yaw"]), num(&r["Roll"]));
        }
        if e.interp != SubUv::None && (e.sub_h > 1 || e.sub_v > 1) && !matches!(e.kind, Kind::Mesh { .. }) && e.material.is_empty() {
            notes.push("no material".into());
        }
        for mr in lp["Modules"].as_array().into_iter().flatten() {
            let Some(mo) = export(&ex, mr) else { continue };
            let ty = mo["Type"].as_str().unwrap_or("").to_string();
            let p = &mo["Properties"];
            if !p["bEnabled"].as_bool().unwrap_or(true) {
                continue;
            }
            let d = |k: &str, notes: &mut Vec<String>| dist(&ex, &p[k], notes);
            let pb = |k: &str, def: bool| p[k].as_bool().unwrap_or(def);
            let short = ty.trim_start_matches("ParticleModule").to_string();
            let m = match short.trim_end_matches("_Seeded") {
                "Lifetime" => Some(Module::Lifetime(d("Lifetime", &mut notes))),
                "Size" => Some(Module::Size(d("StartSize", &mut notes))),
                "SizeMultiplyLife" => Some(Module::SizeMultiplyLife { d: d("LifeMultiplier", &mut notes), axes: [pb("MultiplyX", true), pb("MultiplyY", true), pb("MultiplyZ", true)] }),
                "SizeScale" => Some(Module::SizeScale { d: d("SizeScale", &mut notes), axes: [pb("EnableX", true), pb("EnableY", true), pb("EnableZ", true)] }),
                "Velocity" => Some(Module::Velocity { d: d("StartVelocity", &mut notes), radial: d("StartVelocityRadial", &mut notes), world: pb("bInWorldSpace", false), owner_scale: pb("bApplyOwnerScale", false) }),
                "VelocityOverLifetime" => Some(Module::VelocityOverLife { d: d("VelOverLife", &mut notes), absolute: pb("Absolute", false), world: pb("bInWorldSpace", false) }),
                "Color" => Some(Module::InitialColor { c: d("StartColor", &mut notes), a: if p.get("StartAlpha").is_some() { d("StartAlpha", &mut notes) } else { Dist::Const([1.0; 3]) } }),
                "ColorOverLife" => Some(Module::ColorOverLife { c: d("ColorOverLife", &mut notes), a: if p.get("AlphaOverLife").is_some() { d("AlphaOverLife", &mut notes) } else { Dist::Const([1.0; 3]) } }),
                "ColorScaleOverLife" => Some(Module::ColorScaleOverLife {
                    c: if p.get("ColorScaleOverLife").is_some() { d("ColorScaleOverLife", &mut notes) } else { Dist::Const([1.0; 3]) },
                    a: if p.get("AlphaScaleOverLife").is_some() { d("AlphaScaleOverLife", &mut notes) } else { Dist::Const([1.0; 3]) },
                    emitter_time: pb("bEmitterTime", false),
                }),
                "Rotation" => Some(Module::Rotation(d("StartRotation", &mut notes))),
                "RotationRate" => Some(Module::RotationRate(d("StartRotationRate", &mut notes))),
                "RotationOverLifetime" => Some(Module::RotationOverLife { d: d("RotationOverLife", &mut notes), scale: pb("Scale", true) }),
                "RotationRateMultiplyLife" => Some(Module::RotationRateMultiplyLife(d("LifeMultiplier", &mut notes))),
                "SubUV" => Some(Module::SubUv(d("SubImageIndex", &mut notes))),
                "AccelerationDrag" => Some(Module::Drag(d("DragCoefficientRaw", &mut notes))),
                "Acceleration" => Some(Module::Accel { d: d("Acceleration", &mut notes), world: pb("bAlwaysInWorldSpace", false), owner_scale: pb("bApplyOwnerScale", false) }),
                "AccelerationConstant" => Some(Module::AccelConst { a: Vec3::from(v3(&p["Acceleration"], 0.0)), world: pb("bAlwaysInWorldSpace", false) }),
                "AccelerationOverLifetime" => Some(Module::AccelOverLife { d: d("AccelOverLife", &mut notes), world: pb("bAlwaysInWorldSpace", false) }),
                "Location" => Some(Module::Location(d("StartLocation", &mut notes))),
                "LocationPrimitiveSphere" => Some(Module::Sphere {
                    start: d("StartLocation", &mut notes),
                    radius: d("StartRadius", &mut notes),
                    axes: axes(p),
                    surface: pb("SurfaceOnly", false),
                    velocity: pb("Velocity", false),
                    vscale: if p.get("VelocityScale").is_some() { d("VelocityScale", &mut notes) } else { Dist::Const([1.0; 3]) },
                }),
                "LocationPrimitiveCylinder" => Some(Module::Cylinder {
                    start: d("StartLocation", &mut notes),
                    radius: d("StartRadius", &mut notes),
                    height: d("StartHeight", &mut notes),
                    axis: match p["HeightAxis"].as_str().unwrap_or("") {
                        "PMLPC_HEIGHTAXIS_X" => 0,
                        "PMLPC_HEIGHTAXIS_Y" => 1,
                        _ => 2,
                    },
                    axes: axes(p),
                    surface: pb("SurfaceOnly", false),
                    velocity: pb("Velocity", false),
                    radial: pb("RadialVelocity", true),
                    vscale: if p.get("VelocityScale").is_some() { d("VelocityScale", &mut notes) } else { Dist::Const([1.0; 3]) },
                }),
                "MeshRotation" => Some(Module::MeshRotation(d("StartRotation", &mut notes))),
                "MeshRotationRate" => Some(Module::MeshRotationRate(d("StartRotationRate", &mut notes))),
                "MeshRotationRateMultiplyLife" => Some(Module::MeshRotationRateMultiplyLife(d("LifeMultiplier", &mut notes))),
                "ParameterDynamic" => {
                    let ps: Vec<_> = p["DynamicParams"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .take(4)
                        .map(|x| {
                            let method = match x["ValueMethod"].as_str().unwrap_or("EDPV_UserSet") {
                                "EDPV_AutoSet" => 1,
                                "EDPV_VelocityX" => 2,
                                "EDPV_VelocityY" => 3,
                                "EDPV_VelocityZ" => 4,
                                "EDPV_VelocityMag" => 5,
                                _ => 0,
                            };
                            (
                                dist(&ex, &x["ParamValue"], &mut notes),
                                x["bUseEmitterTime"].as_bool().unwrap_or(false),
                                x["bSpawnTimeOnly"].as_bool().unwrap_or(false),
                                method,
                                x["bScaleVelocityByParamValue"].as_bool().unwrap_or(false),
                            )
                        })
                        .collect();
                    Some(Module::Dynamic(ps))
                }
                "OrientationAxisLock" => {
                    e.axis_lock = match p["LockAxisFlags"].as_str().unwrap_or("EPAL_NONE") {
                        "EPAL_X" => 1,
                        "EPAL_Y" => 2,
                        "EPAL_Z" => 3,
                        "EPAL_NEGATIVE_X" => 4,
                        "EPAL_NEGATIVE_Y" => 5,
                        "EPAL_NEGATIVE_Z" => 6,
                        "EPAL_ROTATE_X" => 7,
                        "EPAL_ROTATE_Y" => 8,
                        "EPAL_ROTATE_Z" => 9,
                        _ => 0,
                    };
                    e.module_list.push((short.clone(), true));
                    None
                }
                "PivotOffset" => {
                    let po = &p["PivotOffset"];
                    let off = (num(&po["X"]), num(&po["Y"]));
                    e.module_list.push((short.clone(), off == (0.0, 0.0)));
                    if off != (0.0, 0.0) {
                        notes.push(format!("pivot offset {off:?} not applied"));
                    }
                    None
                }
                _ => {
                    e.module_list.push((short.clone(), false));
                    None
                }
            };
            if let Some(m) = m {
                if matches!(m, Module::MeshRotation(_) | Module::MeshRotationRate(_) | Module::MeshRotationRateMultiplyLife(_)) {
                    e.mesh_rot_active = true;
                }
                if matches!(m, Module::Dynamic(_)) {
                    e.has_dynamic = true;
                }
                e.modules.push(m);
                e.module_list.push((short, true));
            }
        }
        let missing: Vec<&str> = e.module_list.iter().filter(|m| !m.1).map(|m| m.0.as_str()).collect();
        if !missing.is_empty() {
            notes.push(format!("not simulated: {}", missing.join(", ")));
        }
        if req["bOrientZAxisTowardCamera"].as_bool().unwrap_or(false) {
            notes.push("bOrientZAxisTowardCamera not applied".into());
        }
        notes.sort();
        notes.dedup();
        e.notes = notes;
        sys.emitters.push(e);
    }
    Ok(sys)
}

/// the mesh rotation payload (FMeshRotationPayloadData), degrees
#[derive(Clone, Copy, Default)]
struct MeshRot {
    init_orient: Vec3,
    init_rot: Vec3,
    rot: Vec3,
    cont: Vec3,
    rate: Vec3,
    rate_base: Vec3,
}

#[derive(Clone, Copy, Default)]
struct P {
    pos: Vec3,
    vel: Vec3,
    base_vel: Vec3,
    size: Vec3,
    base_size: Vec3,
    rot: f32,
    rot_rate: f32,
    base_rot_rate: f32,
    color: Vec4,
    base_color: Vec4,
    rel: f32,
    inv_life: f32,
    just_spawned: bool,
    sub: f32,
    rand_image_time: f32,
    accel: Vec3,
    mesh: MeshRot,
    dyn0: [f32; 4],
}

/// a particle as kept per frame for drawing (simulation space)
#[derive(Clone, Copy)]
pub struct Drawn {
    pub pos: Vec3,
    pub vel: Vec3,
    pub size: Vec3,
    pub rot: f32,
    pub color: [f32; 4],
    pub sub: f32,
    /// mesh payload: rotation and initial orientation (degrees, roll/pitch/yaw as UE's euler)
    pub mesh_rot: Vec3,
    pub orient: Vec3,
    pub dyn0: [f32; 4],
    /// RelativeTime (0..1 over the particle's life)
    pub rel: f32,
}

/// what the modules read about the emitter and its owner this tick
struct Ctx {
    et: f32,
    local: bool,
    /// EmitterToSimulation (no scale)
    e2s: Mat4,
    /// the component transform without scale, and its scale
    c2w: Mat4,
    scale: Vec3,
    total_images: i32,
}

struct Inst {
    seconds: f32,
    et: f32,
    loops_done: u32,
    duration: f32,
    cur_delay: f32,
    fraction: f32,
    fired: Vec<bool>,
    parts: Vec<P>,
    rng: Rng,
    loc: Option<Vec3>,
}

impl Inst {
    fn new(e: &Emitter, seed: u32) -> Inst {
        let mut i = Inst { seconds: 0.0, et: 0.0, loops_done: 0, duration: 0.0, cur_delay: 0.0, fraction: 0.0, fired: vec![false; e.bursts.len()], parts: Vec::new(), rng: Rng(seed), loc: None };
        i.setup_duration(e);
        i
    }

    fn setup_duration(&mut self, e: &Emitter) {
        self.cur_delay = if e.delay_range { e.delay_low + (e.delay - e.delay_low) * self.rng.frand() } else { e.delay };
        let d = if e.duration_range { e.duration_low + (e.duration - e.duration_low) * self.rng.frand() } else { e.duration };
        self.duration = d + self.cur_delay;
        if self.loops_done == 1 && e.delay_first_only && (e.loops == 0 || e.loops > 1) {
            self.duration -= self.cur_delay;
        }
    }

    /// FParticleEmitterInstance::Tick (+ the mesh instance's rotation payload steps)
    fn tick(&mut self, e: &Emitter, dt: f32, owner: Mat4, suppress: bool) {
        let first = self.seconds <= 0.0;
        let (scale, rot, trans) = owner.to_scale_rotation_translation();
        let c2w = Mat4::from_rotation_translation(rot, trans);
        let e2c = Mat4::from_rotation_translation(e.rotation, e.origin);
        let e2s = if e.local { e2c } else { c2w * e2c };
        let old_loc = self.loc.unwrap_or(trans);
        self.loc = Some(trans);
        // Tick_EmitterTimeSetup
        self.seconds += dt;
        let mut looped = false;
        if !e.legacy_time {
            self.et += dt;
            looped = self.duration > 0.0 && self.et >= self.duration;
        } else {
            self.et = self.seconds;
            if self.duration > 1e-4 {
                self.et = self.seconds % self.duration;
                looped = self.seconds - self.duration * self.loops_done as f32 >= self.duration;
            }
        }
        if looped {
            self.loops_done += 1;
            self.fired.iter_mut().for_each(|f| *f = false);
            if !e.legacy_time {
                self.et -= self.duration;
            }
            if e.delay_first_only && self.loops_done == 1 {
                self.setup_duration(e);
            }
        }
        let delay = if e.delay_first_only && self.loops_done > 0 { 0.0 } else { self.cur_delay };
        self.et -= delay;
        let cx = Ctx { et: self.et, local: e.local, e2s, c2w, scale, total_images: (e.sub_h * e.sub_v) as i32 };
        let mesh = matches!(e.kind, Kind::Mesh { .. });
        // mesh instance: rotation rate reset, rotation from the payload
        if mesh && e.mesh_rot_active {
            for p in &mut self.parts {
                p.mesh.rate = p.mesh.rate_base;
                p.mesh.rot = p.mesh.init_rot + p.mesh.cont;
            }
        }
        // KillParticles, ResetParticleParameters
        self.parts.retain(|p| p.rel <= 1.0);
        for p in &mut self.parts {
            p.vel = p.base_vel;
            p.size = p.base_size;
            p.rot_rate = p.base_rot_rate;
            p.color = p.base_color;
            let skip = p.just_spawned && !e.legacy_spawn;
            if !skip {
                p.rel += p.inv_life * dt;
            }
        }
        // Tick_ModuleUpdate
        for m in &e.modules {
            for i in 0..self.parts.len() {
                let mut p = self.parts[i];
                update(m, e, &cx, &mut p, dt, &mut self.rng);
                self.parts[i] = p;
            }
        }
        // Tick_SpawnParticles
        if !suppress && self.et >= 0.0 && (e.loops == 0 || self.loops_done < e.loops || self.seconds < self.duration * e.loops as f32 || first) {
            self.spawn(e, &cx, dt, old_loc, trans);
        }
        // UpdateBoundingBox: integrate
        for p in &mut self.parts {
            let skip = p.just_spawned && !e.legacy_spawn;
            p.just_spawned = false;
            if !skip {
                p.pos += p.vel * dt;
                p.rot = (p.rot + p.rot_rate * dt) % (2.0 * std::f32::consts::PI);
            }
        }
        if mesh && e.mesh_rot_active {
            for p in &mut self.parts {
                p.mesh.cont += p.mesh.rate * dt;
            }
        }
        self.et += delay;
    }

    fn spawn(&mut self, e: &Emitter, cx: &Ctx, dt: f32, old_loc: Vec3, loc: Vec3) {
        let rate = (e.rate.f(cx.et, &mut self.rng) * e.rate_scale.f(cx.et, &mut self.rng)).max(0.0);
        let mut burst = 0i32;
        for (k, &(count, low, time)) in e.bursts.iter().enumerate() {
            if !self.fired[k] && cx.et >= time {
                let mut c = count;
                if low > -1 {
                    c = low + self.rng.helper(count - low + 1);
                }
                c = (c as f32 * e.burst_scale.f(cx.et, &mut self.rng)).ceil() as i32;
                burst += c;
                self.fired[k] = true;
            }
        }
        if rate <= 0.0 && burst <= 0 {
            return;
        }
        let old = self.fraction;
        let mut left = old + dt * rate;
        let mut number = left.floor() as i32;
        let inc = if rate > 0.0 { 1.0 / rate } else { 0.0 };
        let start = dt + old * inc - inc;
        left -= number as f32;
        let room = MAX_PARTICLES.saturating_sub(self.parts.len()) as i32;
        burst = burst.min(room).max(0);
        number = number.min(room - burst).max(0);
        let b_inc = if e.legacy_spawn && burst > 0 { 1.0 / burst as f32 } else { 0.0 };
        let b_start = if e.legacy_spawn { dt * b_inc } else { 0.0 };
        self.spawn_particles(e, cx, number, start, inc, old_loc, loc);
        self.spawn_particles(e, cx, burst, b_start, b_inc, old_loc, loc);
        self.fraction = left;
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_particles(&mut self, e: &Emitter, cx: &Ctx, count: i32, start: f32, inc: f32, old_loc: Vec3, loc: Vec3) {
        let mut spawn_time = start;
        let mut interp = 1.0f32;
        let interp_inc = if count > 0 && inc > 0.0 { 1.0 / count as f32 } else { 0.0 };
        for _ in 0..count {
            if e.legacy_spawn {
                interp -= interp_inc;
            }
            let mut p = P { pos: cx.e2s.w_axis.truncate(), ..Default::default() };
            for m in &e.modules {
                spawn(m, e, cx, &mut p, spawn_time, &mut self.rng);
            }
            // PostSpawn
            if !e.local && old_loc.distance_squared(loc) > 1.0 {
                p.pos += interp * (old_loc - loc);
            }
            p.pos += spawn_time * p.vel;
            p.just_spawned = true;
            if let Kind::Mesh { rpy, .. } = &e.kind {
                p.mesh.init_orient = rpy.0.v(spawn_time, &mut self.rng);
            }
            if p.rel <= 1.0 {
                self.parts.push(p);
            }
            if !e.legacy_spawn {
                spawn_time -= inc;
                interp -= interp_inc;
            }
        }
    }
}

/// a module's Spawn on a new particle
fn spawn(m: &Module, e: &Emitter, cx: &Ctx, p: &mut P, spawn_time: f32, rng: &mut Rng) {
    let et = cx.et;
    match m {
        Module::Lifetime(d) => {
            let life = d.f(et, rng);
            p.inv_life = if p.inv_life > 0.0 { 1.0 / (life + 1.0 / p.inv_life) } else if life > 0.0 { 1.0 / life } else { 0.0 };
            if p.rel <= 1.0 {
                p.rel = spawn_time * p.inv_life;
            }
        }
        Module::Size(d) => {
            let s = d.v(et, rng);
            p.size += s;
            p.base_size += s;
        }
        Module::SizeMultiplyLife { d, axes } => {
            let s = d.v(p.rel, rng);
            for k in 0..3 {
                if axes[k] {
                    p.size[k] *= s[k];
                }
            }
        }
        Module::SizeScale { d, .. } => p.size = p.base_size * d.v(p.rel, rng),
        Module::Velocity { d, radial, world, owner_scale } => {
            let mut v = d.v(et, rng);
            let from_origin = (p.pos - cx.e2s.w_axis.truncate()).normalize_or_zero();
            let os = if *owner_scale { cx.scale } else { Vec3::ONE };
            if cx.local {
                v = if *world { cx.c2w.inverse().transform_vector3(v) } else { cx.e2s.transform_vector3(v) };
            } else if !world {
                v = cx.e2s.transform_vector3(v);
            }
            v *= os;
            v += from_origin * radial.f(et, rng) * os;
            p.vel += v;
            p.base_vel += v;
        }
        Module::VelocityOverLife { d, absolute: true, .. } => {
            let v = d.v(p.rel, rng);
            p.vel = v;
            p.base_vel = v;
        }
        Module::InitialColor { c, a } => {
            let col = c.v(et, rng);
            let al = a.f(et, rng);
            p.color = col.extend(al);
            p.base_color = p.color;
        }
        Module::ColorOverLife { c, a } => {
            let col = c.v(p.rel, rng);
            p.color = col.extend(a.f(p.rel, rng));
            p.base_color = p.color;
        }
        Module::ColorScaleOverLife { c, a, emitter_time } => {
            let t = if *emitter_time { et } else { p.rel };
            p.color *= c.v(t, rng).extend(a.f(t, rng));
        }
        Module::Rotation(d) => p.rot += std::f32::consts::TAU * d.f(et, rng),
        Module::RotationRate(d) => {
            let r = std::f32::consts::TAU * d.f(et, rng);
            p.rot_rate += r;
            p.base_rot_rate += r;
        }
        Module::RotationRateMultiplyLife(d) => p.rot_rate *= d.f(p.rel, rng),
        Module::SubUv(d) => p.sub = image_index(e, cx, d, p, rng),
        Module::Accel { d, world, owner_scale } => {
            let mut a = d.v(et, rng);
            if *owner_scale {
                a *= cx.scale;
            }
            p.accel = a;
            let a = local_accel(cx, a, *world);
            p.vel += a * spawn_time;
            p.base_vel += a * spawn_time;
        }
        Module::AccelConst { a, world } => {
            let a = local_accel(cx, *a, *world);
            p.vel += a * spawn_time;
            p.base_vel += a * spawn_time;
        }
        Module::Location(d) => p.pos += cx.e2s.transform_vector3(d.v(et, rng)),
        Module::Sphere { start, radius, axes, surface, velocity, vscale } => {
            let st = start.v(et, rng);
            let mut u = unit_dir(axes, rng);
            let nd = u.normalize_or_zero();
            if *surface {
                u = u.normalize_or_zero();
            }
            let r = radius.f(et, rng);
            let mut off = u * r;
            for k in 0..3 {
                off[k] = if axes[k][0] || axes[k][1] { off[k].clamp(-nd[k].abs() * r, nd[k].abs() * r) } else { 0.0 };
            }
            off += st;
            p.pos += cx.e2s.transform_vector3(off);
            if *velocity {
                let v = cx.e2s.transform_vector3((off - st) * vscale.f(et, rng));
                p.vel += v;
                p.base_vel += v;
            }
        }
        Module::Cylinder { start, radius, height, axis, axes, surface, velocity, radial, vscale } => {
            let (h, r0, r1) = match axis {
                0 => (0, 1, 2),
                1 => (1, 0, 2),
                _ => (2, 0, 1),
            };
            let st = start.v(et, rng);
            let r = radius.f(et, rng);
            let hh = height.f(et, rng) / 2.0;
            let mut u = Vec3::ZERO;
            for _ in 0..50 {
                u = unit_dir(axes, rng);
                if (u[r0] * r).powi(2) + (u[r1] * r).powi(2) <= r * r {
                    break;
                }
            }
            let mut nd = u.normalize_or_zero();
            let n2 = glam::Vec2::new(u[r0], u[r1]).normalize_or_zero();
            let mut off = Vec3::ZERO;
            off[h] = u[h] * hh;
            nd[r0] = n2.x;
            nd[r1] = n2.y;
            if *surface && ((off[h].abs() - hh).abs() > 1e-4) {
                off[r0] = nd[r0] * r;
                off[r1] = nd[r1] * r;
            } else {
                off[r0] = u[r0] * r;
                off[r1] = u[r1] * r;
            }
            off[r0] = off[r0].clamp(-nd[r0].abs() * r, nd[r0].abs() * r);
            off[r1] = off[r1].clamp(-nd[r1].abs() * r, nd[r1].abs() * r);
            off[h] = off[h].clamp(-hh, hh);
            off += st;
            p.pos += cx.e2s.transform_vector3(off);
            if *velocity {
                let mut v = off - st;
                if *radial {
                    v[h] = 0.0;
                }
                let v = cx.e2s.transform_vector3(v * vscale.f(et, rng));
                p.vel += v;
                p.base_vel += v;
            }
        }
        Module::MeshRotation(d) => {
            let r = d.v(et, rng) * 360.0;
            p.mesh.init_rot = r;
            p.mesh.rot += r;
        }
        Module::MeshRotationRate(d) => {
            let r = d.v(et, rng) * 360.0;
            p.mesh.rate_base += r;
            p.mesh.rate += r;
        }
        Module::MeshRotationRateMultiplyLife(d) => p.mesh.rate *= d.v(p.rel, rng),
        Module::Dynamic(ps) => dynamic(ps, cx, p, rng, true),
        _ => {}
    }
}

/// a module's Update on a live particle
fn update(m: &Module, e: &Emitter, cx: &Ctx, p: &mut P, dt: f32, rng: &mut Rng) {
    match m {
        Module::SizeMultiplyLife { d, axes } => {
            let s = d.v(p.rel, rng);
            for k in 0..3 {
                if axes[k] {
                    p.size[k] *= s[k];
                }
            }
        }
        Module::SizeScale { d, axes } => {
            let s = d.v(p.rel, rng);
            for k in 0..3 {
                if axes[k] {
                    p.size[k] = p.base_size[k] * s[k];
                }
            }
        }
        Module::VelocityOverLife { d, absolute, world } => {
            let v = d.v(p.rel, rng);
            if *absolute {
                p.vel = if !cx.local && !world { cx.c2w.transform_vector3(v) * cx.scale } else { v };
            } else {
                p.vel *= v;
            }
        }
        Module::ColorOverLife { c, a } => p.color = c.v(p.rel, rng).extend(a.f(p.rel, rng)),
        Module::ColorScaleOverLife { c, a, emitter_time } => {
            let t = if *emitter_time { cx.et } else { p.rel };
            p.color *= c.v(t, rng).extend(a.f(t, rng));
        }
        Module::RotationOverLife { d, scale } => {
            let r = d.f(p.rel, rng) * std::f32::consts::TAU;
            p.rot = if *scale { p.rot * r } else { p.rot + r };
        }
        Module::RotationRateMultiplyLife(d) => p.rot_rate *= d.f(p.rel, rng),
        Module::SubUv(d) => {
            if p.rel <= 1.0 {
                p.sub = image_index(e, cx, d, p, rng);
            }
        }
        Module::Drag(d) => {
            let drag = p.vel * -d.f(p.rel, rng);
            p.vel += drag * dt;
            p.base_vel += drag * dt;
        }
        Module::Accel { world, .. } => {
            let a = local_accel(cx, p.accel, *world);
            p.vel += a * dt;
            p.base_vel += a * dt;
        }
        Module::AccelConst { a, world } => {
            let a = local_accel(cx, *a, *world);
            p.vel += a * dt;
            p.base_vel += a * dt;
        }
        Module::AccelOverLife { d, world } => {
            let a = d.v(p.rel, rng);
            let a = if *world && cx.local { cx.c2w.inverse().transform_vector3(a) } else { a };
            p.vel += a * dt;
            p.base_vel += a * dt;
        }
        Module::MeshRotationRateMultiplyLife(d) => p.mesh.rate *= d.v(p.rel, rng),
        Module::Dynamic(ps) => dynamic(ps, cx, p, rng, false),
        _ => {}
    }
}

/// acceleration in simulation space (UParticleModuleAcceleration*: world-space acceleration into a local emitter)
fn local_accel(cx: &Ctx, a: Vec3, world: bool) -> Vec3 {
    if world && cx.local {
        cx.c2w.inverse().transform_vector3(a)
    } else if cx.local {
        cx.e2s.transform_vector3(a)
    } else {
        a
    }
}

/// UParticleModuleLocationPrimitiveBase::DetermineUnitDirection
fn unit_dir(axes: &[[bool; 2]; 3], rng: &mut Rng) -> Vec3 {
    let r = [rng.frand(), rng.frand(), rng.frand()];
    let mut u = Vec3::ZERO;
    for k in 0..3 {
        u[k] = match axes[k] {
            [true, true] => r[k] * 2.0 - 1.0,
            [true, false] => r[k],
            [false, true] => -r[k],
            _ => 0.0,
        };
    }
    u
}

/// UParticleModuleSubUV::DetermineImageIndex
fn image_index(e: &Emitter, cx: &Ctx, d: &Dist, p: &mut P, rng: &mut Rng) -> f32 {
    match e.interp {
        SubUv::None => 0.0,
        SubUv::Linear | SubUv::LinearBlend => {
            let i = d.f(p.rel, rng);
            if e.interp == SubUv::Linear {
                i.trunc()
            } else {
                i
            }
        }
        SubUv::Random | SubUv::RandomBlend => {
            let mut i = p.sub;
            if !e.random_image_changes && p.rand_image_time != 0.0 {
                return i;
            }
            if e.random_image_time == 0.0 || p.rel - p.rand_image_time > e.random_image_time || p.rand_image_time == 0.0 {
                i = rng.helper(cx.total_images) as f32;
                p.rand_image_time = p.rel;
            }
            i.trunc()
        }
    }
}

/// UParticleModuleParameterDynamic: value per parameter (user set from its distribution, or the velocity)
fn dynamic(ps: &[(Dist, bool, bool, u8, bool)], cx: &Ctx, p: &mut P, rng: &mut Rng, at_spawn: bool) {
    for (k, (d, emitter_time, spawn_only, method, scale)) in ps.iter().enumerate() {
        if *spawn_only && !at_spawn {
            continue;
        }
        let t = if *emitter_time { cx.et } else { p.rel };
        let v = match method {
            0 => d.f(t, rng),
            1 => 0.0,
            m => {
                let vel = p.vel;
                let x = match m {
                    2 => vel.x,
                    3 => vel.y,
                    4 => vel.z,
                    _ => vel.length(),
                };
                if *scale {
                    x * d.f(t, rng)
                } else {
                    x
                }
            }
        };
        p.dyn0[k] = v;
    }
}

/// one system run: the emitter instances of one notify
pub struct Sim {
    sys: Arc<System>,
    ems: Vec<Inst>,
    t: f32,
}

impl Sim {
    pub fn new(sys: Arc<System>) -> Sim {
        let ems = sys.emitters.iter().enumerate().map(|(i, e)| Inst::new(e, 0x9E37_79B9u32.wrapping_mul(i as u32 + 1) ^ 0x5bd1_e995)).collect();
        Sim { sys, ems, t: 0.0 }
    }

    pub fn step(&mut self, dt: f32, owner: Mat4, suppress: bool) {
        self.t += dt;
        if self.t <= self.sys.delay {
            return;
        }
        let sys = self.sys.clone();
        for (e, i) in sys.emitters.iter().zip(&mut self.ems) {
            if e.enabled && !matches!(e.kind, Kind::NotDrawn(_)) {
                i.tick(e, dt, owner, suppress);
            }
        }
    }

    /// every emitter that loops a fixed number of times has finished and nothing is alive (HasCompleted)
    pub fn finished(&self) -> bool {
        self.sys.emitters.iter().zip(&self.ems).all(|(e, i)| !e.enabled || matches!(e.kind, Kind::NotDrawn(_)) || (e.loops != 0 && i.seconds >= i.duration * e.loops as f32 && i.parts.is_empty()))
    }

    pub fn particles(&self, ei: usize) -> Vec<Drawn> {
        self.ems[ei]
            .parts
            .iter()
            .map(|p| Drawn { pos: p.pos, vel: p.vel, size: p.size, rot: p.rot, color: p.color.to_array(), sub: p.sub, mesh_rot: p.mesh.rot, orient: p.mesh.init_orient, dyn0: p.dyn0, rel: p.rel })
            .collect()
    }
}

/// what a system draws with: the shared effect assets, plus per material whether the stand-in adds
#[derive(Default, Clone)]
pub struct Assets {
    pub fx: FxAssets,
    pub additive: HashMap<String, bool>,
    /// (material, the emitter's vertex factory) -> key in fx.materials: the material path for the first
    /// vertex factory it loads for, "<path>#<vf>" when a second kind of emitter draws with it too
    pub keys: HashMap<(String, crate::fxmat::Vf), String>,
}

/// the vertex factory an emitter's pixel shaders were cooked for (Cascade: sprite or mesh particle)
pub fn emitter_vf(e: &Emitter) -> crate::fxmat::Vf {
    match e.kind {
        Kind::Mesh { .. } => crate::fxmat::Vf::MeshParticle,
        _ => crate::fxmat::Vf::Sprite,
    }
}

/// the material path of an fx.materials key
pub fn material_of(key: &str) -> &str {
    key.split('#').next().unwrap_or(key)
}

/// the material with the emitter's own vertex factory shader; the Niagara mesh shader when that one is missing
/// (the drawing then reads the Niagara interpolants); the error names both when neither loads
fn load_cascade_material(fm: &Fmcli, mat: &str, vf: crate::fxmat::Vf) -> Result<crate::fxmat::FxMaterial, String> {
    // MS_FX_NIAGARA_VF=1: the Niagara mesh shader for every Cascade emitter, as before (for comparisons)
    if std::env::var_os("MS_FX_NIAGARA_VF").is_some() {
        return crate::fxmat::load(fm, mat).map_err(|e| format!("{e:#}"));
    }
    match crate::fxmat::load_vf(fm, mat, vf) {
        Ok(m) => Ok(m),
        Err(e1) => match crate::fxmat::load(fm, mat) {
            Ok(mut m) => {
                m.notes.push(format!("{}: {e1:#}; drawn with the Niagara mesh shader", vf.type_name()));
                Ok(m)
            }
            Err(e2) => Err(format!("{e1:#}; {e2:#}")),
        },
    }
}

/// the material chain's blend mode (instances only override it with bOverride_BlendMode)
fn material_blend(fm: &Fmcli, path: &str, depth: u32) -> Option<String> {
    if depth > 6 {
        return None;
    }
    let j = import::effect_json(fm, path).ok()?;
    let v: Value = serde_json::from_str(&std::fs::read_to_string(j).ok()?).ok()?;
    let o = v.as_array()?.iter().find(|o| o["Type"].as_str().is_some_and(|t| t.starts_with("Material")))?;
    let p = &o["Properties"];
    if o["Type"] == "Material" {
        return Some(p["BlendMode"].as_str().unwrap_or("BLEND_Opaque").to_string());
    }
    let bo = &p["BasePropertyOverrides"];
    if bo["bOverride_BlendMode"].as_bool().unwrap_or(false) {
        return bo["BlendMode"].as_str().map(|s| s.to_string());
    }
    material_blend(fm, &strip(p["Parent"]["ObjectPath"].as_str()?), depth + 1)
}

/// the materials an emitter draws with, per mesh section (sprites: one)
fn emitter_materials(e: &Emitter, a: &FxAssets) -> Vec<String> {
    match &e.kind {
        Kind::Mesh { mesh, override_material, .. } => match a.meshes.get(mesh) {
            Some(Some(m)) => (0..m.sections.len().max(1)).map(|s| if *override_material || m.sections.get(s).is_none_or(|x| x.2.is_empty()) { e.material.clone() } else { m.sections[s].2.clone() }).collect(),
            _ => vec![e.material.clone()],
        },
        _ => vec![e.material.clone()],
    }
}

/// meshes, textures and materials a system draws with (runs fmcli: call off the UI thread)
pub fn load_assets(fm: &Fmcli, sys: &System) -> Assets {
    let mut out = Assets::default();
    let a = &mut out.fx;
    for e in sys.emitters.iter().filter(|e| e.enabled) {
        if let Kind::Mesh { mesh, .. } = &e.kind {
            if !mesh.is_empty() && !a.meshes.contains_key(mesh) {
                let m = fx::load_mesh(fm, mesh);
                if let Err(err) = &m {
                    a.notes.push(format!("{mesh}: {err:#}"));
                }
                a.meshes.insert(mesh.clone(), m.ok());
            }
        }
        if matches!(e.kind, Kind::NotDrawn(_)) {
            continue;
        }
        let vf = emitter_vf(e);
        for mat in emitter_materials(e, a) {
            if mat.is_empty() || out.keys.contains_key(&(mat.clone(), vf)) {
                continue;
            }
            if a.material_tex.contains_key(&mat) {
                // drawn by another kind of emitter already: its own key for this vertex factory
                if !a.skipped.contains(&mat) {
                    let key = format!("{mat}#{vf:?}");
                    let m = load_cascade_material(fm, &mat, vf).map(Arc::new);
                    if let Err(err) = &m {
                        a.notes.push(format!("{} ({}): stand-in material ({err})", import::slug(&mat), vf.type_name()));
                    }
                    a.materials.insert(key.clone(), m);
                    out.keys.insert((mat, vf), key);
                }
                continue;
            }
            let t = match fx::material_texture(fm, &mat, 0) {
                Ok(t) => t.or_else(|| (!e.cutout.is_empty()).then(|| e.cutout.clone())),
                Err(()) => {
                    a.skipped.push(mat.clone());
                    None
                }
            };
            if let Some(t) = &t {
                if !a.textures.contains_key(t) {
                    match fx::load_texture(fm, t) {
                        Ok(img) => {
                            a.textures.insert(t.clone(), img);
                        }
                        Err(err) => a.notes.push(format!("{t}: {err:#}")),
                    }
                }
            }
            if !a.skipped.contains(&mat) {
                let m = load_cascade_material(fm, &mat, vf).map(Arc::new);
                if let Err(err) = &m {
                    a.notes.push(format!("{}: stand-in material ({err})", import::slug(&mat)));
                }
                let add = match &m {
                    Ok(fm) => fm.blend == crate::fxmat::Blend::Additive,
                    Err(_) => material_blend(fm, &mat, 0).is_some_and(|b| b == "BLEND_Additive"),
                };
                out.additive.insert(mat.clone(), add);
                a.materials.insert(mat.clone(), m);
                out.keys.insert((mat.clone(), vf), mat.clone());
            }
            a.material_tex.insert(mat, t);
        }
    }
    out
}

/// one notify's Cascade run, advanced on demand and kept per frame (as fx::FxRun)
pub struct Run {
    pub sys: Arc<System>,
    sim: Sim,
    pub attach: Attach,
    /// seconds after which spawning stops (a state notify's end: ours, see `stop_at` in main)
    pub stop_at: Option<f32>,
    pub frames: Vec<(Mat4, Vec<Vec<Drawn>>)>,
    pub done: bool,
}

impl Run {
    pub fn new(sys: Arc<System>, attach: Attach, stop_at: Option<f32>) -> Run {
        Run { sim: Sim::new(sys.clone()), sys, attach, stop_at, frames: Vec::new(), done: false }
    }

    /// simulate up to frame `k`; `owner_at(s)` is the component transform `s` seconds after the notify
    pub fn advance(&mut self, k: usize, owner_at: &dyn Fn(f32) -> Mat4) {
        let k = k.min(MAX_FRAMES);
        while self.frames.len() <= k && !self.done {
            let f = self.frames.len();
            let s = f as f32 / FPS;
            let mut so = s;
            if self.attach.detach > 0.0 {
                so = so.min(self.attach.detach);
            }
            let owner = owner_at(so);
            let suppress = self.stop_at.is_some_and(|t| s >= t);
            self.sim.step(1.0 / FPS, owner, suppress);
            let parts: Vec<_> = (0..self.sys.emitters.len()).map(|ei| self.sim.particles(ei)).collect();
            let alive = parts.iter().any(|p| !p.is_empty());
            self.frames.push((owner, parts));
            if (!alive && f > 2 && (self.sim.finished() || suppress)) || self.frames.len() > MAX_FRAMES {
                self.done = true;
            }
        }
    }

    /// the draws for frame k (uploads what they need)
    pub fn draw(&self, k: usize, assets: &Assets, vp: &mut render::Viewport, rs: &egui_wgpu::RenderState, out: &mut Vec<FxDraw>) {
        let Some((owner, parts)) = self.frames.get(k) else { return };
        let a = &assets.fx;
        let (scale, _, _) = owner.to_scale_rotation_translation();
        let standin = std::env::var_os("MS_FX_STANDIN").is_some();
        for (ei, e) in self.sys.emitters.iter().enumerate() {
            if !e.enabled || parts[ei].is_empty() {
                continue;
            }
            let space = if e.local { *owner } else { Mat4::IDENTITY };
            let mats = emitter_materials(e, a);
            let (mesh_key, mesh) = match &e.kind {
                Kind::Sprite => (render::SPRITE_MESH.to_string(), None),
                Kind::Mesh { mesh, .. } => match a.meshes.get(mesh) {
                    Some(Some(m)) => (mesh.clone(), Some(m)),
                    _ => continue,
                },
                Kind::NotDrawn(_) => continue,
            };
            if let Some(m) = mesh {
                if !vp.has_fx_mesh(&mesh_key) {
                    vp.add_fx_mesh(&rs.device, &mesh_key, &m.verts, &m.uvs, &m.colors, &m.indices);
                }
            }
            let sections: Vec<(u32, u32, String)> = match mesh {
                Some(m) if !m.sections.is_empty() => m.sections.iter().enumerate().map(|(s, x)| (x.0, x.1, mats.get(s).cloned().unwrap_or_default())).collect(),
                Some(m) => vec![(0, m.indices.len() as u32, mats.first().cloned().unwrap_or_default())],
                None => vec![(0, 6, mats.first().cloned().unwrap_or_default())],
            };
            // per section: the material key (own shader) or the stand-in texture
            let mut binds = Vec::new();
            for (first, count, mat) in &sections {
                if a.skipped.contains(mat) {
                    continue;
                }
                let tex = a.material_tex.get(mat).cloned().flatten().unwrap_or_default();
                if !tex.is_empty() && !vp.has_fx_tex(&tex) {
                    if let Some(img) = a.textures.get(&tex) {
                        vp.add_fx_tex(&rs.device, &rs.queue, &tex, img);
                    }
                }
                let mut key = String::new();
                let mk = assets.keys.get(&(mat.clone(), emitter_vf(e))).unwrap_or(mat);
                if let (Some(Ok(m)), false) = (a.materials.get(mk), standin) {
                    if !vp.has_fx_mat(mk) {
                        vp.add_fx_mat(&rs.device, &rs.queue, mk, m);
                    }
                    if matches!(vp.fx_mat_status(mk), Some(Ok(()))) {
                        key = mk.clone();
                    }
                }
                binds.push((*first, *count, key, tex, assets.additive.get(mat).copied().unwrap_or(false)));
            }
            let dyn_mask = e.has_dynamic as u32;
            for p in &parts[ei] {
                if p.color[3] <= 0.0 && p.color[..3].iter().all(|c| *c <= 0.0) {
                    continue;
                }
                let (sub, mut sub2) = sub_uv(e, p.sub);
                sub2[3] = p.rel; // PARTICLE_TIME (RelativeTime)
                // no dynamic parameter module: Cascade binds GNullDynamicParameterVertexBuffer, (1,1,1,1)
                let dyn0 = if e.has_dynamic { p.dyn0 } else { [1.0; 4] };
                let (model, sprite) = match &e.kind {
                    Kind::Sprite => (Mat4::IDENTITY, Some(sprite(e, p, space, scale))),
                    _ => (space * mesh_matrix(e, p, scale), None),
                };
                for (first, count, key, tex, additive) in &binds {
                    out.push(FxDraw {
                        mesh: mesh_key.clone(),
                        first: *first,
                        count: *count,
                        mat: key.clone(),
                        tex: tex.clone(),
                        dyn_mask,
                        inst: FxInstance { model: model.to_cols_array_2d(), color: p.color, dyn0, sub, sub2 },
                        sprite,
                        additive: *additive,
                        sort: render::FxSort { group: ei as u32, mode: e.sort, age: p.rel },
                    });
                }
            }
        }
    }
}

/// the sub-UV frames as UV offsets (frame A, frame B), the cell size and the blend between them
/// (ParticleSpriteVertexFactory: column = index mod H, row = floor(index / H))
fn sub_uv(e: &Emitter, idx: f32) -> ([f32; 4], [f32; 4]) {
    if e.interp == SubUv::None {
        return (fx::NO_SUB[0], fx::NO_SUB[1]);
    }
    let [a, b] = fx::sub_cells((e.sub_h as f32, e.sub_v as f32), idx, matches!(e.interp, SubUv::LinearBlend | SubUv::RandomBlend));
    (a, b)
}

fn sprite(e: &Emitter, p: &Drawn, space: Mat4, scale: Vec3) -> Sprite {
    let center = space.transform_point3(p.pos);
    let w = (p.size.x * scale.x).abs();
    let h = if matches!(e.align, Align::Square | Align::FacingCameraPosition | Align::Other) { w } else { (p.size.y * scale.y).abs() };
    // ComputeLockedAxes: UE's sprite "up" points down the texture, ours up it
    let ax = |k: usize| if e.local { space.col(k).truncate().normalize_or_zero() } else { [Vec3::X, Vec3::Y, Vec3::Z][k] };
    let facing = if e.align == Align::Velocity {
        Facing::Velocity(space.transform_vector3(p.vel))
    } else {
        match e.axis_lock {
            1 => Facing::Plane { right: -ax(1), up: ax(2) },
            2 => Facing::Plane { right: ax(0), up: ax(2) },
            3 => Facing::Plane { right: ax(1), up: ax(0) },
            4 => Facing::Plane { right: ax(1), up: ax(2) },
            5 => Facing::Plane { right: -ax(0), up: ax(2) },
            6 => Facing::Plane { right: -ax(1), up: ax(0) },
            7..=9 => Facing::Axis(ax((e.axis_lock - 7) as usize)),
            _ if e.align == Align::FacingCameraPosition => Facing::CameraPosition,
            _ => Facing::Camera,
        }
    };
    let rot = if e.axis_lock == 9 { p.rot + std::f32::consts::FRAC_PI_2 } else { p.rot };
    Sprite { center, size: [w, h], rot, facing }
}

/// FDynamicMeshEmitterData::CalculateParticleTransform (no camera facing, no locked axis): translate, rotate by the
/// particle's rotation on all three axes plus the payload rotation, scale by size, after the initial orientation
fn mesh_matrix(e: &Emitter, p: &Drawn, scale: Vec3) -> Mat4 {
    let deg = p.rot.to_degrees();
    // FRotator::MakeFromEuler(v) = (pitch v.y, yaw v.z, roll v.x); rotators add per component
    let r = Vec3::splat(deg) + p.mesh_rot;
    let mut rot = fx::rotator(r.y, r.z, r.x);
    if e.align == Align::Velocity && p.vel.length_squared() > 1e-8 {
        rot = Quat::from_rotation_arc(Vec3::X, p.vel.normalize()) * rot;
    }
    let mut m = Mat4::from_translation(p.pos) * Mat4::from_quat(rot) * Mat4::from_scale(p.size * scale);
    if let Kind::Mesh { rpy, .. } = &e.kind {
        if rpy.0.nonzero() {
            m *= Mat4::from_quat(fx::rotator(p.orient.y, p.orient.z, p.orient.x));
        }
    }
    m
}

/// the Effects panel's view of a Cascade system: emitters, what draws, what is not simulated
pub fn panel(ui: &mut egui::Ui, sys: &System, assets: &Assets) {
    let a = &assets.fx;
    let drawn = sys.emitters.iter().filter(|e| e.enabled && !matches!(e.kind, Kind::NotDrawn(_))).count();
    ui.label(
        egui::RichText::new(format!(
            "viewport: {drawn} of {} emitters drawn, {} of {} materials with their own shader; simulated on the CPU from the module data (UE's Cascade tick, ported)",
            sys.emitters.len(),
            a.materials.values().filter(|m| m.is_ok()).count(),
            a.materials.len()
        ))
        .weak()
        .size(11.0),
    );
    crate::fx::oodle_warning(ui, a.materials.values());
    ui.label(
        egui::RichText::new("ours: random streams; sprites and mesh particles use the material's pixel shader for their own vertex factory (sprite: camera-facing quad; no velocity or sprite rotation inputs)")
            .weak()
            .size(11.0),
    );
    for n in sys.notes.iter().chain(&a.notes) {
        ui.colored_label(egui::Color32::YELLOW, egui::RichText::new(n).size(11.0));
    }
    for (i, e) in sys.emitters.iter().enumerate() {
        let kind = match &e.kind {
            Kind::Sprite if e.gpu => "GPU sprite".to_string(),
            Kind::Sprite => "sprite".to_string(),
            Kind::Mesh { mesh, .. } => format!("mesh {}", import::slug(mesh)),
            Kind::NotDrawn(t) => t.trim_start_matches("ParticleModuleTypeData").to_string(),
        };
        let title = format!("{} [{kind}, {}]{}", e.name, if e.local { "local" } else { "world" }, if e.enabled { "" } else { " (disabled)" });
        egui::CollapsingHeader::new(title).id_salt(("casc", sys.path.as_str(), i)).show(ui, |ui| {
            ui.label(egui::RichText::new(format!("material {}", import::slug(&e.material))).size(11.0));
            ui.label(
                egui::RichText::new(format!(
                    "loops {} x {:.2} s, delay {:.2} s, {:?}{}",
                    if e.loops == 0 { "forever".to_string() } else { e.loops.to_string() },
                    e.duration,
                    e.delay,
                    e.align,
                    if e.interp != SubUv::None { format!(", sub-UV {}x{} {:?}", e.sub_h, e.sub_v, e.interp) } else { String::new() }
                ))
                .weak()
                .size(11.0),
            );
            ui.label(egui::RichText::new(e.module_list.iter().map(|m| if m.1 { m.0.clone() } else { format!("{} (not simulated)", m.0) }).collect::<Vec<_>>().join(", ")).weak().size(11.0));
            for n in &e.notes {
                ui.colored_label(egui::Color32::YELLOW, egui::RichText::new(n).size(11.0));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_lookup() {
        // ColorOverLife-like table: 2 entries over [0.6, 1.0] (TimeScale 2.5, TimeBias 0.6)
        let d = Dist::Table { scale: 2.5, bias: 0.6, op: 1, count: 2, stride: 3, sub: 0, lock: 0, values: vec![15.0, 2.5, 0.0, 20.0, 10.0, 0.0] };
        let mut r = Rng(1);
        assert_eq!(d.get(0.0, &mut r, 3), [15.0, 2.5, 0.0]);
        let m = d.get(0.8, &mut r, 3);
        assert!((m[0] - 17.5).abs() < 1e-4 && (m[1] - 6.25).abs() < 1e-4);
        assert_eq!(d.get(2.0, &mut r, 3), [20.0, 10.0, 0.0]);
        // random range between two constant vectors
        let d = Dist::Table { scale: 0.0, bias: 0.0, op: 2, count: 1, stride: 6, sub: 3, lock: 0, values: vec![25.0, 25.0, 25.0, 30.0, 30.0, 35.0] };
        for _ in 0..20 {
            let v = d.get(0.0, &mut r, 3);
            assert!((25.0..=30.0).contains(&v[0]) && (25.0..=35.0).contains(&v[2]));
        }
    }

    #[test]
    fn curve() {
        let k = |t: f32, o: f32| Key { t, out: [o, 0.0, 0.0, 0.0, 0.0, 0.0], arrive: [0.0; 6], leave: [0.0; 6], mode: 0 };
        let d = Dist::Curve { keys: vec![k(0.0, 0.0), k(1.0, 12.0)], uniform: false };
        assert!((d.f(0.25, &mut Rng(3)) - 3.0).abs() < 1e-5);
    }

    #[test]
    fn sub_uv_cells() {
        let mut e = Emitter {
            name: String::new(),
            kind: Kind::Sprite,
            gpu: false,
            enabled: true,
            material: String::new(),
            cutout: String::new(),
            local: true,
            align: Align::Square,
            axis_lock: 0,
            sort: render::SortMode::None,
            sub_h: 4,
            sub_v: 4,
            interp: SubUv::LinearBlend,
            random_image_time: 0.0,
            random_image_changes: false,
            legacy_time: false,
            legacy_spawn: true,
            duration: 1.0,
            duration_low: 0.0,
            duration_range: false,
            delay: 0.0,
            delay_low: 0.0,
            delay_range: false,
            delay_first_only: false,
            loops: 1,
            origin: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            rate: Dist::Zero,
            rate_scale: Dist::Const([1.0; 3]),
            bursts: vec![(2, -1, 0.0)],
            burst_scale: Dist::Const([1.0; 3]),
            modules: vec![Module::Lifetime(Dist::Const([0.2, 0.0, 0.0]))],
            mesh_rot_active: false,
            has_dynamic: false,
            module_list: Vec::new(),
            notes: Vec::new(),
        };
        let (s, s2) = sub_uv(&e, 5.5);
        assert_eq!(s, [0.25, 0.25, 0.5, 0.25]);
        assert_eq!(s2, [0.25, 0.25, 0.5, 0.0]);
        // a 2-particle burst at t=0 living 0.2 s: still drawn on the 13th tick (relative time just past 1, killed
        // at the start of the next), gone on the 14th; the emitter is complete after 1 s
        e.interp = SubUv::None;
        let sys = Arc::new(System { path: String::new(), emitters: vec![e], delay: 0.0, notes: Vec::new() });
        let mut sim = Sim::new(sys);
        sim.step(1.0 / 60.0, Mat4::IDENTITY, false);
        assert_eq!(sim.particles(0).len(), 2);
        for _ in 0..12 {
            sim.step(1.0 / 60.0, Mat4::IDENTITY, false);
        }
        assert_eq!(sim.particles(0).len(), 2);
        sim.step(1.0 / 60.0, Mat4::IDENTITY, false);
        assert_eq!(sim.particles(0).len(), 0);
        for _ in 0..60 {
            sim.step(1.0 / 60.0, Mat4::IDENTITY, false);
        }
        assert!(sim.finished());
    }
}
