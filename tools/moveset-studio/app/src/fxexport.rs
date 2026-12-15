//! Effect edits into the cooked packages (see fxedit.rs for the edits, DESIGN 9h for why it works this way).
//!
//! A Niagara system is never re-saved through UAssetAPI: the save drops its scripts' native data and the game then
//! silently never spawns the effect. So the system's own cooked bytes (`retoc to-legacy`) are patched in place and
//! nothing changes size:
//! - tagged properties (colour curve `ShaderLUT`s, mesh renderer `Scale`): UAssetAPI saves the system twice, as read
//!   and with the edit; per export, each run of bytes that differs between the two is put into the original export
//!   where the same 32 bytes before it plus the old bytes occur (the k-th occurrence for the k-th; a re-save can shift
//!   offsets but not those bytes). As AltAFO/tools/fx_swing.py bincopy() does.
//! - script literals (native VM data): the script's literal table, as fmcli reads it, is found in the script export's
//!   original bytes and the float is written there.
//! Material instances have no native data and go through UAssetAPI like montages.

use crate::fxedit::{self, FxCopy, FxEdit, Target};
use crate::import::Fmcli;
use crate::modpaks::Container;
use crate::zen::{self, ZenTools};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;

/// a package this writes, and what the container must read back as
pub struct Written {
    pub pkg: String,
    /// the bytes written (uasset, uexp); a system's must come back from the container unchanged
    pub bytes: Option<(Vec<u8>, Vec<u8>)>,
    pub report: String,
}

/// UAssetAPI export id: outer names below the package's top-level export, then the name (as fxedit::export_name)
fn ua_ids(j: &Value) -> Vec<String> {
    let x = j["Exports"].as_array().cloned().unwrap_or_default();
    (0..x.len())
        .map(|i| {
            let mut parts = vec![x[i]["ObjectName"].as_str().unwrap_or("").to_string()];
            let mut o = x[i]["OuterIndex"].as_i64().unwrap_or(0);
            while o > 0 {
                let e = &x[o as usize - 1];
                if e["OuterIndex"].as_i64().unwrap_or(0) == 0 {
                    break; // the system asset itself
                }
                parts.push(e["ObjectName"].as_str().unwrap_or("").to_string());
                o = e["OuterIndex"].as_i64().unwrap_or(0);
            }
            parts.reverse();
            parts.join(".")
        })
        .collect()
}

/// (offset in the uexp, size) of every export
fn ranges(j: &Value, uasset_len: usize) -> Vec<(usize, usize)> {
    j["Exports"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| ((e["SerialOffset"].as_i64().unwrap_or(0) as usize).saturating_sub(uasset_len), e["SerialSize"].as_i64().unwrap_or(0) as usize))
        .collect()
}

fn find_all(hay: &[u8], pat: &[u8]) -> Vec<usize> {
    if pat.is_empty() || hay.len() < pat.len() {
        return Vec::new();
    }
    (0..=hay.len() - pat.len()).filter(|&i| &hay[i..i + pat.len()] == pat).collect()
}

fn fromjson(z: &ZenTools, j: &Value, json: &Path, out: &Path) -> Result<()> {
    std::fs::write(json, serde_json::to_string(j)?)?;
    zen::run(Command::new(&z.uatool).arg("fromjson").arg(json).arg(out)).context("uatool fromjson")?;
    Ok(())
}

fn uexp(p: &Path) -> PathBuf {
    p.with_extension("uexp")
}

/// tagged-property edits in the UAssetAPI json of a system; returns how many values changed
fn edit_json(j: &mut Value, ids: &[String], sys: &crate::niagara::System, edits: &[&FxEdit]) -> Result<usize> {
    let mut n = 0;
    for e in edits {
        match &e.target {
            Target::Mesh { emitter, renderer, entry } => {
                let r = sys
                    .emitters
                    .iter()
                    .find(|x| &x.name == emitter)
                    .and_then(|x| x.renderers.get(*renderer))
                    .with_context(|| format!("no renderer {renderer} on {emitter}"))?;
                let id = fxedit::export_name(sys, r.export);
                let k = ids.iter().position(|x| *x == id).with_context(|| format!("renderer export {id} not in the package"))?;
                let data = &mut j["Exports"][k]["Data"];
                let meshes = zen::prop_mut(data, "Meshes").with_context(|| format!("{id}: no Meshes"))?;
                let m = meshes["Value"].get_mut(*entry).with_context(|| format!("{id}: no mesh entry {entry}"))?;
                // an entry without a Scale tag has the default (1,1,1) and no bytes to patch
                let sc = zen::prop_mut(&mut m["Value"], "Scale").with_context(|| format!("{id} mesh {entry}: Scale is the default (not in the cooked data), can't be patched in place"))?;
                let v = &mut sc["Value"][0]["Value"];
                for (c, x) in ["X", "Y", "Z"].iter().zip(&e.value) {
                    v[*c] = zen::fl(*x as f64);
                }
                n += 1;
            }
            Target::Color { curve } => {
                let k = ids.iter().position(|x| x == curve).with_context(|| format!("colour curve {curve} not in the package"))?;
                let data = &mut j["Exports"][k]["Data"];
                let lut = zen::prop_mut(data, "ShaderLUT").with_context(|| format!("{curve}: no ShaderLUT"))?;
                let vals = lut["Value"].as_array_mut().context("ShaderLUT")?;
                for px in vals.chunks_mut(4) {
                    if px.len() < 3 {
                        continue;
                    }
                    let rgb = [0, 1, 2].map(|i| zen::num(&px[i]["Value"]) as f32);
                    let c = fxedit::recolor(rgb, &e.value);
                    for i in 0..3 {
                        px[i]["Value"] = zen::fl(c[i] as f64);
                    }
                }
                n += 1;
            }
            _ => {}
        }
    }
    Ok(n)
}

/// put the bytes `plain` -> `edited` changed (per export) into `orig`, anchored on what precedes them
fn transplant(orig: &mut [u8], orig_r: &[(usize, usize)], plain: &[u8], plain_r: &[(usize, usize)], edited: &[u8], edited_r: &[(usize, usize)], ids: &[String]) -> Result<usize> {
    let mut n = 0;
    for k in 0..orig_r.len().min(plain_r.len()).min(edited_r.len()) {
        let (po, ps) = plain_r[k];
        let (eo, es) = edited_r[k];
        if ps != es {
            bail!("{}: the edit changed the export's size ({ps} -> {es})", ids[k]);
        }
        let (Some(p), Some(e)) = (plain.get(po..po + ps), edited.get(eo..eo + es)) else { continue };
        if p == e {
            continue;
        }
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for d in 0..ps {
            if p[d] != e[d] {
                match runs.last_mut() {
                    Some(r) if d - r.1 <= 8 => r.1 = d + 1,
                    _ => runs.push((d, d + 1)),
                }
            }
        }
        let (oo, os) = orig_r[k];
        for (r0, r1) in runs {
            let a = r0.saturating_sub(32);
            let pat = &p[a..r1];
            let occ_p = find_all(p, pat);
            let occ_x = find_all(&orig[oo..oo + os], pat);
            let which = occ_p.iter().position(|&i| i == a).context("anchor")?;
            if occ_p.len() != occ_x.len() {
                bail!("{}: the edited bytes at {r0} can't be placed in the cooked export ({} matches there, {} in the re-save)", ids[k], occ_x.len(), occ_p.len());
            }
            let at = oo + occ_x[which] + (r0 - a);
            orig[at..at + (r1 - r0)].copy_from_slice(&e[r0..r1]);
            n += r1 - r0;
        }
    }
    Ok(n)
}

/// an FString as a cooked header stores it (length with the NUL, bytes, NUL): matches a whole name, not a prefix
fn fstring(s: &str) -> Vec<u8> {
    let mut v = ((s.len() + 1) as i32).to_le_bytes().to_vec();
    v.extend_from_slice(s.as_bytes());
    v.push(0);
    v
}

/// same-length renames in a cooked header (package name, name map: cooked name entries carry zero hashes, so the
/// bytes are the whole edit)
fn rename(ua: &mut [u8], pairs: &[(String, String)]) -> Result<Vec<usize>> {
    let mut hits = Vec::new();
    for (a, b) in pairs {
        if a.len() != b.len() {
            bail!("{b}: a copy's path must be as long as {a} ({} vs {} characters)", b.len(), a.len());
        }
        let (fa, fb) = (fstring(a), fstring(b));
        let at = find_all(ua, &fa);
        if at.is_empty() {
            bail!("{a} is not in the package header");
        }
        for i in &at {
            ua[*i..*i + fa.len()].copy_from_slice(&fb);
        }
        hits.push(at.len());
    }
    Ok(hits)
}

/// one system's edits into its cooked bytes, written under `content` at `path`; `from` is the package it is a copy
/// of (or `path`), `mis` the material instances it should play from their copies (source, copy)
#[allow(clippy::too_many_arguments)]
fn system(fm: &Fmcli, z: &ZenTools, cache: &Path, cs: &[Container], work: &Path, content: &Path, path: &str, from: &str, mis: &[(String, String)], edits: &[&FxEdit], log: &dyn Fn(String)) -> Result<Written> {
    let short = crate::import::slug(path);
    log(format!("effect {short}{}", if from == path { String::new() } else { " (copy)".into() }));
    let sys = crate::niagara::load_system(&crate::import::effect_json(fm, from)?, from)?;
    let base = zen::legacy(z, cache, cs, from)?;
    let mut ua = std::fs::read(&base)?;
    let mut x = std::fs::read(uexp(&base))?;
    let x0 = x.clone();
    let j = zen::tojson(z, &base, &work.join(format!("{short}.json")))?;
    let ids = ua_ids(&j);
    let orig_r = ranges(&j, ua.len());
    let mut report = String::new();
    // tagged properties: diff two UAssetAPI saves
    let mut je = j.clone();
    let tagged = edit_json(&mut je, &ids, &sys, edits)?;
    if tagged > 0 {
        let (pp, ep) = (work.join(format!("{short}.plain.uasset")), work.join(format!("{short}.edited.uasset")));
        fromjson(z, &j, &work.join(format!("{short}.plain.json")), &pp)?;
        fromjson(z, &je, &work.join(format!("{short}.edited.save.json")), &ep)?;
        let (pj, ej) = (zen::tojson(z, &pp, &work.join(format!("{short}.plain.read.json")))?, zen::tojson(z, &ep, &work.join(format!("{short}.edited.read.json")))?);
        let (pb, eb) = (std::fs::read(uexp(&pp))?, std::fs::read(uexp(&ep))?);
        let (pl, el) = (std::fs::metadata(&pp)?.len() as usize, std::fs::metadata(&ep)?.len() as usize);
        let n = transplant(&mut x, &orig_r, &pb, &ranges(&pj, pl), &eb, &ranges(&ej, el), &ids)?;
        report += &format!("{short}: {tagged} property edits, {n} bytes\n");
    }
    // script literals: the literal table's bytes in the script export
    let mut lits = 0;
    for e in edits {
        let Target::Literal { script, index } = &e.target else { continue };
        let s = fxedit::scripts(&sys).into_iter().find(|s| &fxedit::script_id(&sys, s) == script).with_context(|| format!("no script {script}"))?;
        let k = ids.iter().position(|i| i == script).with_context(|| format!("script export {script} not in the package"))?;
        let (oo, os) = orig_r[k];
        let occ = find_all(&x0[oo..oo + os], &s.literals);
        if occ.is_empty() || s.literals.len() < 8 {
            bail!("{script}: its literal table isn't in the cooked export as one block");
        }
        let v = e.value.first().copied().context("literal value")?;
        for o in &occ {
            let at = oo + o + index * 4;
            x[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        lits += 1;
        report += &format!("{short}: {script} literal #{index} = {v} ({} cop{})\n", occ.len(), if occ.len() == 1 { "y" } else { "ies" });
    }
    if from != path {
        let mut pairs = vec![(from.to_string(), path.to_string())];
        pairs.extend(mis.iter().cloned());
        let hits = rename(&mut ua, &pairs)?;
        report += &format!("{short}: copy of {from} at {path}\n");
        for ((a, b), n) in pairs.iter().zip(hits).skip(1) {
            report += &format!("{short}: plays {b} instead of {a} ({n} names)\n");
        }
    }
    let changed = x.iter().zip(&x0).filter(|(a, b)| a != b).count();
    if x.len() != x0.len() {
        bail!("{short}: size changed");
    }
    report += &format!("{short}: {} edits, {changed} bytes differ from the base, size unchanged ({lits} literals)\n", edits.len());
    let dst = content.join(zen::rel(path)?.1);
    std::fs::create_dir_all(dst.parent().unwrap())?;
    std::fs::write(&dst, &ua)?;
    std::fs::write(uexp(&dst), &x)?;
    Ok(Written { pkg: path.to_string(), bytes: Some((ua, x)), report })
}

/// a material instance's parameter edits (a plain asset: UAssetAPI save)
#[allow(clippy::too_many_arguments)]
fn material_instance(z: &ZenTools, cache: &Path, cs: &[Container], work: &Path, content: &Path, mi: &str, to: &str, edits: &[&FxEdit], log: &dyn Fn(String)) -> Result<Written> {
    let short = crate::import::slug(mi);
    log(format!("material instance {short}{}", if to == mi { "" } else { " (copy)" }));
    let mut j = zen::tojson(z, &zen::legacy(z, cache, cs, mi)?, &work.join(format!("{short}.{:x}.json", to.len() * 131 + to.bytes().map(|b| b as usize).sum::<usize>())))?;
    let k = j["Exports"]
        .as_array()
        .and_then(|a| a.iter().position(|e| e["$type"].as_str().is_some_and(|t| t.contains("NormalExport")) && e["OuterIndex"].as_i64() == Some(0)))
        .context("no material instance export")?;
    let mut report = String::new();
    for e in edits {
        let Target::Mi { param, .. } = &e.target else { continue };
        let list = if e.value.len() == 4 { "VectorParameterValues" } else { "ScalarParameterValues" };
        let data = &mut j["Exports"][k]["Data"];
        let arr = zen::prop_mut(data, list).with_context(|| format!("{short}: no {list} (the parameter is inherited from the parent; adding it isn't supported yet)"))?;
        let entry = arr["Value"]
            .as_array_mut()
            .and_then(|a| {
                a.iter_mut().find(|v| {
                    zen::prop(&v["Value"], "ParameterInfo").and_then(|pi| zen::prop(&pi["Value"], "Name")).and_then(|n| n["Value"].as_str()) == Some(param.as_str())
                })
            })
            .with_context(|| format!("{short}: {param} is inherited from the parent (adding it to the instance isn't supported yet)"))?;
        let pv = zen::prop_mut(&mut entry["Value"], "ParameterValue").context("ParameterValue")?;
        if e.value.len() == 4 {
            let c = &mut pv["Value"][0]["Value"];
            for (ch, v) in ["R", "G", "B", "A"].iter().zip(&e.value) {
                c[*ch] = zen::fl(*v as f64);
            }
        } else {
            pv["Value"] = zen::fl(e.value[0] as f64);
        }
        report += &format!("{short}: {param} = {:?}\n", e.value);
    }
    if to != mi {
        j["FolderName"] = Value::String(to.to_string());
        zen::add_name(&mut j, to);
        report += &format!("{short}: copy at {to}\n");
    }
    zen::write_asset(z, work, content, to, j)?;
    Ok(Written { pkg: to.to_string(), bytes: None, report })
}

/// every effect edit and copy of the project into `content` (for the container); `cs`: the installed mods'
/// containers (a system or instance a mod carries is patched from the mod's copy).
/// A copy's material instance edits go into a copy of the instance that only the copy plays; other systems' go into
/// the instance itself (every effect that uses it changes).
pub fn write(fx: &[FxEdit], copies: &[FxCopy], fm: &Fmcli, z: &ZenTools, cache: &Path, cs: &[Container], work: &Path, content: &Path, log: &dyn Fn(String)) -> Result<Vec<Written>> {
    let mut by_sys: BTreeMap<&str, Vec<&FxEdit>> = BTreeMap::new();
    // instance path as written -> (source instance, edits)
    let mut by_mi: BTreeMap<String, (String, Vec<&FxEdit>)> = BTreeMap::new();
    // copy -> its instances' copies
    let mut mi_of: BTreeMap<&str, Vec<(String, String)>> = BTreeMap::new();
    for c in copies {
        by_sys.entry(c.path.as_str()).or_default();
    }
    for e in fx {
        match &e.target {
            Target::Mi { mi, .. } => {
                let copy = copies.iter().any(|c| c.path == e.system);
                let to = if copy { fxedit::mi_copy(&e.system, mi).with_context(|| format!("no copy path for {mi}"))? } else { mi.clone() };
                if copy {
                    let v = mi_of.entry(e.system.as_str()).or_default();
                    if !v.iter().any(|x| x.1 == to) {
                        v.push((mi.clone(), to.clone()));
                    }
                    by_sys.entry(e.system.as_str()).or_default();
                }
                let slot = by_mi.entry(to).or_insert_with(|| (mi.clone(), Vec::new()));
                slot.1.push(e);
            }
            _ => by_sys.entry(e.system.as_str()).or_default().push(e),
        }
    }
    let mut out = Vec::new();
    for (path, edits) in by_sys {
        let from = fxedit::source(copies, path);
        let mis = mi_of.get(path).cloned().unwrap_or_default();
        out.push(system(fm, z, cache, cs, work, content, path, from, &mis, &edits, log)?);
    }
    for (to, (mi, edits)) in &by_mi {
        out.push(material_instance(z, cache, cs, work, content, mi, to, edits, log)?);
    }
    Ok(out)
}

/// after the container is read back: every system's bytes as written
pub fn check(written: &[Written], back: &Path) -> Result<String> {
    let mut r = String::new();
    let mut seen: HashMap<&str, ()> = HashMap::new();
    for w in written {
        seen.insert(&w.pkg, ());
        let f = back.join(zen::rel(&w.pkg)?.1);
        if !f.is_file() {
            bail!("{} is missing from the container", w.pkg);
        }
        if let Some((_, x)) = &w.bytes {
            let bx = std::fs::read(uexp(&f))?;
            if &bx != x {
                let first = bx.iter().zip(x).position(|(a, b)| a != b);
                bail!("{}: the container's export data differs from what was written ({} vs {} bytes, first difference at {first:?})", w.pkg, bx.len(), x.len());
            }
        }
        r += &format!("{}: read back {}\n", crate::import::slug(&w.pkg), if w.bytes.is_some() { "byte for byte" } else { "present" });
    }
    Ok(r)
}
