//! Montage edits without a cook: the game's own montage, converted to a legacy asset (retoc to-legacy), edited as
//! UAssetAPI JSON (uatool), and packed into a small IoStore container (retoc to-zen) that holds only the changed
//! montages and loads above the game's. Never re-feed a converted container: always start from the game's.

use crate::project::{Project, Timing};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct ZenTools {
    pub retoc: PathBuf,
    pub uatool: PathBuf,
    pub aes: String,
    pub paks: PathBuf,
}

fn exe_in(dirs: &[PathBuf], names: &[&str]) -> Option<PathBuf> {
    for d in dirs {
        for n in names {
            let p = d.join(n);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

impl ZenTools {
    /// RETOC / UATOOL / MS_AES / MS_PAKS, else AJ-ModTools/tools/bin, PATH, and fmcli's games.json ("aj")
    pub fn find(fmcli: &Path, tools: Option<&Path>) -> Result<ZenTools> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Some(t) = tools {
            dirs.push(t.join("bin"));
            dirs.push(t.join("bin/uatool"));
        }
        dirs.extend(std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default());
        let x = if cfg!(windows) { ".exe" } else { "" };
        let retoc = std::env::var_os("RETOC")
            .map(PathBuf::from)
            .or_else(|| exe_in(&dirs, &[&format!("retoc{x}")]))
            .context("retoc not found (set RETOC or put it in AJ-ModTools/tools/bin)")?;
        let uatool = std::env::var_os("UATOOL")
            .map(PathBuf::from)
            .or_else(|| exe_in(&dirs, &[&format!("uatool{x}")]))
            .context("uatool not found (set UATOOL or put it in AJ-ModTools/tools/bin/uatool)")?;
        let (mut aes, mut paks) = (std::env::var("MS_AES").ok(), std::env::var_os("MS_PAKS").map(PathBuf::from));
        if aes.is_none() || paks.is_none() {
            // fmcli reads games.json next to its own binary
            let fm = if fmcli.components().count() > 1 { Some(fmcli.to_path_buf()) } else { exe_in(&dirs, &[&fmcli.to_string_lossy()]) };
            let cfg = fm
                .and_then(|p| std::fs::canonicalize(p).ok())
                .and_then(|p| std::fs::read_to_string(p.with_file_name("games.json")).ok())
                .and_then(|s| serde_json::from_str::<Value>(&s).ok());
            if let Some(g) = cfg.as_ref().map(|c| &c["aj"]) {
                aes = aes.or_else(|| g["aes"].as_str().map(String::from));
                paks = paks.or_else(|| g["dir"].as_str().map(PathBuf::from));
            }
        }
        Ok(ZenTools {
            retoc,
            uatool,
            aes: aes.context("AJ AES key not found (set MS_AES, or fmcli's games.json)")?,
            paks: paks.context("AJ Paks folder not found (set MS_PAKS, or fmcli's games.json)")?,
        })
    }
}

fn run(cmd: &mut Command) -> Result<String> {
    let out = cmd.output().with_context(|| format!("run {cmd:?}"))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        bail!("{}", text.trim());
    }
    Ok(text)
}

/// /Game/Character/X/AM_y -> (Character/X/AM_y, HeroGame/Content/Character/X/AM_y.uasset)
fn rel(montage: &str) -> Result<(String, PathBuf)> {
    let r = montage.strip_prefix("/Game/").with_context(|| format!("not a /Game path: {montage}"))?;
    Ok((r.to_string(), Path::new("HeroGame/Content").join(format!("{r}.uasset"))))
}

/// the game's montage as a legacy asset, cached under <cache>/legacy (extracted once)
fn legacy(z: &ZenTools, cache: &Path, montage: &str) -> Result<PathBuf> {
    let (r, file) = rel(montage)?;
    let root = cache.join("legacy");
    let p = root.join(&file);
    if !p.is_file() {
        run(Command::new(&z.retoc)
            .args(["-a", &z.aes, "to-legacy", "--version", "UE5_4", "-f", &r])
            .arg(&z.paks)
            .arg(&root))
        .with_context(|| format!("retoc to-legacy {r}"))?;
        if !p.is_file() {
            bail!("retoc did not extract {}", file.display());
        }
    }
    Ok(p)
}

fn tojson(z: &ZenTools, asset: &Path, json: &Path) -> Result<Value> {
    run(Command::new(&z.uatool).arg("tojson").arg(asset).arg(json)).context("uatool tojson")?;
    Ok(serde_json::from_str(&std::fs::read_to_string(json)?)?)
}

// UAssetAPI property lists: [{"Name": .., "Value": ..}, ..]
fn prop<'a>(list: &'a Value, name: &str) -> Option<&'a Value> {
    list.as_array()?.iter().find(|p| p["Name"] == name)
}
fn prop_mut<'a>(list: &'a mut Value, name: &str) -> Option<&'a mut Value> {
    list.as_array_mut()?.iter_mut().find(|p| p["Name"] == name)
}
fn num(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => s.trim_start_matches('+').parse().unwrap_or(0.0),
        _ => 0.0,
    }
}
/// UAssetAPI writes zero floats as "+0"
fn fl(x: f64) -> Value {
    if x.abs() < 1e-7 {
        Value::String("+0".into())
    } else {
        serde_json::json!(x)
    }
}
fn set(list: &mut Value, name: &str, v: Value) {
    if let Some(p) = prop_mut(list, name) {
        p["Value"] = v;
    }
}

struct Seg {
    start: f64,
    len: f64,
    anim_ref: Value,
}

/// the montage export's property list
fn montage_props(j: &mut Value) -> Result<&mut Value> {
    j["Exports"]
        .as_array_mut()
        .context("no Exports")?
        .iter_mut()
        .map(|e| &mut e["Data"])
        .find(|d| prop(d, "Notifies").is_some() || prop(d, "SlotAnimTracks").is_some())
        .context("no montage export")
}

fn segments(d: &Value) -> Vec<Seg> {
    let mut out = Vec::new();
    let Some(slot) = prop(d, "SlotAnimTracks").and_then(|p| p["Value"].as_array()).and_then(|a| a.first()) else { return out };
    let Some(track) = prop(&slot["Value"], "AnimTrack") else { return out };
    for s in prop(&track["Value"], "AnimSegments").and_then(|p| p["Value"].as_array()).into_iter().flatten() {
        let v = &s["Value"];
        let g = |k: &str| prop(v, k).map(|p| num(&p["Value"])).unwrap_or(0.0);
        let rate = if g("AnimPlayRate") == 0.0 { 1.0 } else { g("AnimPlayRate") };
        out.push(Seg {
            start: g("StartPos"),
            len: (g("AnimEndTime") - g("AnimStartTime")) / rate.abs(),
            anim_ref: prop(v, "AnimReference").map(|p| p["Value"].clone()).unwrap_or(Value::Null),
        });
    }
    out
}

/// point an FAnimLinkableElement at montage time `t`: the segment it falls in, absolute link value
fn link(p: &mut Value, segs: &[Seg], t: f64) {
    if !segs.is_empty() {
        let i = segs.iter().rposition(|s| s.start <= t + 1e-6).unwrap_or(0);
        set(p, "SegmentIndex", serde_json::json!(i));
        set(p, "SegmentBeginTime", fl(segs[i].start));
        set(p, "SegmentLength", fl(segs[i].len));
        let has_seq = prop(p, "LinkedSequence").map(|v| num(&v["Value"]) != 0.0).unwrap_or(false);
        if has_seq && !segs[i].anim_ref.is_null() {
            set(p, "LinkedSequence", segs[i].anim_ref.clone());
        }
    }
    set(p, "LinkValue", fl(t));
}

/// apply one montage's timing edits to its UAssetAPI JSON
fn retime(j: &mut Value, edits: &[&Timing]) -> Result<()> {
    let d = montage_props(j)?;
    let segs = segments(d);
    let notifies = prop_mut(d, "Notifies").and_then(|p| p["Value"].as_array_mut()).context("montage has no Notifies")?;
    for e in edits {
        let n = notifies.get_mut(e.idx).with_context(|| format!("notify #{} missing", e.idx))?;
        let p = &mut n["Value"];
        let name = prop(p, "NotifyName").and_then(|v| v["Value"].as_str()).unwrap_or("");
        if name != e.name {
            bail!("notify #{} is {name}, project has {} (did the game update?)", e.idx, e.name);
        }
        let (t, dur) = (e.new.0 as f64, e.new.1.max(0.0) as f64);
        link(p, &segs, t);
        set(p, "Duration", fl(dur));
        if let Some(el) = prop_mut(p, "EndLink") {
            link(&mut el["Value"], &segs, t + dur);
        }
    }
    Ok(())
}

fn read_back(j: &Value) -> Result<Vec<(String, f64, f64)>> {
    let mut j = j.clone();
    let d = montage_props(&mut j)?;
    Ok(prop(d, "Notifies")
        .and_then(|p| p["Value"].as_array())
        .into_iter()
        .flatten()
        .map(|n| {
            let v = &n["Value"];
            let g = |k: &str| prop(v, k).map(|p| num(&p["Value"])).unwrap_or(0.0);
            (prop(v, "NotifyName").and_then(|p| p["Value"].as_str()).unwrap_or("").to_string(), g("LinkValue"), g("Duration"))
        })
        .collect())
}

/// project timing edits -> out/zzz_<name>_P.{utoc,ucas,pak}, checked by converting it back
pub fn export(p: &Project, z: &ZenTools, cache: &Path, name: &str, log: &dyn Fn(String)) -> Result<(PathBuf, String)> {
    let work = p.dir.join("zen");
    let _ = std::fs::remove_dir_all(&work);
    let content = work.join("content");
    std::fs::create_dir_all(&content)?;
    let outd = p.dir.join("out");
    std::fs::create_dir_all(&outd)?;
    let mut by: BTreeMap<&str, Vec<&Timing>> = BTreeMap::new();
    for t in &p.timing {
        by.entry(t.montage.as_str()).or_default().push(t);
    }
    let mut report = String::new();
    for (m, edits) in &by {
        let short = m.rsplit('/').next().unwrap_or(m);
        log(format!("montage {short}"));
        let src = legacy(z, cache, m)?;
        let mut j = tojson(z, &src, &work.join(format!("{short}.json")))?;
        retime(&mut j, edits).with_context(|| short.to_string())?;
        // retoc to-zen drops names past this count
        j["NamesReferencedFromExportDataCount"] = serde_json::json!(j["NameMap"].as_array().map(|a| a.len()).unwrap_or(0));
        let ej = work.join(format!("{short}.edited.json"));
        std::fs::write(&ej, serde_json::to_string(&j)?)?;
        let dst = content.join(rel(m)?.1);
        std::fs::create_dir_all(dst.parent().unwrap())?;
        run(Command::new(&z.uatool).arg("fromjson").arg(&ej).arg(&dst)).context("uatool fromjson")?;
    }
    let utoc = outd.join(format!("zzz_{name}_P.utoc"));
    for ext in ["utoc", "ucas", "pak"] {
        let _ = std::fs::remove_file(utoc.with_extension(ext));
    }
    log("retoc to-zen".into());
    run(Command::new(&z.retoc).args(["to-zen", "--version", "UE5_4"]).arg(&content).arg(&utoc)).context("retoc to-zen")?;
    // check: convert the new container back (it needs the game's global.utoc beside it) and compare
    log("checking container".into());
    let chk = work.join("check");
    std::fs::create_dir_all(&chk)?;
    for ext in ["utoc", "ucas", "pak"] {
        std::fs::copy(utoc.with_extension(ext), chk.join(format!("zzz_{name}_P.{ext}")))?;
    }
    for g in ["global.utoc", "global.ucas"] {
        link_or_copy(&z.paks.join(g), &chk.join(g))?;
    }
    let back = work.join("back");
    run(Command::new(&z.retoc).args(["to-legacy", "--version", "UE5_4"]).arg(&chk).arg(&back)).context("retoc check")?;
    for (m, edits) in &by {
        let short = m.rsplit('/').next().unwrap_or(m);
        let got = read_back(&tojson(z, &back.join(rel(m)?.1), &work.join(format!("{short}.back.json")))?)?;
        for e in edits {
            let ok = got
                .get(e.idx)
                .map(|(n, t, d)| n == &e.name && (t - e.new.0 as f64).abs() < 1e-4 && (d - e.new.1.max(0.0) as f64).abs() < 1e-4)
                .unwrap_or(false);
            if !ok {
                bail!("{short} #{} {}: container reads back {:?}", e.idx, e.name, got.get(e.idx));
            }
            report.push_str(&format!(
                "{short}  {}  {:.4}+{:.4} -> {:.4}+{:.4}  ok\n",
                e.name, e.old.0, e.old.1, e.new.0, e.new.1
            ));
        }
    }
    report.push_str(&format!("{} montage(s) in {}\n", by.len(), utoc.display()));
    Ok((utoc, report))
}

fn link_or_copy(src: &Path, dst: &Path) -> Result<()> {
    #[cfg(unix)]
    if std::os::unix::fs::symlink(src, dst).is_ok() {
        return Ok(());
    }
    std::fs::copy(src, dst).with_context(|| format!("copy {}", src.display()))?;
    Ok(())
}
