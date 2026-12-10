//! A fighter's moves, joined from the four layers (see ../DESIGN.md, "Where a move lives"):
//! Lua (steps + anim ids) -> DA_AnimTable (anim id -> AM_ montage) -> montage notifies -> DB hitboxes/damage.
//! Port of spike/move_timeline.py.

use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

pub const FPS: f32 = 60.0;

/// fmcli may write several pak copies of one asset into the same file without truncating:
/// decode values one after another and stop at the first broken one.
pub fn load_json_any(path: &Path) -> Result<Vec<Value>> {
    let s = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let s = s.trim_start_matches('\u{feff}');
    let mut out = Vec::new();
    for v in serde_json::Deserializer::from_str(s).into_iter::<Value>() {
        match v {
            Ok(v) => out.push(v),
            Err(_) => break,
        }
    }
    Ok(out)
}

/// all export objects in a json dump, flattened
pub fn exports(path: &Path) -> Result<Vec<Value>> {
    let mut v = Vec::new();
    for o in load_json_any(path)? {
        match o {
            Value::Array(a) => v.extend(a),
            o => v.push(o),
        }
    }
    Ok(v)
}

pub fn read_db(path: &Path) -> Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or(Value::Null)
}

#[derive(Clone, Debug)]
pub enum Ev {
    Step(i32),
    Anim(String),
    Call(String),
}

/// per Lua function, in order: InitializeActionAttack(n), anim ids, cancel/projectile calls
pub fn lua_plan(text: &str) -> Vec<(String, Vec<Ev>)> {
    let mut funcs: Vec<(String, Vec<Ev>)> = Vec::new();
    for line in text.lines() {
        let code = line.split("--").next().unwrap_or("");
        let t = code.trim_start();
        let t = t.strip_prefix("local ").unwrap_or(t);
        if let Some(rest) = t.strip_prefix("function ") {
            if let Some(name) = rest.split('(').next() {
                funcs.push((name.trim().to_string(), Vec::new()));
                continue;
            }
        }
        let Some(cur) = funcs.last_mut() else { continue };
        let mut i = 0;
        while let Some(p) = code[i..].find("InitializeActionAttack(") {
            let s = i + p + "InitializeActionAttack(".len();
            let n: String = code[s..].trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(n) = n.parse() {
                cur.1.push(Ev::Step(n));
            }
            i = s;
        }
        let mut i = 0;
        while let Some(p) = code[i..].find("AnimationId::") {
            let s = i + p + "AnimationId::".len();
            let k: String = code[s..].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            if !k.is_empty() && code[..i + p].rfind('"').is_some() {
                cur.1.push(Ev::Anim(k));
            }
            i = s;
        }
        for pat in ["Attack.", "Projectile."] {
            let mut i = 0;
            while let Some(p) = code[i..].find(pat) {
                let s = i + p;
                let name: String = code[s..].chars().take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.').collect();
                let after = &code[s + name.len()..];
                if (pat == "Projectile." || name.contains("Cancel")) && after.starts_with('(') {
                    let args = after[1..].split(')').next().unwrap_or("").trim();
                    cur.1.push(Ev::Call(format!("{name}({args})")));
                }
                i = s + name.len().max(1);
            }
        }
    }
    funcs.retain(|f| !f.1.is_empty());
    funcs
}

#[derive(Clone, Debug)]
pub struct Notify {
    /// montage seconds
    pub t: f32,
    pub dur: f32,
    pub name: String,
    pub track: i32,
    pub props: Value,
    /// "" for montage notifies, else the clip name they come from
    pub clip: String,
    /// index in its asset's Notifies array (the montage's, or the clip's for clip notifies)
    pub idx: Option<usize>,
    /// clip notifies: index of the montage segment that plays the clip
    pub seg: Option<usize>,
    /// vanilla timing in montage seconds, before project edits
    pub v_t: f32,
    pub v_dur: f32,
    /// vanilla timing as the asset stores it (clip seconds for clip notifies)
    pub v_raw: (f32, f32),
    /// the project removes this notify
    pub removed: bool,
}

#[derive(Clone, Debug)]
pub struct Segment {
    pub clip_path: String, // /Game/... package path, no object suffix
    pub start_pos: f32,
    pub anim_start: f32,
    pub anim_end: f32,
    pub rate: f32,
}

impl Segment {
    pub fn len(&self) -> f32 {
        (self.anim_end - self.anim_start) / self.rate.abs().max(1e-6)
    }
    pub fn clip_name(&self) -> &str {
        self.clip_path.rsplit('/').next().unwrap_or("")
    }
    /// montage time -> clip time
    pub fn clip_time(&self, t: f32) -> f32 {
        self.anim_start + (t - self.start_pos) * self.rate
    }
    pub fn montage_time(&self, ct: f32) -> f32 {
        self.start_pos + (ct - self.anim_start) / self.rate
    }
}

#[derive(Clone, Debug, Default)]
pub struct Montage {
    pub path: String,
    pub length: f32,
    pub sections: Vec<(String, f32, String)>,
    pub notifies: Vec<Notify>,
    pub segments: Vec<Segment>,
    /// (start, end, speed or None if the asset leaves it at the unknown class default)
    pub speeds: Vec<(f32, f32, Option<f32>)>,
}

fn f(v: &Value) -> f32 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0) as f32,
        Value::String(s) => s.parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// "Type'Outer:Name_N'" -> "Name_N"
fn object_name(r: &Value) -> Option<String> {
    let s = r.get("ObjectName")?.as_str()?;
    let inner = s.split('\'').nth(1)?;
    Some(inner.rsplit(':').next()?.rsplit('.').next()?.to_string())
}

fn props_of(exports: &[Value]) -> BTreeMap<String, Value> {
    exports
        .iter()
        .filter_map(|e| Some((e.get("Name")?.as_str()?.to_string(), e.get("Properties").cloned().unwrap_or(Value::Null))))
        .collect()
}

/// notifies of an anim asset (montage or sequence) as (time, duration, name, track, props)
fn read_notifies(props: &Value, objs: &BTreeMap<String, Value>, clip: &str) -> Vec<Notify> {
    let mut out = Vec::new();
    for (i, n) in props.get("Notifies").and_then(|v| v.as_array()).into_iter().flatten().enumerate() {
        let r = n.get("NotifyStateClass").filter(|v| !v.is_null()).or_else(|| n.get("Notify").filter(|v| !v.is_null()));
        let p = r.and_then(object_name).and_then(|k| objs.get(&k).cloned()).unwrap_or(Value::Null);
        let (t, dur) = (f(n.get("LinkValue").unwrap_or(&Value::Null)), f(n.get("Duration").unwrap_or(&Value::Null)));
        out.push(Notify {
            t,
            dur,
            idx: Some(i),
            seg: None,
            v_t: t,
            v_dur: dur,
            v_raw: (t, dur),
            removed: false,
            name: n.get("NotifyName").and_then(|v| v.as_str()).unwrap_or("?").to_string(),
            track: n.get("TrackIndex").map(|v| f(v) as i32).unwrap_or(0),
            props: p,
            clip: clip.to_string(),
        });
    }
    out
}

pub fn read_montage(path: &Path) -> Result<Montage> {
    let ex = exports(path)?;
    let am = ex
        .iter()
        .filter(|e| e.get("Type").and_then(|v| v.as_str()) == Some("AnimMontage"))
        .last()
        .and_then(|e| e.get("Properties"))
        .context("no AnimMontage in export")?;
    let objs = props_of(&ex);
    let mut m = Montage { length: f(&am["SequenceLength"]), ..Default::default() };
    m.notifies = read_notifies(am, &objs, "");
    for s in am.get("CompositeSections").and_then(|v| v.as_array()).into_iter().flatten() {
        m.sections.push((
            s["SectionName"].as_str().unwrap_or("").into(),
            f(&s["LinkValue"]),
            s.get("NextSectionName").and_then(|v| v.as_str()).unwrap_or("").into(),
        ));
    }
    if let Some(slot) = am.get("SlotAnimTracks").and_then(|v| v.as_array()).and_then(|a| a.first()) {
        for seg in slot["AnimTrack"]["AnimSegments"].as_array().into_iter().flatten() {
            let p = seg["AnimReference"]["ObjectPath"].as_str().unwrap_or("");
            let p = p.rsplit_once('.').map(|x| x.0).unwrap_or(p);
            m.segments.push(Segment {
                clip_path: p.to_string(),
                start_pos: f(&seg["StartPos"]),
                anim_start: f(&seg["AnimStartTime"]),
                anim_end: f(&seg["AnimEndTime"]),
                rate: { let r = f(&seg["AnimPlayRate"]); if r == 0.0 { 1.0 } else { r } },
            });
        }
    }
    m.notifies.sort_by(|a, b| a.t.total_cmp(&b.t).then(a.name.cmp(&b.name)));
    m.refresh_speeds();
    Ok(m)
}

/// a clip's own notifies (effects, sounds, face changes), mapped into montage time through a segment
pub fn read_clip_notifies(path: &Path, seg: &Segment, si: usize) -> Result<Vec<Notify>> {
    let ex = exports(path)?;
    let seq = ex
        .iter()
        .filter(|e| e.get("Type").and_then(|v| v.as_str()) == Some("AnimSequence"))
        .last()
        .and_then(|e| e.get("Properties"))
        .context("no AnimSequence in export")?;
    let objs = props_of(&ex);
    let mut v = read_notifies(seq, &objs, seg.clip_name());
    v.retain(|n| n.t >= seg.anim_start - 1e-4 && n.t <= seg.anim_end + 1e-4);
    for n in v.iter_mut() {
        n.t = seg.montage_time(n.t);
        n.dur /= seg.rate.abs().max(1e-6);
        n.v_t = n.t;
        n.v_dur = n.dur;
        n.seg = Some(si);
    }
    Ok(v)
}

impl Montage {
    pub fn refresh_speeds(&mut self) {
        self.speeds = self
            .notifies
            .iter()
            .filter(|n| n.name == "ANS_AnimSpeed" && !n.removed)
            .map(|n| (n.t, n.t + n.dur, n.props.get("Speed").map(f).filter(|s| *s > 0.0)))
            .collect();
    }

    /// montage time of the nearest game-frame boundary to `t` (frames are uneven under ANS_AnimSpeed)
    pub fn snap(&self, t: f32) -> f32 {
        self.time_of_frame(self.frame(t).round())
    }

    /// montage time where one-based game frame `target` starts
    pub fn time_of_frame(&self, target: f32) -> f32 {
        let (mut lo, mut hi) = (0.0f32, self.length.max(1.0) * 10.0);
        for _ in 0..40 {
            let mid = 0.5 * (lo + hi);
            if self.frame(mid) < target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        hi
    }

    pub fn speed_at(&self, t: f32) -> f32 {
        let mut s = 1.0;
        for &(a, b, v) in &self.speeds {
            if a <= t && t < b {
                if let Some(v) = v {
                    s = v;
                }
            }
        }
        s
    }
    /// montage seconds -> one-based game frame at 60 fps after ANS_AnimSpeed
    pub fn frame(&self, t: f32) -> f32 {
        let mut edges: Vec<f32> = vec![0.0, t];
        for &(a, b, _) in &self.speeds {
            for e in [a, b] {
                if e < t && e > 0.0 {
                    edges.push(e);
                }
            }
        }
        edges.sort_by(|a, b| a.total_cmp(b));
        edges.dedup();
        let mut real = 0.0;
        for w in edges.windows(2) {
            real += (w[1] - w[0]) / self.speed_at((w[0] + w[1]) / 2.0);
        }
        real * FPS + 1.0
    }
    pub fn unknown_speed(&self) -> bool {
        self.speeds.iter().any(|s| s.2.is_none())
    }
    pub fn segment_at(&self, t: f32) -> Option<&Segment> {
        self.segments.iter().find(|s| t >= s.start_pos && t < s.start_pos + s.len()).or(self.segments.last())
    }
    /// is a hit window (ANS_AttackMelee) open at montage time t
    pub fn hit_open(&self, t: f32) -> bool {
        self.notifies.iter().any(|n| n.name == "ANS_AttackMelee" && !n.removed && n.t <= t && t < n.t + n.dur)
    }
}

#[derive(Clone, Debug)]
pub struct Hitbox {
    pub socket: String,
    pub shape: String,
    pub radius: f32,
    pub offset: glam::Vec3,
    pub damage_row: String,
}

/// one anim played by a Lua function, with the DB step that was initialised before it
#[derive(Clone, Debug)]
pub struct MoveAnim {
    pub func: String,
    pub key: String,
    pub step: Option<i32>,
}

#[derive(Clone, Debug, Default)]
pub struct Attack {
    pub name: String,
    /// DB folder relative to DB/, e.g. Character/Player/Pl02/Attack/Melee
    pub db_rel: String,
    pub plan: Vec<(String, Vec<Ev>)>,
    pub anims: Vec<MoveAnim>,
    pub attack_param: Value,
    pub damage_param: Value,
}

impl Attack {
    pub fn hitboxes(&self, step: i32, air: bool) -> (String, Vec<Hitbox>) {
        let order = if air { ["Air", "Ground"] } else { ["Ground", "Air"] };
        for g in order {
            let key = format!("{}_{}_{}", self.name, g, step + 1);
            if let Some(v) = self.attack_param.get(&key) {
                let hb = v
                    .get("コリジョン")
                    .and_then(|c| c.as_array())
                    .into_iter()
                    .flatten()
                    .map(|c| {
                        let o = &c["相対座標"];
                        Hitbox {
                            socket: c["ソケット"].as_str().unwrap_or("").into(),
                            shape: c["形状"].as_str().unwrap_or("").into(),
                            radius: f(&c["半径"]),
                            offset: glam::Vec3::new(f(&o["X"]), f(&o["Y"]), f(&o["Z"])),
                            damage_row: c["ダメージ設定"].as_str().unwrap_or("").into(),
                        }
                    })
                    .collect();
                return (key, hb);
            }
        }
        (String::new(), Vec::new())
    }
}

pub fn build_attack(name: &str, db_rel: &str, lua: &str, attack_param: Value, damage_param: Value) -> Attack {
    let plan = lua_plan(lua);
    let mut anims: Vec<MoveAnim> = Vec::new();
    for (func, evs) in &plan {
        let mut step = None;
        for e in evs {
            match e {
                Ev::Step(n) => step = Some(*n),
                Ev::Anim(k) => {
                    if !anims.iter().any(|a| &a.key == k) {
                        anims.push(MoveAnim { func: func.clone(), key: k.clone(), step });
                    }
                }
                _ => {}
            }
        }
    }
    Attack { name: name.into(), db_rel: db_rel.into(), plan, anims, attack_param, damage_param }
}

/// DA_AnimTable_PlNN json -> anim id -> /Game/... montage package path
pub fn read_anim_table(path: &Path) -> Result<BTreeMap<String, String>> {
    let mut t = BTreeMap::new();
    for e in exports(path)? {
        for row in e.get("Properties").and_then(|p| p.get("Data")).and_then(|d| d.as_array()).into_iter().flatten() {
            if let (Some(k), Some(v)) = (row["Key"].as_str(), row["Value"]["AssetPathName"].as_str()) {
                t.insert(k.to_string(), v.split('.').next().unwrap_or(v).to_string());
            }
        }
    }
    Ok(t)
}

/// short one-line view of notify properties
pub fn short_props(v: &Value) -> String {
    if v.is_null() {
        return String::new();
    }
    let s = v.to_string();
    if s.chars().count() > 120 {
        s.chars().take(117).collect::<String>() + "..."
    } else {
        s
    }
}

/// an effect notify's system: ("Niagara" | "Cascade", /Game/... package path)
pub fn effect_of(props: &Value) -> Option<(&'static str, String)> {
    for (k, kind) in [("NiagaraTemplate", "Niagara"), ("NiagaraSystem", "Niagara"), ("PSTemplate", "Cascade"), ("Template", "Cascade")] {
        if let Some(p) = props.get(k).and_then(|r| r.get("ObjectPath")).and_then(|v| v.as_str()) {
            let p = p.rsplit_once('.').map(|(a, _)| a).unwrap_or(p);
            return Some((kind, p.to_string()));
        }
    }
    None
}
