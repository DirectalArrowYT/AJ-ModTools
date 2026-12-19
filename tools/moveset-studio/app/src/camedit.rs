//! Editing a camera asset's numbers (a /Game/Sequencer/... LevelSequence such as `Pl01_pu000_cam`), in place.
//!
//! UAssetAPI cannot write a LevelSequence back (its MovieScene export holds object-locator data it fails on), so the
//! cooked bytes are patched where they are, like the effect systems. Nothing changes size. Two things are editable:
//! - a float track's keys (focal length, focus distance, aperture, post-process floats): a float channel stores its keys
//!   as 28-byte records `value, arrive tangent, leave tangent, arrive weight, leave weight, modes`; `scale x` multiplies
//!   every key's value and tangents (the curve keeps its shape), `key i v` sets one key's value;
//! - the camera component's `FieldOfView` (a tagged float, found by its value in the component's bytes).
//! Not editable here: key times, adding or removing keys, and the filmback (a class default the asset doesn't save).
//!
//! cam.txt, one line per edit: `cam <game path of the asset> <track property path | FieldOfView> scale <x> | key <i> <v> | set <v>`

use crate::fxexport::Written;
use crate::modpaks::Container;
use crate::zen::{self, ZenTools};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Scale(f32),
    Key(usize, f32),
    /// FieldOfView only
    Set(f32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct CamEdit {
    pub asset: String,
    /// a float track's property path (`CurrentFocalLength`) or `FieldOfView`
    pub prop: String,
    pub op: Op,
}

pub fn text(v: &[CamEdit]) -> String {
    let mut s = String::from("# camera asset edits: cam <asset> <track property | FieldOfView> scale <x> | key <i> <v> | set <v>\n");
    for e in v {
        let op = match e.op {
            Op::Scale(x) => format!("scale {x}"),
            Op::Key(i, x) => format!("key {i} {x}"),
            Op::Set(x) => format!("set {x}"),
        };
        s.push_str(&format!("cam {} {} {op}\n", e.asset, e.prop));
    }
    s
}

pub fn parse_all(t: &str) -> Vec<CamEdit> {
    t.lines()
        .filter_map(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            let op = match w.get(3..)? {
                ["scale", x] => Op::Scale(x.parse().ok()?),
                ["key", i, x] => Op::Key(i.parse().ok()?, x.parse().ok()?),
                ["set", x] => Op::Set(x.parse().ok()?),
                _ => return None,
            };
            if w[0] != "cam" {
                return None;
            }
            Some(CamEdit { asset: w.get(1)?.to_string(), prop: w.get(2)?.to_string(), op })
        })
        .collect()
}

const REC: usize = 28;

fn f32at(b: &[u8], p: usize) -> f32 {
    f32::from_le_bytes(b[p..p + 4].try_into().unwrap())
}

fn put(b: &mut [u8], p: usize, x: f32) {
    b[p..p + 4].copy_from_slice(&x.to_le_bytes());
}

/// (offset in the uexp, size) of export `i`
fn range(j: &Value, i: usize, uasset_len: usize) -> Option<(usize, usize)> {
    let e = &j["Exports"][i];
    Some((e["SerialOffset"].as_i64()? as usize - uasset_len, e["SerialSize"].as_i64()? as usize))
}

/// the export index of the float section (MovieSceneFloatSection) of the track whose property path is `prop`, and its key values
fn track_section(j: &Value, prop: &str) -> Result<(usize, Vec<f32>)> {
    let ex = j["Exports"].as_array().context("no exports")?;
    let track = ex
        .iter()
        .position(|e| e["ObjectName"].as_str().is_some_and(|n| n.starts_with("MovieSceneFloatTrack")) && prop_path(e).as_deref() == Some(prop))
        .with_context(|| format!("no float track {prop}"))?;
    let tname = ex[track]["ObjectName"].as_str().unwrap_or("");
    let sec = ex
        .iter()
        .position(|e| e["ObjectName"].as_str().is_some_and(|n| n.starts_with("MovieSceneFloatSection")) && outer_is(j, e, tname))
        .with_context(|| format!("{prop}: no float section"))?;
    let vals = values_of(&ex[sec]).with_context(|| format!("{prop}: the section has no float channel"))?;
    Ok((sec, vals))
}

fn prop_path(e: &Value) -> Option<String> {
    let b = zen::prop(&e["Data"], "PropertyBinding")?;
    let v = &b["Value"];
    let f = |n: &str| zen::prop(v, n).and_then(|p| p["Value"].as_str().map(String::from));
    f("PropertyPath").or_else(|| f("PropertyName"))
}

/// the section's outer is the export named `tname` (OuterIndex is 1-based)
fn outer_is(j: &Value, e: &Value, tname: &str) -> bool {
    let o = e["OuterIndex"].as_i64().unwrap_or(0);
    o > 0 && j["Exports"][(o - 1) as usize]["ObjectName"].as_str() == Some(tname)
}

fn values_of(sec: &Value) -> Option<Vec<f32>> {
    let ch = zen::prop(&sec["Data"], "FloatCurve")?;
    let v = &ch["Value"][0]["Value"]["Values"];
    Some(v.as_array()?.iter().map(|k| zen::num(&k["Value"]) as f32).collect())
}

/// patch the uexp for one edit; returns a line for the report
/// `orig` is the uexp before any edit (the keys are found by their original values); `uexp` gets the edits
pub fn patch(j: &Value, uasset_len: usize, orig: &[u8], uexp: &mut [u8], e: &CamEdit) -> Result<String> {
    if e.prop == "FieldOfView" {
        let Op::Set(x) = e.op else { bail!("FieldOfView takes `set <degrees>`") };
        let comp = j["Exports"].as_array().context("exports")?.iter().position(|c| c["ObjectName"] == "CameraComponent").context("no CameraComponent")?;
        let cur = zen::prop(&j["Exports"][comp]["Data"], "FieldOfView").map(|p| zen::num(&p["Value"]) as f32).context("FieldOfView is not saved (the class default): nothing to patch in place")?;
        let (off, size) = range(j, comp, uasset_len).context("component range")?;
        let o = &orig[off..off + size];
        let seg = &mut uexp[off..off + size];
        let hits: Vec<usize> = (0..o.len().saturating_sub(3)).filter(|&p| o[p..p + 4] == cur.to_le_bytes()).collect();
        if hits.len() != 1 {
            bail!("FieldOfView {cur}: found {} times in the component's bytes, expected once", hits.len());
        }
        put(seg, hits[0], x);
        return Ok(format!("FieldOfView {cur} -> {x}"));
    }
    let (sec, vals) = track_section(j, &e.prop)?;
    if vals.is_empty() {
        bail!("{}: the track has no keys (it holds a constant); nothing to scale", e.prop);
    }
    let (off, size) = range(j, sec, uasset_len).context("section range")?;
    let o = &orig[off..off + size];
    let seg = &mut uexp[off..off + size];
    // the channel's value records: the first value's bytes, then every 28 bytes
    let p0 = (0..o.len().saturating_sub(3)).find(|&p| o[p..p + 4] == vals[0].to_le_bytes() && vals.iter().enumerate().all(|(i, v)| p + i * REC + 4 <= o.len() && o[p + i * REC..p + i * REC + 4] == v.to_le_bytes())).with_context(|| format!("{}: could not find the key records in the cooked bytes", e.prop))?;
    match e.op {
        Op::Scale(x) => {
            for i in 0..vals.len() {
                let b = p0 + i * REC;
                // value, arrive tangent, leave tangent (the weights are unitless)
                for d in [0, 4, 8] {
                    let v = f32at(seg, b + d);
                    put(seg, b + d, v * x);
                }
            }
            let (a, b) = (lo(&vals) * x, hi(&vals) * x);
            Ok(format!("{} x{x}: {} key(s), values {:.3}..{:.3} -> {:.3}..{:.3}", e.prop, vals.len(), lo(&vals), hi(&vals), a.min(b), a.max(b)))
        }
        Op::Key(i, x) => {
            if i >= vals.len() {
                bail!("{}: key {i} of {}", e.prop, vals.len());
            }
            put(seg, p0 + i * REC, x);
            Ok(format!("{} key {i}: {} -> {x}", e.prop, vals[i]))
        }
        Op::Set(_) => bail!("{}: `set` is for FieldOfView; use scale or key", e.prop),
    }
}

fn lo(v: &[f32]) -> f32 {
    v.iter().copied().fold(f32::MAX, f32::min)
}
fn hi(v: &[f32]) -> f32 {
    v.iter().copied().fold(f32::MIN, f32::max)
}

pub fn packages(edits: &[CamEdit]) -> Vec<String> {
    edits.iter().map(|e| e.asset.clone()).collect()
}

/// each edited asset into the container's content folder, patched (the uasset as it is, the uexp with the edits)
pub fn write(edits: &[CamEdit], z: &ZenTools, cache: &Path, cs: &[Container], work: &Path, content: &Path, log: &dyn Fn(String)) -> Result<Vec<Written>> {
    let mut assets: Vec<&str> = edits.iter().map(|e| e.asset.as_str()).collect();
    assets.dedup();
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for a in assets.into_iter().filter(|a| seen.insert(a.to_string())) {
        log(format!("camera {a}"));
        let legacy = zen::legacy(z, cache, cs, a).with_context(|| format!("camera asset {a}"))?;
        let j = zen::tojson(z, &legacy, &work.join(format!("cam.{}.json", crate::import::slug(a))))?;
        let ua = std::fs::read(&legacy)?;
        let orig = std::fs::read(legacy.with_extension("uexp"))?;
        let mut ux = orig.clone();
        let mut report = String::new();
        for e in edits.iter().filter(|e| e.asset == a) {
            report.push_str(&format!("camera {}: {}\n", crate::import::slug(a), patch(&j, ua.len(), &orig, &mut ux, e)?));
        }
        let (_, file) = zen::rel(a)?;
        let dst = content.join(&file);
        std::fs::create_dir_all(dst.parent().unwrap())?;
        std::fs::write(&dst, &ua)?;
        std::fs::write(dst.with_extension("uexp"), &ux)?;
        out.push(Written { pkg: a.to_string(), bytes: Some((ua, ux)), report });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn key(v: f32, a: f32, l: f32) -> Vec<u8> {
        let mut b = Vec::new();
        for x in [v, a, l, 0.0, 0.5] {
            b.extend(x.to_le_bytes());
        }
        b.extend([3, 0, 0, 0, 2, 1, 0, 0]);
        assert_eq!(b.len(), REC);
        b
    }

    /// a synthetic uasset of 10 bytes and a uexp holding a camera component and a float section
    fn asset() -> (Value, Vec<u8>) {
        let mut ux = vec![9u8; 6];
        let comp = ux.len();
        ux.extend(37.5f32.to_le_bytes());
        ux.extend([7u8; 4]);
        let sec = ux.len();
        ux.extend([1u8; 5]);
        for (v, a, l) in [(40.0, 1.0, -1.0), (30.0, 2.0, 0.0), (20.0, 0.0, 0.5)] {
            ux.extend(key(v, a, l));
        }
        ux.extend([2u8; 3]);
        let j = json!({"Exports": [
            {"ObjectName": "CameraComponent", "SerialOffset": 10 + comp, "SerialSize": 8, "Data": [{"Name": "FieldOfView", "Value": 37.5}]},
            {"ObjectName": "MovieSceneFloatTrack_5", "SerialOffset": 10, "SerialSize": 1, "Data": [{"Name": "PropertyBinding", "Value": [{"Name": "PropertyPath", "Value": "CurrentFocalLength"}]}]},
            {"ObjectName": "MovieSceneFloatSection_3", "OuterIndex": 2, "SerialOffset": 10 + sec, "SerialSize": 5 + 3 * REC + 3, "Data": [{"Name": "FloatCurve", "Value": [{"Value": {"Values": [{"Value": 40.0}, {"Value": 30.0}, {"Value": 20.0}]}}]}]}
        ]});
        (j, ux)
    }

    #[test]
    fn scales_keys_and_tangents_and_sets_one_key() {
        let (j, mut ux) = asset();
        let orig = ux.clone();
        let n = ux.len();
        let e = CamEdit { asset: "/Game/Sequencer/Player/Pl99/Pl99_cam".into(), prop: "CurrentFocalLength".into(), op: Op::Scale(0.5) };
        patch(&j, 10, &orig, &mut ux, &e).unwrap();
        assert_eq!(ux.len(), n);
        let k0 = 6 + 4 + 4 + 5;
        assert_eq!((f32at(&ux, k0), f32at(&ux, k0 + 4), f32at(&ux, k0 + 8), f32at(&ux, k0 + 12)), (20.0, 0.5, -0.5, 0.0));
        assert_eq!(f32at(&ux, k0 + REC * 2), 10.0);
        // the modes and weights are untouched
        assert_eq!(&ux[k0 + 20..k0 + 24], &[3, 0, 0, 0]);
        let e = CamEdit { op: Op::Key(1, 12.5), ..e };
        patch(&j, 10, &orig, &mut ux, &e).unwrap();
        assert_eq!(f32at(&ux, k0 + REC), 12.5);
        assert!(patch(&j, 10, &orig, &mut ux, &CamEdit { op: Op::Key(3, 1.0), ..e.clone() }).is_err());
        assert!(patch(&j, 10, &orig, &mut ux, &CamEdit { prop: "Nope".into(), ..e }).is_err());
    }

    #[test]
    fn field_of_view_and_text() {
        let (j, mut ux) = asset();
        let orig = ux.clone();
        let e = CamEdit { asset: "/Game/Sequencer/Player/Pl99/Pl99_cam".into(), prop: "FieldOfView".into(), op: Op::Set(50.0) };
        patch(&j, 10, &orig, &mut ux, &e).unwrap();
        assert_eq!(f32at(&ux, 6), 50.0);
        let v = vec![e, CamEdit { asset: "/Game/S/x".into(), prop: "CurrentFocalLength".into(), op: Op::Scale(1.5) }, CamEdit { asset: "/Game/S/x".into(), prop: "A.B".into(), op: Op::Key(2, 0.25) }];
        assert_eq!(parse_all(&text(&v)), v);
    }
}
