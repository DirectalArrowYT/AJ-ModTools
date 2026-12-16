//! Training stage, phase 1 (DESIGN.md 9d): run a move's Lua the way the game does, on a 60 fps clock.
//!
//! The VM is sandboxed (no io/os/debug/package, no file loading from Lua; `doscript` only reads the game
//! scripts from the cache). It loads Common/Battle/Initial.lua and the fighter's Battle/Initial.lua like the
//! game, calls `OnBeginFunction_ActionAttack<X>`, then the game's own scheduler (`Tick_ActionScript` from
//! ActionCommon.lua) once per frame. Native calls are answered by the stand-in API below. Every native is
//! tagged with how much we know about it: `db` (reads the move's DB), `model` (behaviour known from the
//! data or the research notes), `approx` (our own model, not measured against the game) or `stub` (unknown:
//! returns a default, and is listed as such). Nothing unknown is answered silently.

use crate::data::{Montage, Notify};
use crate::dummy::{self, DFrame, Dummy, DummyOpts, Hit, Sphere};
use anyhow::{bail, Result};
use glam::Vec3;
use mlua::{HookTriggers, Lua, LuaOptions, MultiValue, StdLib, Table, Value as LV, VmState};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// mlua errors aren't Send (no `send` feature): carry them as text
trait Lx<T> {
    fn lx(self) -> Result<T>;
}

impl<T> Lx<T> for mlua::Result<T> {
    fn lx(self) -> Result<T> {
        self.map_err(|e| anyhow::anyhow!("{e}"))
    }
}

pub const DT: f32 = 1.0 / 60.0;
/// facing direction in mesh space (UE fighters face +Y in their mesh; root motion of a forward jab grows +Y)
pub const FWD: Vec3 = Vec3::Y;
/// instructions one frame may run before the sim calls it a runaway loop
const BUDGET: u64 = 5_000_000;

/// one montage the move played, with what the viewport needs to pose it
pub struct Loaded {
    pub key: String,
    pub montage: Montage,
    /// montage + clip notifies in montage time (with the project's timing edits)
    pub notifies: Vec<Notify>,
    pub clips: Vec<crate::Clip>,
}

impl Loaded {
    fn name(&self) -> String {
        crate::import::slug(&self.montage.path)
    }
    /// root bone translation (mesh space) at montage time t: (segment index, position); None when the clip
    /// keys no root motion
    pub fn root_at(&self, t: f32) -> Option<(usize, Vec3)> {
        let i = self.clips.iter().position(|c| t >= c.seg.start_pos && t < c.seg.start_pos + c.seg.len())
            .or(if self.clips.is_empty() { None } else { Some(self.clips.len() - 1) })?;
        let c = &self.clips[i];
        let (a, map) = c.anim.as_ref()?;
        let tr = &a.tracks[map.first().copied().flatten()?];
        if tr.pos.len() < 2 {
            return None;
        }
        let ct = c.seg.clip_time(t.min(c.seg.start_pos + c.seg.len()));
        Some((i, tr.sample_pos(ct * a.fps)?))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Press {
    /// the move's button pressed every frame (combo strings play through)
    Mash,
    None,
    /// pressed on these sim frames (one-based)
    At(Vec<u32>),
}

/// the inputs scripts branch on (DESIGN.md section 4)
#[derive(Clone, Debug, PartialEq)]
pub struct Opts {
    pub ground: bool,
    pub press: Press,
    /// frames the move's button stays held (IsReleaseLawButton turns true after)
    pub hold: u32,
    pub hit: bool,
    pub blocked: bool,
    pub rising: bool,
    /// opponent distance in cm, straight ahead (no dummy yet: it doesn't move)
    pub target_dist: f32,
    pub max_frames: u32,
    /// phase 2: a dummy stands at target_dist; hit/blocked then come from real hit tests
    pub dummy: Option<DummyOpts>,
}

impl Default for Opts {
    fn default() -> Self {
        Opts { ground: true, press: Press::Mash, hold: 0, hit: false, blocked: false, rising: false, target_dist: 200.0, max_frames: 600, dummy: None }
    }
}

impl Opts {
    pub fn describe(&self) -> String {
        let press = match &self.press {
            Press::Mash => "mash".to_string(),
            Press::None => "none".to_string(),
            Press::At(v) => v.iter().map(|f| format!("f{f}")).collect::<Vec<_>>().join(","),
        };
        let hit = match &self.dummy {
            Some(d) => d.describe(),
            None => (if self.hit { "on hit" } else if self.blocked { "on block" } else { "whiff" }).to_string(),
        };
        format!(
            "{}, press {press}, hold {}f, {hit}{}, target {} cm",
            if self.ground { "ground" } else { "air" },
            self.hold,
            if self.rising { ", Rising" } else { "" },
            self.target_dist
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fid {
    Db,
    Model,
    Approx,
    Stub,
}

impl Fid {
    pub fn tag(self) -> &'static str {
        match self {
            Fid::Db => "db",
            Fid::Model => "model",
            Fid::Approx => "approx",
            Fid::Stub => "stub",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Call {
    pub fid: Fid,
    pub count: u32,
    pub first: u32,
    pub ret: String,
}

#[derive(Clone, Debug, Default)]
pub struct Frame {
    /// one-based sim frame
    pub n: u32,
    /// index into Run::montages
    pub anim: Option<usize>,
    /// montage time at the start of the frame, and the frame's one-based number inside the montage
    pub mt: f32,
    pub mframe: u32,
    /// montage seconds per game frame / DT (play rate x ANS_AnimSpeed x SetAnimationSpeed)
    pub rate: f32,
    pub step: Option<i32>,
    /// AttackParam row the step reads (`<X>_Ground_<step+1>`)
    pub row: String,
    /// an ANS_AttackMelee window overlaps this frame
    pub hit: bool,
    /// notify windows (ANS_*) overlapping this frame
    pub windows: Vec<String>,
    /// what happened: Lua calls of interest, notifies fired
    pub events: Vec<String>,
    /// stub natives called this frame
    pub stubs: Vec<String>,
    pub pos: Vec3,
    pub ground: bool,
    /// the attacker is in hit stop this frame (anim and movement frozen)
    pub freeze: bool,
    pub dummy: Option<DFrame>,
    /// index into Run::hits of the hit landed this frame
    pub dhit: Option<usize>,
    /// projectiles alive this frame
    pub prj: Vec<PFrame>,
}

pub struct Run {
    pub attack: String,
    pub opts: Opts,
    pub frames: Vec<Frame>,
    pub montages: Vec<Arc<Loaded>>,
    pub calls: Vec<(String, Call)>,
    pub log: Vec<String>,
    pub errors: Vec<String>,
    pub notes: Vec<String>,
    pub end: String,
    /// the frame the move ended on (SetFinishAndShiftAction, or its coroutine ending)
    pub end_frame: Option<u32>,
    /// hits on the dummy
    pub hits: Vec<Hit>,
    pub hp: Option<f32>,
}

/// hitbox spheres of the move at (montage, montage time, step, air), in the attacker's space with the sim
/// position at the origin (the root motion already taken out, as the viewport poses it)
pub type HitFn<'a> = dyn Fn(&Loaded, f32, i32, bool) -> Vec<Sphere> + 'a;
/// a projectile as its Prj file sets it up (DESIGN.md 9d layer 3)
#[derive(Clone, Debug, Default)]
pub struct PrjSpec {
    /// where it launches from: its collision socket on the attacker at the spawn pose (the root when None),
    /// attacker space with the sim position at the origin. The 弾 entry's launch offset goes on top
    pub at: Vec3,
    /// hit spheres around the projectile (their radius is scaled by `scale`)
    pub spheres: Vec<Sphere>,
    /// seconds of projectile time: collision delay and active time (0 = until death), 寿命, end motion
    pub delay: f32,
    pub active: f32,
    pub life: f32,
    pub end: f32,
    /// スケール: start, end, seconds, easing and its exponent
    pub scale: (f32, f32, f32, String, f32),
    /// 加速性能 and the horizontal / vertical homing
    pub accel: f32,
    pub homing: (f32, f32),
    /// 死亡条件 キャラクタにヒットしたら死亡
    pub die_on_hit: bool,
    /// 死亡条件 背景（壁）にヒットしたら死亡
    pub die_on_wall: bool,
    /// 仕様用途 Melee (else FlyingWeapon): who takes the attacker's hit slow
    pub melee: bool,
    /// 生成時補完ヒット: a hit on the spawn frame
    pub spawn_hit: bool,
}

impl PrjSpec {
    pub fn scale_at(&self, tau: f32) -> f32 {
        let (a, b, t, ease, k) = &self.scale;
        if *t <= 0.0 {
            return *b;
        }
        let x = (tau / t).clamp(0.0, 1.0);
        let e = match ease.as_str() {
            "SinusoidalOut" => (x * std::f32::consts::FRAC_PI_2).sin(),
            "SinusoidalIn" => 1.0 - (x * std::f32::consts::FRAC_PI_2).cos(),
            "EaseIn" => x.powf(k.max(1e-3)),
            "EaseOut" => 1.0 - (1.0 - x).powf(k.max(1e-3)),
            _ => x,
        };
        a + (b - a) * e
    }
    /// collisions on at projectile time `tau`
    pub fn hits_at(&self, tau: f32) -> bool {
        // a collision delay counts from the frame after the spawn (fitted on q1's 0.05 s: its first active
        // frame is 4 f after the spawn, not 3; q2's zero delay hits on the spawn frame)
        let on = if self.delay > 0.0 { self.delay + DT } else { 0.0 };
        tau >= on - 1e-6 && tau < self.life - 1e-6 && (self.active <= 0.0 || tau < on + self.active - 1e-6)
    }
}

/// a projectile's setup at spawn, from the montage pose at that time
pub type PrjFn<'a> = dyn Fn(&Loaded, f32, &str) -> Option<PrjSpec> + 'a;

/// a projectile on one frame
#[derive(Clone, Debug, Default)]
pub struct PFrame {
    pub id: u32,
    pub name: String,
    pub pos: Vec3,
    /// the largest hit sphere's radius this frame
    pub r: f32,
    /// collisions on
    pub active: bool,
    /// it hit the dummy this frame
    pub hit: bool,
}

/// a live projectile
#[derive(Clone)]
struct Live {
    id: u32,
    name: String,
    spec: PrjSpec,
    pos: Vec3,
    /// projectile time (s): it runs slow through the projectile's own hit slow
    tau: f32,
    slow: u32,
    /// frames since the spawn; its 弾 spawn wait (s)
    age: u32,
    wait: f32,
    step: Option<i32>,
}

/// measured (q2's three projectiles, the scale curve): a projectile's clock runs at this rate in its hit slow
/// the stage wall plane past the dummy's wall stop (half the 76 cm contact gap)
const PRJ_WALL_PAD: f32 = 38.0;
/// (see above) a projectile's hit-slow clock rate
pub const PRJ_SLOW_RATE: f32 = 0.02;

/// everything a run reads
pub struct Setup<'a> {
    pub pl: String,
    pub attack: String,
    /// script roots, highest priority first; each holds HeroGame/Content/Script/...
    pub roots: Vec<PathBuf>,
    /// a Deluxe clone: (clone PlNN, base PlNN); the clone's missing scripts come from the base
    pub clone_of: Option<(String, String)>,
    pub action_param: Value,
    pub attack_param: Value,
    pub table: BTreeMap<String, String>,
    pub opts: Opts,
    pub damage_param: Value,
    /// needed for the dummy's hit test (the skeleton poses the hitboxes)
    pub hitboxes: Option<&'a HitFn<'a>>,
    pub projectiles: Option<&'a PrjFn<'a>>,
    /// played live (the Play tab): the pad drives the button, frames stream out as they are made
    pub live: Option<&'a LiveHooks<'a>>,
}

/// the pad on one frame, for a live run
#[derive(Clone, Copy, Debug, Default)]
pub struct LiveIn {
    /// the move's button went down this frame
    pub pressed: bool,
    /// the move's button is held
    pub held: bool,
}

/// a live run's hooks: `input` is called at the start of each frame (it paces the run to real time) and returns
/// the pad, or None to stop the move there (a cancel into another move, or the player left); `emit` gets each
/// frame as soon as it is made, with the montages and hits so far
pub struct LiveHooks<'a> {
    pub input: &'a dyn Fn(u32) -> Option<LiveIn>,
    pub emit: &'a dyn Fn(&Frame, &[Arc<Loaded>], &[Hit], &[String]),
}

pub type Loader<'a> = dyn FnMut(&str) -> Result<Arc<Loaded>> + 'a;

#[derive(Clone, Copy)]
struct Ramp {
    a: f32,
    b: f32,
    time: f32,
    t0: f32,
}

impl Ramp {
    fn at(&self, e: f32) -> f32 {
        if self.time <= 0.0 {
            self.b
        } else {
            self.a + (self.b - self.a) * ((e - self.t0) / self.time).clamp(0.0, 1.0)
        }
    }
    fn same(&self, a: f32, b: f32, time: f32) -> bool {
        self.a == a && self.b == b && self.time == time
    }
}

struct St {
    opts: Opts,
    attack: String,
    action_param: Value,
    attack_param: Value,
    table: BTreeMap<String, String>,
    n: u32,
    elapsed: f32,
    /// montage keys -> loaded index; requests the loader must serve between ticks
    want: Option<String>,
    montages: Vec<Arc<Loaded>>,
    keys: BTreeMap<String, usize>,
    cur: Option<usize>,
    mt: f32,
    mframe: u32,
    finished: bool,
    anim_override: Option<f32>,
    play_rate: f32,
    // one-tick flags set by the previous frame's montage advance
    change_section: bool,
    turn_end: bool,
    step: Option<i32>,
    attack_count: i32,
    pos: Vec3,
    start: Vec3,
    on_ground: bool,
    h: Option<Ramp>,
    v: Option<Ramp>,
    pressed_pending: bool,
    /// the pad this frame on a live run
    live_in: Option<LiveIn>,
    /// tracking speed of the current step (SetAttackSpeedHByDistance)
    track_v: Option<f32>,
    /// the step's AN_DisabledHoming has fired: an air move stops homing on the dummy
    homing_off: bool,
    finish: Option<String>,
    events: Vec<String>,
    stubs_now: Vec<String>,
    calls: BTreeMap<String, Call>,
    log: Vec<String>,
    errors: Vec<String>,
    notes: Vec<String>,
    dummy: Option<Dummy>,
    /// attacker hit-stop frames left
    freeze: u32,
    /// steps whose attack hit / was blocked
    hit_steps: std::collections::BTreeSet<i32>,
    blocked_steps: std::collections::BTreeSet<i32>,
    /// projectiles reserved this frame (their names) and the live ones: spheres, frames left, step
    prj_new: Vec<(String, Vec3, f32, f32, Option<i32>)>,
    /// the reserve notify's time this frame (frame number + its fraction of the frame)
    prj_t: f32,
    prj_id: u32,
    /// the speed left over when tracking ends (追従終了時 慣性): added to the Lua speed until it decays
    inertia: Option<Ramp>,
    prj_live: Vec<Live>,
}

impl St {
    fn note_call(&mut self, name: &str, fid: Fid, ret: &str) {
        let n = self.n;
        let c = self.calls.entry(name.to_string()).or_insert(Call { fid, count: 0, first: n, ret: ret.to_string() });
        c.count += 1;
        if fid == Fid::Stub && !self.stubs_now.iter().any(|s| s == name) {
            self.stubs_now.push(name.to_string());
        }
    }
    fn note(&mut self, s: impl Into<String>) {
        let s = s.into();
        if !self.notes.contains(&s) {
            self.notes.push(s);
        }
    }
    fn dist(&self) -> f32 {
        if let Some(d) = &self.dummy {
            return (d.pos - self.pos).dot(FWD);
        }
        (self.start + FWD * self.opts.target_dist - self.pos).dot(FWD)
    }
    /// the distance the tracking natives compare with 停止距離: with a dummy, the gap between the two
    /// capsules (measured: the Pl02 jab ends its tracking while pushing a dummy whose centre stays 76 cm
    /// away, which a centre distance would never bring under its 50 cm stop distance)
    /// the montage still has an AN_SetAirialState notify ahead: a ground move that lifts off there
    fn airial_pending(&self) -> bool {
        self.montage().is_some_and(|m| m.notifies.iter().any(|n| !n.removed && n.name == "AN_SetAirialState" && n.t >= self.mt))
    }
    fn track_dist(&self) -> f32 {
        if self.dummy.is_some() {
            return self.dist() - dummy::push_gap();
        }
        self.dist()
    }
    /// the move's current ActionAttackParam step (`<X>.地上[i]` / `<X>.空中[i]`)
    fn aap_step(&self) -> Option<&Value> {
        let s = self.step.unwrap_or(0).max(0) as usize;
        let root = self.action_param.get(&self.attack)?;
        let order = if self.opts.ground { ["地上", "空中"] } else { ["空中", "地上"] };
        order.iter().find_map(|k| root.get(*k).and_then(|l| l.get(s)))
    }
    fn tracking(&self, key: &str) -> Option<&Value> {
        self.aap_step()?.get("追従")?.get(key)
    }
    fn row(&self) -> String {
        let Some(s) = self.step else { return String::new() };
        let order = if self.opts.ground { ["Ground", "Air"] } else { ["Air", "Ground"] };
        for g in order {
            let k = format!("{}_{}_{}", self.attack, g, s + 1);
            if self.attack_param.get(&k).is_some() {
                return k;
            }
        }
        format!("{}_{}_{} (no row)", self.attack, order[0], s + 1)
    }
    fn montage(&self) -> Option<&Arc<Loaded>> {
        self.cur.map(|i| &self.montages[i])
    }
    /// montage seconds advanced per game frame
    /// montage time one game frame after `self.mt`: real time runs at 60 fps and each ANS_AnimSpeed edge
    /// changes the rate mid-frame (as the timeline's frame numbers do). A SetAnimationSpeed override holds until
    /// the next ANS_AnimSpeed edge. Returns (time, the override ended)
    fn next_mt(&self) -> (f32, bool) {
        let Some(m) = self.montage() else { return (self.mt, false) };
        let mo = &m.montage;
        let (mut t, mut left, mut ov, mut ended) = (self.mt, DT, self.anim_override, false);
        for _ in 0..32 {
            let r = self.play_rate * ov.unwrap_or(mo.speed_at(t + 1e-6));
            if r <= 0.0 {
                break;
            }
            let edge = mo.speeds.iter().flat_map(|&(a, b, _)| [a, b]).filter(|&e| e > t + 1e-6).fold(f32::INFINITY, f32::min);
            let need = (edge - t) / r;
            if left <= need {
                t += left * r;
                break;
            }
            t = edge;
            left -= need;
            if ov.take().is_some() {
                ended = true;
            }
        }
        (t, ended)
    }
    fn button_pressed(&self) -> bool {
        if let Some(l) = self.live_in {
            return l.pressed;
        }
        match &self.opts.press {
            Press::Mash => true,
            Press::None => false,
            Press::At(v) => v.contains(&self.n),
        }
    }
    /// a notify state is open when the script ticks: its begin fired during an earlier frame's anim advance
    /// (the game ticks Lua, then advances the anim) and its end has not
    fn window_open(&self, name: &str) -> bool {
        let Some(m) = self.montage() else { return false };
        let t = self.mt;
        m.notifies.iter().any(|n| !n.removed && n.name == name && n.t <= t + 1e-6 && n.t + n.dur > t + 1e-6)
    }
}

fn num(a: &[LV], i: usize) -> f32 {
    match a.get(i) {
        Some(LV::Integer(n)) => *n as f32,
        Some(LV::Number(n)) => *n as f32,
        Some(LV::String(s)) => s.to_string_lossy().trim().parse().unwrap_or(0.0),
        Some(LV::Boolean(b)) => *b as i32 as f32,
        _ => 0.0,
    }
}

fn text(a: &[LV], i: usize) -> String {
    match a.get(i) {
        Some(LV::String(s)) => s.to_string_lossy(),
        Some(LV::Integer(n)) => n.to_string(),
        Some(LV::Number(n)) => n.to_string(),
        Some(LV::Boolean(b)) => b.to_string(),
        Some(LV::Nil) | None => "nil".into(),
        Some(v) => v.type_name().to_string(),
    }
}

fn args_text(a: &[LV]) -> String {
    a.iter()
        .enumerate()
        .map(|(i, v)| match v {
            LV::String(_) => format!("\"{}\"", text(a, i)),
            _ => text(a, i),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// what a stub returns: Is*/Check*/Can* -> false, Get* -> 0, else nothing
fn stub_default(name: &str) -> LV {
    // Lua treats 0 as true: flag-like getters (GetEnable*, GetIs*, ..) must default to false, not 0
    let flag = |n: &str| ["Is", "Check", "Can", "Has", "Enable", "Disable", "Use"].iter().any(|p| n.starts_with(p));
    if flag(name) || name.strip_prefix("Get").is_some_and(flag) {
        LV::Boolean(false)
    } else if name.starts_with("Get") {
        LV::Number(0.0)
    } else {
        LV::Nil
    }
}

fn lv_text(v: &LV) -> String {
    match v {
        LV::Nil => "nil".into(),
        LV::Boolean(b) => b.to_string(),
        LV::Number(n) => format!("{n}"),
        LV::Integer(n) => n.to_string(),
        LV::String(s) => format!("\"{}\"", s.to_string_lossy()),
        v => v.type_name().into(),
    }
}

/// a DB value by Lua path `Melee.地上[1].速度.垂直.初期速度`
fn db_path<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = v;
    for part in path.split('.') {
        let (key, idx) = match part.find('[') {
            Some(p) => (&part[..p], Some(&part[p..])),
            None => (part, None),
        };
        if !key.is_empty() {
            cur = cur.get(key)?;
        }
        if let Some(idx) = idx {
            for i in idx.split('[').filter(|s| !s.is_empty()) {
                cur = cur.get(i.trim_end_matches(']').parse::<usize>().ok()?)?;
            }
        }
    }
    Some(cur)
}

fn json_num(v: &Value) -> Option<f32> {
    match v {
        Value::Number(n) => n.as_f64().map(|x| x as f32),
        Value::String(s) => s.trim().parse().ok().or(match s.as_str() {
            "True" | "true" => Some(1.0),
            "False" | "false" => Some(0.0),
            _ => None,
        }),
        Value::Bool(b) => Some(*b as i32 as f32),
        _ => None,
    }
}

type Native = Box<dyn Fn(&Lua, &mut St, &[LV]) -> mlua::Result<LV>>;

struct Api {
    lua: Lua,
    st: Rc<RefCell<St>>,
}

impl Api {
    fn table(&self, name: &str) -> mlua::Result<Table> {
        let g = self.lua.globals();
        if let Ok(t) = g.raw_get::<Table>(name) {
            return Ok(t);
        }
        let t = self.lua.create_table()?;
        stub_meta(&self.lua, &t, name, &self.st)?;
        g.raw_set(name, &t)?;
        Ok(t)
    }

    fn def(&self, tname: &str, name: &str, fid: Fid, f: impl Fn(&Lua, &mut St, &[LV]) -> mlua::Result<LV> + 'static) -> mlua::Result<()> {
        let t = self.table(tname)?;
        let st = self.st.clone();
        let full = if tname.is_empty() { name.to_string() } else { format!("{tname}.{name}") };
        let f: Native = Box::new(f);
        let func = self.lua.create_function(move |lua, args: MultiValue| {
            let args: Vec<LV> = args.into_iter().collect();
            let mut s = st.borrow_mut();
            let r = f(lua, &mut s, &args)?;
            let rt = lv_text(&r);
            s.note_call(&full, fid, &rt);
            Ok(r)
        })?;
        t.raw_set(name, func)
    }

    /// a function returning a fixed value
    fn konst(&self, tname: &str, name: &str, fid: Fid, v: LV) -> mlua::Result<()> {
        self.def(tname, name, fid, move |_, _, _| Ok(v.clone()))
    }
}

/// unknown functions on an API table: logged stubs with a default return
fn stub_meta(lua: &Lua, t: &Table, tname: &str, st: &Rc<RefCell<St>>) -> mlua::Result<()> {
    let mt = lua.create_table()?;
    let st = st.clone();
    let tname = tname.to_string();
    mt.raw_set(
        "__index",
        lua.create_function(move |lua, (t, k): (Table, String)| {
            let full = format!("{tname}.{k}");
            let st2 = st.clone();
            let kk = k.clone();
            let f = lua.create_function(move |_, args: MultiValue| {
                let args: Vec<LV> = args.into_iter().collect();
                let r = stub_default(&kk);
                let mut s = st2.borrow_mut();
                let rt = lv_text(&r);
                s.note_call(&full, Fid::Stub, &rt);
                let _ = args;
                Ok(r)
            })?;
            t.raw_set(k, &f)?;
            Ok(f)
        })?,
    )?;
    t.set_metatable(Some(mt));
    Ok(())
}

fn b(v: bool) -> LV {
    LV::Boolean(v)
}
fn n(v: f32) -> LV {
    LV::Number(v as f64)
}

/// the stand-in engine API
fn install(api: &Api, setup: &Setup) -> mlua::Result<()> {
    let lua = &api.lua;
    let g = lua.globals();
    // sandbox: nothing that touches files or the OS
    for k in ["dofile", "loadfile", "load", "require", "collectgarbage"] {
        g.raw_set(k, LV::Nil)?;
    }
    let pkg = lua.create_table()?;
    pkg.raw_set("path", "")?;
    pkg.raw_set("loaded", lua.create_table()?)?;
    g.raw_set("package", pkg)?;
    g.raw_set("str", lua.create_function(|lua, v: LV| -> mlua::Result<String> {
        Ok(match v {
            LV::String(s) => s.to_string_lossy(),
            v => lua.globals().get::<mlua::Function>("tostring")?.call::<String>(v)?,
        })
    })?)?;
    {
        let st = api.st.clone();
        g.raw_set("printf", lua.create_function(move |_, a: MultiValue| {
            let a: Vec<LV> = a.into_iter().collect();
            let mut s = st.borrow_mut();
            if s.log.len() < 2000 {
                let n = s.n;
                s.log.push(format!("f{n} printf {}", args_text(&a)));
            }
            Ok(())
        })?)?;
    }
    // undefined globals read as nil, as in the game; Pl<N><Name> class tables are fighters' native APIs: stubs
    {
        let st = api.st.clone();
        let mt = lua.create_table()?;
        mt.raw_set("__index", lua.create_function(move |lua, (_g, k): (Table, LV)| {
            let LV::String(k) = k else { return Ok(LV::Nil) };
            let k = k.to_string_lossy();
            let is_class = k.starts_with("Pl") && k[2..].chars().next().is_some_and(|c| c.is_ascii_digit());
            if is_class {
                let t = lua.create_table()?;
                stub_meta(lua, &t, &k, &st)?;
                lua.globals().raw_set(k.as_str(), &t)?;
                return Ok(LV::Table(t));
            }
            Ok(LV::Nil)
        })?)?;
        g.set_metatable(Some(mt));
    }

    let pl = setup.pl.clone();
    let chara = format!("Character.Player.{pl}.");
    api.konst("characterbase", "GetCharaScriptPath", Fid::Model, LV::String(lua.create_string(&chara)?))?;
    api.konst("characterbase", "GetCommonScriptPath", Fid::Model, LV::String(lua.create_string("Character.Player.Common.")?))?;
    api.konst("characterbase", "IsSidekick", Fid::Model, b(false))?;
    api.def("characterbase", "EnsureMessage", Fid::Model, |_, s, a| {
        let n = s.n;
        s.errors.push(format!("f{n}: script error: {}", text(a, 0)));
        Ok(LV::Nil)
    })?;
    api.konst("core", "GetContentRoot", Fid::Model, LV::String(lua.create_string("")?))?;
    api.def("core", "Print", Fid::Model, |_, s, a| {
        if s.log.len() < 2000 {
            let n = s.n;
            s.log.push(format!("f{n} {}", text(a, 0)));
        }
        Ok(LV::Nil)
    })?;
    api.def("action", "LogPrint", Fid::Model, |_, s, a| {
        if s.log.len() < 2000 {
            let n = s.n;
            s.log.push(format!("f{n} {}", text(a, 0)));
        }
        Ok(LV::Nil)
    })?;

    // ---- the move: DB step and montage
    api.def("Attack", "InitializeActionAttack", Fid::Model, |_, s, a| {
        let i = num(a, 0) as i32;
        s.step = Some(i);
        s.attack_count += 1;
        s.track_v = None;
        s.inertia = None;
        s.homing_off = false;
        let row = s.row();
        s.events.push(format!("step {i} -> {row}"));
        Ok(LV::Nil)
    })?;
    for (t, f) in [("Attack", "PlayAnimation"), ("animation", "PlaySimple"), ("animation", "PlayAnimationWithSpecifyBlendInTime")] {
        api.def(t, f, Fid::Model, move |_, s, a| {
            let id = text(a, 0);
            let key = id.rsplit("::").next().unwrap_or(&id).to_string();
            s.want = Some(key);
            Ok(LV::Nil)
        })?;
    }
    api.def("Attack", "GetChangeSection", Fid::Model, |_, s, _| Ok(b(s.change_section)))?;
    api.def("Attack", "CheckTrackingChangeSection", Fid::Approx, |_, s, _| Ok(b(s.change_section)))?;
    api.def("Attack", "IsTurnAnimEnd", Fid::Model, |_, s, _| Ok(b(s.turn_end || s.finished)))?;
    api.def("animation", "IsFinished", Fid::Model, |_, s, _| Ok(b(s.finished || s.cur.is_none())))?;
    api.def("animation", "SetAnimationSpeed", Fid::Approx, |_, s, a| {
        let v = num(a, 0);
        s.anim_override = Some(v);
        s.events.push(format!("anim speed {v}"));
        Ok(LV::Nil)
    })?;
    api.def("Attack", "SetAnimPlayRate", Fid::Approx, |_, s, a| {
        s.play_rate = num(a, 0);
        let r = s.play_rate;
        s.events.push(format!("play rate {r}"));
        Ok(LV::Nil)
    })?;
    api.def("Attack", "GetBeginOnGround", Fid::Model, |_, s, _| Ok(b(s.opts.ground)))?;
    api.def("Attack", "GetAttackCount", Fid::Approx, |_, s, _| Ok(n(s.attack_count as f32)))?;
    for f in ["GetAttackParamAsFloat", "GetAttackParamAsInt"] {
        let int = f.ends_with("Int");
        api.def("Attack", f, Fid::Db, move |_, s, a| {
            let p = text(a, 0);
            let v = db_path(&s.action_param, &p).or_else(|| db_path(&s.attack_param, &p)).and_then(json_num);
            if v.is_none() {
                s.note(format!("DB path not found, read as 0: {p}"));
            }
            let v = v.unwrap_or(0.0);
            Ok(if int { LV::Integer(v as i64) } else { n(v) })
        })?;
    }
    api.def("action", "SetFinishAndShiftAction", Fid::Model, |_, s, a| {
        if s.finish.is_none() {
            s.finish = Some(text(a, 0));
        }
        Ok(LV::Nil)
    })?;
    api.def("action", "GetPastTimeAfterTick", Fid::Model, |_, s, _| Ok(n(s.elapsed + DT)))?;
    api.def("action", "GetPastTimeBeforeTick", Fid::Model, |_, s, _| Ok(n(s.elapsed)))?;

    // ---- inputs (the toggles)
    for f in ["CheckAnimChangeCustomizeCommand", "CheckAnimChangeCommand"] {
        api.def("Attack", f, Fid::Approx, |_, s, _| {
            if s.button_pressed() {
                s.pressed_pending = true;
            }
            let ok = s.pressed_pending && s.window_open("ANS_ShiftChangeAnimation");
            if ok {
                s.pressed_pending = false;
                s.events.push("combo input taken (ANS_ShiftChangeAnimation open)".into());
            }
            Ok(b(ok))
        })?;
    }
    api.def("Attack", "CheckPushCommand", Fid::Approx, |_, s, _| Ok(b(s.button_pressed())))?;
    for f in ["IsReleaseLawButton", "IsReleaseHold"] {
        api.def("Attack", f, Fid::Approx, |_, s, _| Ok(b(match s.live_in {
            Some(l) => !l.held,
            None => s.n > s.opts.hold,
        })))?;
    }
    api.def("Awaking", "IsAwaking", Fid::Model, |_, s, _| Ok(b(s.opts.rising)))?;
    // with a dummy: what the hit test found for the current (previous) step; without: the toggles
    api.def("state", "IsHitMyAttack", Fid::Approx, |_, s, _| {
        Ok(b(if s.dummy.is_some() { s.hit_steps.contains(&s.step.unwrap_or(-1)) } else { s.opts.hit && s.attack_count > 0 }))
    })?;
    api.def("state", "IsBlockedMyAttack", Fid::Approx, |_, s, _| {
        Ok(b(if s.dummy.is_some() { s.blocked_steps.contains(&s.step.unwrap_or(-1)) } else { s.opts.blocked && s.attack_count > 0 }))
    })?;
    api.def("state", "IsHitSlow", Fid::Model, |_, s, _| Ok(b(s.freeze > 0)))?;
    api.def("Attack", "CheckPrevAttackHit", Fid::Approx, |_, s, _| {
        Ok(b(if s.dummy.is_some() { s.hit_steps.contains(&(s.step.unwrap_or(0) - 1)) } else { s.opts.hit && s.attack_count > 1 }))
    })?;

    // ---- facing: fixed toward the target straight ahead (no turning in phase 1)
    for (t, f) in [
        ("character", "GetAdjustTargetDirection"),
        ("character", "GetTargetDirection"),
        ("character", "GetForwardDirection"),
        ("action", "GetMoveDirection"),
        ("Attack", "GetLastTurnDirection"),
        ("Attack", "GetInitialTurnDirection"),
        ("character", "GetAngleUpToTargetDirection"),
    ] {
        api.konst(t, f, Fid::Approx, n(0.0))?;
    }
    api.konst("action", "UpdateTurnToDirection", Fid::Approx, b(true))?;
    // the target is straight ahead, so there is never a turn to wait for
    api.konst("Attack", "GetEnableWaitTurnUp", Fid::Approx, b(false))?;
    api.konst("Attack", "GetViewingAngle", Fid::Approx, n(180.0))?;
    api.konst("Attack", "GetTurnRate", Fid::Approx, n(1.0))?;
    for (t, f) in [("Attack", "SetInitialTurnDirection"), ("Attack", "SetLastTurnDirection"), ("Attack", "UpdateMoveDirection"), ("action", "SetTurnToDirection"), ("action", "SetMoveDirection")] {
        api.konst(t, f, Fid::Approx, LV::Nil)?;
    }

    // ---- distance, tracking (ActionAttackParam 追従)
    for f in ["GetAdjustTargetDistance", "GetTargetDistance", "GetAdjustTargetDistanceAtGroundState"] {
        api.def("character", f, Fid::Approx, |_, s, _| Ok(n(s.dist())))?;
    }
    api.def("character", "GetGroundDistance", Fid::Approx, |_, s, _| Ok(n(s.pos.z.max(0.0))))?;
    for (f, key) in [
        ("GetTrackingInitialSpeedV", "初期速度（垂直）"),
        ("GetTrackingLastSpeedV", "最終速度（垂直）"),
        ("GetTrackingGravity", "重力"),
        ("GetTrackingTimeV", "速度変化時間（垂直）"),
        ("GetTrackingTimeH", "移動時間（水平）"),
        ("GetTrackingMaxDistance", "最大距離"),
        ("GetTrackingStopDistance", "停止距離"),
        ("GetMinimumTrackingTime", "最低追従時間"),
    ] {
        api.def("Attack", f, Fid::Db, move |_, s, _| Ok(n(s.tracking(key).and_then(json_num).unwrap_or(0.0))))?;
    }
    for (f, key) in [
        ("IsTrackingEnableOutOfRange", "追従範囲外でも移動はさせる"),
        ("IsTrackingEnableStartWaitTime", "追従開始時に待ち時間を作るか"),
        ("GetDisableCheckPrevAttackHit", "攻撃がヒットしなくても追従する"),
    ] {
        api.def("Attack", f, Fid::Db, move |_, s, _| Ok(b(s.tracking(key).and_then(json_num).unwrap_or(0.0) != 0.0)))?;
    }
    api.def("Attack", "CheckTrackingStart", Fid::Approx, |_, s, _| {
        let max = s.tracking("最大距離").and_then(json_num).unwrap_or(0.0);
        Ok(b(s.dist() <= max))
    })?;
    api.def("Attack", "SetAttackSpeedHByDistance", Fid::Approx, |_, s, a| {
        // (time, max distance, stop distance, minimum time)
        let (time, max, stop) = (num(a, 0), num(a, 1), num(a, 2));
        let left = (s.track_dist() - stop).max(0.0);
        if s.dummy.is_some() {
            // measured (AJBot, Pl02 jab, gaps 120-241 cm): the rush runs at max distance / time whatever
            // the gap and keeps that speed while it pushes the dummy, until CheckTrackingFinish
            if s.track_v.is_none() {
                let mut v = if time > 0.0 { max / time } else { 0.0 };
                let cap = s.tracking("最大速度（水平）").and_then(json_num).unwrap_or(0.0);
                if cap > 0.0 {
                    v = v.min(cap);
                }
                s.track_v = Some(v);
                s.note("tracking speed = max distance / time (measured on the Pl02 jab only)");
            }
            let (v, e) = (s.track_v.unwrap_or(0.0), s.elapsed);
            s.h = Some(Ramp { a: v, b: v, time: 0.0, t0: e });
            return Ok(b(left <= 0.5));
        }
        // cover (distance - stop distance) in `time`, capped by 最大速度（水平） when it is set
        // the speed is set once per step from the distance left, then held until the stop distance
        if left <= 0.5 {
            s.h = None;
            return Ok(b(true));
        }
        if s.track_v.is_none() {
            let mut v = if time > 0.0 { left / time } else { 0.0 };
            let cap = s.tracking("最大速度（水平）").and_then(json_num).unwrap_or(0.0);
            if cap > 0.0 {
                v = v.min(cap);
            }
            s.track_v = Some(v);
        }
        let (v, e) = (s.track_v.unwrap_or(0.0), s.elapsed);
        s.h = Some(Ramp { a: v, b: v, time: 0.0, t0: e });
        Ok(b(false))
    })?;
    api.def("Attack", "CheckTrackingFinish", Fid::Approx, |_, s, a| {
        let (enable, min) = (num(a, 2), num(a, 3));
        let stop = s.tracking("停止距離").and_then(json_num).unwrap_or(0.0);
        let done = (enable <= 0.0 || s.track_dist() <= stop + 0.5) && min <= 0.0;
        if done {
            s.h = None;
            // measured (Pl02 jab 1 and 2, with a dummy): the rush keeps rate x its speed when tracking
            // ends and that decays to 0 over the time (the hit / not-yet-hit variant of the step)
            if let (true, Some(v)) = (s.dummy.is_some(), s.track_v) {
                let hit = s.step.is_some_and(|x| s.hit_steps.contains(&x) || s.blocked_steps.contains(&x));
                let k = if hit { "攻撃ヒット済み" } else { "攻撃ヒット未達成" };
                let rate = s.tracking(&format!("追従終了時 {k} 慣性減速率")).and_then(json_num).unwrap_or(0.0);
                let time = s.tracking(&format!("追従終了時 {k} 慣性減速時間")).and_then(json_num).unwrap_or(0.0);
                if rate > 0.0 && time > 0.0 {
                    let e = s.elapsed;
                    s.inertia = Some(Ramp { a: v * rate, b: 0.0, time, t0: e });
                    s.note("after tracking the rush keeps rate x its speed, decaying to 0 over the inertia time (measured on the Pl02 jab only)");
                }
            }
        }
        Ok(b(done))
    })?;

    // ---- movement
    api.def("Attack", "SetAttackSpeedHBySpeed", Fid::Approx, |_, s, a| {
        let (x, y, t) = (num(a, 0), num(a, 1), num(a, 2));
        if !s.h.is_some_and(|r| r.same(x, y, t)) {
            let e = s.elapsed;
            s.h = Some(Ramp { a: x, b: y, time: t, t0: e });
        }
        Ok(LV::Nil)
    })?;
    api.def("Attack", "SetAttackSpeedV", Fid::Approx, |_, s, a| {
        // (initial, last, gravity, gravity, ?, ?, time): the gravity arguments are not modelled
        let (x, y, t) = (num(a, 0), num(a, 1), num(a, 6));
        if !s.v.is_some_and(|r| r.same(x, y, t)) {
            let e = s.elapsed;
            s.v = Some(Ramp { a: x, b: y, time: t, t0: e });
            // the lift-off is decided in the physics step (a pending AN_SetAirialState holds it)
        }
        Ok(LV::Nil)
    })?;
    for f in ["ClearAllSpeeds", "ClearSpeed"] {
        api.def("move", f, Fid::Approx, |_, s, _| {
            s.h = None;
            s.v = None;
            Ok(LV::Nil)
        })?;
    }
    api.def("move", "SetSpeedH", Fid::Approx, |_, s, a| {
        let v = num(a, 0);
        let e = s.elapsed;
        s.h = if v == 0.0 { None } else { Some(Ramp { a: v, b: v, time: 0.0, t0: e }) };
        Ok(LV::Nil)
    })?;
    api.def("move", "SetSpeedV", Fid::Approx, |_, s, a| {
        let v = num(a, 0);
        let e = s.elapsed;
        s.v = if v == 0.0 { None } else { Some(Ramp { a: v, b: v, time: 0.0, t0: e }) };
        Ok(LV::Nil)
    })?;
    api.def("move", "IsTouchGround", Fid::Approx, |_, s, _| Ok(b(s.on_ground)))?;
    api.def("state", "IsOnGround", Fid::Approx, |_, s, _| Ok(b(s.on_ground)))?;
    api.def("state", "SetGroundState", Fid::Approx, |_, s, _| {
        s.on_ground = true;
        s.pos.z = 0.0;
        s.v = None;
        s.events.push("ground state".into());
        Ok(LV::Nil)
    })?;
    api.def("state", "SetAirialState", Fid::Approx, |_, s, _| {
        s.on_ground = false;
        s.events.push("air state".into());
        Ok(LV::Nil)
    })?;

    // ---- markers for the timeline
    api.def("Projectile", "ReserveProjectileGenerate", Fid::Model, |_, s, a| {
        let i = num(a, 0) as usize;
        let e = s.aap_step().and_then(|v| v.get("弾")).and_then(|l| l.get(i)).cloned().unwrap_or(Value::Null);
        let name = e.get("弾名").and_then(|v| v.as_str()).map(String::from);
        s.events.push(format!("projectile {i}{}", name.as_ref().map(|x| format!(" ({x})")).unwrap_or_default()));
        if let Some(n) = name {
            let fl = |v: &Value| v.as_str().and_then(|x| x.parse::<f32>().ok()).or(v.as_f64().map(|x| x as f32)).unwrap_or(0.0);
            let o = &e["発射時のオフセット座標"];
            // the offset is in the facing frame (X forward, Y right): measured, q2's land offset X cm ahead
            let off = FWD * fl(&o["X"]) + Vec3::new(-fl(&o["Y"]), 0.0, 0.0) + Vec3::Z * fl(&o["Z"]);
            if fl(&o["Y"]) != 0.0 {
                s.note("a projectile launch offset Y is taken as the facing's right (its sign is unmeasured)");
            }
            let a = &e["発射時のオフセット角度"];
            if fl(&a["Pitch"]) != 0.0 || fl(&a["Yaw"]) != 0.0 {
                s.note("projectile launch angles are not modelled (no Pl02 projectile flies: unmeasured)");
            }
            let (t, stp) = (s.prj_t, s.step);
            s.prj_new.push((n, off, fl(&e["生成待ち時間"]), t, stp));
        }
        Ok(LV::Nil)
    })?;
    for f in [
        "SetHitAttackCancel",
        "SetDefaultAttackCancel",
        "SetHitCustomizeAttackCancel",
        "SetDefaultCustomizeAttackCancel",
        "SetNotBlockedAttackCancel",
        "SetEnableActionToShift",
    ] {
        api.def("action", f, Fid::Model, move |_, s, a| {
            s.events.push(format!("{f}({})", args_text(a)));
            Ok(LV::Nil)
        })?;
    }
    api.def("Attack", "SetAttack", Fid::Model, |_, s, a| {
        s.events.push(format!("SetAttack({}): switching moves is not simulated", args_text(a)));
        s.note("Attack.SetAttack switches to another move: the sim stays in this one");
        Ok(LV::Nil)
    })?;
    for (t, f) in [("state", "SetInvincible"), ("state", "ClearInvincible"), ("state", "SetSuperArmorForAttack"), ("state", "SetCounterState")] {
        api.def(t, f, Fid::Model, move |_, s, a| {
            s.events.push(format!("{t}.{f}({})", args_text(a)));
            Ok(LV::Nil)
        })?;
    }
    // make sure the tables a script may nil-check exist (their unknown functions are stubs)
    for t in ["Attack", "action", "state", "character", "move", "animation", "command", "Awaking", "Projectile", "UseAttack", "ParkourEffect"] {
        api.table(t)?;
    }
    // doscript: run a game script by module name from the cache (nothing else is readable)
    {
        let roots = setup.roots.clone();
        let clone_of = setup.clone_of.clone();
        let st = api.st.clone();
        g.raw_set(
            "doscript",
            lua.create_function(move |lua, m: String| {
                match resolve(&roots, clone_of.as_ref(), &m) {
                    Some(p) => {
                        let src = std::fs::read(&p).map_err(mlua::Error::external)?;
                        let src = String::from_utf8_lossy(&src);
                        let src = src.trim_start_matches('\u{feff}');
                        if let Err(e) = lua.load(src).set_name(format!("@{m}")).exec() {
                            st.borrow_mut().errors.push(format!("load {m}: {e}"));
                        }
                    }
                    None => st.borrow_mut().note(format!("doscript: no file for {m} (the game would show a load error)")),
                }
                Ok(())
            })?,
        )?;
    }
    Ok(())
}

/// module name -> cached file
pub fn resolve(roots: &[PathBuf], clone_of: Option<&(String, String)>, m: &str) -> Option<PathBuf> {
    let rel = format!("{}/Script/{}.lua", crate::import::C, m.replace('.', "/"));
    let mut cands = vec![rel.clone()];
    if let Some((c, base)) = clone_of {
        let from = format!("/Player/{c}/");
        if rel.contains(&from) {
            cands.push(rel.replace(&from, &format!("/Player/{base}/")));
        }
    }
    cands.iter().find_map(|r| roots.iter().map(|d| d.join(r)).find(|p| p.is_file()))
}

/// run the move until its action ends, its script stops, or `opts.max_frames`
pub fn run(setup: &Setup<'_>, loader: &mut Loader) -> Result<Run> {
    let lua = Lua::new_with(StdLib::COROUTINE | StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8, LuaOptions::new()).lx()?;
    lua.set_memory_limit(512 << 20).lx()?;
    let budget = Rc::new(Cell::new(0u64));
    {
        let budget = budget.clone();
        lua.set_hook(HookTriggers::new().every_nth_instruction(1000), move |_, _| {
            budget.set(budget.get() + 1000);
            if budget.get() > BUDGET {
                return Err(mlua::Error::runtime(format!("runaway: over {BUDGET} instructions in one frame")));
            }
            Ok(VmState::Continue)
        });
    }
    let st = Rc::new(RefCell::new(St {
        opts: setup.opts.clone(),
        attack: setup.attack.clone(),
        action_param: setup.action_param.clone(),
        attack_param: setup.attack_param.clone(),
        table: setup.table.clone(),
        n: 0,
        elapsed: 0.0,
        want: None,
        montages: Vec::new(),
        keys: BTreeMap::new(),
        cur: None,
        mt: 0.0,
        mframe: 0,
        finished: false,
        anim_override: None,
        play_rate: 1.0,
        change_section: false,
        turn_end: false,
        step: None,
        attack_count: 0,
        pos: Vec3::ZERO,
        start: Vec3::ZERO,
        on_ground: setup.opts.ground,
        h: None,
        v: None,
        pressed_pending: false,
        live_in: None,
        track_v: None,
        finish: None,
        events: Vec::new(),
        stubs_now: Vec::new(),
        calls: BTreeMap::new(),
        log: Vec::new(),
        errors: Vec::new(),
        notes: Vec::new(),
        dummy: setup.opts.dummy.clone().map(|d| Dummy::new(d, &setup.pl, &setup.attack, FWD * setup.opts.target_dist)),
        freeze: 0,
        hit_steps: Default::default(),
        blocked_steps: Default::default(),
        prj_new: Vec::new(),
        prj_t: 0.0,
        prj_id: 0,
        inertia: None,
        homing_off: false,
        prj_live: Vec::new(),
    }));
    if setup.opts.dummy.is_some() && setup.hitboxes.is_none() {
        st.borrow_mut().note("no skeleton: the dummy can't be hit");
    }
    if !setup.opts.ground {
        st.borrow_mut().pos.z = 300.0;
        st.borrow_mut().note("air start: 300 cm up, no gravity (fall speed is unmeasured)");
    }
    let api = Api { lua, st: st.clone() };
    install(&api, setup).lx()?;
    let lua = &api.lua;
    let g = lua.globals();
    let doscript: mlua::Function = g.raw_get("doscript").lx()?;
    let x = &setup.attack;
    // load like the game: Common Initial, the fighter's Initial (its attack scripts, then CallBattleSetting)
    let pl = &setup.pl;
    for m in [
        "Character.Player.Common.Initial".to_string(),
        format!("Character.Player.{pl}.Initial"),
        "Character.Player.Common.Battle.Initial".to_string(),
        format!("Character.Player.{pl}.Battle.Initial"),
    ] {
        if resolve(&setup.roots, setup.clone_of.as_ref(), &m).is_none() {
            st.borrow_mut().note(format!("{m} not in the cache"));
        }
        budget.set(0);
        doscript.call::<()>(m).lx()?;
    }
    let begin = format!("OnBeginFunction_ActionAttack{x}");
    if g.raw_get::<LV>(begin.as_str()).lx()?.is_nil() {
        let m = format!("Character.Player.{}.Battle.Action.Attack.ActionAttack{x}", setup.pl);
        st.borrow_mut().note(format!("the fighter's Initial.lua doesn't load ActionAttack{x}: loaded it directly"));
        doscript.call::<()>(m).lx()?;
    }
    if g.raw_get::<LV>("Tick_ActionScript").lx()?.is_nil() {
        bail!("Tick_ActionScript is not defined: Common/Battle/Action/ActionCommon.lua didn't load (see the import log)");
    }
    let begin_f: mlua::Function = match g.raw_get::<LV>(begin.as_str()).lx()? {
        LV::Function(f) => f,
        _ => bail!("{begin} is not defined: no Lua for {x}"),
    };
    if let LV::Function(f) = g.raw_get::<LV>(format!("LoadJsonParam_ActionAttack{x}").as_str()).lx()? {
        budget.set(0);
        f.call::<()>(()).lx()?;
    }
    // know when the game's scheduler runs out of coroutines
    let ended = Rc::new(Cell::new(false));
    {
        let ended = ended.clone();
        let orig: LV = g.raw_get("Terminate_ActionScript").lx()?;
        g.raw_set(
            "Terminate_ActionScript",
            lua.create_function(move |_, a: MultiValue| {
                ended.set(true);
                if let LV::Function(f) = &orig {
                    f.call::<()>(a)?;
                }
                Ok(())
            }).lx()?,
        ).lx()?;
    }
    let tick: mlua::Function = g.raw_get("Tick_ActionScript").lx()?;
    let prj_cb = format!("SetReserveProjectileGenerate_ActionAttack{x}");
    let mut frames = Vec::new();
    let mut end = String::new();
    let mut end_frame: Option<u32> = None;
    st.borrow_mut().calls.clear();
    let emit = |f: &Frame, st: &Rc<RefCell<St>>| {
        if let Some(l) = setup.live {
            let s = st.borrow();
            let hits = s.dummy.as_ref().map(|d| d.hits.clone()).unwrap_or_default();
            (l.emit)(f, &s.montages, &hits, &s.notes);
        }
    };
    for fr in 1..=setup.opts.max_frames {
        if let Some(l) = setup.live {
            match (l.input)(fr) {
                Some(i) => st.borrow_mut().live_in = Some(i),
                None => {
                    end = format!("frame {fr}: the player moved on");
                    end_frame = Some(fr);
                    break;
                }
            }
        }
        {
            let mut s = st.borrow_mut();
            s.n = fr;
            s.events.clear();
            s.stubs_now.clear();
        }
        budget.set(0);
        let r = if fr == 1 { begin_f.call::<()>(()).and_then(|_| tick.call::<()>(())) } else { tick.call::<()>(()) };
        if let Err(e) = r {
            st.borrow_mut().errors.push(format!("f{fr}: {e}"));
            end = format!("script error on frame {fr}");
        }
        // montage requests made during the tick (the last PlayAnimation of the frame wins)
        let want = st.borrow_mut().want.take();
        if let Some(key) = want {
            let have = st.borrow().keys.get(&key).copied();
            let idx = match have {
                Some(i) => Some(i),
                None if !st.borrow().table.contains_key(&key) => {
                    st.borrow_mut().note(format!("anim {key}: not in the fighter's anim table (resolved natively by the game; not simulated)"));
                    None
                }
                None => match loader(&key) {
                    Ok(l) => {
                        let mut s = st.borrow_mut();
                        s.montages.push(l);
                        let i = s.montages.len() - 1;
                        s.keys.insert(key.clone(), i);
                        Some(i)
                    }
                    Err(e) => {
                        st.borrow_mut().errors.push(format!("anim {key}: {e:#}"));
                        None
                    }
                },
            };
            let mut s = st.borrow_mut();
            let nm = idx.map(|i| s.montages[i].name()).unwrap_or_else(|| format!("({key})"));
            s.events.push(format!("play {nm}"));
            s.cur = idx;
            s.mt = 0.0;
            s.mframe = 0;
            s.finished = false;
            s.anim_override = None;
        }
        let mut s = st.borrow_mut();
        s.change_section = false;
        s.turn_end = false;
        if s.cur.is_some() {
            s.mframe += 1;
        }
        // effective montage seconds per game frame / DT (ANS_AnimSpeed, overrides and play rate)
        let rate = (s.next_mt().0 - s.mt) / DT;
        let mut f = Frame {
            n: fr,
            anim: s.cur,
            mt: s.mt,
            mframe: s.mframe,
            rate,
            step: s.step,
            row: s.row(),
            pos: s.pos,
            ground: s.on_ground,
            ..Default::default()
        };
        if let Some(m) = s.montage() {
            let (a, bb) = (s.mt, s.next_mt().0.max(s.mt + 1e-5));
            for n in m.notifies.iter().filter(|n| !n.removed && n.dur > 0.0 && n.t < bb && n.t + n.dur > a) {
                let w = if n.name == "ANS_AnimSpeed" {
                    format!("AnimSpeed x{}", n.props.get("Speed").and_then(|v| v.as_f64()).map(|v| v.to_string()).unwrap_or("?".into()))
                } else {
                    n.name.trim_start_matches("ANS_").to_string()
                };
                if n.name.starts_with("ANS_AttackMelee") {
                    f.hit = true;
                }
                if !f.windows.contains(&w) {
                    f.windows.push(w);
                }
            }
        }
        // ---- the dummy: hit test on this frame's pose, then its own frame
        let frozen = s.freeze > 0;
        f.freeze = frozen;
        // projectiles reserved by a notify spawn after their 弾 wait (real time, counted from the notify's
        // moment within its frame: measured, q2's three spawn on obs frames 22, 33, 43)
        let mut spawn = Vec::new();
        s.prj_new.retain(|p| {
            let ready = (fr as f32 - p.3 + PRJ_T0) * DT >= p.2 - 1e-5;
            if ready {
                spawn.push(p.clone());
            }
            !ready
        });
        for (name, off, wait, _, stp) in spawn {
            let spawned = match (setup.projectiles, s.montage().cloned()) {
                (Some(pf), Some(m)) => pf(&m, s.mt, &name),
                _ => None,
            };
            match spawned {
                Some(spec) => {
                    if spec.accel > 0.01 + 1e-6 || spec.homing.0 > 0.0 || spec.homing.1 > 0.0 {
                        s.note(&format!("projectile {name}: its flight (acceleration {}, homing {:?}) is unmeasured: it is held where it spawns", spec.accel, spec.homing));
                    }
                    if spec.spheres.is_empty() {
                        s.note(&format!("projectile {name}: no hit spheres found, it can't hit the dummy"));
                    }
                    s.prj_id += 1;
                    let pos = s.pos + spec.at + off;
                    let id = s.prj_id;
                    s.events.push(format!("projectile {id} spawns ({name})"));
                    s.prj_live.push(Live { id, name, spec, pos, tau: 0.0, slow: 0, age: 0, wait, step: stp });
                }
                None => s.note(&format!("projectile {name}: no Prj file found, it is not simulated")),
            }
        }
        let mut prj_hit = None;
        if s.dummy.is_some() {
            // candidate sphere sets this frame: the melee hitboxes, then each live projectile
            let mut sets: Vec<(Vec<Sphere>, Option<i32>, Option<u32>)> = Vec::new();
            if f.hit && !frozen {
                if let (Some(hf), Some(m), Some(step)) = (setup.hitboxes, s.montage().cloned(), s.step) {
                    let pos = s.pos;
                    // the step's rows follow where the move began (a ground move that lifts off keeps its
                    // ground rows: measured, Pl02 jab 2 deals 地上格闘2 in the air)
                    let sph: Vec<Sphere> = hf(&m, s.mt, step, !s.opts.ground).into_iter().map(|mut x| {
                        x.c += pos;
                        x
                    }).collect();
                    sets.push((sph, s.step, None));
                }
            }
            prj_hit = hit_test(&mut s, setup, fr, sets, &mut f);
            let mut notes = std::mem::take(&mut s.notes);
            s.dummy.as_mut().unwrap().advance(fr, FWD, &mut notes);
            s.notes = notes;
        }
        prj_tick(&mut s, &mut f, prj_hit);
        let finish = s.finish.clone();
        if let Some(a) = &finish {
            s.events.push(format!("action ends: shift to {a}"));
        }
        f.events = std::mem::take(&mut s.events);
        f.stubs = std::mem::take(&mut s.stubs_now);
        drop(s);
        f.dummy = dummy_frame(&st, loader);
        emit(&f, &st);
        let mut s = st.borrow_mut();
        frames.push(f);
        if let Some(a) = finish {
            end = format!("frame {fr}: action.SetFinishAndShiftAction({a})");
            end_frame = Some(fr);
            drop(s);
            if let LV::Function(f) = g.raw_get::<LV>(format!("OnEndFunction_ActionAttack{x}").as_str()).lx()? {
                budget.set(0);
                let _ = f.call::<()>(());
            }
            break;
        }
        if !end.is_empty() {
            break;
        }
        if ended.get() {
            end = format!("frame {fr}: the move's coroutine ended without shifting action");
            end_frame = Some(fr);
            break;
        }
        // hit stop: the attacker's anim and movement hold (Lua still ticks: IsHitSlow is how it sees it)
        let mut fire_prj: Vec<f32> = Vec::new();
        if frozen {
            s.freeze -= 1;
        } else {
        // physics: Lua speeds (cm/s) + root motion
        let e = s.elapsed;
        let vh = s.h.map(|r| r.at(e)).unwrap_or(0.0) + s.inertia.map(|r| r.at(e)).unwrap_or(0.0);
        let mut vz = s.v.map(|r| r.at(e)).unwrap_or(0.0);
        if s.on_ground && vz > 0.0 {
            // measured (Pl02 jab 2): a ground move whose anim lifts off with AN_SetAirialState stays on
            // the ground until that notify, whatever upward speed the Lua set before it
            if s.airial_pending() {
                vz = 0.0;
                // the speed curve starts when the fighter lifts off
                if let Some(r) = s.v.as_mut() {
                    r.t0 = e;
                }
            } else {
                s.on_ground = false;
            }
        }
        let mut d = FWD * vh * DT + Vec3::Z * vz * DT;
        // an air move homes on the target until its AN_DisabledHoming: its forward speed is aimed at the
        // dummy's centre in height too, so a rush at another height meets the dummy instead of passing over it
        if let (false, false, false, Some(dm)) = (s.opts.ground, s.on_ground, s.homing_off, s.dummy.as_ref()) {
            let to = dm.pos - s.pos;
            let (dx, dz) = (to.dot(FWD), to.z);
            if vh > 0.0 && dx > 0.0 && dz.abs() > 1.0 {
                let l = (dx * dx + dz * dz).sqrt();
                d = FWD * (vh * DT * dx / l) + Vec3::Z * (vz * DT + vh * DT * dz / l);
                s.note("an air move's forward speed is aimed at the dummy (centre to centre) until its AN_DisabledHoming (unmeasured)");
            }
        }
        let (mt0, (mt1, ov_ended)) = (s.mt, s.next_mt());
        if let Some(m) = s.montage() {
            if let (Some((i0, p0)), Some((i1, p1))) = (m.root_at(mt0), m.root_at(mt1.min(m.montage.length))) {
                if i0 == i1 {
                    let mut r = p1 - p0;
                    // measured (Pl02 jab 2): on the ground the root's rise is not applied until the
                    // anim's AN_SetAirialState notify puts the fighter in the air
                    if s.on_ground && r.z > 0.0 {
                        r.z = 0.0;
                    }
                    d += r;
                }
            }
        }
        s.pos += d;
        // the dummy's capsule stops the attacker (a rush can't run through it): measured contact gap
        if let Some((gap, dz)) = s.dummy.as_ref().map(|dm| ((dm.pos - s.pos).dot(FWD), dm.pos.z - s.pos.z)) {
            let pg = dummy::push_gap();
            if gap < pg && gap > -pg && dz.abs() < dummy::CAP_H {
                // measured: the dummy (standing, guarding or jumping) is pushed along and the gap holds
                let back = pg - gap;
                let mut stuck = 0.0;
                if let Some(dm) = s.dummy.as_mut() {
                    let before = dm.pos;
                    dm.pos += FWD * back;
                    dm.clamp_wall(FWD);
                    let moved = (dm.pos - before).dot(FWD);
                    dm.base += FWD * moved;
                    stuck = back - moved;
                }
                s.note("the attacker pushes the dummy along at the measured contact gap (the dummy takes all of the push)");
                if stuck > 0.0 {
                    // against the wall the dummy can't give way: the attacker is held at the gap instead
                    s.pos -= FWD * stuck;
                    s.note("a dummy at the stage wall holds the attacker back at the contact gap");
                }
            }
        }
        if s.pos.z <= 0.0 && vz <= 0.0 && !s.on_ground && s.v.is_some() {
            s.pos.z = 0.0;
            s.on_ground = true;
        }
        s.elapsed += DT;
        // montage advance: notifies in [mt0, mt1) fire for the next tick
        if let Some(m) = s.montage().cloned() {
            let len = m.montage.length;
            let mut to = mt1;
            let mut jump: Option<(f32, f32)> = None;
            // a section whose next section is not the one after it in time: jump there
            let mut secs: Vec<&(String, f32, String)> = m.montage.sections.iter().collect();
            secs.sort_by(|a, b| a.1.total_cmp(&b.1));
            if let Some(i) = secs.iter().rposition(|x| x.1 <= mt0 + 1e-6) {
                let send = secs.get(i + 1).map(|x| x.1).unwrap_or(len);
                let next = &secs[i].2;
                if mt1 >= send && send < len && !next.is_empty() && next != "None" {
                    if let Some(j) = secs.iter().position(|x| &x.0 == next) {
                        if j != i + 1 {
                            jump = Some((send, secs[j].1 + (mt1 - send)));
                            to = send;
                        }
                    }
                } else if mt1 >= send && send < len && (next.is_empty() || next == "None") {
                    s.note("a montage section with no next section plays on into the next one in time (unmeasured)");
                }
            }
            // each notify with its moment as a fraction of this frame's advance
            let mut fired: Vec<(String, f32)> = Vec::new();
            let span = (mt1 - mt0).max(1e-6);
            let mut fire = |from: f32, to: f32, last: bool, base: f32| {
                for n in m.notifies.iter().filter(|n| !n.removed) {
                    let hit = (n.t >= from && n.t < to) || (last && n.t >= from && n.t <= to + 1e-6);
                    if hit {
                        fired.push((n.name.clone(), ((base + n.t - from) / span).clamp(0.0, 1.0)));
                    }
                }
            };
            let last = to >= len && mt0 < len;
            fire(mt0, to.min(len), last, 0.0);
            let mut new_mt = to.min(len);
            if let Some((_, dest)) = jump {
                s.events.push(String::new());
                fire(dest - (mt1 - to.min(len)), dest, false, to.min(len) - mt0);
                new_mt = dest;
            }
            let mut evs = Vec::new();
            for (name, at) in &fired {
                match name.as_str() {
                    "AN_ChangeSection" => s.change_section = true,
                    "AN_TurnAnimEnd" => s.turn_end = true,
                    "AN_AnimEnd" => s.finished = true,
                    "AN_SetAirialState" => s.on_ground = false,
                    "AN_DisabledHoming" => s.homing_off = true,
                    "AN_ReserveProjectileGenerate" => fire_prj.push(fr as f32 + at),
                    _ => {}
                }
                if name.starts_with("AN_") || name.starts_with("ANS_") {
                    evs.push(name.clone());
                }
            }
            s.events.retain(|e| !e.is_empty());
            // AnimSpeed edges end a SetAnimationSpeed override
            if ov_ended {
                s.anim_override = None;
            }
            if new_mt >= len {
                new_mt = len;
                s.finished = true;
            }
            s.mt = new_mt;
            // shown on the frame the notify passed
            if let Some(f) = frames.last_mut() {
                for e in evs {
                    f.events.push(format!("notify {e}"));
                }
            }
        }
        }
        drop(s);
        for t in fire_prj {
            st.borrow_mut().prj_t = t;
            if let LV::Function(f) = g.raw_get::<LV>(prj_cb.as_str()).lx()? {
                budget.set(0);
                if let Err(e) = f.call::<()>(()) {
                    st.borrow_mut().errors.push(format!("f{fr}: {prj_cb}: {e}"));
                }
                // calls made by the callback belong to this frame
                let mut s = st.borrow_mut();
                let ev = std::mem::take(&mut s.events);
                let stubs = std::mem::take(&mut s.stubs_now);
                if let Some(f) = frames.last_mut() {
                    f.events.extend(ev);
                    f.stubs.extend(stubs);
                }
            }
        }
    }
    if end.is_empty() {
        end = format!("stopped at the frame cap ({})", setup.opts.max_frames);
    }
    // the dummy plays out its reaction after the move ends (the attacker stands where it stopped)
    let last = frames.last().map(|f| (f.n, f.pos, f.ground)).unwrap_or((0, Vec3::ZERO, true));
    let mut n = last.0;
    if !st.borrow().prj_new.is_empty() {
        st.borrow_mut().note("a projectile still waiting to spawn when the move ends is dropped (unmeasured)");
    }
    // ...and the live projectiles run out their lives (measured: q1's lives 寿命 + its end motion, past the move)
    let mut stuck = false;
    while n < setup.opts.max_frames && (!stuck && st.borrow().dummy.as_ref().is_some_and(|d| d.reacting()) || !st.borrow().prj_live.is_empty()) {
        if let Some(l) = setup.live {
            if (l.input)(n + 1).is_none_or(|i| i.pressed) {
                break;
            }
        }
        n += 1;
        let mut f = Frame { n, pos: last.1, ground: last.2, events: vec!["(move over: the dummy's reaction plays out)".into()], ..Default::default() };
        {
            let mut s = st.borrow_mut();
            let mut prj_hit = None;
            if s.dummy.is_some() {
                prj_hit = hit_test(&mut s, setup, n, Vec::new(), &mut f);
                let mut notes = std::mem::take(&mut s.notes);
                let d = s.dummy.as_mut().unwrap();
                let before = d.react.as_ref().map(|(_, f0)| *f0);
                if !stuck {
                    d.advance(n, FWD, &mut notes);
                }
                // a cut reaction holds forever: stop at its last measured frame
                stuck = stuck || (d.react.as_ref().is_some_and(|(m, f0)| m.cut && n - f0 >= m.frames) && before.is_some());
                s.notes = notes;
            }
            prj_tick(&mut s, &mut f, prj_hit);
            f.events.extend(std::mem::take(&mut s.events));
        }
        f.dummy = dummy_frame(&st, loader);
        emit(&f, &st);
        frames.push(f);
    }
    let s = st.borrow();
    let mut calls: Vec<(String, Call)> = s.calls.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    calls.sort_by(|a, b| b.1.fid.cmp(&a.1.fid).then(a.1.first.cmp(&b.1.first)).then(a.0.cmp(&b.0)));
    Ok(Run {
        attack: setup.attack.clone(),
        opts: setup.opts.clone(),
        frames,
        montages: s.montages.clone(),
        calls,
        log: s.log.clone(),
        errors: s.errors.clone(),
        notes: s.notes.clone(),
        end,
        end_frame,
        hits: s.dummy.as_ref().map(|d| d.hits.clone()).unwrap_or_default(),
        hp: dummy::hp(&setup.pl),
    })
}

/// test the frame's sphere sets (the melee ones first) and each live projectile's against the dummy: the first
/// that lands is the frame's hit. Returns the projectile that hit
fn hit_test(s: &mut St, setup: &Setup, fr: u32, mut sets: Vec<(Vec<Sphere>, Option<i32>, Option<u32>)>, f: &mut Frame) -> Option<u32> {
    let mut prj_hit = None;
    // projectiles keep hitting through the attacker's hit stop (their clock is their own)
    for p in &s.prj_live {
        if p.spec.hits_at(p.tau) {
            let k = p.spec.scale_at(p.tau);
            let sph = p.spec.spheres.iter().map(|x| Sphere { c: p.pos + x.c, r: x.r * k, row: x.row.clone() }).collect();
            sets.push((sph, p.step, Some(p.id)));
        }
    }
    for (sph, stp, pid) in sets {
        let mut notes = std::mem::take(&mut s.notes);
        let h = s.dummy.as_mut().unwrap().test(fr, stp, pid, &sph, &setup.damage_param, &mut notes);
        s.notes = notes;
        if let Some(mut h) = h {
            if let Some(id) = pid {
                // who takes the attacker's hit slow (fitted, one projectile each): a Melee-purpose projectile
                // spawned with no wait freezes the character (q1: 2 f for its 0.04 s; jab 3); one spawned after
                // a wait gives it to nobody (q2's first: neither it nor the character slows); a FlyingWeapon
                // one slows its own clock (q2's second and third: x0.02 for 17 f, each hit restarting it) and
                // the character plays on
                let mut own = 0;
                if let Some(p) = s.prj_live.iter_mut().find(|p| p.id == id) {
                    if p.spec.melee && p.wait <= 0.0 {
                        s.freeze = h.hs_atk;
                        own = h.hs_atk;
                    } else if !p.spec.melee {
                        p.slow = h.hs_atk;
                        s.events.push(format!("projectile {id} slowed {}f", h.hs_atk));
                    }
                    if p.spec.die_on_hit {
                        // its collisions end; the end motion still plays
                        p.tau = p.tau.max(p.spec.life);
                    }
                }
                // the hit records the character's own freeze
                if let Some(x) = s.dummy.as_mut().and_then(|d| d.hits.last_mut()) {
                    x.hs_atk = own;
                }
                h.hs_atk = own;
                s.note("a projectile's hit slow goes to the character (Melee, no spawn wait), nobody (Melee after a wait) or the projectile (FlyingWeapon): fitted on q1, jab 3 and q2, one projectile each");
                prj_hit = Some(id);
            } else {
                s.freeze = h.hs_atk;
            }
            let st_ = stp.unwrap_or(-1);
            if h.blocked { s.blocked_steps.insert(st_); } else { s.hit_steps.insert(st_); }
            s.events.push(format!(
                "{} {} dmg {:.2} (x{:.3}), hit stop {}f/{}f{}",
                if h.blocked { "BLOCKED" } else { "HIT" }, h.row, h.dmg, h.scale, h.hs_atk, h.hs_dmg,
                h.react.as_ref().map(|r| format!(", {r}")).unwrap_or_default()
            ));
            f.dhit = Some(s.dummy.as_ref().unwrap().hits.len() - 1);
            break;
        }
    }
    prj_hit
}

/// spawn-wait origin, in frames (fitted on q2's spawn frames)
const PRJ_T0: f32 = 0.0;

/// record the live projectiles on the frame, then run their clocks one frame
fn prj_tick(s: &mut St, f: &mut Frame, hit: Option<u32>) {
    for p in &s.prj_live {
        let k = p.spec.scale_at(p.tau);
        let r = p.spec.spheres.iter().map(|x| x.r * k).fold(0.0, f32::max);
        f.prj.push(PFrame { id: p.id, name: p.name.clone(), pos: p.pos, r, active: p.spec.hits_at(p.tau), hit: hit == Some(p.id) });
    }
    // a wall-dying projectile whose collision comes on past the stage wall dies there (measured on q1 only:
    // its center against the wall plane, the dummy's wall stop plus half the contact gap)
    let wall = s.dummy.as_ref().and_then(|d| d.opts.wall);
    let mut died = Vec::new();
    for p in s.prj_live.iter_mut() {
        if let Some(w) = wall {
            if p.spec.die_on_wall && p.tau < p.spec.life && p.spec.hits_at(p.tau) && p.pos.dot(FWD) > w + PRJ_WALL_PAD {
                p.tau = p.spec.life;
                died.push(p.id);
            }
        }
    }
    for id in died {
        s.events.push(format!("projectile {id} hits the stage wall and dies"));
        s.note("a projectile that dies on a wall dies when its collision comes on past the wall (measured on q1 only)");
    }
    for p in s.prj_live.iter_mut() {
        let rate = if p.slow > 0 {
            p.slow -= 1;
            PRJ_SLOW_RATE
        } else {
            1.0
        };
        p.tau += DT * rate;
        p.age += 1;
    }
    // after 寿命 its collisions are off; the actor lingers for its end motion
    s.prj_live.retain(|p| p.tau < p.spec.life + p.spec.end - 1e-6);
}

/// the dummy's frame: its anim (loaded through the loader like the move's) and position
fn dummy_frame(st: &Rc<RefCell<St>>, loader: &mut Loader) -> Option<DFrame> {
    let (key, t0, n) = {
        let s = st.borrow();
        let d = s.dummy.as_ref()?;
        (d.anim_key.clone(), d.anim_t0, d.n)
    };
    let mut anim = None;
    if let Some(k) = &key {
        let have = st.borrow().keys.get(k).copied();
        anim = match have {
            Some(i) => Some(i),
            None if !st.borrow().table.contains_key(k) => None,
            None => match loader(k) {
                Ok(l) => {
                    let mut s = st.borrow_mut();
                    s.montages.push(l);
                    let i = s.montages.len() - 1;
                    s.keys.insert(k.clone(), i);
                    Some(i)
                }
                Err(e) => {
                    let mut s = st.borrow_mut();
                    let msg = format!("dummy anim {k}: {e:#}");
                    if !s.errors.contains(&msg) {
                        s.errors.push(msg);
                    }
                    s.keys.insert(k.clone(), usize::MAX);
                    None
                }
            },
        };
        if anim == Some(usize::MAX) {
            anim = None;
        }
    }
    let s = st.borrow();
    let d = s.dummy.as_ref()?;
    let mut mt = n.saturating_sub(t0) as f32 * DT;
    if let Some(i) = anim {
        let len = s.montages[i].montage.length.max(DT);
        // idle and guard loop; reactions hold their last pose
        mt = if d.react.is_none() { mt % len } else { mt.min(len) };
    }
    Some(DFrame { pos: d.pos, act: d.act.clone(), anim, mt, hitstop: d.hitstop > 0 })
}

/// frame data of one run (DESIGN.md 9d layer 4): frames are one-based sim frames
#[derive(Clone, Debug, Default)]
pub struct FrameData {
    /// first frame a hitbox (a melee window or a projectile's collision) is on
    pub startup: Option<u32>,
    pub last_active: Option<u32>,
    /// frames with a hitbox on, between the first and the last
    pub active: u32,
    /// the attacker's first free frame (the frame after the move ends), and the frames from the last active
    /// one to it
    pub atk_free: Option<u32>,
    pub recovery: Option<u32>,
    /// the dummy's first free frame after the last hit (back in Idle, or Guard): None when the run never
    /// frees it (its reaction is unmeasured past a point) or it was never hit
    pub dmy_free: Option<u32>,
    /// dummy free − attacker free: plus means the attacker acts first
    pub adv: Option<i32>,
    pub blocked: bool,
    pub hits: usize,
    /// damage after combo scaling, summed over the run's hits
    pub damage: f32,
    pub why: Vec<String>,
}

impl FrameData {
    pub fn line(&self) -> String {
        let o = |v: Option<u32>| v.map(|x| x.to_string()).unwrap_or("-".into());
        let adv = match self.adv {
            Some(a) => format!("{}{a} on {}", if a > 0 { "+" } else { "" }, if self.blocked { "block" } else { "hit" }),
            None => format!("unmeasured on {}", if self.blocked { "block" } else { "hit" }),
        };
        format!(
            "startup {}  active {}  recovery {}  advantage {}  damage {:.2} ({} hit{})",
            o(self.startup),
            self.active,
            o(self.recovery),
            adv,
            self.damage,
            self.hits,
            if self.hits == 1 { "" } else { "s" }
        )
    }
}

impl Run {
    pub fn frame_data(&self) -> FrameData {
        let mut d = FrameData::default();
        let on: Vec<u32> = self.frames.iter().filter(|f| (f.hit && !f.freeze) || f.prj.iter().any(|p| p.active)).map(|f| f.n).collect();
        d.startup = on.first().copied();
        d.last_active = on.last().copied();
        d.active = on.len() as u32;
        d.atk_free = self.end_frame.map(|e| e + 1);
        if d.atk_free.is_none() {
            d.why.push("the move never ended (no free frame for the attacker)".into());
        }
        d.recovery = match (d.atk_free, d.last_active) {
            (Some(a), Some(l)) => Some(a.saturating_sub(l + 1)),
            _ => None,
        };
        d.hits = self.hits.len();
        d.damage = self.hits.iter().map(|h| h.dmg).sum();
        d.blocked = self.hits.iter().any(|h| h.blocked) || self.opts.dummy.as_ref().is_some_and(|o| o.stance == dummy::Stance::Guard);
        if let Some(last) = self.hits.last() {
            // measured stun when there is one (block, DamageWeak), else when the reaction plays back to Idle
            d.dmy_free = last.free.map(|k| last.frame + k).or_else(|| {
                // no recorded reaction: the dummy just stands there in the sim, so an Idle frame means nothing
                last.react.as_ref()?;
                d.why.push(format!("{} reaction: the dummy's free frame is when its recorded reaction is back to Idle (it may act sooner: unmeasured)", last.react.as_deref().unwrap_or("this")));
                self
                .frames
                .iter()
                .filter(|f| f.n > last.frame)
                .find(|f| f.dummy.as_ref().is_some_and(|x| !x.hitstop && (x.act == "Idle" || x.act == "Guard")))
                .map(|f| f.n)
            });
            if d.dmy_free.is_none() {
                d.why.push(if last.react.is_none() { "no recorded reaction to this hit (on this stance): the dummy's free frame is unmeasured".into() } else { "the dummy's reaction is unmeasured to its end".into() });
            }
        } else if self.opts.dummy.is_some() {
            d.why.push("no hit on the dummy".into());
        }
        if let (Some(a), Some(b)) = (d.atk_free, d.dmy_free) {
            d.adv = Some(b as i32 - a as i32);
        }
        d
    }

    pub fn montage_name(&self, f: &Frame) -> String {
        f.anim.map(|i| self.montages[i].name()).unwrap_or_else(|| "-".into())
    }

    /// hit windows as (step, row, montage, first sim frame, last sim frame, first/last montage frame)
    pub fn hit_spans(&self) -> Vec<(Option<i32>, String, String, u32, u32, u32, u32)> {
        let mut out: Vec<(Option<i32>, String, String, u32, u32, u32, u32)> = Vec::new();
        let mut prev = false;
        for f in &self.frames {
            if f.hit {
                let m = self.montage_name(f);
                match out.last_mut() {
                    Some(l) if prev && l.2 == m && l.0 == f.step => {
                        l.4 = f.n;
                        l.6 = f.mframe;
                    }
                    _ => out.push((f.step, f.row.clone(), m, f.n, f.n, f.mframe, f.mframe)),
                }
            }
            prev = f.hit;
        }
        out
    }

    /// the whole run as text (the `--sim` output)
    pub fn text(&self, pl: &str) -> String {
        use std::fmt::Write;
        let mut o = String::new();
        let _ = writeln!(o, "sim {pl} {}  ({})", self.attack, self.opts.describe());
        let _ = writeln!(o, "  frame  montage                      mf  mtime   rate  step row                  hit  pos y/z        windows | events");
        for f in &self.frames {
            let mut tail = f.windows.join(",");
            if let Some(d) = &f.dummy {
                tail = format!("dummy {:.0}/{:.0} {}{} | {tail}", d.pos.dot(FWD), d.pos.z, d.act, if d.hitstop { " (hit stop)" } else { "" });
            }
            if !f.events.is_empty() {
                tail = format!("{tail} | {}", f.events.join("; "));
            }
            if !f.stubs.is_empty() {
                tail = format!("{tail} | stubs: {}", f.stubs.len());
            }
            let _ = writeln!(
                o,
                "  {:5}  {:28} {:3}  {:.4}  {:4.2}  {:4} {:20} {:3}  {:6.1} {:5.1}  {}",
                f.n,
                self.montage_name(f),
                f.mframe,
                f.mt,
                f.rate,
                f.step.map(|s| s.to_string()).unwrap_or("-".into()),
                f.row,
                if f.hit { "HIT" } else { "" },
                f.pos.dot(FWD),
                f.pos.z,
                tail
            );
        }
        let _ = writeln!(o, "end: {}", self.end);
        let fd = self.frame_data();
        let _ = writeln!(o, "frame data: {}", fd.line());
        for w in &fd.why {
            let _ = writeln!(o, "  ({w})");
        }
        let _ = writeln!(o, "montages:");
        for (i, m) in self.montages.iter().enumerate() {
            let fs: Vec<u32> = self.frames.iter().filter(|f| f.anim == Some(i)).map(|f| f.n).collect();
            if let (Some(a), Some(b)) = (fs.first(), fs.last()) {
                let _ = writeln!(o, "  {:28} anim {:28} sim f{a}-f{b} ({} frames)", m.name(), m.key, fs.len());
            }
        }
        let _ = writeln!(o, "hit windows:");
        for (step, row, m, a, b, ma, mb) in self.hit_spans() {
            let _ = writeln!(o, "  step {} {row}: sim f{a}-f{b}, {m} f{ma}-f{mb}", step.map(|s| s.to_string()).unwrap_or("-".into()));
        }
        if self.opts.dummy.is_some() {
            let _ = writeln!(o, "dummy (frame: act, position along/height cm):");
            let mut prev = String::new();
            for f in &self.frames {
                if let Some(d) = &f.dummy {
                    let line = format!("{} {:.0}/{:.0}", d.act, d.pos.dot(FWD), d.pos.z);
                    if d.act != prev || f.dhit.is_some() {
                        let _ = writeln!(o, "  f{:<4} {line}{}", f.n, if d.hitstop { " (hit stop)" } else { "" });
                        prev = d.act.clone();
                    }
                }
            }
            let _ = writeln!(o, "hits on the dummy:");
            let mut total = 0.0;
            for h in &self.hits {
                total += h.dmg;
                let _ = writeln!(
                    o,
                    "  f{:<4} step {} {:24} {} dmg {:.2} (combo x{:.3}) hit stop atk {}f dummy {}f  reaction {}",
                    h.frame,
                    h.step.map(|s| s.to_string()).unwrap_or("-".into()),
                    h.row,
                    if h.blocked { "BLOCKED" } else { "hit    " },
                    h.dmg,
                    h.scale,
                    h.hs_atk,
                    h.hs_dmg,
                    h.react.as_ref().map(|r| format!("{r} (measured: {})", h.react_src)).unwrap_or("unmeasured".into())
                );
            }
            match self.hp {
                Some(hp) => { let _ = writeln!(o, "  total {total:.2} of {hp} health ({:.1}%)", 100.0 * total / hp); }
                None => { let _ = writeln!(o, "  total {total:.2} (this fighter's health is unmeasured)"); }
            }
        }
        let _ = writeln!(o, "natives called (db = reads the DB, model = known behaviour, approx = our model, not measured, stub = unknown: default return):");
        for (name, c) in &self.calls {
            let _ = writeln!(o, "  {:6} {:48} x{:<5} from f{:<4} -> {}", c.fid.tag(), name, c.count, c.first, c.ret);
        }
        for n in &self.notes {
            let _ = writeln!(o, "note: {n}");
        }
        for e in &self.errors {
            let _ = writeln!(o, "error: {e}");
        }
        o
    }
}
