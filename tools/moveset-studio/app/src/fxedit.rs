//! Effect edits: parameter changes to a cooked Niagara system and the material instances it draws with, kept in the
//! project (`effects.txt`) against the base asset (the game's, or the Paks layer's). The same edits are applied to the
//! loaded system for the viewport and, on export, to the cooked bytes (fxexport.rs).
//!
//! effects.txt, one edit per line (tab separated, values after `=`):
//!   <system>  mesh     <emitter>  <renderer#>  <entry#>  = sx sy sz          mesh entry scale (0 0 0 hides it)
//!   <system>  color    <curve export>               = hue sat val r g b  colour curve: hue (degrees), saturation
//!                                                                          and value factors, then a tint
//!   <system>  literal  <script export>  <float#>    = v                  a float in a script's literal table
//!   <system>  mi       <material instance>  <param> = v [v v v]          a material instance's scalar or vector
//!   <copy>    copy     <source system>  <montage>  <clip or ->         a copy of a system that this move plays
//!                                                                          (its montage, or its clip's copy) instead
//!
//! A copy has its own package path, the same length as the source's (only the first folder below /Game/ differs),
//! because the cooked system is copied byte for byte and renamed in place. Edits whose <system> is the copy change
//! only the moves that play the copy. A material instance edited for a copy is copied too, renamed the same way.

use crate::niagara::{Di, System};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Target {
    Mesh { emitter: String, renderer: usize, entry: usize },
    Color { curve: String },
    Literal { script: String, index: usize },
    Mi { mi: String, param: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct FxEdit {
    pub system: String,
    pub target: Target,
    pub value: Vec<f32>,
}

pub const COLOR_IDENTITY: [f32; 6] = [0.0, 1.0, 1.0, 1.0, 1.0, 1.0];

impl FxEdit {
    pub fn line(&self) -> String {
        let v: Vec<String> = self.value.iter().map(|x| format!("{x}")).collect();
        let t = match &self.target {
            Target::Mesh { emitter, renderer, entry } => format!("mesh\t{emitter}\t{renderer}\t{entry}"),
            Target::Color { curve } => format!("color\t{curve}"),
            Target::Literal { script, index } => format!("literal\t{script}\t{index}"),
            Target::Mi { mi, param } => format!("mi\t{mi}\t{param}"),
        };
        format!("{}\t{t}\t= {}", self.system, v.join(" "))
    }

    pub fn parse(line: &str) -> Option<FxEdit> {
        let (head, val) = line.split_once('=')?;
        let f: Vec<&str> = head.split('\t').map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
        let value: Vec<f32> = val.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        let target = match *f.get(1)? {
            "mesh" => Target::Mesh { emitter: f.get(2)?.to_string(), renderer: f.get(3)?.parse().ok()?, entry: f.get(4)?.parse().ok()? },
            "color" => Target::Color { curve: f.get(2)?.to_string() },
            "literal" => Target::Literal { script: f.get(2)?.to_string(), index: f.get(3)?.parse().ok()? },
            "mi" => Target::Mi { mi: f.get(2)?.to_string(), param: f.get(3)?.to_string() },
            _ => return None,
        };
        Some(FxEdit { system: f.first()?.to_string(), target, value })
    }

    pub fn describe(&self) -> String {
        let v: Vec<String> = self.value.iter().map(|x| format!("{x:.3}")).collect();
        match &self.target {
            Target::Mesh { emitter, renderer, entry } if self.value.iter().all(|x| *x == 0.0) => format!("{emitter}: renderer {renderer} mesh {entry} hidden"),
            Target::Mesh { emitter, renderer, entry } => format!("{emitter}: renderer {renderer} mesh {entry} scale {}", v.join(" ")),
            Target::Color { curve } => format!("{curve}: hue {} sat {} val {} tint {} {} {}", v[0], v[1], v[2], v[3], v[4], v[5]),
            Target::Literal { script, index } => format!("{script}: literal #{index} = {}", v.join(" ")),
            Target::Mi { mi, param } => format!("{}: {param} = {}", crate::import::slug(mi), v.join(" ")),
        }
    }
}

/// a move that plays a copy of a system instead of the system
#[derive(Clone, Debug, PartialEq)]
pub struct FxCopy {
    /// the copy's /Game/... package path
    pub path: String,
    /// the system it copies
    pub from: String,
    /// the montage whose notify plays it, and the clip ("" for a montage notify; a clip notify's clip gets a copy
    /// that only this montage plays, as for timing edits)
    pub montage: String,
    pub clip: String,
}

impl FxCopy {
    pub fn line(&self) -> String {
        format!("{}\tcopy\t{}\t{}\t{}", self.path, self.from, self.montage, if self.clip.is_empty() { "-" } else { &self.clip })
    }
    pub fn parse(line: &str) -> Option<FxCopy> {
        let f: Vec<&str> = line.split('\t').map(|s| s.trim()).collect();
        if f.get(1) != Some(&"copy") || f.len() < 5 {
            return None;
        }
        Some(FxCopy { path: f[0].into(), from: f[2].into(), montage: f[3].into(), clip: if f[4] == "-" { String::new() } else { f[4].into() } })
    }
}

pub fn parse_all(text: &str) -> Vec<FxEdit> {
    text.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')).filter_map(FxEdit::parse).collect()
}

pub fn parse_copies(text: &str) -> Vec<FxCopy> {
    text.lines().filter_map(FxCopy::parse).collect()
}

pub fn text(edits: &[FxEdit], copies: &[FxCopy]) -> String {
    let mut s = String::from("# Moveset Studio effect edits (see fxedit.rs)\n");
    for c in copies {
        s += &c.line();
        s.push('\n');
    }
    for e in edits {
        s += &e.line();
        s.push('\n');
    }
    s
}

/// what a notify of `montage` (in `clip`, "" for the montage) that plays `system` plays with the project's copies
pub fn shown<'a>(copies: &'a [FxCopy], montage: &str, clip: &str, system: &'a str) -> &'a str {
    copies.iter().find(|c| c.from == system && c.montage == montage && c.clip == clip).map(|c| c.path.as_str()).unwrap_or(system)
}

/// the package a system's data comes from (a copy's source; else itself)
pub fn source<'a>(copies: &'a [FxCopy], system: &'a str) -> &'a str {
    copies.iter().find(|c| c.path == system).map(|c| c.from.as_str()).unwrap_or(system)
}

/// `path` with its first folder below /Game/ replaced by `tag` (which must be as long), e.g.
/// /Game/Effect/Pl216/Effect/NS_x -> /Game/Mk3q9z/Pl216/Effect/NS_x
pub fn retag(path: &str, tag: &str) -> Option<String> {
    let rest = path.strip_prefix("/Game/")?;
    let (first, tail) = rest.split_once('/')?;
    (first.len() == tag.len()).then(|| format!("/Game/{tag}/{tail}"))
}

/// a same-length folder name for a project's copies: "M" + letters/digits from the project name and source, so two
/// projects' copies don't collide in the game
pub fn copy_tag(project: &str, path: &str, n: usize) -> Option<String> {
    let first = path.strip_prefix("/Game/")?.split('/').next()?;
    if first.len() < 3 {
        return None;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (project, path, n).hash(&mut h);
    let mut x = h.finish();
    let abc = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut t = String::from("M");
    while t.len() < first.len() {
        t.push(abc[(x % abc.len() as u64) as usize] as char);
        x /= abc.len() as u64;
        if x == 0 {
            x = h.finish().rotate_left(t.len() as u32 * 7) | 1;
        }
    }
    Some(t)
}

/// a copy of `system` for a notify of `montage` (in `clip`): the copy this montage already plays for another of its
/// notifies (one move plays one copy, whether its montage or its clip holds the notify), else a new free path
pub fn new_copy(copies: &[FxCopy], project: &str, system: &str, montage: &str, clip: &str) -> Option<FxCopy> {
    if let Some(c) = copies.iter().find(|c| c.from == system && c.montage == montage) {
        return Some(FxCopy { path: c.path.clone(), from: system.into(), montage: montage.into(), clip: clip.into() });
    }
    (0..64).find_map(|n| {
        let path = retag(system, &copy_tag(project, system, n)?)?;
        (!copies.iter().any(|c| c.path == path)).then(|| FxCopy { path, from: system.into(), montage: montage.into(), clip: clip.into() })
    })
}

/// a copy's material instance: the instance path with the copy's folder tag (same length as the instance's own first
/// folder when it differs: then a tag of that length from the same hash)
pub fn mi_copy(copy: &str, mi: &str) -> Option<String> {
    let tag = copy.strip_prefix("/Game/")?.split('/').next()?;
    retag(mi, tag).or_else(|| retag(mi, &copy_tag(copy, mi, 0)?))
}

/// record an edit, replacing one with the same target; `base` is the unedited value (an edit back to it is dropped)
pub fn set(edits: &mut Vec<FxEdit>, e: FxEdit, base: &[f32]) {
    let same = |a: &[f32], b: &[f32]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
    let i = edits.iter().position(|x| x.system == e.system && x.target == e.target);
    match (i, same(&e.value, base)) {
        (Some(i), true) => {
            edits.remove(i);
        }
        (Some(i), false) => edits[i] = e,
        (None, false) => edits.push(e),
        (None, true) => {}
    }
}

pub fn get<'a>(edits: &'a [FxEdit], system: &str, target: &Target) -> Option<&'a [f32]> {
    edits.iter().find(|e| e.system == system && &e.target == target).map(|e| e.value.as_slice())
}

/// a hash of a system's edits (keys cached runs and edited materials)
pub fn hash(edits: &[&FxEdit]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for e in edits {
        e.line().hash(&mut h);
    }
    h.finish()
}

/// an export's id inside the package: its outers below the package and its name, e.g.
/// `Slash01002_1.SpawnScript.NiagaraDataInterfaceColorCurve_0` (names alone repeat per emitter and script)
pub fn export_name(sys: &System, export: usize) -> String {
    let Some(o) = sys.raw.as_array().and_then(|a| a.get(export)) else { return "?".into() };
    let name = o["Name"].as_str().unwrap_or("?");
    let outer = o["Outer"]["ObjectName"].as_str().unwrap_or("");
    // "NiagaraScript'NS_x:Slash01002_1.SpawnScript'" -> "Slash01002_1.SpawnScript"
    let inner = outer.trim_end_matches('\'').split_once(':').map(|x| x.1).unwrap_or("");
    if inner.is_empty() {
        name.to_string()
    } else {
        format!("{inner}.{name}")
    }
}

/// a script's id (see export_name)
pub fn script_id(sys: &System, s: &crate::niagara::Script) -> String {
    export_name(sys, s.export)
}

/// the system's scripts by export name
pub fn scripts_mut(sys: &mut System) -> Vec<&mut crate::niagara::Script> {
    let mut v: Vec<&mut crate::niagara::Script> = Vec::new();
    v.extend(sys.sys_spawn.as_mut());
    v.extend(sys.sys_update.as_mut());
    for e in &mut sys.emitters {
        v.extend(e.spawn.as_mut());
        v.extend(e.update.as_mut());
    }
    v
}

pub fn scripts(sys: &System) -> Vec<&crate::niagara::Script> {
    let mut v: Vec<&crate::niagara::Script> = Vec::new();
    v.extend(sys.sys_spawn.as_ref());
    v.extend(sys.sys_update.as_ref());
    for e in &sys.emitters {
        v.extend(e.spawn.as_ref());
        v.extend(e.update.as_ref());
    }
    v
}

pub fn literal(s: &crate::niagara::Script, i: usize) -> Option<f32> {
    s.literals.get(i * 4..i * 4 + 4).map(|b| f32::from_le_bytes(b.try_into().unwrap()))
}

/// literal floats worth showing (not ints or flags read as floats)
pub fn plausible(x: f32) -> bool {
    x.is_finite() && (x == 0.0 || (x.abs() > 1e-6 && x.abs() < 1e7))
}

fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let d = mx - mn;
    let h = if d <= 0.0 {
        0.0
    } else if mx == r {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if mx == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, if mx > 0.0 { d / mx } else { 0.0 }, mx)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let c = v * s;
    let hp = h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    (r + m, g + m, b + m)
}

/// one colour through a `color` edit (hue, sat, val, tint r g b); alpha untouched
pub fn recolor(rgb: [f32; 3], v: &[f32]) -> [f32; 3] {
    let p = |i: usize, d: f32| v.get(i).copied().unwrap_or(d);
    let (h, s, val) = rgb_to_hsv(rgb[0], rgb[1], rgb[2]);
    let (r, g, b) = hsv_to_rgb(h + p(0, 0.0), (s * p(1, 1.0)).clamp(0.0, 1.0), val * p(2, 1.0));
    [r * p(3, 1.0), g * p(4, 1.0), b * p(5, 1.0)]
}

/// the colour curves' LUTs by export name
pub fn color_curves(sys: &System) -> Vec<(usize, String, &Vec<f32>)> {
    sys.dis
        .iter()
        .filter_map(|(i, d)| match d {
            Di::Curve { class, lut, .. } if class == "NiagaraDataInterfaceColorCurve" => Some((*i, export_name(sys, *i), lut)),
            _ => None,
        })
        .collect()
}

/// a copy of the system with the edits applied (mesh scales, colour curves, literals); returns what didn't apply
pub fn apply(base: &System, edits: &[&FxEdit]) -> (System, Vec<String>) {
    let mut sys = base.clone();
    let mut notes = Vec::new();
    let names: HashMap<usize, String> = sys.dis.keys().map(|&i| (i, export_name(&sys, i))).collect();
    for e in edits {
        let ok = match &e.target {
            Target::Mesh { emitter, renderer, entry } => {
                let m = sys
                    .emitters
                    .iter_mut()
                    .find(|x| &x.name == emitter)
                    .and_then(|x| x.renderers.get_mut(*renderer))
                    .and_then(|r| r.meshes.get_mut(*entry));
                match (m, e.value.len()) {
                    (Some(m), 3) => {
                        m.scale = [e.value[0], e.value[1], e.value[2]];
                        true
                    }
                    _ => false,
                }
            }
            Target::Color { curve } => {
                let idx = names.iter().find(|(_, n)| *n == curve).map(|(i, _)| *i);
                match idx.and_then(|i| sys.dis.get_mut(&i)) {
                    Some(Di::Curve { lut, elems: 4, .. }) => {
                        for px in lut.chunks_mut(4) {
                            let c = recolor([px[0], px[1], px[2]], &e.value);
                            px[..3].copy_from_slice(&c);
                        }
                        true
                    }
                    _ => false,
                }
            }
            Target::Literal { script, index } => {
                let ids: Vec<(usize, String)> = scripts(&sys).iter().map(|s| (s.export, script_id(&sys, s))).collect();
                let want = ids.iter().find(|x| &x.1 == script).map(|x| x.0);
                let s = scripts_mut(&mut sys).into_iter().find(|s| Some(s.export) == want);
                match (s, e.value.first()) {
                    (Some(s), Some(v)) if s.literals.len() >= index * 4 + 4 => {
                        s.literals[index * 4..index * 4 + 4].copy_from_slice(&v.to_le_bytes());
                        true
                    }
                    _ => false,
                }
            }
            Target::Mi { .. } => true, // applied to the materials (fxmat::FxMaterial::with_params)
        };
        if !ok {
            notes.push(format!("not applied: {}", e.describe()));
        }
    }
    (sys, notes)
}
