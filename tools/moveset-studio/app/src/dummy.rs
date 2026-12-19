//! Training stage, phase 2 (DESIGN.md 9d): the dummy the move hits.
//!
//! The hit rules come from `calib/tables/rules.json`: numbers AJBot measured in the real game (calib/README.md).
//! What the recordings cover is used as measured; what they don't is reported as "unmeasured", never guessed.
//! Measured on one game build, one fighter (attacker and dummy both the table's `fighter`): another fighter
//! gets the general rules (hit stop, combo scaling, chip). Reactions the recordings don't have run the game's own
//! damage Lua (Common/Battle/Damage, `ReactFn`), with the damage.* natives read from the exe (calib/HIT_RULES.md);
//! `--react-check Pl02` compares that path with the recordings.
//!
//! The dummy is its own fighter (`victim_pl`, base Pl01 by default): its capsule and health come from its DB
//! (`Body`), its reactions from its damage Lua and its anims. Recorded reactions apply only to the recorded pair.
//! Read from the exe (calib/HIT_RULES.md "Damage, combo scaling, hit stop"): the damage (combo scaling through the
//! ComboPower gauge and the FC_DamageComboAdjust curve, chip, the combo damage cap) and which HitSlowSec values a
//! hit uses. Still measured with attacker == dummy == Pl02 and used for any dummy: the hit stop countdown, the air
//! stance's jump (`air_z`, Pl02's jump), tech windows, and the contact gap read as the sum of the two radii.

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
    /// the stage's walls as planes in the sim's frame: a fighter's centre stays where n . pos <= d (from the same
    /// measured bounds). Empty = only `wall`. A centre past one is pushed back along n, so it slides along the wall
    pub walls: Vec<(Vec3, f32)>,
}

impl Default for DummyOpts {
    fn default() -> Self {
        DummyOpts { stance: Stance::Stand, tech: false, wall: None, walls: Vec::new() }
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
/// the fighter the recordings used as the dummy (rules.json `dummy`)
pub fn recorded_dummy() -> &'static str {
    rules()["dummy"].as_str().unwrap_or("Pl02")
}

thread_local! {
    static VICTIM: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// the training stage's dummy fighter: base Pl01 (the game's roster: its first fighter), MS_VICTIM to try another,
/// the recorded dummy inside a recordings check (`VictimGuard`)
pub fn victim_pl() -> String {
    if let Some(v) = VICTIM.with(|v| v.borrow().clone()) {
        return v;
    }
    std::env::var("MS_VICTIM").ok().filter(|v| v.starts_with("Pl")).unwrap_or_else(|| "Pl01".into())
}

/// on this thread, the dummy is `pl` until the guard drops (the recordings checks replay the recorded pair)
pub struct VictimGuard(Option<String>);

impl VictimGuard {
    pub fn set(pl: &str) -> VictimGuard {
        VictimGuard(VICTIM.with(|v| v.borrow_mut().replace(pl.to_string())))
    }
}

impl Drop for VictimGuard {
    fn drop(&mut self) {
        let old = self.0.take();
        VICTIM.with(|v| *v.borrow_mut() = old);
    }
}

/// a fighter's body from its DB: the capsule (CharacterParam CapsuleSize) and health (GaugeParam Health
/// ゲージ最大量). The recorded Pl02 matches: radius 38 (contact gap 76 = 2 x 38), half height 92, health 250
/// (measured 250.5)
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    pub pl: String,
    pub radius: f32,
    /// capsule height (2 x HalfHeight), feet to top
    pub height: f32,
    pub hp: Option<f32>,
    /// the damage rules' data for this fighter as the one hit (combo gauge, curves); None: not read
    pub damage: Option<DamageRule>,
}

/// a CurveFloat asset's FloatCurve (UE FRichCurve), as fmcli's json gives it
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Curve {
    pub keys: Vec<CurveKey>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CurveKey {
    pub t: f32,
    pub v: f32,
    /// RCIM_Linear / RCIM_Constant / RCIM_Cubic: how the segment from this key to the next runs
    pub interp: String,
    pub arrive: f32,
    pub leave: f32,
}

impl Curve {
    /// from `fmcli json` of a CurveFloat asset
    pub fn from_asset(v: &Value) -> Option<Curve> {
        let o = v.as_array()?.iter().find(|e| e["Type"].as_str() == Some("CurveFloat"))?;
        let keys: Vec<CurveKey> = o["Properties"]["FloatCurve"]["Keys"]
            .as_array()?
            .iter()
            .map(|k| CurveKey {
                t: jf(&k["Time"]),
                v: jf(&k["Value"]),
                interp: k["InterpMode"].as_str().unwrap_or("RCIM_Linear").into(),
                arrive: jf(&k["ArriveTangent"]),
                leave: jf(&k["LeaveTangent"]),
            })
            .collect();
        (!keys.is_empty()).then_some(Curve { keys })
    }

    /// FRichCurve::Eval with constant extrapolation (the assets set no other)
    pub fn eval(&self, t: f32) -> f32 {
        let k = &self.keys;
        if k.is_empty() {
            return 0.0;
        }
        if t <= k[0].t {
            return k[0].v;
        }
        let last = &k[k.len() - 1];
        if t >= last.t {
            return last.v;
        }
        let i = k.windows(2).position(|w| t < w[1].t).unwrap_or(0);
        let (a, b) = (&k[i], &k[i + 1]);
        let d = b.t - a.t;
        let x = if d > 0.0 { (t - a.t) / d } else { 0.0 };
        match a.interp.as_str() {
            "RCIM_Constant" => a.v,
            "RCIM_Cubic" => {
                // UE: Bezier through the tangents scaled by a third of the segment
                let (p0, p3) = (a.v, b.v);
                let (p1, p2) = (p0 + a.leave * d / 3.0, p3 - b.arrive * d / 3.0);
                let u = 1.0 - x;
                u * u * u * p0 + 3.0 * u * u * x * p1 + 3.0 * u * x * x * p2 + x * x * x * p3
            }
            _ => a.v + (b.v - a.v) * x,
        }
    }
}

/// what a hit's damage reads besides the row (exe 12-02, calib/HIT_RULES.md "Damage"): the game's data, never
/// numbers of ours
#[derive(Clone, Debug, PartialEq, Default)]
pub struct DamageRule {
    /// /Game/Character/Common/Curve/FC_DamageComboAdjust (the damage component's +0x998): combo gauge -> scale
    pub combo_curve: Option<Curve>,
    /// /Game/Character/Common/Curve/FC_DamageVitalAdjust (+0x990): health -> scale
    pub vital_curve: Option<Curve>,
    /// the victim's GaugeParam ComboPower ゲージ最大量 (EGaugeName 13)
    pub combo_max: Option<f32>,
    /// ActionParam ダメージ.ガード時のコンボ補正増加倍率 (+0xa40): a guarded hit adds ComboPower x this
    pub guard_combo_rate: Option<f32>,
}

/// floor(x * 1000) / 1000, as the exe rounds its scale factors (roundps mode 1, x 1000.0 at 0x147762e60, x 0.001
/// at 0x147751c30)
fn milli_floor(x: f32) -> f32 {
    (x * 1000.0).floor() * 0.001
}

/// the combo scaling of a hit (exe FUN_1458a1760, damage component vtable +0x520): the FC_DamageComboAdjust curve
/// at the victim's ComboPower gauge (clamped 0..100), floored to 0.001, at most 1, at least the row's
/// ComboPowerMinRate. None when the curve wasn't read
pub fn combo_scale(rule: Option<&DamageRule>, gauge: f32, min_rate: f32) -> Option<f32> {
    let c = rule?.combo_curve.as_ref()?;
    Some(milli_floor(c.eval(gauge.clamp(0.0, 100.0))).min(1.0).max(min_rate))
}

/// a hit's damage (exe FUN_1458a27d0, damage component vtable +0x518). `scale` is combo_scale's, `acc` the
/// damage the victim took so far in this combo (+0xa34, cleared when its combo count is 0), `hp` its max health.
/// Not modelled (no attacker or victim state in the sim): the attacker's buffs (FUN_1458a11d0, 1 with none), the
/// state halvings (x0.5 at 0x14a12c3c8 / 0x14a12c3cc), the attacker's guard-rate bonus (FUN_1458050e0, 0 with no
/// status) and the victim's guard factor (+0x1d4 of FUN_1458ac4d0, not read; the recordings' chip fits 1)
pub fn hit_damage(r: &Row, blocked: bool, scale: f32, acc: f32, hp: Option<f32>, rule: Option<&DamageRule>, notes: &mut Vec<String>) -> f32 {
    let mut d = r.value;
    if blocked {
        // a guarded hit (param 1 or 3): x clamp(GuardMitigationRate + bonus, 0, 1)
        d *= r.guard_rate.clamp(0.0, 1.0);
    }
    // FC_DamageVitalAdjust: one constant key in this build, then the health input doesn't matter
    match rule.and_then(|x| x.vital_curve.as_ref()) {
        Some(c) if c.keys.len() == 1 => d *= milli_floor(c.keys[0].v).clamp(0.0, 1.0),
        Some(_) => note(notes, "FC_DamageVitalAdjust has several keys: not applied (its health input isn't verified)".into()),
        None => {}
    }
    d *= scale;
    // the combo damage cap: 0.9 of max health (0x14784685c; 0.8 at 0x14779ae70 when the hit's +0x34f is set, not
    // read). Up to it a hit is cut to what is left; past it a hit does floor(d x 0.02) (0x147762dac), clamped to
    // 0.1 (0x14777e1d8) .. 1
    if let Some(hp) = hp {
        let cap = hp * 0.9;
        if acc < cap {
            if acc + d > cap {
                d = cap - acc;
            }
        } else {
            d = (d * 0.02).floor().clamp(0.1, 1.0);
        }
    }
    d
}

impl Body {
    /// the recorded dummy's body (rules.json), for runs without the game's DB at hand (tests, --sim-check)
    pub fn recorded() -> Body {
        let r = rules();
        Body {
            pl: recorded_dummy().into(),
            radius: r["push_gap"]["cm"].as_f64().map(|v| v as f32 / 2.0).unwrap_or(38.0),
            height: 184.0,
            hp: r["hp"].as_f64().map(|v| v as f32),
            damage: None,
        }
    }

    /// from the fighter's CharacterParam.json and GaugeParam.json (Common's GaugeParam when it has none)
    pub fn from_db(pl: &str, char_param: &Value, gauge: &Value) -> Option<Body> {
        let c = &char_param["CapsuleSize"];
        let radius = jf_opt(&c["Radius"])?;
        let half = jf_opt(&c["HalfHeight"])?;
        Some(Body { pl: pl.into(), radius, height: 2.0 * half, hp: jf_opt(&gauge["Health"]["ゲージ最大量"]), damage: None })
    }
}

fn jf_opt(v: &Value) -> Option<f32> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).map(|x| x as f32)
}

pub fn cap_r() -> f32 {
    Body::recorded().radius
}
/// the recorded dummy's capsule height in cm (Pl02 CharacterParam HalfHeight 92 x 2)
pub const CAP_H: f32 = 184.0;

fn seg_dist(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
    (a + ab * t - p).length()
}

/// a sphere touches the dummy's capsule standing at `pos` (feet)
pub fn touches(s: &Sphere, pos: Vec3, body: &Body) -> bool {
    let r = body.radius;
    seg_dist(s.c, pos + Vec3::Z * r, pos + Vec3::Z * (body.height - r).max(r)) <= s.r + r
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
#[derive(Clone, Debug, Default)]
pub struct Row {
    pub value: f32,
    pub kind: String,
    pub combo: f32,
    /// Group_Basic ComboPowerMinRate: the combo scaling never goes below it
    pub combo_min: f32,
    pub guard_rate: f32,
    pub unguardable: bool,
    /// HitSlowSec Attack, Damage, AttackAtGuard, DamageAtGuard
    pub hs: [f32; 4],
    pub hits: u32,
    pub interval: f32,
    /// Group_Basic AdditionalFrame: extra hitstun frames
    pub additional: f32,
    /// Group_Basic NoDownFrame (the row's +0x20, x 1/60 by the reader 0x145915a51)
    pub no_down: f32,
    /// Group_Basic DamagePower, GravityRate, KnockBackTime / Distance; Group_Direction DamageDirectionAdjustPitch
    pub power: f32,
    pub gravity_rate: f32,
    pub kb_time: f32,
    pub kb_dist: f32,
    pub pitch: f32,
    /// Group_Direction DamageDirectionAdjustYaw (the row's +0xac): the damage direction turned about up (0x145892a10)
    pub yaw: f32,
    /// 属性 受け身不可能, ダウン受け身不可能; 壁バウンド有効
    pub no_tech: bool,
    pub no_down_tech: bool,
    pub wall_bound: bool,
    /// 壁バウンド時の初期速度倍率 (the row's +0x1e4; the reader's default 1.0 when the row has none)
    pub wall_rate: f32,
    /// Group_Basic bForceAirGuard (the row's +0x70): a block puts a ground guard into AirGuard
    pub force_air_guard: bool,
}

/// one hit as the game's damage Lua sees it (the damage.* getters): the row's values and where the dummy is.
/// The exe (12-02 build, calib/HIT_RULES.md): DamagePower +0x1a0 (SetDamageImpact clamps it to 0..1),
/// AdditionalTime +0x1a4, GravityRate +0x1b4 (GetDamageGravity: max(rate, 0.1) x gravity, or x1 when asked to
/// ignore it), KnockBackTime / Distance +0xa38 / +0xa3c
#[derive(Clone, Debug, PartialEq)]
pub struct DamageReq {
    /// the reaction: BeginDamage_<process> in Common/Battle/Damage
    pub process: String,
    pub power: f32,
    /// seconds (AdditionalFrame / 60)
    pub add_time: f32,
    /// seconds (NoDownFrame / 60): damage.IsTouchGroundForDamage is false before this
    pub no_down_time: f32,
    pub gravity_rate: f32,
    pub kb_time: f32,
    pub kb_dist: f32,
    /// degrees up from the hit's direction (DamageDirectionAdjustPitch)
    pub pitch: f32,
    /// the dummy's height when hit
    pub z: f32,
    /// the dummy techs (mashes jump) where the row lets it: 属性 受け身不可能 / ダウン受け身不可能
    pub tech: bool,
    pub no_tech: bool,
    pub no_down_tech: bool,
    /// cm from the dummy to the attacker (flat on the ground, 3D in the air): damage.SetAnimationForDamagePulledUp
    /// scales its root motion by this / 350
    pub atk_dist: f32,
    /// cm from the dummy back to the stage wall (its centre's stop), and the row's 壁バウンド有効
    pub wall: Option<f32>,
    /// the stage walls in the reaction run's own frame (n . pos <= d from where it was hit); empty = `wall` only
    pub walls: Vec<(Vec3, f32)>,
    pub wall_bound: bool,
    /// the row's wall-bounce speed rate (damage.GetWallBoundInitialSpeedRate)
    pub wall_rate: f32,
}

impl DamageReq {
    /// the hit of row `r` on a dummy at height `z`
    pub fn of(r: &Row, z: f32) -> Self {
        DamageReq {
            process: process_for(&r.kind),
            power: r.power,
            add_time: r.additional.max(0.0) / 60.0,
            no_down_time: r.no_down / 60.0,
            gravity_rate: r.gravity_rate,
            kb_time: r.kb_time,
            kb_dist: r.kb_dist,
            pitch: r.pitch,
            z,
            tech: false,
            no_tech: r.no_tech,
            no_down_tech: r.no_down_tech,
            atk_dist: 0.0,
            wall: None,
            walls: Vec::new(),
            wall_bound: r.wall_bound,
            wall_rate: r.wall_rate,
        }
    }
}

/// the reaction the game runs for a row's DamageType on an ordinary hit (the picker 0x1458bc570 takes the row's
/// process for situations 0 and 5): the same name, AlwaysWeak as Weak. The other situations (air, wall, down) and
/// the process ids are native: unmeasured
pub fn process_for(kind: &str) -> String {
    match kind {
        "AlwaysWeak" | "" => "Weak".into(),
        k => k.into(),
    }
}

/// runs a reaction through the game's damage Lua (main.rs: a `damage:` sim run of the dummy's fighter)
pub type ReactFn<'a> = dyn Fn(&DamageReq) -> Option<Reaction> + 'a;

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
        combo_min: jf(&b["ComboPowerMinRate"]),
        guard_rate: jf(&b["GuardMitigationRate"]),
        unguardable: jf(&b["Unguardable"]) != 0.0,
        hs: [jf(&h["HitSlowSecAttack"]), jf(&h["HitSlowSecDamage"]), jf(&h["HitSlowSecAttackAtGuard"]), jf(&h["HitSlowSecDamageAtGuard"])],
        hits: (jf(&v["連続ヒット"]["ヒット回数"]) as u32).max(1),
        interval: jf(&v["連続ヒット"]["ヒット間隔時間"]),
        additional: jf(&b["AdditionalFrame"]),
        no_down: jf(&b["NoDownFrame"]),
        power: jf(&b["DamagePower"]),
        gravity_rate: if b["GravityRate"].is_null() { 1.0 } else { jf(&b["GravityRate"]) },
        kb_time: jf(&b["KnockBackTime"]),
        kb_dist: jf(&b["KnockBackDistance"]),
        pitch: jf(&v["Group_Direction"]["DamageDirectionAdjustPitch"]),
        yaw: jf(&v["Group_Direction"]["DamageDirectionAdjustYaw"]),
        no_tech: jb(&v["属性"]["受け身不可能"]),
        no_down_tech: jb(&v["属性"]["ダウン受け身不可能"]),
        wall_bound: jb(&v["壁バウンド有効"]),
        wall_rate: jf_opt(&v["壁バウンド時の初期速度倍率"]).unwrap_or(1.0),
        force_air_guard: jb(&b["bForceAirGuard"]),
    })
}

fn jb(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::String(s) => s.eq_ignore_ascii_case("true") || s.trim() == "1",
        Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
        _ => false,
    }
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
    /// per curve frame: the anim and its montage time (a reaction run through the game's Lua); empty for a
    /// recording (anim_for picks one anim)
    pub anims: Vec<(String, f32)>,
    /// frames from the hit to the first free frame, when the reaction says (SetReturnToNormalFromDamage)
    pub free: Option<u32>,
    /// per curve frame: the dummy can't be hit (the reaction's invincibility); empty = never
    pub inv: Vec<bool>,
    /// the reaction's Lua calls damage.TurnToDamageDirection (exe 0x1458c54a0): the dummy turns to face against the
    /// damage direction when it starts
    pub turn: bool,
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

/// the centre gap where two fighters' capsules touch. Measured 76 cm with Pl02 on both sides (2 x radius 38); the
/// sum of the two radii is our reading of that, the recordings can't tell it apart from twice the dummy's
pub fn push_gap(attacker_r: f32, victim: &Body) -> f32 {
    attacker_r + victim.radius
}

pub fn hp(pl: &str) -> Option<f32> {
    let r = rules();
    (r["dummy"].as_str() == Some(pl)).then(|| jf(&r["hp"]))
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
    /// the dummy's horizontal facing (unit; zero = toward the attacker's start, -FWD)
    pub face: Vec3,
}

/// the dummy moving from `hv0` to `hv` (attacker-to-dummy, horizontal) doesn't get closer to the attacker than the
/// contact gap `gap`, or than it already was: the move back along the side it came from (`hv0`) that undoes the
/// rest, keeping its sideways part. None when it didn't close in, or the heights don't overlap (`dz`, the dummy's
/// capsule height `h`). See Dummy::stop_at_attacker
pub fn block_into(hv0: Vec3, hv: Vec3, dz: f32, gap: f32, h: f32) -> Option<Vec3> {
    let d0 = hv0.length();
    if d0 < 1e-3 || dz.abs() >= h {
        return None;
    }
    let n = hv0 / d0;
    let along = hv.dot(n);
    let floor = gap.min(d0);
    (along < floor - 1e-4).then(|| n * (floor - along))
}

/// the dummy's running state inside a sim run
pub struct Dummy {
    pub opts: DummyOpts,
    /// where the attacker is this frame (the sim sets it before the hit test)
    pub atk_pos: Vec3,
    /// the attacker
    #[allow(dead_code)]
    pub pl: String,
    /// the dummy's own fighter: its capsule and health
    pub body: Body,
    /// the attacker's capsule radius (the contact gap)
    pub atk_r: f32,
    pub attack: String,
    pub pos: Vec3,
    pub base: Vec3,
    pub react: Option<(Reaction, u32)>,
    pub react_frame: u32,
    /// the reaction's horizontal direction away from the attacker: the attacker's facing at the hit turned by the
    /// row's DamageDirectionAdjustYaw (exe 0x145892a10: RotateAngleAxis(yaw, up), then the pitch); set on its first
    /// frame from the row's yaw
    pub kdir: Option<Vec3>,
    pub kyaw: f32,
    /// the attacker's facing on the last frame (advance's `fwd`)
    pub fwd: Vec3,
    /// the dummy's horizontal facing: toward the attacker (-FWD) until a reaction turns it (Reaction::turn)
    pub face: Vec3,
    pub hitstop: u32,
    /// the victim's ComboPower gauge (EGaugeName 13): the ComboPower of the combo's hits so far
    pub combo: f32,
    /// the damage taken in this combo (the damage component's +0xa34; the combo damage cap)
    pub combo_dmg: f32,
    pub hits: Vec<Hit>,
    /// (step, row) -> (count, last frame)
    pub landed: std::collections::BTreeMap<(i32, String), (u32, u32)>,
    pub act: String,
    pub anim_key: Option<String>,
    pub anim_t0: u32,
    /// frames the anim had already played before this run (a dummy carried over from the last move, carry_over)
    pub anim_carry: u32,
    pub n: u32,
    /// it has been hit (an air dummy stops its jump then)
    pub touched: bool,
    /// the frame it can act again after its last hit, where measured (Hit::free)
    pub free_at: Option<u32>,
    /// the anim's montage time this frame, when the reaction gives it (Reaction::anims)
    pub anim_mt: Option<f32>,
}

impl Dummy {
    pub fn new(opts: DummyOpts, pl: &str, body: Body, atk_r: f32, attack: &str, at: Vec3) -> Self {
        Dummy {
            body,
            atk_r,
            act: if opts.stance == Stance::Guard { "Guard".into() } else { "Idle".into() },
            anim_key: Some(if opts.stance == Stance::Guard { "co050_Guard".into() } else { "co000_Idle".into() }),
            opts,
            pl: pl.into(),
            attack: attack.into(),
            pos: at,
            base: at,
            react: None,
            atk_pos: Vec3::ZERO,
            react_frame: 0,
            kdir: None,
            kyaw: 0.0,
            fwd: crate::sim::FWD,
            hitstop: 0,
            combo: 0.0,
            combo_dmg: 0.0,
            hits: Vec::new(),
            landed: Default::default(),
            anim_t0: 0,
            anim_carry: 0,
            n: 0,
            touched: false,
            free_at: None,
            anim_mt: None,
            face: -crate::sim::FWD,
        }
    }

    fn play(&mut self, key: &str, n: u32) {
        self.anim_key = Some(key.into());
        self.anim_t0 = n;
        self.anim_carry = 0;
        self.anim_mt = None;
    }

    /// keep this dummy for the next move of a live session (the Play tab): its reaction, hit stop and combo
    /// scaling go on, with the next run's frames counted from 1 and the attacker back at the origin.
    /// `attacker` is where the attacker ended this run, `n_end` this run's last frame.
    pub fn carry_over(&mut self, attacker: Vec3, n_end: u32, attack: &str) {
        let flat = Vec3::new(attacker.x, attacker.y, 0.0);
        self.pos -= flat;
        self.base -= flat;
        if let Some((m, f0)) = &mut self.react {
            let e = n_end.saturating_sub(*f0) as usize;
            m.curve.drain(..e.min(m.curve.len()));
            m.anims.drain(..e.min(m.anims.len()));
            m.inv.drain(..e.min(m.inv.len()));
            m.frames = m.frames.saturating_sub(e as u32);
            *f0 = 0;
        }
        self.anim_carry += n_end.saturating_sub(self.anim_t0);
        self.anim_t0 = 0;
        // past (or at) the end of this run: free from the next run's first frame
        self.free_at = self.free_at.map(|f| f.saturating_sub(n_end));
        self.react_frame = 0;
        self.n = 0;
        // a new move's rows: their multi-hit counts start over; its hits list is its own
        self.landed.clear();
        self.hits.clear();
        self.attack = attack.into();
    }

    pub fn reacting(&self) -> bool {
        self.react.is_some()
    }

    /// test the frame's hitbox spheres; on a hit returns it (the caller freezes the attacker)
    /// `prj`: the projectile instance the spheres belong to (its multi-hit count is its own, and its interval
    /// runs in real frames: measured, q2's projectiles hit every 9 f through the attacker's hit stop)
    /// `lua`: runs a reaction the recordings don't have through the game's damage Lua
    pub fn test(&mut self, n: u32, step: Option<i32>, prj: Option<u32>, spheres: &[Sphere], damage_param: &Value, lua: Option<&ReactFn>, notes: &mut Vec<String>) -> Option<Hit> {
        let st = match prj { Some(i) => 1000 + i as i32, None => step.unwrap_or(-1) };
        // the reaction's invincible frames (a knockdown, getting up, a tech): hits pass through
        if let Some((m, f0)) = &self.react {
            if m.inv.get(n.saturating_sub(*f0) as usize).copied().unwrap_or(false) {
                if spheres.iter().any(|s| touches(s, self.pos, &self.body)) {
                    note(notes, format!("the dummy is invincible ({}): the hit passes through", m.act));
                }
                return None;
            }
        }
        for s in spheres {
            if !touches(s, self.pos, &self.body) {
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
            // a hit on a free dummy starts a new combo: past its last hit's free frame, where that is measured
            // (with no known free frame the combo goes on, as it did before live sessions)
            if self.react.is_none() && self.hitstop == 0 && self.free_at.is_some_and(|f| n >= f) {
                self.combo = 0.0;
                self.combo_dmg = 0.0;
            }
            self.touched = true;
            let blocked = self.opts.stance == Stance::Guard && !r.unguardable;
            // damage and combo scaling: exe FUN_14589c110 (the hit) -> vtable +0x518 FUN_1458a27d0 (calib/HIT_RULES.md)
            let rule = self.body.damage.as_ref();
            let scale = combo_scale(rule, self.combo, r.combo_min).unwrap_or_else(|| {
                note(notes, "combo scaling unknown: FC_DamageComboAdjust not read (no scaling applied)".into());
                1.0
            });
            let dmg = hit_damage(&r, blocked, scale, self.combo_dmg, self.body.hp, rule, notes);
            self.combo_dmg += dmg;
            // the gauge grows after the hit: ComboPower (vtable +0x540), x ガード時のコンボ補正増加倍率 on guard,
            // clamped to the gauge's max
            let add = if blocked {
                match rule.and_then(|x| x.guard_combo_rate) {
                    Some(k) => r.combo * k,
                    None => {
                        note(notes, "a guarded hit's combo gain is unknown: ActionParam ダメージ.ガード時のコンボ補正増加倍率 not read (taken as 1)".into());
                        r.combo
                    }
                }
            } else {
                r.combo
            };
            let max = rule.and_then(|x| x.combo_max).unwrap_or(f32::MAX);
            self.combo = (self.combo + add).clamp(0.0, max);
            // hit stop seconds (exe FUN_1458a2cf0, vtable +0x4d0): HitSlowSecAttack / Damage; on a guarded hit the
            // AtGuard values, each only when it is >= 0
            let (sa, sd) = if blocked {
                (if r.hs[2] >= 0.0 { r.hs[2] } else { r.hs[0] }, if r.hs[3] >= 0.0 { r.hs[3] } else { r.hs[1] })
            } else {
                (r.hs[0], r.hs[1])
            };
            let hs_atk = timer_frames(sa).saturating_sub(1);
            let hs_dmg = timer_frames(sd);
            // the interval timer stops while the attacker is frozen (calib: chain hits 11 f apart on hit, 12 on
            // guard, for a 9 f interval)
            self.landed.get_mut(&(st, s.row.clone())).unwrap().1 = if prj.is_some() { n } else { n + hs_atk };
            let state = if self.opts.stance == Stance::Guard && !blocked { "guard" } else { self.opts.state_key() };
            // the game's own reaction script for the row (a block: the Guard action's guard success). AJBot
            // recordings only check it (--sim-check), they never stand in for it
            let _ = nth;
            let mut re: Option<Reaction> = None;
            if let Some(f) = lua {
                let mut q = DamageReq::of(&r, self.pos.z.max(0.0));
                if blocked {
                    // exe 0x1458b6b70: a row with bForceAirGuard (not parried) shifts a ground guard (action 0x1a)
                    // to AirGuard (0x1d); a dummy already in the air guards with AirGuard too
                    q.process = if r.force_air_guard || q.z > 0.0 { "AirGuard" } else { "Guard" }.into();
                }
                q.tech = self.opts.tech;
                let to = self.atk_pos - self.pos;
                q.atk_dist = if q.z > 0.0 { to.length() } else { crate::sim::flat(to).length() };
                // the wall ahead of the attacker is behind the dummy (fwd: the line's direction)
                q.wall = self.opts.wall.map(|w| (w - self.pos.dot(crate::sim::FWD)).max(0.0)).filter(|d| *d < 3000.0);
                if !self.opts.walls.is_empty() {
                    // each wall in the reaction run's frame: the run faces the attacker and moves back along -FWD,
                    // which is the damage direction k here (the attacker's facing turned by the row's yaw)
                    let k = crate::sim::yawed(self.fwd, r.yaw);
                    q.wall = None;
                    q.walls = self.opts.walls.iter().map(|(nw, d)| {
                        let nr = Vec3::new(nw.y * k.x - nw.x * k.y, -(nw.x * k.x + nw.y * k.y), 0.0);
                        (nr, d - nw.dot(crate::sim::flat(self.pos)))
                    }).collect();
                }
                re = f(&q).map(|mut m| {
                    // through its hit stop the dummy's time runs at the hit-slow rate 0.02 (exe 0x1458ecf30: the
                    // hit-slow timer sets the fighter's time rate to 0x147762dac = 0.02, animation and movement), so
                    // its reaction creeps toward the first frame (ours: linearly from where it was hit)
                    // (the curve's first point is where the dummy was hit; the second is a frame of motion on)
                    let from = m.curve.first().copied().unwrap_or([0.0, 0.0, q.z]);
                    let first = m.curve.get(1).copied().unwrap_or(from);
                    let a0 = m.anims.first().map(|(k, _)| (k.clone(), 0.0));
                    for k in (1..=hs_dmg).rev() {
                        let t = (k as f32 * crate::sim::PRJ_SLOW_RATE).min(1.0);
                        m.curve.insert(0, [from[0] + (first[0] - from[0]) * t, from[1] + (first[1] - from[1]) * t, from[2] + (first[2] - from[2]) * t]);
                        if let Some(a) = &a0 {
                            m.anims.insert(0, a.clone());
                        }
                        if !m.inv.is_empty() {
                            m.inv.insert(0, false);
                        }
                    }
                    m.frames += hs_dmg;
                    m.free = m.free.map(|f| f + hs_dmg);
                    m
                });
            }
            let (react, src) = match &re {
                Some(m) => (Some(m.act.clone()), m.source.clone()),
                None => {
                    note(notes, format!("reaction to {}/{} ({state}) unmeasured: the dummy stays where it is", self.attack, s.row));
                    (None, String::new())
                }
            };
            let lua_free = re.as_ref().and_then(|m| m.free);
            self.base = self.pos;
            self.kdir = None;
            self.kyaw = r.yaw;
            self.react = re.map(|m| (m, n));
            self.react_frame = n;
            self.hitstop = hs_dmg;
            if let Some(a) = &react {
                let launched = self.react.as_ref().map(|(m, _)| m.curve.iter().any(|p| p[2] > 50.0)).unwrap_or(false);
                self.act = a.clone();
                self.play(anim_for(a, self.pos.z > 5.0, launched), n);
            }
            // when the dummy can act again: the reaction's Lua says (SetReturnToNormalFromDamage; a guard's
            // knockback ending after KnockBackTime), else the end of its script
            let free = lua_free;
            self.free_at = free.map(|f| n + f);
            let h = Hit { frame: n, step, row: s.row.clone(), dmg, scale, blocked, hs_atk, hs_dmg, react, react_src: src, free };
            self.hits.push(h.clone());
            return Some(h);
        }
        None
    }

    /// a reaction knocked toward the attacker (its damage direction runs at it: DamageDirectionAdjustYaw 180) stops at
    /// the attacker's body, on the side it came from. `atk` is the attacker's position, `hv0` the attacker-to-dummy
    /// offset before this frame's move. The game's fighter profiles overlap each other (DefaultEngine.ini: the Pawn
    /// channel is ECR_Overlap in every one the mover sets, 0x145949f40), so the push is its own code; it isn't
    /// traced. Measured: on open floor the recordings never have the fighters closer than the 76 cm gap. The pass-
    /// throughs they do have are at walls, a dummy bouncing back into the attacker (chain 110, tech 130 ho), so a
    /// reaction whose direction runs away from the attacker is left alone
    pub fn stop_at_attacker(&mut self, atk: Vec3, hv0: Vec3) -> bool {
        if self.react.is_none() || !self.kdir.is_some_and(|k| k.dot(hv0) < 0.0) {
            return false;
        }
        let hv = crate::sim::flat(self.pos - atk);
        let Some(m) = block_into(hv0, hv, self.pos.z - atk.z, push_gap(self.atk_r, &self.body), self.body.height) else {
            return false;
        };
        let before = self.pos;
        self.pos += m;
        // the stage walls still hold the dummy: against one the bodies may overlap
        self.clamp_wall(crate::sim::FWD);
        self.base += self.pos - before;
        true
    }

    /// move the dummy one frame (after the hit test). `fwd` is the attacker's facing.
    /// the stage wall stops the dummy's center (along only: height still follows the curve)
    pub fn clamp_wall(&mut self, fwd: Vec3) {
        if !self.opts.walls.is_empty() {
            for (nrm, d) in &self.opts.walls {
                let e = nrm.dot(crate::sim::flat(self.pos)) - d;
                if e > 0.0 {
                    self.pos -= *nrm * e;
                }
            }
            return;
        }
        if let Some(w) = self.opts.wall {
            let a = self.pos.dot(fwd);
            if a > w {
                self.pos -= fwd * (a - w);
            }
        }
    }

    pub fn advance(&mut self, n: u32, fwd: Vec3, notes: &mut Vec<String>) {
        self.n = n;
        self.fwd = fwd;
        if self.hitstop > 0 {
            self.hitstop -= 1;
        }
        if let Some((m, f0)) = &self.react {
            let i = (n - f0) as usize;
            if let Some((k, mt)) = m.anims.get(i) {
                if self.anim_key.as_deref() != Some(k.as_str()) {
                    self.anim_key = Some(k.clone());
                }
                self.anim_mt = Some(*mt);
            }
            if let Some(p) = m.curve.get(i) {
                let k = match self.kdir {
                    Some(k) => k,
                    None => {
                        let k = crate::sim::yawed(fwd, self.kyaw);
                        self.kdir = Some(k);
                        // exe 0x1458c54a0 (TurnToDamageDirection): the fighter faces the damage direction (+0x4d0)
                        // with its part along its up axis taken out, negated (unless the component's +0x23a)
                        if m.turn {
                            self.face = -k;
                        }
                        k
                    }
                };
                self.pos = Vec3::new(self.base.x, self.base.y, 0.0) + crate::sim::to_face(Vec3::new(-p[1], p[0], p[2]), k);
                self.clamp_wall(fwd);
            } else if i as u32 >= m.frames {
                if m.cut {
                    note(notes, format!("{} past frame {} unmeasured (the recording was hit again): the dummy holds", m.act, m.frames));
                } else {
                    self.act = if self.opts.stance == Stance::Guard { "Guard".into() } else { "Idle".into() };
                    self.play(if self.opts.stance == Stance::Guard { "co050_Guard" } else { "co000_Idle" }, n);
                    self.pos.z = 0.0;
                    self.react = None;
                }
            }
            return;
        }
        if self.opts.stance == Stance::Air && !self.touched {
            self.pos.z = air_z(n.saturating_sub(1) as usize);
            let a = air_act(n.saturating_sub(1) as usize);
            if a != self.act {
                let key = match a.as_str() {
                    "JumpBegin" => "co020_JumpBegin",
                    "JumpRise" => "co021_JumpRise",
                    "JumpTop" => "co022_JumpTop",
                    "Land" => "co030_Land",
                    _ => "co000_Idle",
                };
                self.play(key, n);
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

#[cfg(test)]
mod victim_tests {
    use super::*;
    #[test]
    fn body_from_db() {
        let cp = serde_json::json!({"CapsuleSize": {"Radius": "38", "HalfHeight": "88"}});
        let g = serde_json::json!({"Health": {"ゲージ最大量": "300"}});
        let b = Body::from_db("Pl01", &cp, &g).unwrap();
        assert_eq!((b.radius, b.height, b.hp), (38.0, 176.0, Some(300.0)));
        assert!(Body::from_db("Pl01", &serde_json::Value::Null, &g).is_none());
        // the recorded dummy's body agrees with its DB (Pl02: radius 38, half height 92)
        let r = Body::recorded();
        assert_eq!((r.radius, r.height), (38.0, 184.0));
        assert_eq!(push_gap(38.0, &r), 76.0);
        let vic = recorded_dummy();
        // the recordings check's guard
        {
            let _g = VictimGuard::set(vic);
            assert_eq!(victim_pl(), vic);
        }
        assert_ne!(victim_pl(), vic.to_string() + "x");
    }
}

#[cfg(test)]
mod damage_tests {
    use super::*;

    fn key(t: f32, v: f32, interp: &str) -> CurveKey {
        CurveKey { t, v, interp: interp.into(), arrive: 0.0, leave: 0.0 }
    }

    #[test]
    fn curve_eval_and_combo_scale() {
        // a made-up curve (the game's is read from its asset at run time)
        let c = Curve { keys: vec![key(0.0, 1.0, "RCIM_Linear"), key(10.0, 0.5, "RCIM_Constant"), key(20.0, 0.2, "RCIM_Linear")] };
        assert_eq!(c.eval(-5.0), 1.0);
        assert!((c.eval(5.0) - 0.75).abs() < 1e-6);
        assert_eq!(c.eval(15.0), 0.5);
        assert_eq!(c.eval(99.0), 0.2);
        let rule = DamageRule { combo_curve: Some(c), ..Default::default() };
        // floored to 0.001, never under the row's min rate, gauge clamped to 100
        assert!((combo_scale(Some(&rule), 5.0, 0.0).unwrap() - 0.75).abs() < 1e-6);
        assert_eq!(combo_scale(Some(&rule), 300.0, 0.3), Some(0.3));
        assert!((combo_scale(Some(&rule), 1.0, 0.0).unwrap() - 0.95).abs() < 1e-6);
        assert_eq!(combo_scale(None, 5.0, 0.0), None);
    }

    #[test]
    fn damage_cap_and_chip() {
        let r = Row { value: 10.0, guard_rate: 0.25, ..Default::default() };
        let mut notes = Vec::new();
        assert_eq!(hit_damage(&r, false, 1.0, 0.0, Some(100.0), None, &mut notes), 10.0);
        assert_eq!(hit_damage(&r, true, 1.0, 0.0, Some(100.0), None, &mut notes), 2.5);
        // up to 0.9 x max health, then floor(d x 0.02) clamped to 0.1 .. 1
        assert!((hit_damage(&r, false, 1.0, 85.0, Some(100.0), None, &mut notes) - 5.0).abs() < 1e-4);
        assert_eq!(hit_damage(&r, false, 1.0, 90.0, Some(100.0), None, &mut notes), 0.1);
    }
}

#[cfg(test)]
mod yaw_tests {
    use super::*;
    use crate::sim::FWD;

    /// one hit whose row has DamageDirectionAdjustYaw `yaw`, on a standing dummy 100 cm ahead of an attacker facing
    /// FWD: where the dummy ends up relative to where it was hit, and which way it then faces
    fn knock(yaw: f32) -> (Vec3, Vec3) {
        knock_at(yaw, None)
    }

    /// the same, with the attacker's body at `body` stopping the reaction (Dummy::stop_at_attacker, as the sim does
    /// after the dummy moves each frame)
    fn knock_at(yaw: f32, body: Option<Vec3>) -> (Vec3, Vec3) {
        let dp = serde_json::json!({"jab": {
            "Group_Basic": {"DamageValue": "10", "DamageType": "Weak", "DamagePower": "1"},
            "Group_Direction": {"ダメージ方向タイプ": "AttackedCharacterDirection", "DamageDirectionAdjustYaw": yaw.to_string()},
        }});
        // a made-up reaction (the run's frame: back from the attacker): 100 cm straight back over 10 frames, its Lua
        // turning the dummy to the damage direction
        let lua = |_: &DamageReq| {
            Some(Reaction {
                act: "DamageWeak".into(),
                frames: 11,
                cut: false,
                curve: (0..=10).map(|i| [i as f32 * 10.0, 0.0, 0.0]).collect(),
                source: "test".into(),
                anims: Vec::new(),
                free: None,
                inv: Vec::new(),
                turn: true,
            })
        };
        let at = FWD * 100.0;
        let mut d = Dummy::new(DummyOpts::default(), "Pl02", Body::recorded(), 38.0, "Test", at);
        assert_eq!(d.face, -FWD, "a dummy faces the attacker before it is hit");
        let mut notes = Vec::new();
        let hit = Sphere { c: at + Vec3::Z * 90.0, r: 20.0, row: "jab".into() };
        assert!(d.test(1, Some(0), None, &[hit], &dp, Some(&lua as &ReactFn), &mut notes).is_some());
        for n in 1..=12 {
            let hv0 = body.map(|a| crate::sim::flat(d.pos - a));
            d.advance(n, FWD, &mut notes);
            if let (Some(a), Some(hv0)) = (body, hv0) {
                d.stop_at_attacker(a, hv0);
            }
        }
        (d.pos - at, d.face)
    }

    #[test]
    fn yaw_180_from_contact_stays_in_front_of_the_attacker() {
        // the attacker's centre 76 cm behind the dummy (the contact gap: 38 + the recorded dummy's 38)
        let gap = push_gap(38.0, &Body::recorded());
        let atk = FWD * (100.0 - gap);
        // yaw 180 runs the dummy back at the attacker: it stops at the gap, still in front
        let (off, _) = knock_at(180.0, Some(atk));
        let ahead = (FWD * 100.0 + off - atk).dot(FWD);
        assert!((ahead - gap).abs() < 0.1, "yaw 180 stays in front at the gap: {ahead}");
        // yaw 0 runs away from it: the body doesn't touch it
        let (off0, _) = knock_at(0.0, Some(atk));
        assert!((off0.dot(FWD) - 100.0).abs() < 0.1, "yaw 0: {off0:?}");
    }

    #[test]
    fn yaw_180_sends_the_dummy_the_other_way() {
        let (off0, face0) = knock(0.0);
        let (off180, face180) = knock(180.0);
        // yaw 0: away from the attacker along its facing; 180: back toward (and past) it, the same distance
        assert!((off0.dot(FWD) - 100.0).abs() < 0.1, "yaw 0: {off0:?}");
        assert!((off180.dot(FWD) + 100.0).abs() < 0.1, "yaw 180: {off180:?}");
        assert!((off0 + off180).length() < 0.1, "opposite: {off0:?} {off180:?}");
        // TurnToDamageDirection: the dummy faces against the damage direction, so with yaw 180 it turns its back to
        // the attacker
        assert!((face0 + FWD).length() < 1e-4, "yaw 0 faces the attacker: {face0:?}");
        assert!((face180 - FWD).length() < 1e-4, "yaw 180 faces away: {face180:?}");
        // +90 goes to the attacker's right (RotateAngleAxis: + toward the fighter's local +Y, the sim's -X)
        let (off90, _) = knock(90.0);
        assert!((off90.dot(FWD)).abs() < 0.1 && (off90.x + 100.0).abs() < 0.1, "yaw 90: {off90:?}");
    }
}
