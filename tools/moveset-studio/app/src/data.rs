//! A fighter's moves, joined from the four layers (see ../DESIGN.md, "Where a move lives"):
//! Lua (steps + anim ids) -> DA_AnimTable (anim id -> AM_ montage) -> montage notifies -> DB hitboxes/damage.
//! Port of spike/move_timeline.py.

use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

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

/// per Lua function, in order: InitializeActionAttack(n), anim ids, cancel/projectile calls.
/// Mod Lua often builds ids as `ANIM .. "name"` (with `local ANIM = "E...AnimationId::"`) inside local helpers that
/// take the anim name and step as arguments; calls to such helpers are expanded with their literal arguments.
pub fn lua_plan(text: &str) -> Vec<(String, Vec<Ev>)> {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    // the id part after `E...AnimationId::` (fighter anims) or `EBattleAnimId::` (shared names)
    fn id_at(code: &str, from: usize) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for pat in ["AnimationId::", "AnimId::"] {
            let mut i = from;
            while let Some(p) = code[i..].find(pat) {
                out.push((i + p, i + p + pat.len()));
                i += p + pat.len();
            }
        }
        out.sort();
        out
    }
    // pass 1: anim-id prefix variables (`ANIM = "E..AnimationId::"`), constants holding a whole id
    // (`START = "EBattleAnimId::sp110_..."`), and every function's parameters
    let mut prefixes: Vec<String> = Vec::new();
    let mut consts: Vec<(String, String)> = Vec::new();
    let mut params: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for line in text.lines() {
        let code = line.split("--").next().unwrap_or("");
        let t = code.trim_start();
        let t = t.strip_prefix("local ").unwrap_or(t);
        if let Some((var, val)) = t.split_once('=') {
            let var = var.trim();
            let val = val.trim();
            if !var.is_empty() && var.chars().all(ident) && val.starts_with('"') {
                if let Some(&(_, e)) = id_at(val, 0).first() {
                    let k: String = val[e..].chars().take_while(|c| ident(*c)).collect();
                    if k.is_empty() && val[e..].starts_with('"') {
                        prefixes.push(var.to_string());
                    } else if !k.is_empty() {
                        consts.push((var.to_string(), k));
                    }
                }
            }
        }
        if let Some(rest) = t.strip_prefix("function ") {
            if let Some((name, args)) = rest.split_once('(') {
                let args = args.split(')').next().unwrap_or("");
                let ps = args.split(',').map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect();
                params.insert(name.trim().to_string(), ps);
            }
        }
    }
    // pass 2: events; `$name` anims and StepVar are a function's own parameters, CallFn a call to a function above
    #[derive(Clone)]
    enum Raw {
        Ev(Ev),
        StepVar(String),
        CallFn(String, Vec<String>),
    }
    let mut funcs: Vec<(String, Vec<Raw>)> = Vec::new();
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
        let my_params = params.get(&cur.0).cloned().unwrap_or_default();
        // (position in line, event), sorted at the end so events keep their order on the line
        let mut evs: Vec<(usize, Raw)> = Vec::new();
        let mut i = 0;
        while let Some(p) = code[i..].find("InitializeActionAttack(") {
            let s = i + p + "InitializeActionAttack(".len();
            let arg: String = code[s..].trim_start().chars().take_while(|c| ident(*c)).collect();
            if let Ok(n) = arg.parse() {
                evs.push((s, Raw::Ev(Ev::Step(n))));
            } else if my_params.contains(&arg) {
                evs.push((s, Raw::StepVar(arg)));
            }
            i = s;
        }
        let defines = |v: &str| t.split('=').next().is_some_and(|l| l.trim() == v) && !t.contains("==");
        for (p, s) in id_at(code, 0) {
            let k: String = code[s..].chars().take_while(|c| ident(*c)).collect();
            if !k.is_empty() && code[..p].rfind('"').is_some() && !consts.iter().any(|(v, _)| defines(v)) {
                evs.push((s, Raw::Ev(Ev::Anim(k))));
            }
        }
        for (v, k) in &consts {
            if defines(v) {
                continue;
            }
            let mut i = 0;
            while let Some(p) = code[i..].find(v.as_str()) {
                let s = i + p;
                i = s + v.len();
                if !code[..s].chars().next_back().is_some_and(|c| ident(c) || c == '"') && !code[i..].chars().next().is_some_and(ident) {
                    evs.push((s, Raw::Ev(Ev::Anim(k.clone()))));
                }
            }
        }
        for v in &prefixes {
            let mut i = 0;
            while let Some(p) = code[i..].find(v.as_str()) {
                let s = i + p;
                i = s + v.len();
                if code[..s].chars().next_back().is_some_and(ident) || code[i..].chars().next().is_some_and(ident) {
                    continue;
                }
                let Some(rest) = code[i..].trim_start().strip_prefix("..") else { continue };
                let rest = rest.trim_start();
                if let Some(lit) = rest.strip_prefix('"') {
                    let k: String = lit.chars().take_while(|c| ident(*c)).collect();
                    if !k.is_empty() {
                        evs.push((s, Raw::Ev(Ev::Anim(k))));
                    }
                } else {
                    let a: String = rest.chars().take_while(|c| ident(*c)).collect();
                    if my_params.contains(&a) {
                        evs.push((s, Raw::Ev(Ev::Anim(format!("${a}")))));
                    }
                }
            }
        }
        for (f, _) in &params {
            if *f == cur.0 {
                continue;
            }
            let mut i = 0;
            while let Some(p) = code[i..].find(f.as_str()) {
                let s = i + p;
                i = s + f.len();
                if code[..s].chars().next_back().is_some_and(|c| ident(c) || c == '.' || c == ':') {
                    continue;
                }
                let Some(args) = code[i..].strip_prefix('(') else { continue };
                let args = args.split(')').next().unwrap_or("");
                let args = args.split(',').map(|a| a.trim().to_string()).collect();
                evs.push((s, Raw::CallFn(f.clone(), args)));
            }
        }
        for pat in ["Attack.", "Projectile."] {
            let mut i = 0;
            while let Some(p) = code[i..].find(pat) {
                let s = i + p;
                let name: String = code[s..].chars().take_while(|c| ident(*c) || *c == '.').collect();
                let after = &code[s + name.len()..];
                if (pat == "Projectile." || name.contains("Cancel")) && after.starts_with('(') {
                    let args = after[1..].split(')').next().unwrap_or("").trim();
                    evs.push((s, Raw::Ev(Ev::Call(format!("{name}({args})")))));
                }
                i = s + name.len().max(1);
            }
        }
        evs.sort_by_key(|e| e.0);
        cur.1.extend(evs.into_iter().map(|e| e.1));
    }
    // expand calls to helpers that take an anim or step as a parameter
    fn takes_args(f: &str, all: &BTreeMap<String, Vec<Raw>>, params: &BTreeMap<String, Vec<String>>, depth: u32) -> bool {
        let (Some(evs), Some(ps)) = (all.get(f), params.get(f)) else { return false };
        depth < 8
            && evs.iter().any(|e| match e {
                Raw::StepVar(_) => true,
                Raw::Ev(Ev::Anim(k)) => k.starts_with('$'),
                Raw::CallFn(c, args) => args.iter().any(|a| ps.contains(a)) && takes_args(c, all, params, depth + 1),
                _ => false,
            })
    }
    fn expand(
        evs: &[Raw],
        bind: &BTreeMap<String, String>,
        all: &BTreeMap<String, Vec<Raw>>,
        params: &BTreeMap<String, Vec<String>>,
        depth: u32,
        out: &mut Vec<Ev>,
    ) {
        let val = |a: &str| bind.get(a).cloned().unwrap_or_else(|| a.to_string());
        for e in evs {
            match e {
                Raw::Ev(Ev::Anim(k)) if k.starts_with('$') => {
                    let v = val(&k[1..]);
                    if let Some(lit) = v.strip_prefix('"') {
                        out.push(Ev::Anim(lit.trim_end_matches('"').to_string()));
                    }
                }
                Raw::Ev(e) => out.push(e.clone()),
                Raw::StepVar(a) => {
                    if let Ok(n) = val(a).parse() {
                        out.push(Ev::Step(n));
                    }
                }
                Raw::CallFn(f, args) => {
                    let Some(body) = all.get(f) else { continue };
                    if depth >= 8 || !takes_args(f, all, params, 0) {
                        continue;
                    }
                    let ps = params.get(f).cloned().unwrap_or_default();
                    let b = ps.iter().cloned().zip(args.iter().map(|a| val(a))).collect();
                    expand(body, &b, all, params, depth + 1, out);
                }
            }
        }
    }
    let all: BTreeMap<String, Vec<Raw>> = funcs.iter().cloned().collect();
    let mut plan: Vec<(String, Vec<Ev>)> = funcs
        .iter()
        .map(|(name, evs)| {
            let mut out = Vec::new();
            expand(evs, &BTreeMap::new(), &all, &params, 0, &mut out);
            (name.clone(), out)
        })
        .collect();
    plan.retain(|f| !f.1.is_empty());
    plan
}

#[derive(Clone, Debug, Default)]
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
    /// added by the project: index in its notifies.txt
    pub added: Option<usize>,
    /// vanilla timing in untrimmed montage seconds (v_t/v_dur follow the project's trim)
    pub o_t: f32,
    pub o_dur: f32,
    /// timing with the project's edits, in untrimmed montage seconds (t/dur follow the trim)
    pub pre: (f32, f32),
    /// outside the project's trim of the montage: it doesn't play (also marked removed)
    pub cut: bool,
}

impl Notify {
    /// t/dur (and the vanilla v_t/v_dur) moved into a montage trimmed to untrimmed seconds from..from+len;
    /// marked cut when it falls outside. An instant notify at the montage's start (setup, e.g.
    /// AN_NextEasyComboDetail) stays at the start. A montage's AN_AnimEnd outside moves to the end: it is what
    /// finishes the part in the game (fighters never get one added), so a trimmed part without it never ends.
    /// zen::trim_montage writes the same.
    pub fn trim(&mut self, from: f32, len: f32) {
        // clip notifies stay in the clip: before the new start they don't play
        let montage = self.seg.is_none();
        let end_marker = montage && self.name == "AN_AnimEnd";
        let fit = |t: f32, dur: f32| -> (f32, f32, bool) {
            let (a, b) = (t - from, t - from + dur);
            if end_marker && dur <= 0.0 && (a < -1e-4 || a > len + 1e-4) {
                return (len, 0.0, false);
            }
            let at_start = montage && dur <= 0.0 && t <= 1e-4;
            let out = if dur > 0.0 { b <= 1e-5 || a >= len - 1e-5 } else { !at_start && (a < -1e-4 || a > len + 1e-4) };
            let a2 = a.clamp(0.0, len);
            (a2, if dur > 0.0 { (b.min(len) - a2).max(0.0) } else { 0.0 }, out)
        };
        let (t, dur, out) = fit(self.t, self.dur);
        (self.t, self.dur) = (t, dur);
        (self.v_t, self.v_dur, _) = fit(self.v_t, self.v_dur);
        if out && !self.removed {
            self.cut = true;
            self.removed = true;
        }
    }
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
    /// this segment in a montage trimmed to untrimmed seconds from..to (zero length when it falls outside)
    pub fn trimmed(&self, from: f32, to: f32) -> Segment {
        let (a, b) = (self.start_pos, self.start_pos + self.len());
        let lo = a.max(from).min(b);
        let hi = b.min(to).max(lo);
        Segment { start_pos: (lo - from).max(0.0), anim_start: self.clip_time(lo), anim_end: self.clip_time(hi), ..self.clone() }
    }
}

#[cfg(test)]
mod trim_tests {
    use super::*;
    fn n(t: f32, dur: f32) -> Notify {
        Notify { t, dur, name: "N".into(), track: 0, props: Value::Null, clip: String::new(), idx: Some(0), seg: None, v_t: t, v_dur: dur, v_raw: (t, dur), removed: false, added: None, o_t: t, o_dur: dur, pre: (t, dur), cut: false }
    }
    #[test]
    fn null_refs_filled_from_full_read() {
        let mut m = vec![n(0.1, 0.0), n(0.3, 0.0), n(0.5, 0.0)];
        m[0].props = serde_json::json!({"PSTemplate": null, "SocketName": "R_hand"});
        m[1].props = serde_json::json!({"PSTemplate": null});
        m[2].props = serde_json::json!({"bShouldFire": null});
        let mut full = vec![n(0.1, 0.0), n(0.3, 0.0)];
        full[0].props = serde_json::json!({"PSTemplate": {"ObjectName": "ParticleSystem'P_A'"}, "SocketName": "R_hand"});
        full[1].props = serde_json::json!({"PSTemplate": null});
        assert!(!has_null_ref(&m[2].props));
        assert_eq!(fill_null_refs(&mut m, &full), 1);
        assert!(m[0].props["PSTemplate"].is_object());
        assert!(m[1].props["PSTemplate"].is_null(), "a null in the full read too is left alone");
    }
    #[test]
    fn notify_and_segment() {
        let mut a = n(0.05, 0.0);
        a.trim(0.2, 0.6);
        assert!(a.cut && a.removed);
        let mut s0 = n(0.0, 0.0);
        s0.trim(0.2, 0.6);
        assert!(!s0.cut && s0.t == 0.0, "a setup notify at the start stays");
        let mut c0 = n(0.0, 0.0);
        c0.seg = Some(0);
        c0.trim(0.2, 0.6);
        assert!(c0.cut, "a clip notify at the start doesn't play");
        let mut b = n(0.1, 0.3);
        b.trim(0.2, 0.6);
        assert!(!b.cut && b.t == 0.0 && (b.dur - 0.2).abs() < 1e-6);
        let mut e = n(0.9, 0.0);
        e.name = "AN_AnimEnd".into();
        e.trim(0.2, 0.6);
        assert!(!e.cut && !e.removed && (e.t - 0.6).abs() < 1e-6 && (e.v_t - 0.6).abs() < 1e-6, "AN_AnimEnd past the end moves to the end");
        let mut e0 = n(0.1, 0.0);
        e0.name = "AN_AnimEnd".into();
        e0.trim(0.2, 0.6);
        assert!(!e0.cut && (e0.t - 0.6).abs() < 1e-6, "and one before the start too");
        let mut c = n(0.7, 0.3);
        c.trim(0.2, 0.6);
        assert!(!c.cut && (c.t - 0.5).abs() < 1e-6 && (c.dur - 0.1).abs() < 1e-6);
        let s = Segment { clip_path: String::new(), start_pos: 0.0, anim_start: 0.5, anim_end: 1.5, rate: 2.0 };
        let t = s.trimmed(0.1, 0.4);
        assert!((t.anim_start - 0.7).abs() < 1e-6 && (t.anim_end - 1.3).abs() < 1e-6 && t.start_pos == 0.0);
        let mut m = Montage { length: 0.5, segments: vec![s], sections: vec![("End".into(), 0.5, "End".into())], ..Default::default() };
        m.trim_to(0.1, 0.4);
        assert!((m.length - 0.3).abs() < 1e-6 && (m.sections[0].1 - 0.3).abs() < 1e-6 && m.trim_from() == 0.1);
        m.untrim();
        assert!(m.length == 0.5 && m.trim.is_none() && m.segments[0].anim_start == 0.5);
    }
}

/// the untrimmed montage's timeline, kept while a trim is applied
#[derive(Clone, Debug)]
pub struct Untrimmed {
    pub length: f32,
    pub sections: Vec<(String, f32, String)>,
    pub segments: Vec<Segment>,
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
    /// the project's trim (untrimmed seconds from, to) while applied, and the timeline before it
    pub trim: Option<(f32, f32)>,
    pub untrimmed: Option<Box<Untrimmed>>,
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
            added: None,
            o_t: t,
            o_dur: dur,
            pre: (t, dur),
            cut: false,
            name: n.get("NotifyName").and_then(|v| v.as_str()).unwrap_or("?").to_string(),
            track: n.get("TrackIndex").map(|v| f(v) as i32).unwrap_or(0),
            props: p,
            clip: clip.to_string(),
        });
    }
    out
}

/// a notify's settings hold an object reference that read as null (its asset is in a container that was not mounted)
pub fn has_null_ref(props: &Value) -> bool {
    props.as_object().is_some_and(|o| o.iter().any(|(k, v)| v.is_null() && !k.starts_with("bShould")))
}

/// for each notify of `m` whose settings have a null reference, take the settings of the notify in `full` (the same
/// montage read with every container mounted) with the same name and time. Returns how many were filled
pub fn fill_null_refs(m: &mut [Notify], full: &[Notify]) -> usize {
    let mut used = vec![false; full.len()];
    let mut n = 0;
    for x in m.iter_mut().filter(|x| has_null_ref(&x.props)) {
        let hit = full.iter().enumerate().position(|(i, y)| !used[i] && y.name == x.name && (y.t - x.t).abs() < 1e-4 && y.track == x.track && !has_null_ref(&y.props));
        if let Some(i) = hit {
            used[i] = true;
            x.props = full[i].props.clone();
            n += 1;
        }
    }
    n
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

/// a notify that can be copied into a montage: notify `idx` of anim asset `asset` (/Game path)
#[derive(Clone, Debug)]
pub struct Donor {
    pub asset: String,
    pub idx: usize,
    pub name: String,
    pub dur: f32,
    pub props: Value,
}

/// every montage and clip notify in the fmcli cache (all imported fighters), one per name + properties
pub fn notify_catalog(cache: &Path) -> Vec<Donor> {
    let mut out: Vec<Donor> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut files = Vec::new();
    // fighters cached from the game's Paks (<cache>/<pl>) and from layers (<cache>/layer-<name>/<pl>, MS_LAYER)
    let mut pls: Vec<PathBuf> = Vec::new();
    for e in std::fs::read_dir(cache).into_iter().flatten().flatten() {
        // _iostore etc.: each mod pak's files on their own, not what the game loads (another pak can win)
        if e.file_name().to_string_lossy().starts_with('_') {
            continue;
        }
        if e.file_name().to_string_lossy().starts_with("layer-") {
            pls.extend(std::fs::read_dir(e.path()).into_iter().flatten().flatten().map(|e| e.path()));
        } else {
            pls.push(e.path());
        }
    }
    for pl in pls {
        // am: montages opened one by one; am_all: every montage of a fighter (the roster's cancel scan)
        for sub in ["am", "am_all", "clip"] {
            let mut stack = vec![pl.join(sub)];
            while let Some(d) = stack.pop() {
                for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else if p.extension().is_some_and(|x| x == "json") {
                        files.push(p);
                    }
                }
            }
        }
    }
    // the game as installed (the layer: vanilla + mods) first: export reads a donor from there, so its notifies
    // are the ones to list when a mod changed the montage
    files.sort_by_key(|f| (!f.to_string_lossy().replace('\\', "/").contains("/layer-"), f.clone()));
    let mut layer_assets = std::collections::HashSet::new();
    for f in files {
        // Windows paths: backslashes
        let s = f.to_string_lossy().replace('\\', "/");
        let Some(rel) = s.split("/HeroGame/Content/").nth(1) else { continue };
        let asset = format!("/Game/{}", rel.trim_end_matches(".json"));
        // a vanilla copy of a montage the installed game has its own version of: not what export reads
        if s.contains("/layer-") {
            layer_assets.insert(asset.clone());
        } else if layer_assets.contains(&asset) {
            continue;
        }
        let Ok(ex) = exports(&f) else { continue };
        let Some(props) = ex
            .iter()
            .filter(|e| matches!(e.get("Type").and_then(|v| v.as_str()), Some("AnimMontage" | "AnimSequence")))
            .last()
            .and_then(|e| e.get("Properties"))
        else {
            continue;
        };
        let objs = props_of(&ex);
        for n in read_notifies(props, &objs, "") {
            if n.name.is_empty() || n.name == "?" {
                continue;
            }
            let key = format!("{}|{}|{}", n.name, n.dur > 0.0, n.props);
            if seen.insert(key) {
                out.push(Donor { asset: asset.clone(), idx: n.idx.unwrap_or(0), name: n.name, dur: n.dur, props: n.props });
            }
        }
    }
    out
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
        (n.o_t, n.o_dur, n.pre) = (n.t, n.dur, (n.t, n.dur));
        n.seg = Some(si);
    }
    Ok(v)
}

impl Montage {
    /// back to the untrimmed timeline (notifies are the caller's: see apply_timing)
    pub fn untrim(&mut self) {
        if let Some(u) = self.untrimmed.take() {
            self.length = u.length;
            self.sections = u.sections;
            self.segments = u.segments;
        }
        self.trim = None;
    }

    /// play only untrimmed seconds from..to: length, sections and segments refit as the export writes them
    pub fn trim_to(&mut self, from: f32, to: f32) {
        self.untrim();
        let u = Untrimmed { length: self.length, sections: self.sections.clone(), segments: self.segments.clone() };
        let len = (to - from).max(0.0);
        for s in &mut self.sections {
            s.1 = (s.1 - from).clamp(0.0, len);
        }
        for s in &mut self.segments {
            *s = s.trimmed(from, to);
        }
        self.length = len;
        self.trim = Some((from, to));
        self.untrimmed = Some(Box::new(u));
    }

    /// untrimmed seconds = shown seconds + this
    pub fn trim_from(&self) -> f32 {
        self.trim.map(|t| t.0).unwrap_or(0.0)
    }

    /// the untrimmed timeline's segments
    pub fn untrimmed_segments(&self) -> &[Segment] {
        self.untrimmed.as_ref().map(|u| u.segments.as_slice()).unwrap_or(&self.segments)
    }

    pub fn untrimmed_length(&self) -> f32 {
        self.untrimmed.as_ref().map(|u| u.length).unwrap_or(self.length)
    }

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
    /// the combo step the move list counts it in: `step`, or what `step` is a Make Unique copy of
    pub combo: Option<i32>,
    /// a part Split added: it plays in the Lua's order, not its name's
    pub chain: bool,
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
    /// ActionAttackParam.json (steps' tracking, turning, projectiles): what the sim's Lua reads
    pub action_param: Value,
    /// CustomizeAttackParam.json (attack priority...)
    pub customize: Value,
    /// projectile files the move fires (`弾名` in its ActionAttackParam): (name, DB file relative to DB/, contents)
    pub projectiles: Vec<(String, String, Value)>,
    /// steps with no row of their own in `anims`: (anim index whose row they share, function, DB step), see shared_steps
    pub shared: Vec<(usize, String, Option<i32>)>,
}

/// every `弾名` in an ActionAttackParam, in order, once each
pub fn projectile_names(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                match (k.as_str(), x.as_str()) {
                    ("弾名", Some(n)) if !n.is_empty() && !out.iter().any(|o| o == n) => out.push(n.to_string()),
                    _ => projectile_names(x, out),
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| projectile_names(x, out)),
        _ => {}
    }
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

/// a combo step Moveset Studio removed or cut: its call is only in a Moveset Studio note, no live code calls it
pub fn removed_step(lua: &str, func: &str) -> bool {
    let call = format!("{func}()");
    let mut noted = false;
    for l in lua.lines() {
        let t = l.trim();
        if !t.contains(&call) {
            continue;
        }
        if t.contains("Moveset Studio") && (t.contains("step removed") || t.contains("cut by")) {
            noted = true;
        }
        let code = t.split("--").next().unwrap_or("");
        if code.contains(&call) && !code.trim_start().starts_with("function ") {
            return false;
        }
    }
    noted
}

pub fn build_attack(name: &str, db_rel: &str, lua: &str, attack_param: Value, damage_param: Value) -> Attack {
    let plan = lua_plan(lua);
    let mut anims: Vec<MoveAnim> = Vec::new();
    for (func, evs) in &plan {
        if removed_step(lua, func) {
            continue;
        }
        let mut step = None;
        for e in evs {
            match e {
                Ev::Step(n) => step = Some(*n),
                Ev::Anim(k) => {
                    if !anims.iter().any(|a| &a.key == k) {
                        let quoted = format!("::{k}\"");
                        let chain = lua.lines().any(|l| l.contains(crate::steps::SPLIT_MARK) && l.contains(&quoted));
                        let combo = step.map(|s| crate::steps::copied_from(lua, s));
                        anims.push(MoveAnim { func: func.clone(), key: k.clone(), step, combo, chain });
                    }
                }
                _ => {}
            }
        }
    }
    let mut a = Attack { name: name.into(), db_rel: db_rel.into(), plan, anims, attack_param, damage_param, action_param: Value::Null, customize: Value::Null, projectiles: Vec::new(), shared: Vec::new() };
    a.shared = shared_steps(lua, &a);
    a
}

/// steps with no row of their own in `a.anims` (it lists each anim once, by the function that plays it first): a
/// step that plays no anim of its own goes on in the montage before it (the game's Pl02 Melee steps 2 and 5, a
/// `--lua-step` step), one that plays an anim an earlier step played shares that anim's row.
/// (anim index whose row it shares, function, DB step), in Lua order
pub fn shared_steps(lua: &str, a: &Attack) -> Vec<(usize, String, Option<i32>)> {
    let mut out = Vec::new();
    let mut last: [Option<usize>; 2] = [None, None];
    for (func, evs) in &a.plan {
        if removed_step(lua, func) {
            continue;
        }
        let side = crate::roster::is_air("", func) as usize;
        let mut step = None;
        let mut played = None;
        for e in evs {
            match e {
                Ev::Step(n) => step = step.or(Some(*n)),
                Ev::Anim(k) => {
                    if let Some(i) = a.anims.iter().position(|m| &m.key == k) {
                        played = played.or(Some(i));
                        last[side] = Some(i);
                    }
                }
                _ => {}
            }
        }
        if step.is_none() || a.anims.iter().any(|m| &m.func == func) {
            continue;
        }
        if let Some(i) = played.or(last[side]) {
            out.push((i, func.clone(), step));
        }
    }
    out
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

#[cfg(test)]
mod shared_step_tests {
    #[test]
    fn steps_without_a_row_of_their_own() {
        let lua = r#"
function ActionAttackMelee_Ground_0()
  Attack.InitializeActionAttack(0)
  TrackingProcess("EPl001AnimationId::k0")
  if NextAttack then ActionAttackMelee_Ground_1() end
end
function ActionAttackMelee_Ground_1()
  Attack.InitializeActionAttack(1)
  repeat Sleep(1) until Attack.GetChangeSection()
  if NextAttack then ActionAttackMelee_Ground_2() end
end
function ActionAttackMelee_Ground_2()
  Attack.InitializeActionAttack(2)
  TrackingProcess("EPl001AnimationId::k0")
end
function ActionAttackMelee_Air_0()
  Attack.InitializeActionAttack(0)
  TrackingProcess("EPl001AnimationId::k1")
end
"#;
        let a = super::build_attack("Melee", "", lua, serde_json::Value::Null, serde_json::Value::Null);
        assert_eq!(a.anims.len(), 2, "{:?}", a.anims);
        let got: Vec<(usize, &str, Option<i32>)> = a.shared.iter().map(|(i, f, s)| (*i, f.as_str(), *s)).collect();
        assert_eq!(got, vec![(0, "ActionAttackMelee_Ground_1", Some(1)), (0, "ActionAttackMelee_Ground_2", Some(2))]);
    }
}

#[cfg(test)]
mod slowmo_tests {
    use super::*;

    /// the Speed change lane's presets: a window of one game frame at the hit-stop speed holds the montage for one frame,
    /// and a slow-motion window of d montage seconds at x0.1 takes ten times as many frames
    #[test]
    fn presets_cost_the_frames_they_say() {
        let mut m = Montage { length: 2.0, ..Default::default() };
        let t = 0.5;
        let plain = m.frame(1.0) - m.frame(0.0);
        let stop = 1.0 / FPS * 0.01;
        m.speeds = vec![(t, t + stop, Some(0.01))];
        let extra = (m.frame(1.0) - m.frame(0.0)) - plain;
        // one game frame, less the montage time it covered at full speed
        assert!((extra - 1.0).abs() < 0.02, "{extra}");
        m.speeds = vec![(t, t + 0.1, Some(0.1))];
        let slow = (m.frame(1.0) - m.frame(0.0)) - plain;
        assert!((slow - 0.1 * FPS * 9.0).abs() < 0.01, "{slow}");
    }
}
