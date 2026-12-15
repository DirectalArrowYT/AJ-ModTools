//! Training stage, phase 2 (DESIGN.md 9d): the dummy the move hits.
//!
//! The hit rules come from `calib/tables/rules.json`: numbers AJBot measured in the real game (calib/README.md).
//! What the recordings cover is used as measured; what they don't is reported as "unmeasured", never guessed.
//! Measured on one game build, one fighter (attacker and dummy both the table's `fighter`): another fighter
//! gets the general rules (hit stop, combo scaling, chip) but its reactions are unmeasured.

use glam::Vec3;
use serde_json::Value;
use std::sync::OnceLock;

pub const RULES: &str = include_str!("../../calib/tables/rules.json");

pub fn rules() -> &'static Value {
    static R: OnceLock<Value> = OnceLock::new();
    R.get_or_init(|| serde_json::from_str(RULES).unwrap_or(Value::Null))
}

/// what the dummy does. The game has no crouch (no crouch anims, no crouch state): not offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stance {
    Stand,
    /// jumps on the first frame (the measured jump)
    Air,
    /// holds guard
    Guard,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DummyOpts {
    pub stance: Stance,
    /// mashes jump while hit (recovers early where the recordings show it)
    pub tech: bool,
    /// a stage wall behind the dummy: cm along the line from the attacker's start where fighter centers stop
    /// (measured on St809, rules.json stage.bounds). None = open floor
    pub wall: Option<f32>,
}

impl Default for DummyOpts {
    fn default() -> Self {
        DummyOpts { stance: Stance::Stand, tech: false, wall: None }
    }
}

impl DummyOpts {
    pub fn state_key(&self) -> &'static str {
        match (self.stance, self.tech) {
            (Stance::Guard, _) => "guard",
            (Stance::Air, _) => "air",
            (_, true) => "tech",
            _ => "ground",
        }
    }
    pub fn describe(&self) -> String {
        format!("dummy {}{}", match self.stance { Stance::Stand => "stand", Stance::Air => "air", Stance::Guard => "guard" }, if self.tech { " tech" } else { "" })
    }
}

/// a hitbox sphere in the attacker's space at its sim position
#[derive(Clone, Debug)]
pub struct Sphere {
    pub c: Vec3,
    pub r: f32,
    pub row: String,
}

/// hurt capsule radius: half the measured push gap (two fighters' capsules touching)
pub fn cap_r() -> f32 {
    rules()["push_gap"]["cm"].as_f64().map(|v| v as f32 / 2.0).unwrap_or(38.0)
}
/// hurt capsule height in cm: not measured (the recordings give no height). Our model.
pub const CAP_H: f32 = 184.0;

fn seg_dist(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
    (a + ab * t - p).length()
}

/// a sphere touches the dummy's capsule standing at `pos` (feet)
pub fn touches(s: &Sphere, pos: Vec3) -> bool {
    let r = cap_r();
    seg_dist(s.c, pos + Vec3::Z * r, pos + Vec3::Z * (CAP_H - r).max(r)) <= s.r + r
}

/// frames a hit-slow timer of `sec` stays on (on while t > 0, t -= 1/60 per frame, f32: the fitted rule)
pub fn timer_frames(sec: f32) -> u32 {
    let (mut t, dt, mut n) = (sec, 1.0f32 / 60.0, 0);
    while t > 0.0 && n < 999 {
        n += 1;
        t -= dt;
    }
    n
}

/// one DamageParam row, the fields the rules use
/// frames a blocked dummy stays stuck after its guard hit stop (measured on jab, Quirk 1 and Quirk 2: 28 each)
pub const GUARD_STUN: u32 = 28;
/// frames a DamageWeak dummy stays stuck after its hit stop and AdditionalFrame (measured: jab 40, Quirk 1 42,
/// Unguardable 40-41; all three rows have KnockBackTime 0.45, so how it scales with that is unmeasured)
pub const WEAK_STUN: u32 = 41;

#[derive(Clone, Debug, Default)]
pub struct Row {
    pub value: f32,
    pub kind: String,
    pub combo: f32,
    pub guard_rate: f32,
    pub unguardable: bool,
    /// HitSlowSec Attack, Damage, AttackAtGuard, DamageAtGuard
    pub hs: [f32; 4],
    pub hits: u32,
    pub interval: f32,
    /// Group_Basic AdditionalFrame: extra hitstun frames
    pub additional: f32,
}

fn jf(v: &Value) -> f32 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0) as f32,
        Value::String(s) => s.trim().parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

pub fn row(damage_param: &Value, name: &str) -> Option<Row> {
    let v = damage_param.get(name)?;
    let b = &v["Group_Basic"];
    let h = &v["Group_HitSlow"];
    Some(Row {
        value: jf(&b["DamageValue"]),
        kind: b["DamageType"].as_str().unwrap_or("").into(),
        combo: jf(&b["ComboPower"]),
        guard_rate: jf(&b["GuardMitigationRate"]),
        unguardable: jf(&b["Unguardable"]) != 0.0,
        hs: [jf(&h["HitSlowSecAttack"]), jf(&h["HitSlowSecDamage"]), jf(&h["HitSlowSecAttackAtGuard"]), jf(&h["HitSlowSecDamageAtGuard"])],
        hits: (jf(&v["連続ヒット"]["ヒット回数"]) as u32).max(1),
        interval: jf(&v["連続ヒット"]["ヒット間隔時間"]),
        additional: jf(&b["AdditionalFrame"]),
    })
}

/// a measured reaction: the dummy's path from the hit frame, [along the hit, lateral, height] in cm
#[derive(Clone, Debug)]
pub struct Reaction {
    pub act: String,
    /// frames until the dummy was back to Idle (or the recording's next hit, when `cut`)
    pub frames: u32,
    /// the recording hit again before this reaction ended: past `frames` is unmeasured
    pub cut: bool,
    pub curve: Vec<[f32; 3]>,
    pub source: String,
}

/// the measured reaction for `move/row/state` on `pl`: the longest uncut recording, else the longest
/// `nth`: which hit of a multi-hit row this is (0 = first): each recording's nth hit of the row is
/// preferred, since the knockback differs per hit
pub fn reaction(pl: &str, attack: &str, row: &str, state: &str, nth: usize) -> Option<Reaction> {
    let r = rules();
    if r["fighter"].as_str() != Some(pl) {
        return None;
    }
    let all = r["reactions"].get(format!("{attack}/{row}/{state}"))?.as_array()?;
    let mut nths: Vec<&Value> = Vec::new();
    let mut labels: Vec<&str> = all.iter().filter_map(|m| m["label"].as_str()).collect();
    labels.dedup();
    for l in labels {
        let of: Vec<&Value> = all.iter().filter(|m| m["label"].as_str() == Some(l)).collect();
        if let Some(m) = of.get(nth) {
            nths.push(m);
        }
    }
    let list: Vec<&Value> = if nths.is_empty() { all.iter().collect() } else { nths };
    // ties go to the first recording (max_by_key keeps the last, so search the list reversed)
    // prefer curves the stage wall didn't clip (the sim applies its own wall)
    let best = list.into_iter().rev().max_by_key(|m| (!m["wall"].as_bool().unwrap_or(false), !m["cut"].as_bool().unwrap_or(true), m["frames"].as_u64().unwrap_or(0)))?;
    Some(Reaction {
        act: best["act"].as_str().unwrap_or("").into(),
        frames: best["frames"].as_u64().unwrap_or(0) as u32,
        cut: best["cut"].as_bool().unwrap_or(true),
        curve: best["curve"].as_array()?.iter().map(|p| [jf(&p[0]), jf(&p[1]), jf(&p[2])]).collect(),
        source: format!("{} hit {}", best["label"].as_str().unwrap_or("?"), best["k"].as_u64().unwrap_or(0) + 1),
    })
}

/// the dm/co anim the dummy plays for a reaction act. The game picks it natively
/// (damage.SetAnimationForDamage*): this mapping is ours (approx), by the anim names.
pub fn anim_for(act: &str, airborne: bool, launched: bool) -> &'static str {
    match act {
        "DamageWeak" if airborne => "dm011_DmgFrontWeakAir",
        "DamageWeak" => "dm000_DmgFrontWeak",
        "DamageStrong" if launched => "dm020_DmgBlowOffBack",
        "DamageStrong" => "dm001_DmgFrontStrong",
        "DamageStrongBound" => "dm022_DmgBlowOffBelow",
        "DamageStraight" => "dm020_DmgBlowOffBack",
        "Guard" | "AirGuard" => "co051_GuardKnockBack",
        "DamageDownRecover" => "dm090_Recover",
        _ => "dm000_DmgFrontWeak",
    }
}

pub fn combo_k(guard: bool) -> f32 {
    let c = &rules()["combo"];
    jf(if guard { &c["k_guard"] } else { &c["k"] })
}

pub fn push_gap() -> f32 {
    cap_r() * 2.0
}

pub fn hp(pl: &str) -> Option<f32> {
    let r = rules();
    (r["fighter"].as_str() == Some(pl)).then(|| jf(&r["hp"]))
}

/// the measured jump (z per frame from the jump press)
pub fn air_z(frame: usize) -> f32 {
    let z = rules()["air_jump"]["z"].as_array();
    z.and_then(|z| z.get(frame).or(z.last())).map(jf).unwrap_or(0.0)
}

pub fn air_act(frame: usize) -> String {
    let a = rules()["air_jump"]["act"].as_array();
    a.and_then(|a| a.get(frame).or(a.last())).and_then(|v| v.as_str()).unwrap_or("Idle").into()
}

/// one hit the dummy took
#[derive(Clone, Debug)]
pub struct Hit {
    pub frame: u32,
    pub step: Option<i32>,
    pub row: String,
    pub dmg: f32,
    pub scale: f32,
    pub blocked: bool,
    /// hit stop frames: attacker, dummy
    pub hs_atk: u32,
    pub hs_dmg: u32,
    pub react: Option<String>,
    pub react_src: String,
    /// frames from the hit to the dummy's first free frame, where measured (DESIGN.md 9d phase 4)
    pub free: Option<u32>,
}

/// the dummy on one sim frame
#[derive(Clone, Debug, Default)]
pub struct DFrame {
    pub pos: Vec3,
    pub act: String,
    /// index into Run::montages and the montage time
    pub anim: Option<usize>,
    pub mt: f32,
    pub hitstop: bool,
}

/// the dummy's running state inside a sim run
pub struct Dummy {
    pub opts: DummyOpts,
    pub pl: String,
    pub attack: String,
    pub pos: Vec3,
    pub base: Vec3,
    pub react: Option<(Reaction, u32)>,
    pub react_frame: u32,
    pub hitstop: u32,
    pub combo: f32,
    pub hits: Vec<Hit>,
    /// (step, row) -> (count, last frame)
    pub landed: std::collections::BTreeMap<(i32, String), (u32, u32)>,
    pub act: String,
    pub anim_key: Option<String>,
    pub anim_t0: u32,
    pub n: u32,
}

impl Dummy {
    pub fn new(opts: DummyOpts, pl: &str, attack: &str, at: Vec3) -> Self {
        Dummy {
            act: if opts.stance == Stance::Guard { "Guard".into() } else { "Idle".into() },
            anim_key: Some(if opts.stance == Stance::Guard { "co050_Guard".into() } else { "co000_Idle".into() }),
            opts,
            pl: pl.into(),
            attack: attack.into(),
            pos: at,
            base: at,
            react: None,
            react_frame: 0,
            hitstop: 0,
            combo: 0.0,
            hits: Vec::new(),
            landed: Default::default(),
            anim_t0: 0,
            n: 0,
        }
    }

    pub fn reacting(&self) -> bool {
        self.react.is_some()
    }

    /// test the frame's hitbox spheres; on a hit returns it (the caller freezes the attacker)
    /// `prj`: the projectile instance the spheres belong to (its multi-hit count is its own, and its interval
    /// runs in real frames: measured, q2's projectiles hit every 9 f through the attacker's hit stop)
    pub fn test(&mut self, n: u32, step: Option<i32>, prj: Option<u32>, spheres: &[Sphere], damage_param: &Value, notes: &mut Vec<String>) -> Option<Hit> {
        let st = match prj { Some(i) => 1000 + i as i32, None => step.unwrap_or(-1) };
        for s in spheres {
            if !touches(s, self.pos) {
                continue;
            }
            let Some(r) = row(damage_param, &s.row) else {
                note(notes, format!("hitbox row {} is not in DamageParam: no hit", s.row));
                continue;
            };
            let e = self.landed.entry((st, s.row.clone())).or_insert((0, 0));
            let gap = (r.interval * 60.0).ceil().max(1.0) as u32;
            if e.0 >= r.hits || (e.0 > 0 && n < e.1 + gap) {
                continue;
            }
            e.0 += 1;
            let nth = (e.0 - 1) as usize;
            let blocked = self.opts.stance == Stance::Guard && !r.unguardable;
            let scale = (1.0 - combo_k(blocked) * self.combo).max(0.0);
            self.combo += r.combo;
            let dmg = r.value * scale * if blocked { r.guard_rate } else { 1.0 };
            let (sa, sd) = if blocked { (r.hs[2], r.hs[3]) } else { (r.hs[0], r.hs[1]) };
            let hs_atk = timer_frames(sa).saturating_sub(1);
            let hs_dmg = timer_frames(sd);
            // the interval timer stops while the attacker is frozen (calib: chain hits 11 f apart on hit, 12 on
            // guard, for a 9 f interval)
            self.landed.get_mut(&(st, s.row.clone())).unwrap().1 = if prj.is_some() { n } else { n + hs_atk };
            let state = if self.opts.stance == Stance::Guard && !blocked { "guard" } else { self.opts.state_key() };
            let re = reaction(&self.pl, &self.attack, &s.row, state, nth);
            let (react, src) = match &re {
                Some(m) => (Some(m.act.clone()), m.source.clone()),
                None => {
                    note(notes, format!("reaction to {}/{} ({state}) unmeasured: the dummy stays where it is", self.attack, s.row));
                    (None, String::new())
                }
            };
            self.base = self.pos;
            self.react = re.map(|m| (m, n));
            self.react_frame = n;
            self.hitstop = hs_dmg;
            if let Some(a) = &react {
                let launched = self.react.as_ref().map(|(m, _)| m.curve.iter().any(|p| p[2] > 50.0)).unwrap_or(false);
                self.act = a.clone();
                self.anim_key = Some(anim_for(a, self.pos.z > 5.0, launched).into());
                self.anim_t0 = n;
            }
            // when the dummy can act again (AJBot: the dummy mashes jump, calib/scenarios.py adv): after a block,
            // its hit stop + 28 f (jab, Quirk 1, Quirk 2 alike); after a DamageWeak hit, its hit stop +
            // AdditionalFrame + 41 f (jab 40, Quirk 1 42, Unguardable 40-41). Others (knockdowns) are unmeasured
            let free = if blocked {
                Some(hs_dmg + GUARD_STUN)
            } else if react.as_deref() == Some("DamageWeak") {
                Some(hs_dmg + r.additional.max(0.0) as u32 + WEAK_STUN)
            } else {
                None
            };
            let h = Hit { frame: n, step, row: s.row.clone(), dmg, scale, blocked, hs_atk, hs_dmg, react, react_src: src, free };
            self.hits.push(h.clone());
            return Some(h);
        }
        None
    }

    /// move the dummy one frame (after the hit test). `fwd` is the attacker's facing.
    /// the stage wall stops the dummy's center (along only: height still follows the curve)
    pub fn clamp_wall(&mut self, fwd: Vec3) {
        if let Some(w) = self.opts.wall {
            let a = self.pos.dot(fwd);
            if a > w {
                self.pos -= fwd * (a - w);
            }
        }
    }

    pub fn advance(&mut self, n: u32, fwd: Vec3, notes: &mut Vec<String>) {
        self.n = n;
        if self.hitstop > 0 {
            self.hitstop -= 1;
        }
        if let Some((m, f0)) = &self.react {
            let i = (n - f0) as usize;
            if let Some(p) = m.curve.get(i) {
                // the sim keeps both fighters on one line: in the game the attacker turns after a dummy
                // knocked sideways (p[1]), the sim doesn't model turning, so the sideways part is dropped
                if p[1].abs() > 10.0 {
                    note(notes, "the dummy's sideways knockback is dropped (the sim keeps both fighters on one line; the game's attacker turns after it)".to_string());
                }
                self.pos = Vec3::new(self.base.x, self.base.y, 0.0) + fwd * p[0] + Vec3::Z * p[2];
                self.clamp_wall(fwd);
            } else if i as u32 >= m.frames {
                if m.cut {
                    note(notes, format!("{} past frame {} unmeasured (the recording was hit again): the dummy holds", m.act, m.frames));
                } else {
                    self.act = if self.opts.stance == Stance::Guard { "Guard".into() } else { "Idle".into() };
                    self.anim_key = Some(if self.opts.stance == Stance::Guard { "co050_Guard".into() } else { "co000_Idle".into() });
                    self.anim_t0 = n;
                    self.pos.z = 0.0;
                    self.react = None;
                }
            }
            return;
        }
        if self.opts.stance == Stance::Air && self.hits.is_empty() {
            self.pos.z = air_z(n.saturating_sub(1) as usize);
            let a = air_act(n.saturating_sub(1) as usize);
            if a != self.act {
                self.anim_key = Some(match a.as_str() {
                    "JumpBegin" => "co020_JumpBegin",
                    "JumpRise" => "co021_JumpRise",
                    "JumpTop" => "co022_JumpTop",
                    "Land" => "co030_Land",
                    _ => "co000_Idle",
                }.into());
                self.anim_t0 = n;
                self.act = a;
            }
        }
    }
}

fn note(notes: &mut Vec<String>, s: String) {
    if !notes.contains(&s) {
        notes.push(s);
    }
}
