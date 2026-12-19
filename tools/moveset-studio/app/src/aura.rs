//! The Rising (awakening) aura colour of a character: its own copy of DT_AwakingAuraParam_<PlNNN>.
//!
//! The game reads /Game/DB/InGame/AwakingAuraParam/DT_AwakingAuraParam_<PlNNN> (rows NewRow, Type_1, Type_2; each has an
//! AuraColor and two OutlineBloomParam structs holding OutlineColor / MidlineColor / InlineColor / EdgelineColor and an
//! OutlineGlow). A character without its own table uses its base fighter's, so an edit is one new package in the
//! export's container: a vanilla table (the template) with its coloured values turned, renamed to the character.
//!
//! The turn is a rotation of the RGB colour about the grey axis (a hue rotation in linear space) and a gain on the
//! intensity: black, grey and white stay as they are, the ratios between a row's channels are kept, and values above 1
//! (HDR) stay above 1. Single fields can then be set by hand (`sets`), after the turn.
//!
//! aura.txt, one line per edit:
//!   aura <PlNNN> from <PlMMM> hue <degrees> gain <factor>
//!   set <PlNNN> <field path> <r> <g> <b> <a>      (a colour)  |  set <PlNNN> <field path> <value>  (OutlineGlow)
//! Field paths are `<row>.AuraColor` and `<row>.OutlineBloomParam[<0|1>].<OutlineColor|MidlineColor|InlineColor|EdgelineColor|OutlineGlow>`.

use crate::fxexport::Written;
use crate::modpaks::Container;
use crate::zen::{self, ZenTools};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Debug, PartialEq)]
pub struct AuraEdit {
    /// the character whose table this writes
    pub pl: String,
    /// the table it starts from (a character with a table of its own; `pl` itself to recolour its own)
    pub from: String,
    /// degrees of hue rotation
    pub hue: f32,
    /// intensity factor on every coloured value
    pub gain: f32,
    /// fields set by hand after the turn: (path, values) — four for a colour, one for a glow
    pub sets: Vec<(String, Vec<f32>)>,
}

impl AuraEdit {
    pub fn new(pl: &str, from: &str) -> AuraEdit {
        AuraEdit { pl: pl.into(), from: from.into(), hue: 0.0, gain: 1.0, sets: Vec::new() }
    }
}

/// the package, as the game's files name it on disk (the names inside the package spell it DB/InGame)
pub fn package(pl: &str) -> String {
    format!("/Game/DB/Ingame/AwakingAuraParam/DT_AwakingAuraParam_{pl}")
}

fn num_text(x: f32) -> String {
    let s = format!("{x}");
    s
}

pub fn text(edits: &[AuraEdit]) -> String {
    let mut s = String::from("# Rising aura colours: aura <PlNNN> from <PlMMM> hue <degrees> gain <factor>; set <PlNNN> <field> <values>\n");
    for e in edits {
        s.push_str(&format!("aura {} from {} hue {} gain {}\n", e.pl, e.from, num_text(e.hue), num_text(e.gain)));
        for (p, v) in &e.sets {
            s.push_str(&format!("set {} {} {}\n", e.pl, p, v.iter().map(|x| num_text(*x)).collect::<Vec<_>>().join(" ")));
        }
    }
    s
}

pub fn parse_all(t: &str) -> Vec<AuraEdit> {
    let mut v: Vec<AuraEdit> = Vec::new();
    for l in t.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        match w.as_slice() {
            ["aura", pl, "from", from, "hue", h, "gain", g] => {
                v.push(AuraEdit { pl: pl.to_string(), from: from.to_string(), hue: h.parse().unwrap_or(0.0), gain: g.parse().unwrap_or(1.0), sets: Vec::new() })
            }
            ["set", pl, path, vals @ ..] if !vals.is_empty() => {
                let nums: Vec<f32> = vals.iter().filter_map(|x| x.parse().ok()).collect();
                if nums.len() == vals.len() {
                    if let Some(e) = v.iter_mut().find(|e| e.pl == *pl) {
                        e.sets.retain(|s| s.0 != *path);
                        e.sets.push((path.to_string(), nums));
                    }
                }
            }
            _ => {}
        }
    }
    v
}

/// a rotation about the grey axis by `deg` degrees (the usual hue-rotation matrix); negative results are clipped
pub fn rotate(c: [f32; 3], deg: f32) -> [f32; 3] {
    let (s, co) = deg.to_radians().sin_cos();
    let (a, b, d) = (co + (1.0 - co) / 3.0, (1.0 - co) / 3.0, s / 3f32.sqrt());
    let (r, g, bl) = (c[0], c[1], c[2]);
    [
        (a * r + (b - d) * g + (b + d) * bl).max(0.0),
        ((b + d) * r + a * g + (b - d) * bl).max(0.0),
        ((b - d) * r + (b + d) * g + a * bl).max(0.0),
    ]
}

/// black, grey and white are left alone by the turn
fn is_neutral(c: [f32; 3]) -> bool {
    let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    mx - mn < 1e-6
}

/// HSV hue (degrees) of a colour, None for a neutral one
pub fn hue_of(c: [f32; 3]) -> Option<f32> {
    if is_neutral(c) {
        return None;
    }
    let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let d = mx - mn;
    let h = if mx == c[0] { ((c[1] - c[2]) / d).rem_euclid(6.0) } else if mx == c[1] { (c[2] - c[0]) / d + 2.0 } else { (c[0] - c[1]) / d + 4.0 };
    Some(h * 60.0)
}

/// the rotation (degrees, -180..180) that brings `from`'s hue closest to `to`'s
pub fn shift_for(from: [f32; 3], to: [f32; 3]) -> f32 {
    let Some(t) = hue_of(to) else { return 0.0 };
    let mut best = (f32::MAX, 0.0);
    for i in -180..=180 {
        let Some(h) = hue_of(rotate(from, i as f32)) else { continue };
        let d = (h - t + 540.0).rem_euclid(360.0) - 180.0;
        if d.abs() < best.0 {
            best = (d.abs(), i as f32);
        }
    }
    best.1
}

fn rgba(v: &Value) -> [f32; 4] {
    ["R", "G", "B", "A"].map(|k| zen::num(&v[k]) as f32)
}

fn put_rgba(v: &mut Value, c: [f32; 4]) {
    for (k, x) in ["R", "G", "B", "A"].iter().zip(c) {
        v[*k] = zen::fl(x as f64);
    }
}

/// every colour (the inner LinearColor value) and OutlineGlow float of a table's rows, by field path
fn walk(props: &mut Value, path: &str, f: &mut dyn FnMut(&str, &mut Value, bool)) {
    let Some(list) = props.as_array_mut() else { return };
    let names: Vec<String> = list.iter().map(|p| p["Name"].as_str().unwrap_or("").to_string()).collect();
    for (i, p) in list.iter_mut().enumerate() {
        let name = &names[i];
        let label = if names.iter().filter(|n| *n == name).count() > 1 { format!("{name}[{}]", p["ArrayIndex"].as_i64().unwrap_or(0)) } else { name.clone() };
        let at = if path.is_empty() { label.clone() } else { format!("{path}.{label}") };
        if p["StructType"] == "LinearColor" {
            f(&at, &mut p["Value"][0]["Value"], true);
        } else if p["$type"].as_str().is_some_and(|t| t.contains("StructPropertyData")) {
            walk(&mut p["Value"], &at, f);
        } else if name == "OutlineGlow" {
            f(&at, p, false);
        }
    }
}

fn for_fields(j: &mut Value, f: &mut dyn FnMut(&str, &mut Value, bool)) {
    if let Some(rows) = j["Exports"][0]["Table"]["Data"].as_array_mut() {
        for r in rows {
            let n = r["Name"].as_str().unwrap_or("").to_string();
            walk(&mut r["Value"], &n, f);
        }
    }
}

/// one field of a table: its path and its values (four for a colour, one for a glow)
pub fn fields(j: &mut Value) -> Vec<(String, Vec<f32>)> {
    let mut v = Vec::new();
    for_fields(j, &mut |p, x, color| v.push((p.to_string(), if color { rgba(x).to_vec() } else { vec![zen::num(&x["Value"]) as f32] })));
    v
}

/// `fields` (as `fields` lists them) as `e` turns them, for showing before an export
pub fn preview(fields: &[(String, Vec<f32>)], e: &AuraEdit) -> Vec<(String, Vec<f32>)> {
    let mut out: Vec<(String, Vec<f32>)> = fields
        .iter()
        .map(|(p, v)| {
            if v.len() == 4 && !is_neutral([v[0], v[1], v[2]]) {
                let r = rotate([v[0], v[1], v[2]], e.hue);
                (p.clone(), vec![r[0] * e.gain, r[1] * e.gain, r[2] * e.gain, v[3]])
            } else {
                (p.clone(), v.clone())
            }
        })
        .collect();
    for (path, vals) in &e.sets {
        if let Some(f) = out.iter_mut().find(|f| f.0 == *path && f.1.len() == vals.len()) {
            f.1 = vals.clone();
        }
    }
    out
}

/// the template turned as `e` says; returns what changed (path, before, after). A `set` path the table lacks is an error.
pub fn apply(j: &mut Value, e: &AuraEdit) -> Result<Vec<(String, Vec<f32>, Vec<f32>)>> {
    let mut changes = Vec::new();
    for_fields(j, &mut |p, x, color| {
        if !color {
            return;
        }
        let c = rgba(x);
        let rgb = [c[0], c[1], c[2]];
        if is_neutral(rgb) {
            return;
        }
        let r = rotate(rgb, e.hue);
        let n = [r[0] * e.gain, r[1] * e.gain, r[2] * e.gain, c[3]];
        if n != c {
            put_rgba(x, n);
            changes.push((p.to_string(), c.to_vec(), n.to_vec()));
        }
    });
    for (path, vals) in &e.sets {
        let mut hit = false;
        for_fields(j, &mut |p, x, color| {
            if p != path {
                return;
            }
            hit = true;
            if color && vals.len() == 4 {
                let before = rgba(x).to_vec();
                put_rgba(x, [vals[0], vals[1], vals[2], vals[3]]);
                changes.retain(|c| c.0 != p);
                changes.push((p.to_string(), before, vals.clone()));
            } else if !color && vals.len() == 1 {
                let before = vec![zen::num(&x["Value"]) as f32];
                x["Value"] = zen::fl(vals[0] as f64);
                changes.push((p.to_string(), before, vals.clone()));
            } else {
                hit = false;
            }
        });
        if !hit {
            bail!("aura {}: no field {path} with {} value(s) in the table", e.pl, vals.len());
        }
    }
    Ok(changes)
}

/// the table renamed from `from`'s to `pl`'s (its two names, the export and the folder)
fn rename(j: &mut Value, from: &str, pl: &str) -> Result<()> {
    if from == pl {
        return Ok(());
    }
    let (old, new) = (format!("DT_AwakingAuraParam_{from}"), format!("DT_AwakingAuraParam_{pl}"));
    let mut n = 0;
    if let Some(nm) = j["NameMap"].as_array_mut() {
        for s in nm {
            if let Some(t) = s.as_str().filter(|t| t.contains(&old)) {
                *s = Value::String(t.replace(&old, &new));
                n += 1;
            }
        }
    }
    if n != 2 {
        bail!("aura {pl}: the template's name map holds {n} entries naming {old}, expected 2");
    }
    let o = j["Exports"][0]["ObjectName"].as_str().unwrap_or("");
    if o != old {
        bail!("aura {pl}: the template's first export is {o}, not {old}");
    }
    j["Exports"][0]["ObjectName"] = Value::String(new.clone());
    let f = j["FolderName"].as_str().unwrap_or("").replace(&old, &new);
    j["FolderName"] = Value::String(f);
    if j.to_string().contains(&old) {
        bail!("aura {pl}: {old} is still named in the table after renaming");
    }
    Ok(())
}

/// the packages these edits read (for the container's load order: after any mod carrying one) and write
pub fn packages(edits: &[AuraEdit]) -> Vec<String> {
    edits.iter().flat_map(|e| [package(&e.from), package(&e.pl)]).collect()
}

/// the table of `e` as the json `uatool fromjson` takes, and the changes made
pub fn build(z: &ZenTools, cache: &Path, cs: &[Container], work: &Path, e: &AuraEdit) -> Result<(Value, Vec<(String, Vec<f32>, Vec<f32>)>)> {
    let asset = zen::legacy(z, cache, cs, &package(&e.from)).with_context(|| format!("aura {}: the template table of {}", e.pl, e.from))?;
    let mut j = zen::tojson(z, &asset, &work.join(format!("aura.{}.template.json", e.from)))?;
    let changes = apply(&mut j, e)?;
    rename(&mut j, &e.from, &e.pl)?;
    Ok((j, changes))
}

fn show(v: &[f32]) -> String {
    v.iter().map(|x| format!("{x:.3}")).collect::<Vec<_>>().join(" ")
}

/// writes each table into the container's content folder
pub fn write(edits: &[AuraEdit], z: &ZenTools, cache: &Path, cs: &[Container], work: &Path, content: &Path, log: &dyn Fn(String)) -> Result<Vec<Written>> {
    let mut out = Vec::new();
    for e in edits {
        log(format!("aura {}", e.pl));
        let (j, changes) = build(z, cache, cs, work, e)?;
        let pkg = package(&e.pl);
        let (_, file) = zen::rel(&pkg)?;
        let dst = content.join(&file);
        std::fs::create_dir_all(dst.parent().unwrap())?;
        let json = work.join(format!("aura.{}.json", e.pl));
        std::fs::write(&json, serde_json::to_string(&j)?)?;
        zen::run(Command::new(&z.uatool).arg("fromjson").arg(&json).arg(&dst)).context("uatool fromjson")?;
        let report = format!(
            "aura {}: from {} turned {:+}° x{}, {} value(s) changed{}\n",
            e.pl,
            e.from,
            e.hue,
            e.gain,
            changes.len(),
            if e.sets.is_empty() { String::new() } else { format!(" ({} set by hand)", e.sets.len()) }
        );
        let mut report = report;
        for (p, a, b) in &changes {
            report.push_str(&format!("  {p}: {} -> {}\n", show(a), show(b)));
        }
        out.push(Written { pkg, bytes: Some((std::fs::read(&dst)?, std::fs::read(dst.with_extension("uexp"))?)), report });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn lc(name: &str, c: [f64; 4]) -> Value {
        json!({"$type": "S, UAssetAPI", "StructType": "LinearColor", "Name": name, "ArrayIndex": 0,
               "Value": [{"$type": "LinearColorPropertyData", "Name": name, "Value": {"R": c[0], "G": c[1], "B": c[2], "A": c[3]}}]})
    }
    fn bloom(i: i64, glow: f64, o: [f64; 4]) -> Value {
        json!({"$type": "UAssetAPI.PropertyTypes.Structs.StructPropertyData, UAssetAPI", "StructType": "Cfg", "Name": "OutlineBloomParam", "ArrayIndex": i,
               "Value": [{"$type": "FloatPropertyData", "Name": "OutlineGlow", "Value": glow}, lc("OutlineColor", o), lc("MidlineColor", [0.0, 0.0, 0.0, 0.0])]})
    }
    fn table(pl: &str) -> Value {
        let n = format!("DT_AwakingAuraParam_{pl}");
        json!({"NameMap": [format!("/Game/DB/InGame/AwakingAuraParam/{n}"), n, "Other"], "FolderName": format!("/Game/DB/InGame/AwakingAuraParam/{n}"),
               "Exports": [{"ObjectName": n, "Table": {"Data": [
                   {"Name": "Type_1", "Value": [lc("AuraColor", [1.3, 0.0, 0.1, 1.0]), bloom(0, 7.0, [2.0, 0.1, 0.25, 1.0]), bloom(1, 7.0, [1.0, 1.0, 1.0, 1.0])]}]}}]})
    }

    #[test]
    fn turn_keeps_neutrals_and_scales() {
        let w = rotate([1.0, 1.0, 1.0], 120.0);
        assert!(w.iter().all(|x| (x - 1.0).abs() < 1e-6));
        // 120 degrees takes red to green and keeps the sum
        let g = rotate([1.0, 0.0, 0.0], 120.0);
        assert!(g[1] > 0.99 && g[0] < 1e-5 && g[2] < 1e-5, "{g:?}");
        let s = shift_for([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        assert!(hue_of(rotate([1.0, 0.0, 0.0], s)).unwrap().round() == 240.0, "{s}");
    }

    #[test]
    fn table_turned_renamed_and_set() {
        let mut j = table("Pl20");
        let mut e = AuraEdit::new("Pl160", "Pl20");
        e.hue = 120.0;
        e.gain = 2.0;
        e.sets.push(("Type_1.OutlineBloomParam[1].OutlineGlow".into(), vec![3.0]));
        e.sets.push(("Type_1.OutlineBloomParam[1].OutlineColor".into(), vec![0.5, 0.25, 0.0, 1.0]));
        let ch = apply(&mut j, &e).unwrap();
        rename(&mut j, "Pl20", "Pl160").unwrap();
        let f: std::collections::BTreeMap<String, Vec<f32>> = fields(&mut j).into_iter().collect();
        // red (1.3, 0, 0.1) turned to green and doubled; the black Midline and the white Outline[1] (set by hand) differ
        assert!(f["Type_1.AuraColor"][1] > 2.0 && f["Type_1.AuraColor"][0] < 0.5, "{:?}", f["Type_1.AuraColor"]);
        assert_eq!(f["Type_1.OutlineBloomParam[0].MidlineColor"], vec![0.0; 4]);
        assert_eq!(f["Type_1.OutlineBloomParam[1].OutlineGlow"], vec![3.0]);
        assert_eq!(f["Type_1.OutlineBloomParam[1].OutlineColor"], vec![0.5, 0.25, 0.0, 1.0]);
        assert_eq!(f["Type_1.OutlineBloomParam[0].OutlineGlow"], vec![7.0]);
        assert!(ch.iter().any(|c| c.0 == "Type_1.AuraColor"));
        assert_eq!(j["Exports"][0]["ObjectName"], "DT_AwakingAuraParam_Pl160");
        assert!(j["NameMap"][1] == "DT_AwakingAuraParam_Pl160" && !j.to_string().contains("Pl20"));
        let mut bad = AuraEdit::new("Pl160", "Pl20");
        bad.sets.push(("Type_9.AuraColor".into(), vec![1.0, 1.0, 1.0, 1.0]));
        assert!(apply(&mut table("Pl20"), &bad).is_err());
    }

    #[test]
    fn text_round_trips() {
        let mut e = AuraEdit::new("Pl160", "Pl20");
        e.hue = -45.5;
        e.gain = 1.25;
        e.sets.push(("Type_2.AuraColor".into(), vec![1.0, 0.5, 0.0, 1.0]));
        e.sets.push(("Type_1.OutlineBloomParam[0].OutlineGlow".into(), vec![9.0]));
        assert_eq!(parse_all(&text(&[e.clone()])), vec![e]);
    }
}
