//! Runs a cooked CPU Niagara system the way UE 5.4 does (NiagaraSystemSimulation.cpp, NiagaraEmitterInstanceImpl.cpp),
//! on our VectorVM interpreter:
//!
//! per tick: system spawn (first tick) + system update on the system data set, with the instance-parameter data set
//! as input -> each emitter reads its execution state and spawn infos from the system data set, and its script
//! parameter stores get the system data set values bound by name -> particle update (existing particles, kept ones
//! compacted) -> particle spawn per spawn info (interpolated spawn scripts include the update).
//!
//! Constant tables, as the game binds them: system scripts [global, parameter store, literals]; particle scripts
//! [global, system, owner, emitter, parameter store, (the same five for the previous frame), literals].
//! Everything is deterministic for a given seed, so scrubbing = re-simulating from the effect's start.

use crate::niagara::{Di, Layout, Script, System};
use crate::vvm::{self, Buf, DataSet, ExtCall, Ins, Rand, Vm};
use anyhow::{Context, Result};
use glam::{Mat4, Quat, Vec3};
use std::sync::Arc;

pub const EXEC_ACTIVE: i32 = 0;
pub const EXEC_INACTIVE: i32 = 1;
pub const EXEC_INACTIVE_CLEAR: i32 = 2;
pub const EXEC_COMPLETE: i32 = 3;

struct Compiled {
    code: Vec<Ins>,
    ext_inputs: Vec<usize>,
}

fn compile(s: &Script) -> Result<Compiled> {
    let ext: Vec<usize> = s.ext.iter().map(|f| f.n_in + f.n_out).collect();
    Ok(Compiled {
        code: vvm::decode(&s.bytecode, &ext).with_context(|| format!("decode {} {}", s.name, s.usage))?,
        ext_inputs: s.ext.iter().map(|f| f.n_in).collect(),
    })
}

/// the typed per-frame buffers the particle scripts see (NiagaraTypes.h: FNiagara{Global,System,Owner,Emitter}Parameters)
#[derive(Clone, Default)]
struct Frame {
    global: Vec<u8>,
    system: Vec<u8>,
    owner: Vec<u8>,
}

fn put_f(b: &mut [u8], off: usize, v: f32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}
fn put_i(b: &mut [u8], off: usize, v: i32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

fn global_params(dt: f32, time: f32) -> Vec<u8> {
    let mut b = vec![0u8; 32];
    put_f(&mut b, 0, dt);
    put_f(&mut b, 4, dt);
    put_f(&mut b, 8, if dt > 0.0 { 1.0 / dt } else { 0.0 });
    put_f(&mut b, 12, time);
    put_f(&mut b, 16, time);
    put_i(&mut b, 20, 3); // QualityLevel: AJ on PC (Epic)
    b
}

fn system_params(age: f32, tick: i32, emitters: i32, alive: i32, particles: u32) -> Vec<u8> {
    let mut b = vec![0u8; 64];
    put_f(&mut b, 12, age);
    put_i(&mut b, 16, EXEC_ACTIVE);
    put_i(&mut b, 20, tick);
    put_i(&mut b, 24, emitters);
    put_i(&mut b, 28, alive);
    put_i(&mut b, 44, 1); // NumTimeSteps
    put_f(&mut b, 48, 1.0); // TimeStepFraction
    put_i(&mut b, 52, particles as i32);
    b
}

/// UE FMatrix44f is row-major with row vectors (translation in row 3): the same bytes as glam's column-major Mat4
fn put_m(b: &mut [u8], off: usize, m: &Mat4) {
    for (k, v) in m.to_cols_array().iter().enumerate() {
        put_f(b, off + k * 4, *v);
    }
}

fn owner_params(xf: &Mat4, vel: Vec3) -> Vec<u8> {
    let mut b = vec![0u8; 512];
    let (s, r, t) = xf.to_scale_rotation_translation();
    let inv = xf.inverse();
    let ns = Mat4::from_rotation_translation(r, t);
    put_m(&mut b, 0, xf);
    put_m(&mut b, 64, &inv);
    put_m(&mut b, 128, &xf.transpose());
    put_m(&mut b, 192, &inv.transpose());
    put_m(&mut b, 256, &ns);
    put_m(&mut b, 320, &ns.inverse());
    for (k, v) in [r.x, r.y, r.z, r.w].iter().enumerate() {
        put_f(&mut b, 384 + k * 4, *v);
    }
    let v3 = |b: &mut [u8], off: usize, v: Vec3| {
        put_f(b, off, v.x);
        put_f(b, off + 4, v.y);
        put_f(b, off + 8, v.z);
    };
    v3(&mut b, 400, t);
    v3(&mut b, 416, vel);
    v3(&mut b, 432, r * Vec3::X);
    v3(&mut b, 448, r * Vec3::Y);
    v3(&mut b, 464, r * Vec3::Z);
    v3(&mut b, 480, s);
    b
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SpawnInfo {
    pub count: i32,
    pub start_dt: f32,
    pub interval: f32,
    pub group: i32,
}

#[derive(Clone)]
pub struct EmitterState {
    pub particles: Buf,
    pub state: i32,
    pub spawn: Vec<SpawnInfo>,
    pub total_spawned: i32,
    pub age: f32,
    spawn_params: Vec<u8>,
    update_params: Vec<u8>,
    emitter_now: Vec<u8>,
    emitter_prev: Vec<u8>,
    ids: Vec<i32>,
    free_ids: Vec<i32>,
    id_tag: i32,
}

#[derive(Clone)]
pub struct Sim {
    pub sys: Arc<System>,
    compiled: Arc<Vec<Option<(Compiled, Compiled)>>>,
    sys_scripts: Arc<(Option<Compiled>, Option<Compiled>)>,
    pub layouts: Arc<Vec<Layout>>,
    sys_buf: Buf,
    sys_params: [Vec<u8>; 2],
    pub emitters: Vec<EmitterState>,
    pub time: f32,
    pub tick: i32,
    rand: Rand,
    prev: Frame,
    pub owner: Mat4,
    /// script errors (unsupported data interface functions etc.), once each
    pub warnings: Vec<String>,
}

impl Sim {
    pub fn new(sys: Arc<System>, seed: u32) -> Result<Sim> {
        let mut compiled = Vec::new();
        let mut layouts = Vec::new();
        let mut emitters = Vec::new();
        for e in &sys.emitters {
            let c = match (&e.spawn, &e.update) {
                (Some(s), Some(u)) if e.cpu && e.enabled => Some((compile(s)?, compile(u)?)),
                _ => None,
            };
            let attrs = e.spawn.as_ref().map(|s| s.attributes.clone()).unwrap_or_default();
            let l = Layout::build(&attrs);
            emitters.push(EmitterState {
                particles: Buf::new(l.floats, l.ints, 0),
                state: EXEC_ACTIVE,
                spawn: Vec::new(),
                total_spawned: 0,
                age: 0.0,
                spawn_params: e.spawn.as_ref().map(|s| s.param_data.clone()).unwrap_or_default(),
                update_params: e.update.as_ref().map(|s| s.param_data.clone()).unwrap_or_default(),
                emitter_now: vec![0; 32],
                emitter_prev: vec![0; 32],
                ids: Vec::new(),
                free_ids: Vec::new(),
                id_tag: 0,
            });
            compiled.push(c);
            layouts.push(l);
        }
        let ss = sys.sys_spawn.as_ref().map(compile).transpose()?;
        let su = sys.sys_update.as_ref().map(compile).transpose()?;
        let sp = [
            sys.sys_spawn.as_ref().map(|s| s.param_data.clone()).unwrap_or_default(),
            sys.sys_update.as_ref().map(|s| s.param_data.clone()).unwrap_or_default(),
        ];
        Ok(Sim {
            sys_buf: Buf::new(sys.sys_layout.floats, sys.sys_layout.ints, 0),
            sys,
            compiled: Arc::new(compiled),
            sys_scripts: Arc::new((ss, su)),
            layouts: Arc::new(layouts),
            sys_params: sp,
            emitters,
            time: 0.0,
            tick: 0,
            rand: Rand(seed),
            prev: Frame::default(),
            owner: Mat4::IDENTITY,
            warnings: Vec::new(),
        })
    }

    fn warn(&mut self, w: String) {
        if !self.warnings.contains(&w) {
            self.warnings.push(w);
        }
    }

    /// the system data set value of `name` as raw lanes (instance 0)
    fn sys_value(&self, name: &str) -> Option<Vec<u32>> {
        let (_, s, n) = self.sys.sys_layout.find(name)?;
        if self.sys_buf.n == 0 {
            return None;
        }
        let mut v = Vec::new();
        for k in 0..n.f {
            v.push(self.sys_buf.f[s.f + k][0].to_bits());
        }
        for k in 0..n.i {
            v.push(self.sys_buf.i[s.i + k][0] as u32);
        }
        Some(v)
    }

    /// instance-parameter data set for the system scripts (Engine.* values), by name
    fn instance_params(&self, l: &Layout) -> Buf {
        let mut b = Buf::new(l.floats, l.ints, 1);
        for (v, s, n) in &l.vars {
            let name = v.name.as_str();
            let em = |suffix: &str| {
                self.sys.emitters.iter().position(|e| format!("Engine.{}.{suffix}", e.unique) == name)
            };
            if let Some(i) = em("NumParticles") {
                b.i[s.i][0] = self.emitters[i].particles.n as i32;
            } else if em("SpawnCountScale").is_some() {
                b.f[s.f][0] = 1.0;
            } else if name == "Engine.Owner.ExecutionState" {
                b.i[s.i][0] = EXEC_ACTIVE;
            } else if name == "Engine.Owner.LODDistanceFraction" {
                b.f[s.f][0] = 0.0;
            } else if name == "Engine.Emitter.TotalSpawnedParticles" {
                b.i[s.i][0] = self.emitters.first().map(|e| e.total_spawned).unwrap_or(0);
            } else if n.f > 0 && n.i == 0 {
                // velocities and the rest: zero
            }
        }
        b
    }

    fn run_system(&mut self, which: usize, dt: f32, input: Option<Buf>) -> Result<Buf> {
        let sc = if which == 0 { &self.sys_scripts.0 } else { &self.sys_scripts.1 };
        let Some(c) = sc.as_ref() else { return Ok(input.unwrap_or_default()) };
        let script = if which == 0 { self.sys.sys_spawn.as_ref() } else { self.sys.sys_update.as_ref() }.unwrap();
        let l = if which == 0 { &self.sys.spawn_params_layout } else { &self.sys.update_params_layout };
        let ip = self.instance_params(l);
        let mut consts = global_params(dt, self.time);
        let mut params = self.sys_params[which].clone();
        if let Some((o, _)) = script.param("Engine.ExecutionCount") {
            put_i(&mut params, o, 1);
        }
        consts.extend_from_slice(&params[..script.param_size.min(params.len())]);
        consts.extend_from_slice(&script.literals);
        let mut out = Buf::new(self.sys.sys_layout.floats, self.sys.sys_layout.ints, 1);
        {
            let mut sets = [DataSet::new(input.as_ref(), Some(&mut out)), DataSet::new(Some(&ip), None)];
            let vm = Vm { code: &c.code, num_temp: script.num_temp, consts: &consts, ext_inputs: &c.ext_inputs };
            vm.run(1, 0, &mut sets, &mut self.rand, &mut |_| anyhow::bail!("system script calls a data interface"))?;
        }
        Ok(out)
    }

    /// emitter parameter store: copy the current half to PREV_, then bind system data set values by name
    fn bind_params(&self, ei: usize, script: &Script, store: &mut Vec<u8>, exec_count: i32) {
        let half = script.param_size;
        if script.interpolated() && store.len() >= half * 2 {
            let (a, b) = store.split_at_mut(half);
            b[..half].copy_from_slice(&a[..half]);
        }
        let unique = &self.sys.emitters[ei].unique;
        for (v, off) in &script.params {
            let Some(c) = v.comps() else { continue };
            if v.name.starts_with("PREV_") || *off + (c.f + c.i) * 4 > store.len() {
                continue;
            }
            if v.name == "Engine.ExecutionCount" {
                put_i(store, *off, exec_count);
                continue;
            }
            // names in the store are already resolved (Slash01001.SpawnRate); the system data set uses the same
            let alt = v.name.strip_prefix("Emitter.").map(|r| format!("{unique}.{r}"));
            if let Some(vals) = self.sys_value(&v.name).or_else(|| alt.and_then(|a| self.sys_value(&a))) {
                for (k, x) in vals.iter().enumerate() {
                    put_i(store, off + k * 4, *x as i32);
                }
            }
        }
    }

    pub fn emitter_count(&self) -> usize {
        self.emitters.len()
    }

    /// advance by dt seconds
    pub fn step(&mut self, dt: f32) -> Result<()> {
        // system scripts
        let first = self.tick == 0;
        if first {
            let spawned = self.run_system(0, dt, None)?;
            self.sys_buf = spawned;
            let upd = self.run_system(1, 0.0001, Some(self.sys_buf.clone()))?;
            self.sys_buf = upd;
        } else {
            let upd = self.run_system(1, dt, Some(self.sys_buf.clone()))?;
            self.sys_buf = upd;
        }
        let total: usize = self.emitters.iter().map(|e| e.particles.n).sum();
        let frame = Frame {
            global: global_params(dt, self.time),
            system: system_params(self.time, self.tick, self.emitters.len() as i32, self.emitters.len() as i32, total as u32),
            owner: owner_params(&self.owner, Vec3::ZERO),
        };
        if first {
            self.prev = frame.clone();
        }
        // emitters
        for ei in 0..self.emitters.len() {
            let unique = self.sys.emitters[ei].unique.clone();
            let state = self.sys_value(&format!("{unique}.ExecutionState")).map(|v| v[0] as i32).unwrap_or(EXEC_ACTIVE);
            let mut infos = Vec::new();
            for (v, s, _) in &self.sys.sys_layout.vars {
                if v.class == "NiagaraSpawnInfo" && v.name.starts_with(&format!("{unique}.")) && self.sys_buf.n > 0 {
                    infos.push(SpawnInfo {
                        count: self.sys_buf.i[s.i][0],
                        group: self.sys_buf.i[s.i + 1][0],
                        start_dt: self.sys_buf.f[s.f][0],
                        interval: self.sys_buf.f[s.f + 1][0],
                    });
                }
            }
            {
                let e = &mut self.emitters[ei];
                e.state = state;
                e.spawn = infos;
            }
            if self.compiled[ei].is_none() {
                continue;
            }
            if let Err(err) = self.step_emitter(ei, dt, &frame) {
                self.warn(format!("{}: {err:#}", self.sys.emitters[ei].name));
                self.emitters[ei].particles.resize(0);
            }
        }
        self.prev = frame;
        self.time += dt;
        self.tick += 1;
        Ok(())
    }

    fn consts(&self, script: &Script, frame: &Frame, em_now: &[u8], em_prev: &[u8], store: &[u8]) -> Vec<u8> {
        let half = script.param_size.min(store.len());
        let mut c = Vec::with_capacity(1400);
        c.extend_from_slice(&frame.global);
        c.extend_from_slice(&frame.system);
        c.extend_from_slice(&frame.owner);
        c.extend_from_slice(em_now);
        c.extend_from_slice(&store[..half]);
        if script.interpolated() {
            c.extend_from_slice(&self.prev.global);
            c.extend_from_slice(&self.prev.system);
            c.extend_from_slice(&self.prev.owner);
            c.extend_from_slice(em_prev);
            c.extend_from_slice(&store[half..(half * 2).min(store.len())]);
        }
        c.extend_from_slice(&script.literals);
        c
    }

    fn step_emitter(&mut self, ei: usize, dt: f32, frame: &Frame) -> Result<()> {
        let sys = self.sys.clone();
        let em = &sys.emitters[ei];
        let (spawn_s, update_s) = (em.spawn.as_ref().unwrap(), em.update.as_ref().unwrap());
        let compiled = self.compiled.clone();
        let (cs, cu) = compiled[ei].as_ref().unwrap();
        let layout = self.layouts[ei].clone();
        let state = self.emitters[ei].state;
        if state == EXEC_INACTIVE_CLEAR || state >= EXEC_COMPLETE {
            self.emitters[ei].particles.resize(0);
            return Ok(());
        }
        // emitter parameters (FNiagaraEmitterParameters)
        {
            let e = &mut self.emitters[ei];
            e.emitter_prev = e.emitter_now.clone();
            let mut b = vec![0u8; 32];
            put_i(&mut b, 0, e.particles.n as i32);
            put_i(&mut b, 4, e.total_spawned);
            put_f(&mut b, 8, 1.0);
            put_f(&mut b, 12, e.age);
            put_i(&mut b, 16, em.random_seed);
            put_i(&mut b, 20, 0);
            e.emitter_now = b;
            if self.tick == 0 {
                e.emitter_prev = e.emitter_now.clone();
            }
        }
        let dis = &sys.dis;
        let mut warn: Vec<String> = Vec::new();
        let mut call_di = |script: &Script, call: ExtCall| -> Result<()> {
            let f = &script.ext[call.func];
            let di = f.di.and_then(|i| dis.get(&i));
            match (f.name.as_str(), di) {
                (n, Some(d @ Di::Curve { elems, .. })) if n.starts_with("Sample") => {
                    let mut tmp = [0f32; 4];
                    for k in 0..call.n {
                        d.sample(f32::from_bits(call.inputs[0][k]), &mut tmp);
                        for (o, out) in call.outputs.iter_mut().enumerate().take(*elems) {
                            out[k] = tmp[o].to_bits();
                        }
                    }
                }
                (n, d) => warn.push(format!("unsupported data interface call {n} on {}", d.map(|d| d.class()).unwrap_or("?"))),
            }
            Ok(())
        };

        // update existing particles
        let orig = self.emitters[ei].particles.n;
        let mut out = Buf::new(layout.floats, layout.ints, 0);
        let mut store = std::mem::take(&mut self.emitters[ei].update_params);
        self.bind_params(ei, update_s, &mut store, orig as i32);
        if orig > 0 {
            let consts = self.consts(update_s, frame, &self.emitters[ei].emitter_now, &self.emitters[ei].emitter_prev, &store);
            let e = &mut self.emitters[ei];
            let mut ds = DataSet::new(Some(&e.particles), Some(&mut out));
            ds.id_table = Some(&mut e.ids);
            ds.free_ids = Some(&mut e.free_ids);
            ds.id_tag = e.id_tag;
            let mut sets = [ds];
            let vm = Vm { code: &cu.code, num_temp: update_s.num_temp, consts: &consts, ext_inputs: &cu.ext_inputs };
            vm.run(orig, 0, &mut sets, &mut self.rand, &mut |c| call_di(update_s, c))?;
            let kept = (sets[0].counter + 1).max(0) as usize;
            out.resize(kept);
        }
        self.emitters[ei].update_params = store;

        // spawn
        let mut store = std::mem::take(&mut self.emitters[ei].spawn_params);
        let infos = if state == EXEC_ACTIVE { self.emitters[ei].spawn.clone() } else { Vec::new() };
        let mut bound = false;
        for info in infos.iter().filter(|i| i.count > 0) {
            if !bound {
                self.bind_params(ei, spawn_s, &mut store, info.count);
                bound = true;
            }
            for (name, val) in [("SpawnInterval", info.interval.to_bits()), ("InterpSpawnStartDt", info.start_dt.to_bits())] {
                if let Some((o, _)) = spawn_s.param(&format!("{}.{name}", em.unique)) {
                    put_i(&mut store, o, val as i32);
                }
            }
            if let Some((o, _)) = spawn_s.param(&format!("{}.SpawnGroup", em.unique)) {
                put_i(&mut store, o, info.group);
            }
            if let Some((o, _)) = spawn_s.param("Engine.ExecutionCount") {
                put_i(&mut store, o, info.count);
            }
            {
                let e = &mut self.emitters[ei];
                put_i(&mut e.emitter_now, 4, e.total_spawned);
            }
            let consts = self.consts(spawn_s, frame, &self.emitters[ei].emitter_now, &self.emitters[ei].emitter_prev, &store);
            let e = &mut self.emitters[ei];
            let base = out.n;
            let n = info.count as usize;
            out.resize(base + n);
            let mut ds = DataSet::new(None, Some(&mut out));
            ds.output_offset = base;
            ds.id_table = Some(&mut e.ids);
            ds.free_ids = Some(&mut e.free_ids);
            ds.id_tag = e.id_tag;
            let mut sets = [ds];
            let vm = Vm { code: &cs.code, num_temp: spawn_s.num_temp, consts: &consts, ext_inputs: &cs.ext_inputs };
            vm.run(n, 0, &mut sets, &mut self.rand, &mut |c| call_di(spawn_s, c))?;
            let written = (sets[0].counter + 1).max(0) as usize;
            out.resize(base + written);
            e.total_spawned += n as i32;
        }
        if !bound {
            self.bind_params(ei, spawn_s, &mut store, 0);
        }
        self.emitters[ei].spawn_params = store;
        let e = &mut self.emitters[ei];
        e.particles = out;
        e.age += dt;
        e.id_tag += 1;
        for w in warn {
            self.warn(format!("{}: {w}", em.name));
        }
        Ok(())
    }

    /// float components of a particle attribute (e.g. "Position" -> 3), None if the emitter has no such attribute
    pub fn attr(&self, ei: usize, name: &str) -> Option<Vec<&[f32]>> {
        let (_, s, n) = self.layouts[ei].find(name)?;
        Some((0..n.f).map(|k| self.emitters[ei].particles.f[s.f + k].as_slice()).collect())
    }

    pub fn attr_i(&self, ei: usize, name: &str) -> Option<&[i32]> {
        let (_, s, n) = self.layouts[ei].find(name)?;
        (n.i > 0).then(|| self.emitters[ei].particles.i[s.i].as_slice())
    }
}

/// one drawable particle of a mesh/sprite renderer, in the system's local space
#[derive(Clone, Copy, Debug)]
pub struct Particle {
    pub pos: Vec3,
    pub rot: Quat,
    pub scale: Vec3,
    pub color: [f32; 4],
    pub dyn0: [f32; 4],
    /// bit k: the emitter writes DynamicMaterialParameter set k
    pub dyn_mask: u32,
    pub age01: f32,
    /// sprite renderers: size (full width, height), rotation (degrees), sub-UV image index, velocity
    pub sprite_size: [f32; 2],
    pub sprite_rot: f32,
    pub sub_image: f32,
    pub vel: Vec3,
}

impl Sim {
    /// every emitter has stopped (inactive, complete or disabled) and has no particles left
    pub fn finished(&self) -> bool {
        self.emitters.iter().all(|e| e.state != 0 && e.particles.n == 0)
    }

    /// the particles of emitter ei as its renderers read them (bindings: the default particle attributes)
    pub fn particles(&self, ei: usize) -> Vec<Particle> {
        let n = self.emitters[ei].particles.n;
        let pos = self.attr(ei, "Position");
        let rot = self.attr(ei, "MeshOrientation");
        let scale = self.attr(ei, "Scale");
        let ssize = self.attr(ei, "SpriteSize");
        let col = self.attr(ei, "Color");
        let dynp = self.attr(ei, "DynamicMaterialParameter");
        let age = self.attr(ei, "NormalizedAge");
        // the first sprite renderer's bindings, else the first mesh renderer's (a binding names its attribute in
        // DataSetName, else the default)
        let rs = &self.sys.emitters[ei].renderers;
        let sr = rs.iter().find(|r| r.enabled && r.kind == "Sprite").or_else(|| rs.iter().find(|r| r.enabled && r.kind == "Mesh"));
        let bound = |b: &str, d: &str| {
            let n = sr.and_then(|r| r.props[b]["DataSetName"].as_str()).unwrap_or(d).to_string();
            self.attr(ei, &n)
        };
        let srot = bound("SpriteRotationBinding", "SpriteRotation");
        let sub = bound("SubImageIndexBinding", "SubImageIndex");
        let vel = bound("VelocityBinding", "Velocity");
        let ssize = bound("SpriteSizeBinding", "SpriteSize").or(ssize);
        let mut dyn_mask = dynp.is_some() as u32;
        for (k, n) in ["DynamicMaterialParameter1", "DynamicMaterialParameter2", "DynamicMaterialParameter3"].iter().enumerate() {
            if self.attr(ei, n).is_some() {
                dyn_mask |= 2 << k;
            }
        }
        (0..n)
            .map(|k| {
                let g = |a: &Option<Vec<&[f32]>>, c: usize, d: f32| a.as_ref().and_then(|v| v.get(c)).map(|v| v[k]).unwrap_or(d);
                Particle {
                    pos: Vec3::new(g(&pos, 0, 0.0), g(&pos, 1, 0.0), g(&pos, 2, 0.0)),
                    rot: Quat::from_xyzw(g(&rot, 0, 0.0), g(&rot, 1, 0.0), g(&rot, 2, 0.0), g(&rot, 3, 1.0)).normalize(),
                    scale: if scale.is_some() {
                        Vec3::new(g(&scale, 0, 1.0), g(&scale, 1, 1.0), g(&scale, 2, 1.0))
                    } else {
                        Vec3::new(g(&ssize, 0, 1.0), g(&ssize, 1, 1.0), 1.0)
                    },
                    color: [g(&col, 0, 1.0), g(&col, 1, 1.0), g(&col, 2, 1.0), g(&col, 3, 1.0)],
                    dyn0: [g(&dynp, 0, 0.0), g(&dynp, 1, 0.0), g(&dynp, 2, 0.0), g(&dynp, 3, 0.0)],
                    dyn_mask,
                    age01: g(&age, 0, 0.0),
                    sprite_size: [g(&ssize, 0, 50.0), g(&ssize, 1, 50.0)],
                    sprite_rot: g(&srot, 0, 0.0),
                    sub_image: g(&sub, 0, 0.0),
                    vel: Vec3::new(g(&vel, 0, 0.0), g(&vel, 1, 0.0), g(&vel, 2, 0.0)),
                }
            })
            .collect()
    }
}
