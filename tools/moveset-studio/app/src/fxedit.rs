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
//!   <system>  tint                                  = hue sat val r g b  every colour of the effect (Niagara colour
//!                                                                          curves, Cascade colour modules), as `color`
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
    /// the whole effect's colours (the notify panel's swatch): Niagara colour curves, Cascade colour modules
    Tint,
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
            Target::Tint => "tint".to_string(),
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
            "tint" => Target::Tint,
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
            Target::Tint => format!("tint: hue {} sat {} val {}", v.first().map(String::as_str).unwrap_or("?"), v.get(1).map(String::as_str).unwrap_or("?"), v.get(2).map(String::as_str).unwrap_or("?")),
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
    // a tint last: it works on the colours the other edits leave
    let tint_last = edits.iter().filter(|e| e.target != Target::Tint).chain(edits.iter().filter(|e| e.target == Target::Tint));
    for e in tint_last {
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
            Target::Tint => {
                let lit_edits: Vec<(String, usize, f32)> = edits
                    .iter()
                    .filter_map(|o| match &o.target {
                        Target::Literal { script, index } if o.system == e.system => Some((script.clone(), *index, *o.value.first()?)),
                        _ => None,
                    })
                    .collect();
                let tl = tint_literals(&sys, &e.value, &|sc, i| lit_edits.iter().find(|l| l.0 == sc && l.1 == i).map(|l| l.2));
                for (script, index, _, t) in tl {
                    let ids: Vec<(usize, String)> = scripts(&sys).iter().map(|s| (s.export, script_id(&sys, s))).collect();
                    let want = ids.iter().find(|x| x.1 == script).map(|x| x.0);
                    if let Some(s) = scripts_mut(&mut sys).into_iter().find(|s| Some(s.export) == want) {
                        s.literals[index * 4..index * 4 + 4].copy_from_slice(&t.to_le_bytes());
                    }
                }
                for d in sys.dis.values_mut() {
                    if let Di::Curve { class, lut, elems: 4, .. } = d {
                        if class == "NiagaraDataInterfaceColorCurve" {
                            for px in lut.chunks_mut(4) {
                                let c = recolor([px[0], px[1], px[2]], &e.value);
                                px[..3].copy_from_slice(&c);
                            }
                        }
                    }
                }
                true
            }
        };
        if !ok {
            notes.push(format!("not applied: {}", e.describe()));
        }
    }
    (sys, notes)
}

/// The script literals a tint changes: those whose most direct use is one of the particle colour's r, g, b (a colour
/// set from a constant, or a constant the colour is scaled by), as (script, index, value now, tinted). Three in a row
/// for r, g, b are one colour; a lone one is tinted as a grey of its value. `lits` gives a literal's value where the
/// project already edits it.
pub fn tint_literals(sys: &System, v: &[f32], lits: &dyn Fn(&str, usize) -> Option<f32>) -> Vec<(String, usize, f32, f32)> {
    let mut out = Vec::new();
    for s in scripts(sys) {
        if !s.usage.starts_with("Particle") {
            continue;
        }
        let id = script_id(sys, s);
        let uses = literal_uses(s);
        let comp = |i: usize| -> Option<usize> {
            let u = uses.get(&i)?;
            if u.kill || u.di.is_some() || u.direct == 0 {
                return None;
            }
            let direct = &u.attrs[..u.direct.min(u.attrs.len())];
            let mut c = None;
            for a in direct {
                let k = ["Color.x", "Color.y", "Color.z"].iter().position(|n| n == a)?;
                if c.is_some_and(|c| c != k) {
                    return None;
                }
                c = Some(k);
            }
            c
        };
        let n = s.literals.len() / 4;
        let val = |i: usize| lits(&id, i).unwrap_or_else(|| f32::from_le_bytes(s.literals[i * 4..i * 4 + 4].try_into().unwrap()));
        let mut i = 0;
        while i < n {
            let Some(k) = comp(i) else {
                i += 1;
                continue;
            };
            if k == 0 && i + 2 < n && comp(i + 1) == Some(1) && comp(i + 2) == Some(2) {
                let c = [val(i), val(i + 1), val(i + 2)];
                let t = recolor(c, v);
                for j in 0..3 {
                    out.push((id.clone(), i + j, c[j], t[j]));
                }
                i += 3;
            } else {
                let c = val(i);
                out.push((id.clone(), i, c, recolor([c; 3], v)[k]));
                i += 1;
            }
        }
    }
    out
}

/// What a script literal feeds: the particle attributes its value flows into (through the script's math and data
/// interface calls), and the op that first reads it. Cooked scripts keep no names for their inputs (module input
/// names are compiled out), so this is how the panel names them.
#[derive(Clone, Debug, Default)]
pub struct LiteralUse {
    /// attribute names with the component, e.g. "Scale.y", "Lifetime"
    pub attrs: Vec<String>,
    /// the first op that reads it ("mul", "clamp", a data interface function, ...)
    pub op: String,
    /// read by a data interface call (a curve's sample time, ...)
    pub di: Option<String>,
    /// decides whether the particle is kept (spawn/kill)
    pub kill: bool,
    /// how many of `attrs` (from the start) it reaches most directly: its name
    pub direct: usize,
}

/// byte offset of the literal table in a particle script's constant table (niagara_sim::consts: global 32, system 64,
/// owner 512, emitter 32, parameter store; twice for interpolated spawn scripts); system scripts: global + store
fn literal_base(s: &crate::niagara::Script, particle: bool) -> usize {
    let one = if particle { 32 + 64 + 512 + 32 + s.param_size } else { 32 + s.param_size };
    if particle && s.interpolated() {
        one * 2
    } else {
        one
    }
}

pub fn literal_uses(s: &crate::niagara::Script) -> HashMap<usize, LiteralUse> {
    use crate::vvm::{Ins, Src, OP_NAMES};
    use std::collections::BTreeMap;
    let mut out: HashMap<usize, LiteralUse> = HashMap::new();
    let ext: Vec<usize> = s.ext.iter().map(|f| f.n_in + f.n_out).collect();
    let Ok(code) = crate::vvm::decode(&s.bytecode, &ext) else { return out };
    let particle = s.usage.starts_with("Particle");
    let base = literal_base(s, particle);
    let lit = |off: u16| (off as usize).checked_sub(base).filter(|o| o % 4 == 0 && o / 4 < s.literals.len() / 4).map(|o| o / 4);
    // per data set 0 float/int component, the attribute it belongs to
    let layout = crate::niagara::Layout::build(&s.attributes);
    let comp_name = |kind: u8, c: usize| -> String {
        for (v, st, n) in &layout.vars {
            let (s0, k) = if kind == 1 { (st.i, n.i) } else { (st.f, n.f) };
            if c >= s0 && c < s0 + k {
                let name = v.name.trim_start_matches("Particles.").trim_start_matches("Previous.");
                return if k > 1 { format!("{name}.{}", ["x", "y", "z", "w"].get(c - s0).unwrap_or(&"?")) } else { name.to_string() };
            }
        }
        format!("#{c}")
    };
    // register -> literal -> ops between the literal and the register (how directly it shapes the value)
    type Taint = BTreeMap<usize, u32>;
    let mut regs: HashMap<u16, Taint> = HashMap::new();
    let mut attrs: HashMap<usize, Vec<(String, u32)>> = HashMap::new();
    let merge = |t: &mut Taint, x: &Taint, d: u32| {
        for (l, h) in x {
            let e = t.entry(*l).or_insert(u32::MAX);
            *e = (*e).min(h + d);
        }
    };
    let taint = |regs: &HashMap<u16, Taint>, x: &Src| -> Taint {
        match x {
            Src::Reg(r) => regs.get(r).cloned().unwrap_or_default(),
            Src::Const(o) => lit(*o).into_iter().map(|l| (l, 0)).collect(),
        }
    };
    for ins in &code {
        match ins {
            Ins::Math { op, a, n, dst } => {
                let mut t = Taint::new();
                for x in &a[..*n] {
                    if let Src::Const(o) = x {
                        if let Some(l) = lit(*o) {
                            let u = out.entry(l).or_default();
                            if u.op.is_empty() {
                                u.op = OP_NAMES.get(*op as usize).unwrap_or(&"?").to_string();
                            }
                        }
                    }
                    merge(&mut t, &taint(&regs, x), 1);
                }
                regs.insert(*dst, t);
            }
            Ins::Ext { f, ops } => {
                let func = s.ext.get(*f as usize);
                let nin = func.map(|x| x.n_in).unwrap_or(0).min(ops.len());
                let fname = func.map(|x| x.name.clone()).unwrap_or_default();
                let mut t = Taint::new();
                for &o in &ops[..nin] {
                    if o & 0x8000 != 0 {
                        merge(&mut t, &regs.get(&(o & 0x7FFF)).cloned().unwrap_or_default(), 1);
                    } else if let Some(l) = lit(o) {
                        let u = out.entry(l).or_default();
                        if u.op.is_empty() {
                            u.op = fname.clone();
                        }
                        u.di = Some(fname.clone());
                        t.insert(l, 1);
                    }
                }
                for &o in &ops[nin..] {
                    regs.insert(o & 0x7FFF, t.clone());
                }
            }
            Ins::ExecIndex { dst } | Ins::Input { dst, .. } => {
                regs.insert(*dst, Taint::new());
            }
            Ins::AcquireIndex { keep, dst, .. } => {
                for l in taint(&regs, keep).keys() {
                    out.entry(*l).or_default().kill = true;
                }
                regs.insert(*dst, Taint::new());
            }
            Ins::Output { kind, ds, src, comp, .. } => {
                if *ds != 0 {
                    continue;
                }
                let name = comp_name(*kind, *comp as usize);
                for (l, h) in taint(&regs, src) {
                    let u = out.entry(l).or_default();
                    if u.op.is_empty() {
                        u.op = "set".into();
                    }
                    let v = attrs.entry(l).or_default();
                    match v.iter_mut().find(|x| x.0 == name) {
                        Some(x) => x.1 = x.1.min(h),
                        None => v.push((name.clone(), h)),
                    }
                }
            }
            _ => {}
        }
    }
    // nearest first
    for (l, mut v) in attrs {
        v.sort_by_key(|x| x.1);
        let near = v.first().map(|x| x.1).unwrap_or(0);
        let u = out.entry(l).or_default();
        u.attrs = v.iter().map(|x| x.0.clone()).collect();
        u.direct = v.iter().filter(|x| x.1 <= near + 1).count();
    }
    out
}

/// a plain-words name for a particle attribute ("Scale.y" -> "size y")
pub fn attr_words(a: &str) -> String {
    let (n, c) = a.split_once('.').map(|(n, c)| (n, format!(" {c}"))).unwrap_or((a, String::new()));
    let w = match n {
        "Lifetime" => "lifetime (s)",
        "Age" | "NormalizedAge" => "age",
        "Scale" | "MeshScale" | "SpriteSize" => "size",
        "Color" => "colour",
        "Velocity" => "velocity",
        "Position" => "position",
        "MeshOrientation" | "SpriteRotation" => "rotation",
        "RotationRate" | "MeshRotationRate" | "AngularVelocity" | "RotationalVelocity" => "spin",
        "RotationalInertia" => "spin inertia",
        "MaterialRandom" => "material random",
        "SubImageIndex" => "flipbook frame",
        "CameraOffset" => "camera offset",
        "RibbonWidth" => "ribbon width",
        "DynamicMaterialParameter" | "DynamicMaterialParameter1" => "material param",
        "Mass" => "mass",
        "Drag" => "drag",
        "UniqueID" | "ID" => "id",
        _ => n,
    };
    format!("{w}{c}")
}

/// (name, also affects) for a literal: "size x/y", "colour, age" / "curve input", "not read"
pub fn literal_label_parts(u: Option<&LiteralUse>) -> (String, String) {
    let Some(u) = u else { return ("not read".into(), String::new()) };
    let words = |attrs: &[String]| -> Vec<String> {
        // merge components of one attribute: "size x/y"
        let mut seen: Vec<(String, Vec<String>)> = Vec::new();
        for a in attrs {
            let w = attr_words(a);
            let (n, c) = w.rsplit_once(' ').filter(|(_, c)| ["x", "y", "z", "w"].contains(c)).map(|(n, c)| (n.to_string(), c.to_string())).unwrap_or((w, String::new()));
            match seen.iter_mut().find(|s| s.0 == n) {
                Some(s) if !c.is_empty() && !s.1.contains(&c) => s.1.push(c),
                Some(_) => {}
                None => seen.push((n, if c.is_empty() { vec![] } else { vec![c] })),
            }
        }
        seen.into_iter().map(|(n, cs)| if cs.is_empty() || cs.len() >= 3 { n } else { format!("{n} {}", cs.join("/")) }).collect()
    };
    let near = words(&u.attrs[..u.direct.min(u.attrs.len())]);
    if near.len() > 3 {
        // a 0 or 1 every module reads: changing it changes many things at once
        return (format!("shared constant ({} things)", u.attrs.len()), near.into_iter().take(4).collect::<Vec<_>>().join(", "));
    }
    let base = |w: &str| w.rsplit_once(' ').filter(|(_, c)| c.len() <= 3 && c.chars().all(|ch| "xyzw/".contains(ch))).map(|(n, _)| n.to_string()).unwrap_or(w.to_string());
    let mut far = words(&u.attrs[u.direct.min(u.attrs.len())..]);
    far.retain(|w| !near.iter().any(|n| base(n) == base(w)));
    let mut name = if near.is_empty() {
        if u.kill { "spawn/kill test".to_string() } else if u.di.is_some() { "curve input".to_string() } else { "internal".to_string() }
    } else {
        near.join(", ")
    };
    if let Some(d) = &u.di {
        name += &format!(" (via {d})");
    }
    let mut also = far.into_iter().take(4).collect::<Vec<_>>().join(", ");
    if u.kill && !near.is_empty() {
        also = if also.is_empty() { "spawn/kill".into() } else { format!("{also}, spawn/kill") };
    }
    (name, also)
}

/// one line for a literal: name, then what else it changes and the op that reads it
pub fn literal_label(u: Option<&LiteralUse>) -> String {
    let (n, also) = literal_label_parts(u);
    let op = u.map(|u| u.op.clone()).unwrap_or_default();
    let mut s = n;
    if !also.is_empty() {
        s += &format!("; also {also}");
    }
    if !op.is_empty() {
        s += &format!("  [{op}]");
    }
    s
}

/// a colour curve's main colour: hue (circular mean, weighted by saturation x brightness) and mean saturation
/// (weighted by brightness), so "make it this colour" can be turned into a hue shift and a saturation factor
pub fn curve_main(lut: &[f32]) -> (f32, f32) {
    let (mut x, mut y, mut sw, mut s_sum, mut v_sum) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for px in lut.chunks(4) {
        if px.len() < 3 {
            continue;
        }
        let (h, s, v) = rgb_to_hsv(px[0], px[1], px[2]);
        let w = s * v;
        x += w * h.to_radians().cos();
        y += w * h.to_radians().sin();
        sw += w;
        s_sum += s * v;
        v_sum += v;
    }
    let h = if sw > 0.0 { y.atan2(x).to_degrees().rem_euclid(360.0) } else { 0.0 };
    (h, if v_sum > 0.0 { s_sum / v_sum } else { 0.0 })
}

/// the curve edit's (hue shift, saturation factor, value factor) that make a curve whose main colour is `main` read
/// as `rgb` (0..1, the swatch's colour at value factor 1 = full brightness). A grey/black/white has no hue: the
/// current hue shift `cur` is kept; black keeps the saturation too.
pub fn match_color(main: (f32, f32), rgb: [f32; 3], cur: [f32; 3]) -> [f32; 3] {
    let (h, s, v) = rgb_to_hsv(rgb[0], rgb[1], rgb[2]);
    let dh = if s > 0.01 && v > 0.01 { (h - main.0 + 180.0).rem_euclid(360.0) - 180.0 } else { cur[0] };
    let f = if v <= 0.01 { cur[1] } else if main.1 > 0.01 { (s / main.1).clamp(0.0, 4.0) } else { 1.0 };
    [dh, f, v]
}

/// every Niagara colour curve's LUT, one after another (rgba), for curve_main: the whole effect's main colour
pub fn all_curves(sys: &System) -> Vec<f32> {
    color_curves(sys).into_iter().flat_map(|(_, _, l)| l.iter().copied()).collect()
}

/// a colour from hue (degrees), saturation and value
pub fn hsv(h: f32, s: f32, v: f32) -> [f32; 3] {
    let (r, g, b) = hsv_to_rgb(h, s, v);
    [r, g, b]
}

#[cfg(test)]
mod tests {
    use super::*;

    // a warm curve (orange), as the game's slash curves are
    fn warm() -> Vec<f32> {
        vec![3.0, 1.5, 0.2, 1.0, 1.0, 0.5, 0.05, 1.0]
    }

    #[test]
    fn black_keeps_hue_and_saturation() {
        let main = curve_main(&warm());
        let m = match_color(main, [0.0, 0.0, 0.0], [40.0, 1.2, 1.0]);
        assert_eq!(m, [40.0, 1.2, 0.0]);
        // and the curve comes out black
        let c = recolor([3.0, 1.5, 0.2], &[m[0], m[1], m[2], 1.0, 1.0, 1.0]);
        assert!(c.iter().all(|x| x.abs() < 1e-6), "{c:?}");
    }

    #[test]
    fn grey_keeps_hue() {
        let main = curve_main(&warm());
        let m = match_color(main, [0.5, 0.5, 0.5], [40.0, 1.0, 1.0]);
        assert_eq!(m[0], 40.0);
        assert!(m[1] < 0.01 && (m[2] - 0.5).abs() < 1e-6, "{m:?}");
    }

    #[test]
    fn picked_colour_becomes_the_main_colour() {
        let lut = warm();
        let main = curve_main(&lut);
        let want = hsv(275.0, 0.8, 1.0); // purple
        let m = match_color(main, want, [0.0, 1.0, 1.0]);
        let (h2, s2) = curve_main(&recolor_lut(&lut, &[m[0], m[1], m[2], 1.0, 1.0, 1.0]));
        assert!((h2 - 275.0).abs() < 1.0, "hue {h2}");
        assert!((s2 - 0.8).abs() < 0.02, "sat {s2}");
    }

    fn recolor_lut(lut: &[f32], v: &[f32]) -> Vec<f32> {
        lut.chunks(4).flat_map(|p| {
            let c = recolor([p[0], p[1], p[2]], v);
            [c[0], c[1], c[2], p[3]]
        }).collect()
    }
}
