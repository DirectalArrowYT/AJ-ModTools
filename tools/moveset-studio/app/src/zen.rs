//! Montage edits without a cook: the game's own montage, converted to a legacy asset (retoc to-legacy), edited as
//! UAssetAPI JSON (uatool), and packed into a small IoStore container (retoc to-zen) that holds only the changed
//! montages and loads above the game's. Never re-feed a converted container: always start from the game's.

use crate::project::{Project, Timing};
use crate::modpaks::Container;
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

pub(crate) fn run(cmd: &mut Command) -> Result<String> {
    let out = cmd.output().with_context(|| format!("run {cmd:?}"))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        bail!("{}", text.trim());
    }
    Ok(text)
}

/// /Game/Character/X/AM_y -> (Character/X/AM_y, HeroGame/Content/Character/X/AM_y.uasset)
pub(crate) fn rel(montage: &str) -> Result<(String, PathBuf)> {
    let r = montage.strip_prefix("/Game/").with_context(|| format!("not a /Game path: {montage}"))?;
    Ok((r.to_string(), Path::new("HeroGame/Content").join(format!("{r}.uasset"))))
}

/// the game's montage (or clip) as a legacy asset, cached under <cache>/legacy (extracted once). When a mod
/// container in `cs` carries the package, it's the mod's copy, from the game's containers plus that one (retoc needs
/// the game's packages to name the imports), checked against the container read on its own.
pub(crate) fn legacy(z: &ZenTools, cache: &Path, cs: &[Container], montage: &str) -> Result<PathBuf> {
    let (r, file) = rel(montage)?;
    let Some(c) = crate::modpaks::owner(cs, montage) else {
        let root = cache.join("legacy");
        let p = root.join(&file);
        if !p.is_file() {
            to_legacy(z, &z.paks, &root, &r, &file).map_err(|e| {
                if !e.to_string().starts_with("retoc did not extract") { e } else {
                    anyhow::anyhow!("{montage} is not in the game's own files (a mod adds it), and this project is based on \
                        vanilla. Tick \"with mods\" (CLI: --base <project> mods) so it is edited from the mod's copy.\n({e})")
                }
            })?;
        }
        return Ok(p);
    };
    let root = cache.join("legacy-mods").join(c.stem());
    let p = root.join(&file);
    let stamp = root.join(&file).with_extension("container.txt");
    if !p.is_file() || std::fs::read_to_string(&stamp).ok().as_deref() != Some(c.sig()) {
        let _ = std::fs::remove_file(&p);
        to_legacy(z, &crate::modpaks::full_mount(cache, &z.paks, c)?, &root, &r, &file)?;
        // the export data must be the mod's (only the import names differ on the container's own mount)
        let alone = cache.join("legacy-mods").join(format!("{}.alone", c.stem()));
        let _ = std::fs::remove_dir_all(&alone);
        to_legacy(z, &crate::modpaks::mod_mount(cache, &z.paks, c)?, &alone, &r, &file)?;
        let uexp = |root: &Path| std::fs::read(root.join(&file).with_extension("uexp")).ok();
        if uexp(&root).is_none() || uexp(&root) != uexp(&alone) {
            bail!("{r}: could not read {}'s copy apart from the game's (retoc kept another one)", c.name);
        }
        let _ = std::fs::remove_dir_all(&alone);
        std::fs::write(&stamp, c.sig())?;
    }
    Ok(p)
}

pub(crate) fn to_legacy(z: &ZenTools, paks: &Path, root: &Path, r: &str, file: &Path) -> Result<()> {
    run(Command::new(&z.retoc).args(["-a", &z.aes, "to-legacy", "--version", "UE5_4", "-f", r]).arg(paks).arg(root))
        .with_context(|| format!("retoc to-legacy {r}"))?;
    if !root.join(file).is_file() {
        bail!("retoc did not extract {}", file.display());
    }
    Ok(())
}

pub(crate) fn tojson(z: &ZenTools, asset: &Path, json: &Path) -> Result<Value> {
    run(Command::new(&z.uatool).arg("tojson").arg(asset).arg(json)).context("uatool tojson")?;
    Ok(serde_json::from_str(&std::fs::read_to_string(json)?)?)
}

// UAssetAPI property lists: [{"Name": .., "Value": ..}, ..]
pub(crate) fn prop<'a>(list: &'a Value, name: &str) -> Option<&'a Value> {
    list.as_array()?.iter().find(|p| p["Name"] == name)
}
pub(crate) fn prop_mut<'a>(list: &'a mut Value, name: &str) -> Option<&'a mut Value> {
    list.as_array_mut()?.iter_mut().find(|p| p["Name"] == name)
}
pub(crate) fn num(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => s.trim_start_matches('+').parse().unwrap_or(0.0),
        _ => 0.0,
    }
}
/// UAssetAPI writes zero floats as "+0"
pub(crate) fn fl(x: f64) -> Value {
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

/// apply timing edits and removals to an asset's Notifies (montage: segment links; clip: plain times)
fn apply(j: &mut Value, edits: &[&Timing]) -> Result<()> {
    let d = montage_props(j)?;
    let segs = segments(d);
    let notifies = prop_mut(d, "Notifies").and_then(|p| p["Value"].as_array_mut()).context("asset has no Notifies")?;
    for e in edits {
        let n = notifies.get_mut(e.idx).with_context(|| format!("notify #{} missing", e.idx))?;
        let p = &mut n["Value"];
        let name = prop(p, "NotifyName").and_then(|v| v["Value"].as_str()).unwrap_or("");
        if name != e.name {
            bail!("notify #{} is {name}, project has {} (did the game update?)", e.idx, e.name);
        }
        if e.removed {
            continue;
        }
        let (t, dur) = (e.new.0 as f64, e.new.1.max(0.0) as f64);
        link(p, &segs, t);
        set(p, "Duration", fl(dur));
        if let Some(el) = prop_mut(p, "EndLink") {
            link(&mut el["Value"], &segs, t + dur);
        }
    }
    // removals last, from the back, so the indices above stay valid
    let mut gone: Vec<usize> = edits.iter().filter(|e| e.removed).map(|e| e.idx).collect();
    gone.sort_unstable();
    gone.dedup();
    for i in gone.into_iter().rev() {
        notifies.remove(i);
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

/// the package a montage's own copy of `clip` lives in: next to the montage, so no other montage plays it
pub fn clip_copy_path(montage: &str, clip: &str) -> String {
    let (dir, am) = montage.rsplit_once('/').unwrap_or(("/Game", montage));
    let c = clip.rsplit('/').next().unwrap_or(clip);
    format!("{dir}/MovesetStudio/{am}/{c}")
}

/// make sure `name` (and its base when it ends in _N, as FNames store it) is in the asset's NameMap
pub(crate) fn add_name(j: &mut Value, name: &str) {
    let mut want = vec![name.to_string()];
    if let Some((base, n)) = name.rsplit_once('_') {
        if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) && !n.starts_with('0') {
            want.push(base.to_string());
        }
    }
    if let Some(map) = j["NameMap"].as_array_mut() {
        for w in want {
            if !map.iter().any(|v| v == w.as_str()) {
                map.push(Value::String(w));
            }
        }
    }
}

/// point the montage's import of package `from` at package `to`
fn repoint(j: &mut Value, from: &str, to: &str) -> Result<()> {
    let mut hit = false;
    for i in j["Imports"].as_array_mut().into_iter().flatten() {
        if i["ObjectName"] == from && i["ClassName"] == "Package" {
            i["ObjectName"] = Value::String(to.into());
            hit = true;
        }
    }
    if !hit {
        bail!("the asset does not import {from}");
    }
    add_name(j, to);
    Ok(())
}

fn package_imports(j: &Value) -> Vec<String> {
    j["Imports"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| i["ClassName"] == "Package")
        .filter_map(|i| i["ObjectName"].as_str().map(String::from))
        .collect()
}

pub(crate) fn write_asset(z: &ZenTools, work: &Path, content: &Path, pkg: &str, mut j: Value) -> Result<()> {
    // retoc to-zen drops names past this count
    j["NamesReferencedFromExportDataCount"] = serde_json::json!(j["NameMap"].as_array().map(|a| a.len()).unwrap_or(0));
    let short = pkg.rsplit('/').next().unwrap_or(pkg);
    let ej = work.join(format!("{short}.{:x}.edited.json", pkg.len() * 31 + pkg.bytes().map(|b| b as usize).sum::<usize>()));
    std::fs::write(&ej, serde_json::to_string(&j)?)?;
    let dst = content.join(rel(pkg)?.1);
    std::fs::create_dir_all(dst.parent().unwrap())?;
    run(Command::new(&z.uatool).arg("fromjson").arg(&ej).arg(&dst)).context("uatool fromjson")?;
    Ok(())
}

/// project timing edits -> out/zzz_<name>_P.{utoc,ucas,pak}, checked by converting it back.
/// Montage notifies are edited in the montage. Clip notifies are edited in a copy of the clip under
/// <montage dir>/MovesetStudio/<montage>/, and the montage is pointed at that copy, so the game's clip
/// (which other montages and fighters may share) stays as it is.
/// `cs`: mod containers when the project is based on the installed mods (empty for vanilla); a montage, clip, effect
/// or material instance a mod carries is edited from the mod's copy, and the container is numbered to load after those
/// mods.
/// `floor`: containers that only set the number (a hand-made layer's mods, whose packages are read from the layer)
pub fn export(p: &Project, fm: &crate::import::Fmcli, z: &ZenTools, cache: &Path, cs: &[Container], floor: &[Container], name: &str, log: &dyn Fn(String)) -> Result<(PathBuf, String)> {    let work = p.dir.join("zen");
    let _ = std::fs::remove_dir_all(&work);
    let content = work.join("content");
    std::fs::create_dir_all(&content)?;
    let outd = p.dir.join("out");
    std::fs::create_dir_all(&outd)?;
    let mut by: BTreeMap<&str, BTreeMap<&str, Vec<&Timing>>> = BTreeMap::new();
    for t in &p.timing {
        by.entry(t.montage.as_str()).or_default().entry(t.clip.as_str()).or_default().push(t);
    }
    // montages with added notifies
    for n in &p.notifies {
        by.entry(n.montage.as_str()).or_default().entry("").or_default();
    }
    // moves that play an effect copy: their montage (or clip copy) is repointed below
    for c in &p.fx_copies {
        by.entry(c.montage.as_str()).or_default().entry(c.clip.as_str()).or_default();
    }
    // montages.txt: new montages are written even with no other edit; rows go into their anim table
    let ops = p.montage_ops();
    let news: BTreeMap<&str, (&str, &str, Option<f64>)> = ops
        .iter()
        .filter_map(|o| match o {
            MontageOp::New { path, from, clip, len } => Some((path.as_str(), (from.as_str(), clip.as_str(), *len))),
            _ => None,
        })
        .collect();
    let mut rows: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for o in &ops {
        if let MontageOp::Row { table, key, montage } = o {
            rows.entry(table.as_str()).or_default().push((key.as_str(), montage.as_str()));
        }
    }
    for n in news.keys() {
        by.entry(n).or_default().entry("").or_default();
    }
    // trims: applied last, after the montage's other edits (which are in untrimmed seconds)
    let trims: BTreeMap<&str, (f64, f64)> = ops
        .iter()
        .filter_map(|o| match o {
            MontageOp::Trim { montage, from, to } => Some((montage.as_str(), (*from, *to))),
            _ => None,
        })
        .collect();
    for m in trims.keys() {
        by.entry(m).or_default().entry("").or_default();
    }
    let copies_in = |m: &str, clip: &str| p.fx_copies.iter().filter(move |c| c.montage == m && c.clip == clip).collect::<Vec<_>>();
    let mut report = String::new();
    let mut above = 0;
    let mut based: Vec<String> = Vec::new();
    for (m, assets) in &by {
        let src: Vec<&str> = news.get(m).map(|n| vec![n.0, n.1]).unwrap_or_default();
        for a in std::iter::once(*m).chain(src).chain(assets.keys().copied()).filter(|c| !c.is_empty()) {
            if let Some(c) = crate::modpaks::owner(cs, a).or_else(|| crate::modpaks::owner(floor, a)) {
                above = above.max(c.order());
                based.push(format!("{} ({})", a.rsplit('/').next().unwrap_or(a), c.name));
            }
        }
    }
    for t in rows.keys() {
        if let Some(c) = crate::modpaks::owner(cs, t).or_else(|| crate::modpaks::owner(floor, t)) {
            above = above.max(c.order());
            based.push(format!("{} ({})", short(t), c.name));
        }
    }
    // package -> (expected notifies, expected package imports)
    let mut expect: Vec<(String, Vec<(String, f64, f64)>, Vec<String>)> = Vec::new();
    for (m, assets) in &by {
        let short = m.rsplit('/').next().unwrap_or(m);
        log(format!("montage {short}"));
        let mut mj = match news.get(m) {
            Some((from, clip, len)) => new_montage(z, cache, cs, &work, m, from, clip, *len, &mut report).with_context(|| format!("new montage {short}"))?,
            None => tojson(z, &legacy(z, cache, cs, m)?, &work.join(format!("{short}.json")))?,
        };
        for (clip, edits) in assets {
            if clip.is_empty() {
                apply(&mut mj, edits).with_context(|| short.to_string())?;
                for nn in p.notifies.iter().filter(|n| n.montage == *m) {
                    let ds = nn.donor.rsplit('/').next().unwrap_or(&nn.donor);
                    let dj = tojson(z, &legacy(z, cache, cs, &nn.donor)?, &work.join(format!("{ds}.donor.json")))?;
                    insert_notify(&mut mj, &dj, nn).with_context(|| format!("{short}: add {} (copy of {ds} #{})", nn.name, nn.donor_idx))?;
                    let pr: Vec<String> = nn.params.iter().map(|(k, v)| format!("{k}={v}")).collect();
                    report.push_str(&format!(
                        "{short}  + {} {:.4}+{:.4} (copy of {ds} #{}){}\n",
                        nn.name,
                        nn.t,
                        nn.dur,
                        nn.donor_idx,
                        if pr.is_empty() { String::new() } else { format!(" {}", pr.join(" ")) }
                    ));
                }
                for c in copies_in(m, clip) {
                    repoint(&mut mj, &c.from, &c.path).with_context(|| format!("{short}: plays {}", c.from))?;
                    report.push_str(&format!("{short}: plays {} instead of {}\n", c.path, c.from));
                }
                continue;
            }
            let cshort = clip.rsplit('/').next().unwrap_or(clip);
            let copy = clip_copy_path(m, clip);
            log(format!("clip {cshort} -> copy for {short}"));
            let mut cj = tojson(z, &legacy(z, cache, cs, clip)?, &work.join(format!("{cshort}.json")))?;
            apply(&mut cj, edits).with_context(|| format!("{short} clip {cshort}"))?;
            for c in copies_in(m, clip) {
                repoint(&mut cj, &c.from, &c.path).with_context(|| format!("{short} clip {cshort}: plays {}", c.from))?;
                report.push_str(&format!("{short} [{cshort}]: plays {} instead of {}\n", c.path, c.from));
            }
            cj["FolderName"] = Value::String(copy.clone());
            add_name(&mut cj, &copy);
            repoint(&mut mj, clip, &copy).with_context(|| short.to_string())?;
            expect.push((copy.clone(), read_back(&cj)?, package_imports(&cj)));
            write_asset(z, &work, &content, &copy, cj)?;
            report.push_str(&format!("{short}: clip {cshort} -> own copy {copy}\n"));
        }
        if let Some((from, to)) = trims.get(m) {
            let r = trim_montage(&mut mj, *from, *to).with_context(|| format!("trim {short}"))?;
            report.push_str(&format!("{short}: trimmed: {r}\n"));
        }
        expect.push((m.to_string(), read_back(&mj)?, package_imports(&mj)));
        write_asset(z, &work, &content, m, mj)?;
        for e in assets.values().flatten() {
            let c = if e.clip.is_empty() { String::new() } else { format!(" [{}]", e.clip.rsplit('/').next().unwrap_or("")) };
            if e.removed {
                report.push_str(&format!("{short}{c}  #{} {}  removed\n", e.idx, e.name));
            } else {
                report.push_str(&format!("{short}{c}  #{} {}  {:.4}+{:.4} -> {:.4}+{:.4}\n", e.idx, e.name, e.old.0, e.old.1, e.new.0, e.new.1));
            }
        }
    }
    // anim table rows
    for (t, rs) in &rows {
        let ts = short(t);
        log(format!("anim table {ts}"));
        let mut tj = tojson(z, &legacy(z, cache, cs, t)?, &work.join(format!("{ts}.json")))?;
        for (key, m) in rs {
            if !news.contains_key(m) && !p.timing.iter().any(|e| e.montage == *m) && crate::modpaks::owner(cs, m).is_none() && crate::modpaks::owner(floor, m).is_none() {
                log(format!("{ts} {key}: {m} is not new in this project; it must already be in the game or a mod"));
            }
            let old = set_row(&mut tj, key, m).with_context(|| format!("{ts} {key}"))?;
            report.push_str(&match old {
                Some(o) => format!("{ts}: {key} -> {} (was {})\n", short(m), short(&o)),
                None => format!("{ts}: + {key} -> {} (new key)\n", short(m)),
            });
        }
        write_asset(z, &work, &content, t, tj)?;
    }
    // effect edits: systems patched in their cooked bytes, material instances through UAssetAPI (fxexport.rs);
    // a system or instance a mod carries is patched from the mod's copy, and the container loads after that mod
    let mi_of = |e: &crate::fxedit::FxEdit| match &e.target {
        crate::fxedit::Target::Mi { mi, .. } => Some(mi.clone()),
        _ => None,
    };
    let pkgs = p.fx.iter().map(|e| crate::fxedit::source(&p.fx_copies, &e.system).to_string()).chain(p.fx.iter().filter_map(mi_of)).chain(p.fx_copies.iter().map(|c| c.from.clone()));
    for pkg in pkgs {
        if let Some(c) = crate::modpaks::owner(cs, &pkg).or_else(|| crate::modpaks::owner(floor, &pkg)) {
            above = above.max(c.order());
            let b = format!("{} ({})", pkg.rsplit('/').next().unwrap_or(&pkg), c.name);
            if !based.contains(&b) {
                based.push(b);
            }
        }
    }
    let written = crate::fxexport::write(&p.fx, &p.fx_copies, fm, z, cache, cs, &work, &content, log)?;
    for w in &written {
        report.push_str(&w.report);
    }
    let stem = if above == 0 { format!("zzz_{name}_P") } else { format!("zzz_{name}_{}_P", crate::modpaks::patch_number_above(above)) };
    let mut seen = std::collections::HashSet::new();
    based.retain(|b| seen.insert(b.clone()));
    if !based.is_empty() {
        report.push_str(&format!("From the installed mods: {}. The container is numbered to load after them.\n", based.join(", ")));
    }
    let utoc = outd.join(format!("{stem}.utoc"));
    log("retoc to-zen".into());
    run(Command::new(&z.retoc).args(["to-zen", "--version", "UE5_4"]).arg(&content).arg(&utoc)).context("retoc to-zen")?;
    // check: convert the new container back (it needs the game's global.utoc beside it) and compare
    log("checking container".into());
    let chk = work.join("check");
    std::fs::create_dir_all(&chk)?;
    for ext in ["utoc", "ucas", "pak"] {
        std::fs::copy(utoc.with_extension(ext), chk.join(format!("{stem}.{ext}")))?;
    }
    for g in ["global.utoc", "global.ucas"] {
        link_or_copy(&z.paks.join(g), &chk.join(g))?;
    }
    let back = work.join("back");
    run(Command::new(&z.retoc).args(["to-legacy", "--version", "UE5_4"]).arg(&chk).arg(&back)).context("retoc check")?;
    let ours: Vec<String> = expect.iter().map(|e| e.0.clone()).chain(written.iter().map(|w| w.pkg.clone())).collect();
    for (pkg, want, imports) in &expect {
        let short = pkg.rsplit('/').next().unwrap_or(pkg);
        let f = back.join(rel(pkg)?.1);
        if !f.is_file() {
            bail!("{pkg} is missing from the container");
        }
        let bj = tojson(z, &f, &work.join(format!("{short}.back.json")))?;
        let got = read_back(&bj)?;
        let same = got.len() == want.len()
            && got.iter().zip(want).all(|(g, w)| g.0 == w.0 && (g.1 - w.1).abs() < 1e-4 && (g.2 - w.2).abs() < 1e-4);
        if !same {
            bail!("{short}: container notifies differ\n want {want:?}\n got  {got:?}");
        }
        // packages outside the container read back as /Engine/UnknownPackage (the check only has global.utoc),
        // so compare the count, and by name only the packages this container holds (the montage -> clip copy link)
        let gi = package_imports(&bj);
        if gi.len() != imports.len() {
            bail!("{short}: container has {} package imports, expected {}", gi.len(), imports.len());
        }
        if let Some(miss) = imports.iter().find(|i| ours.contains(i) && !gi.contains(i)) {
            bail!("{short}: container lost the import {miss}");
        }
    }
    for (t, rs) in &rows {
        let ts = short(t);
        let f = back.join(rel(t)?.1);
        if !f.is_file() {
            bail!("{t} is missing from the container");
        }
        let mut bj = tojson(z, &f, &work.join(format!("{ts}.back.json")))?;
        for (key, m) in rs {
            if table_row(&mut bj, key).as_deref() != Some(*m) {
                bail!("{ts}: {key} does not read back as {m}");
            }
        }
    }
    report.push_str(&crate::fxexport::check(&written, &back)?);
    report.push_str(&format!(
        "checked {} package(s) read back exactly\n{} montage(s), {} effect package(s) in {}\n",
        expect.len() + written.len() + rows.len(),
        by.len(),
        written.len(),
        utoc.display()
    ));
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

/// the donor's import `i` (< 0) in `j`: found by class, name and outer, else appended with its outers
fn import_into(j: &mut Value, donor: &Value, i: i64) -> Result<i64> {
    if i >= 0 {
        return Ok(0);
    }
    let di = donor["Imports"].get((-i - 1) as usize).cloned().with_context(|| format!("donor import {i} missing"))?;
    let outer = import_into(j, donor, di["OuterIndex"].as_i64().unwrap_or(0))?;
    let imports = j["Imports"].as_array_mut().context("no Imports")?;
    let same = |x: &Value| x["ClassPackage"] == di["ClassPackage"] && x["ClassName"] == di["ClassName"] && x["ObjectName"] == di["ObjectName"] && x["OuterIndex"].as_i64() == Some(outer);
    if let Some(p) = imports.iter().position(same) {
        return Ok(-(p as i64) - 1);
    }
    let mut n = di.clone();
    n["OuterIndex"] = serde_json::json!(outer);
    imports.push(n);
    let at = -(imports.len() as i64);
    for k in ["ClassPackage", "ClassName", "ObjectName"] {
        if let Some(s) = di[k].as_str() {
            add_name(j, s);
        }
    }
    Ok(at)
}

/// a /Game object import (package + object of `class` from `class_package`) in `j`
fn object_import(j: &mut Value, pkg: &str, class_package: &str, class: &str) -> Result<i64> {
    let name = pkg.rsplit('/').next().unwrap_or(pkg);
    let imports = j["Imports"].as_array().context("no Imports")?;
    let find = |imports: &Vec<Value>, cp: &str, c: &str, o: &str, outer: i64| {
        imports.iter().position(|x| x["ClassPackage"] == cp && x["ClassName"] == c && x["ObjectName"] == o && x["OuterIndex"].as_i64() == Some(outer))
    };
    let tmpl = imports.iter().find(|x| x["ClassName"] == "Package").cloned().context("no package import to copy")?;
    let pi = match find(imports, "/Script/CoreUObject", "Package", pkg, 0) {
        Some(p) => -(p as i64) - 1,
        None => {
            let mut n = tmpl.clone();
            n["ObjectName"] = Value::String(pkg.into());
            n["OuterIndex"] = serde_json::json!(0);
            n["ClassPackage"] = Value::String("/Script/CoreUObject".into());
            n["ClassName"] = Value::String("Package".into());
            j["Imports"].as_array_mut().unwrap().push(n);
            add_name(j, pkg);
            -(j["Imports"].as_array().unwrap().len() as i64)
        }
    };
    let imports = j["Imports"].as_array().unwrap();
    if let Some(p) = find(imports, class_package, class, name, pi) {
        return Ok(-(p as i64) - 1);
    }
    let mut n = tmpl;
    n["ObjectName"] = Value::String(name.into());
    n["OuterIndex"] = serde_json::json!(pi);
    n["ClassPackage"] = Value::String(class_package.into());
    n["ClassName"] = Value::String(class.into());
    j["Imports"].as_array_mut().unwrap().push(n);
    for s in [name, class_package, class] {
        add_name(j, s);
    }
    Ok(-(j["Imports"].as_array().unwrap().len() as i64))
}

/// every string in `v` that the donor's NameMap has goes into `j`'s; object references (ObjectPropertyData) are
/// remapped: imports through `import_into`, exports to `self_export` (the montage)
fn carry(j: &mut Value, donor: &Value, names: &std::collections::HashSet<String>, v: &mut Value, montage_export: i64) -> Result<()> {
    match v {
        Value::Object(o) => {
            let is_obj = o.get("$type").and_then(|t| t.as_str()).is_some_and(|t| t.starts_with("UAssetAPI.PropertyTypes.Objects.ObjectPropertyData"));
            if is_obj {
                if let Some(i) = o.get("Value").and_then(|x| x.as_i64()) {
                    let n = if i < 0 { import_into(j, donor, i)? } else if i > 0 { montage_export } else { 0 };
                    o.insert("Value".into(), serde_json::json!(n));
                }
            }
            for (_, x) in o.iter_mut() {
                carry(j, donor, names, x, montage_export)?;
            }
        }
        Value::Array(a) => {
            for x in a {
                carry(j, donor, names, x, montage_export)?;
            }
        }
        Value::String(s) => {
            if names.contains(s.as_str()) {
                add_name(j, s);
            }
        }
        _ => {}
    }
    Ok(())
}

/// the property at `path` (`A[0].B` style) in a UAssetAPI property list
fn prop_path<'a>(mut list: &'a mut Value, path: &[crate::project::Seg]) -> Result<&'a mut Value> {
    use crate::project::Seg;
    let mut it = path.iter().peekable();
    let mut cur: Option<&'a mut Value> = None;
    while let Some(s) = it.next() {
        let p = match s {
            Seg::Key(k) => prop_mut(list, k).with_context(|| format!("the copied notify does not set {k} (copy one that does)"))?,
            Seg::Idx(_) => bail!("index without a property"),
        };
        let mut p = p;
        while let Some(Seg::Idx(i)) = it.peek() {
            let i = *i;
            it.next();
            let a = p["Value"].as_array_mut().context("not a list")?;
            if i == a.len() && i > 0 {
                let last = a[i - 1].clone();
                a.push(last);
            }
            p = a.get_mut(i).with_context(|| format!("no entry [{i}]"))?;
        }
        if it.peek().is_none() {
            cur = Some(p);
            break;
        }
        list = &mut p["Value"];
    }
    cur.context("empty path")
}

/// set one notify parameter on a UAssetAPI property (by its type)
fn set_param(j: &mut Value, data: &mut Value, path: &str, val: &str) -> Result<()> {
    let segs = crate::project::parse_path(path);
    let p = prop_path(data, &segs).with_context(|| path.to_string())?;
    let ty = p["$type"].as_str().unwrap_or("").to_string();
    let short = ty.split(',').next().unwrap_or("").rsplit('.').next().unwrap_or("").to_string();
    match short.as_str() {
        "FloatPropertyData" | "DoublePropertyData" => p["Value"] = fl(val.parse::<f64>().with_context(|| format!("{path}: not a number"))?),
        "IntPropertyData" | "Int8PropertyData" | "Int16PropertyData" | "Int64PropertyData" | "UInt32PropertyData" => {
            p["Value"] = serde_json::json!(val.parse::<i64>().with_context(|| format!("{path}: not a whole number"))?)
        }
        "BoolPropertyData" => p["Value"] = Value::Bool(matches!(val.to_lowercase().as_str(), "true" | "1" | "yes")),
        "EnumPropertyData" => {
            let e = p["EnumType"].as_str().unwrap_or("").to_string();
            let v = if val.contains("::") { val.to_string() } else { format!("{e}::{val}") };
            add_name(j, &v);
            p["Value"] = Value::String(v);
        }
        "BytePropertyData" => {
            let e = p["EnumType"].as_str().unwrap_or("").to_string();
            let v = if val.contains("::") { val.to_string() } else { format!("{e}::{val}") };
            add_name(j, &v);
            p["EnumValue"] = Value::String(v);
        }
        "NamePropertyData" | "StrPropertyData" => {
            add_name(j, val);
            p["Value"] = Value::String(val.into());
        }
        "ObjectPropertyData" => {
            // a /Game asset of the same class as the one the donor names
            let cur = p["Value"].as_i64().unwrap_or(0);
            let ci = j["Imports"].get((-cur - 1).max(0) as usize).cloned().filter(|_| cur < 0).with_context(|| format!("{path}: the copied notify names no asset here"))?;
            let pkg = val.split('.').next().unwrap_or(val);
            if !pkg.starts_with("/Game/") {
                bail!("{path}: give a /Game/... path");
            }
            p["Value"] = serde_json::json!(object_import(j, pkg, ci["ClassPackage"].as_str().unwrap_or(""), ci["ClassName"].as_str().unwrap_or(""))?);
        }
        "VectorPropertyData" | "StructPropertyData" => bail!("{path}: set its fields (e.g. {path}.X)"),
        _ => bail!("{path}: {short} values can't be set yet"),
    }
    Ok(())
}

/// append notify `nn` to the montage `j`: a copy of the donor asset's notify object (its class and template imported
/// when the montage lacks them) and a Notifies entry linked at nn.t
fn insert_notify(j: &mut Value, donor: &Value, nn: &crate::project::NewNotify) -> Result<()> {
    let names: std::collections::HashSet<String> = donor["NameMap"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
    // donor entry and its notify object
    let mut dj = donor.clone();
    let dd = montage_props(&mut dj)?;
    let dentry = prop(dd, "Notifies")
        .and_then(|p| p["Value"].as_array())
        .and_then(|a| a.get(nn.donor_idx))
        .cloned()
        .with_context(|| format!("{}: no notify #{}", nn.donor, nn.donor_idx))?;
    let r = |k: &str| prop(&dentry["Value"], k).and_then(|p| p["Value"].as_i64()).unwrap_or(0);
    let (state, ei) = if r("NotifyStateClass") > 0 { (true, r("NotifyStateClass")) } else { (false, r("Notify")) };
    if ei <= 0 {
        bail!("{} #{}: the notify has no object to copy", nn.donor, nn.donor_idx);
    }
    let dexp = donor["Exports"].get((ei - 1) as usize).cloned().context("donor notify object missing")?;
    let mexp = j["Exports"]
        .as_array()
        .context("no Exports")?
        .iter()
        .position(|e| prop(&e["Data"], "Notifies").is_some() || prop(&e["Data"], "SlotAnimTracks").is_some())
        .context("no montage export")? as i64
        + 1;
    // the copy of the object
    let mut e = dexp.clone();
    let class = import_into(j, donor, dexp["ClassIndex"].as_i64().unwrap_or(0))?;
    let tmpl = import_into(j, donor, dexp["TemplateIndex"].as_i64().unwrap_or(0))?;
    let cname = j["Imports"][(-class - 1) as usize]["ObjectName"].as_str().unwrap_or("Notify").to_string();
    let taken: Vec<String> = j["Exports"].as_array().unwrap().iter().filter_map(|x| x["ObjectName"].as_str().map(String::from)).collect();
    let oname = (0..).map(|n| format!("{cname}_{n}")).find(|n| !taken.contains(n)).unwrap();
    add_name(j, &oname);
    e["ObjectName"] = Value::String(oname);
    e["OuterIndex"] = serde_json::json!(mexp);
    e["ClassIndex"] = serde_json::json!(class);
    e["TemplateIndex"] = serde_json::json!(tmpl);
    e["SuperIndex"] = serde_json::json!(0);
    let mut data = e["Data"].take();
    carry(j, donor, &names, &mut data, mexp)?;
    for (k, v) in &nn.params {
        set_param(j, &mut data, k, v).with_context(|| format!("{}: {k}={v}", nn.name))?;
    }
    e["Data"] = data;
    let mut dep = |k: &str, j: &mut Value, e: &mut Value| -> Result<()> {
        let mut out = Vec::new();
        for d in dexp[k].as_array().into_iter().flatten().filter_map(|x| x.as_i64()) {
            out.push(if d < 0 { import_into(j, donor, d)? } else { mexp });
        }
        e[k] = serde_json::json!(out);
        Ok(())
    };
    for k in ["SerializationBeforeSerializationDependencies", "CreateBeforeSerializationDependencies", "SerializationBeforeCreateDependencies", "CreateBeforeCreateDependencies"] {
        dep(k, j, &mut e)?;
    }
    let ex = j["Exports"].as_array_mut().unwrap();
    ex.push(e);
    let new = ex.len() as i64;
    if let Some(l) = ex[(mexp - 1) as usize]["CreateBeforeSerializationDependencies"].as_array_mut() {
        l.push(serde_json::json!(new));
    }
    if let Some(d) = j["DependsMap"].as_array_mut() {
        d.push(serde_json::json!([]));
    }
    if let Some(g) = j["Generations"].get_mut(0) {
        g["ExportCount"] = serde_json::json!(new);
    }
    // the Notifies entry: one of the montage's own of the same kind (instant / state) as the template, so the links
    // point at this montage
    let d = montage_props(j)?;
    let segs = segments(d);
    let list = prop_mut(d, "Notifies").and_then(|p| p["Value"].as_array_mut()).context("montage has no Notifies")?;
    let is_state = |n: &Value| prop(&n["Value"], "NotifyStateClass").and_then(|p| p["Value"].as_i64()).unwrap_or(0) > 0;
    let mut entry = list.iter().find(|n| is_state(n) == state).or(list.first()).cloned().unwrap_or(dentry.clone());
    {
        let p = &mut entry["Value"];
        set(p, "NotifyName", Value::String(nn.name.clone()));
        set(p, "Notify", serde_json::json!(if state { 0 } else { new }));
        set(p, "NotifyStateClass", serde_json::json!(if state { new } else { 0 }));
        for k in ["NotifyTriggerChance", "TrackIndex", "MontageTickType"] {
            if let (Some(v), Some(_)) = (prop(&dentry["Value"], k).cloned(), prop(p, k)) {
                if let Some(x) = prop_mut(p, k) {
                    *x = v;
                }
            }
        }
        let dur = if state { nn.dur.max(1.0 / 240.0) as f64 } else { 0.0 };
        set(p, "LinkedMontage", serde_json::json!(mexp));
        link(p, &segs, nn.t as f64);
        set(p, "Duration", fl(dur));
        if let Some(el) = prop_mut(p, "EndLink") {
            if state {
                set(&mut el["Value"], "LinkedMontage", serde_json::json!(mexp));
                link(&mut el["Value"], &segs, nn.t as f64 + dur);
            }
        }
    }
    add_name(j, &nn.name);
    let d = montage_props(j)?;
    prop_mut(d, "Notifies").and_then(|p| p["Value"].as_array_mut()).unwrap().push(entry);
    Ok(())
}

/// montages.txt: new montages (a copy of a montage playing another clip), anim table rows pointed at a montage, and
/// trims (the montage plays only from..to, in seconds of the untrimmed montage).
///   new <path> <from montage> <clip|-> [<clip seconds>]
///   row <anim table> <key> <montage>
///   trim <montage> <from> <to>
#[derive(Clone, Debug, PartialEq)]
pub enum MontageOp {
    New { path: String, from: String, clip: String, len: Option<f64> },
    Row { table: String, key: String, montage: String },
    Trim { montage: String, from: f64, to: f64 },
}

impl MontageOp {
    pub fn line(&self) -> String {
        match self {
            MontageOp::New { path, from, clip, len } => {
                format!("new\t{path}\t{from}\t{}{}", if clip.is_empty() { "-" } else { clip }, len.map(|l| format!("\t{l}")).unwrap_or_default())
            }
            MontageOp::Row { table, key, montage } => format!("row\t{table}\t{key}\t{montage}"),
            MontageOp::Trim { montage, from, to } => format!("trim\t{montage}\t{from}\t{to}"),
        }
    }
    fn same_slot(&self, o: &MontageOp) -> bool {
        match (self, o) {
            (MontageOp::New { path: a, .. }, MontageOp::New { path: b, .. }) => a == b,
            (MontageOp::Row { table: a, key: k, .. }, MontageOp::Row { table: b, key: l, .. }) => a == b && k == l,
            (MontageOp::Trim { montage: a, .. }, MontageOp::Trim { montage: b, .. }) => a == b,
            _ => false,
        }
    }
}

pub fn parse_montage_ops(t: &str) -> Vec<MontageOp> {
    t.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            match f.as_slice() {
                ["new", path, from, clip, rest @ ..] => Some(MontageOp::New {
                    path: path.to_string(),
                    from: from.to_string(),
                    clip: if *clip == "-" { String::new() } else { clip.to_string() },
                    len: rest.first().and_then(|s| s.parse().ok()),
                }),
                ["row", table, key, montage] => Some(MontageOp::Row { table: table.to_string(), key: key.to_string(), montage: montage.to_string() }),
                ["trim", montage, from, to] => Some(MontageOp::Trim { montage: montage.to_string(), from: from.parse().ok()?, to: to.parse().ok()? }),
                _ => None,
            }
        })
        .collect()
}

/// add or replace (same new path, or same table + key)
pub fn put_montage_op(ops: &mut Vec<MontageOp>, op: MontageOp) {
    match ops.iter().position(|o| o.same_slot(&op)) {
        Some(i) => ops[i] = op,
        None => ops.push(op),
    }
}

pub fn montage_ops_text(ops: &[MontageOp]) -> String {
    let mut s = String::from("# new <path> <from montage> <clip|-> [<clip seconds>]   |   row <anim table> <key> <montage>   |   trim <montage> <from s> <to s>\n");
    for o in ops {
        s.push_str(&o.line());
        s.push('\n');
    }
    s
}

fn short(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

/// every scalar property called `name` anywhere under `v`
fn scalars_mut<'a>(v: &'a mut Value, name: &str, out: &mut Vec<&'a mut Value>) {
    match v {
        Value::Array(a) => {
            for x in a {
                scalars_mut(x, name, out);
            }
        }
        Value::Object(_) => {
            let hit = v["Name"].as_str() == Some(name) && !matches!(v.get("Value"), Some(Value::Array(_)) | Some(Value::Object(_)));
            if hit {
                out.push(v);
            } else if let Some(x) = v.get_mut("Value") {
                scalars_mut(x, name, out);
            }
        }
        _ => {}
    }
}

fn clip_length(z: &ZenTools, cache: &Path, cs: &[Container], work: &Path, clip: &str) -> Result<f64> {
    let mut j = tojson(z, &legacy(z, cache, cs, clip)?, &work.join(format!("{}.clip.json", short(clip))))?;
    for e in j["Exports"].as_array_mut().into_iter().flatten() {
        let mut v = Vec::new();
        scalars_mut(&mut e["Data"], "SequenceLength", &mut v);
        if let Some(x) = v.first() {
            return Ok(num(&x["Value"]));
        }
    }
    bail!("{clip}: no SequenceLength (give the clip's length in seconds as the last field of its montages.txt line)")
}

/// a copy of montage `from` saved as `path`, playing `clip` (its one segment refit to the clip's length)
fn new_montage(z: &ZenTools, cache: &Path, cs: &[Container], work: &Path, path: &str, from: &str, clip: &str, len: Option<f64>, report: &mut String) -> Result<Value> {
    let (fs, ns) = (short(from), short(path));
    let mut j = tojson(z, &legacy(z, cache, cs, from)?, &work.join(format!("{fs}.template.json")))?;
    j["FolderName"] = Value::String(path.into());
    add_name(&mut j, path);
    let mut renamed = false;
    for e in j["Exports"].as_array_mut().into_iter().flatten() {
        if e["ObjectName"] == fs {
            e["ObjectName"] = Value::String(ns.into());
            renamed = true;
        }
    }
    if !renamed {
        bail!("{from}: no export named {fs}");
    }
    add_name(&mut j, ns);
    if clip.is_empty() {
        report.push_str(&format!("{ns}: new montage, a copy of {fs}\n"));
        return Ok(j);
    }
    let imports = j["Imports"].as_array().context("no Imports")?.clone();
    let seqs: Vec<usize> = imports.iter().enumerate().filter(|(_, i)| i["ClassName"] == "AnimSequence").map(|(n, _)| n).collect();
    let [seq] = seqs.as_slice() else { bail!("{fs} plays {} clips; pick a template that plays one", seqs.len()) };
    let outer = imports[*seq]["OuterIndex"].as_i64().unwrap_or(0);
    let pkg = usize::try_from(-outer - 1).ok().filter(|i| imports.get(*i).is_some_and(|p| p["ClassName"] == "Package")).context("clip import has no package")?;
    let old_clip = imports[pkg]["ObjectName"].as_str().unwrap_or("").to_string();
    j["Imports"][pkg]["ObjectName"] = Value::String(clip.into());
    j["Imports"][*seq]["ObjectName"] = Value::String(short(clip).into());
    add_name(&mut j, clip);
    add_name(&mut j, short(clip));
    let len = match len {
        Some(l) => l,
        None => clip_length(z, cache, cs, work, clip)?,
    };
    let d = montage_props(&mut j)?;
    let mut tracks = prop_mut(d, "SlotAnimTracks").context("no SlotAnimTracks")?.clone();
    let mut v = Vec::new();
    scalars_mut(&mut tracks, "AnimEndTime", &mut v);
    if v.len() != 1 {
        bail!("{fs} has {} anim segments; pick a template with one", v.len());
    }
    v[0]["Value"] = fl(len);
    let mut s = Vec::new();
    scalars_mut(&mut tracks, "AnimStartTime", &mut s);
    let start = s.first().map(|x| num(&x["Value"])).unwrap_or(0.0);
    let mut r = Vec::new();
    scalars_mut(&mut tracks, "AnimPlayRate", &mut r);
    let rate = r.first().map(|x| num(&x["Value"]).abs()).filter(|r| *r > 1e-6).unwrap_or(1.0);
    let mut l = Vec::new();
    scalars_mut(&mut tracks, "LoopingCount", &mut l);
    let loops = l.first().map(|x| num(&x["Value"]).max(1.0)).unwrap_or(1.0);
    let mlen = (len - start).max(0.0) / rate * loops;
    *prop_mut(d, "SlotAnimTracks").unwrap() = tracks;
    let old_len = prop(d, "SequenceLength").map(|p| num(&p["Value"])).unwrap_or(0.0);
    if let Some(p) = prop_mut(d, "SequenceLength") {
        p["Value"] = fl(mlen);
    }
    if let Some(cs) = prop_mut(d, "CompositeSections") {
        let mut v = Vec::new();
        scalars_mut(cs, "SegmentLength", &mut v);
        for x in v {
            x["Value"] = fl(mlen);
        }
        let mut v = Vec::new();
        scalars_mut(cs, "LinkValue", &mut v);
        for x in v {
            let t = num(&x["Value"]);
            if (t - old_len).abs() < 1e-3 || t > mlen {
                x["Value"] = fl(mlen);
            }
        }
    }
    let late = prop(d, "Notifies")
        .and_then(|n| n["Value"].as_array())
        .map(|a| {
            a.iter()
                .filter(|n| {
                    let mut n = (*n).clone();
                    let mut v = Vec::new();
                    scalars_mut(&mut n, "LinkValue", &mut v);
                    v.first().is_some_and(|x| num(&x["Value"]) > mlen + 1e-4)
                })
                .count()
        })
        .unwrap_or(0);
    report.push_str(&format!(
        "{ns}: new montage, a copy of {fs} playing {} ({len:.4}s clip, {mlen:.4}s montage; was {} {old_len:.4}s){}\n",
        short(clip),
        short(&old_clip),
        if late > 0 { format!(" -- {late} notify(s) start past the end, retime or remove them") } else { String::new() }
    ));
    Ok(j)
}

/// trim a montage asset to untrimmed seconds from..to: its one segment plays only that part of the clip, the length
/// and sections refit, and notifies shift by -from (a window cut by an edge is shortened; one wholly outside is
/// dropped, as are instant notifies outside, except those at the montage's start). The same rules as
/// data::Notify::trim, so the app shows what this writes.
fn trim_montage(j: &mut Value, from: f64, to: f64) -> Result<String> {
    let d = montage_props(j)?;
    let old_len = prop(d, "SequenceLength").map(|p| num(&p["Value"])).context("no SequenceLength")?;
    let to = to.min(old_len);
    if from < -1e-6 || to - from < 1e-3 {
        bail!("trim {from:.4}-{to:.4}s is not inside the {old_len:.4}s montage");
    }
    let len = to - from;
    let mut tracks = prop_mut(d, "SlotAnimTracks").context("no SlotAnimTracks")?.clone();
    {
        let g = |tracks: &mut Value, k: &str| -> Vec<f64> {
            let mut v = Vec::new();
            scalars_mut(tracks, k, &mut v);
            v.iter().map(|x| num(&x["Value"])).collect()
        };
        let ends = g(&mut tracks, "AnimEndTime");
        if ends.len() != 1 {
            bail!("the montage plays {} anim segments; trimming handles one", ends.len());
        }
        for k in ["AnimStartTime", "StartPos"] {
            if g(&mut tracks, k).len() != 1 {
                bail!("the montage's segment has no {k} to change");
            }
        }
        let start = g(&mut tracks, "AnimStartTime").first().copied().unwrap_or(0.0);
        let rate = g(&mut tracks, "AnimPlayRate").first().copied().filter(|r| *r != 0.0).unwrap_or(1.0);
        let sp = g(&mut tracks, "StartPos").first().copied().unwrap_or(0.0);
        if rate < 0.0 {
            bail!("the montage plays its clip backwards; trimming handles forward play");
        }
        if g(&mut tracks, "LoopingCount").first().is_some_and(|l| *l > 1.0) {
            bail!("the montage loops its clip; trimming handles a clip played once");
        }
        let seg_end = sp + (ends[0] - start) / rate;
        let lo = sp.max(from).min(seg_end);
        let hi = seg_end.min(to).max(lo);
        let put = |tracks: &mut Value, k: &str, x: f64| {
            let mut v = Vec::new();
            scalars_mut(tracks, k, &mut v);
            for p in v {
                p["Value"] = fl(x);
            }
        };
        put(&mut tracks, "AnimStartTime", start + (lo - sp) * rate);
        put(&mut tracks, "AnimEndTime", start + (hi - sp) * rate);
        put(&mut tracks, "StartPos", (lo - from).max(0.0));
    }
    *prop_mut(d, "SlotAnimTracks").unwrap() = tracks;
    if let Some(p) = prop_mut(d, "SequenceLength") {
        p["Value"] = fl(len);
    }
    let segs = segments(d);
    if let Some(cs) = prop_mut(d, "CompositeSections").and_then(|p| p["Value"].as_array_mut()) {
        for s in cs {
            let v = &mut s["Value"];
            let t = prop(v, "LinkValue").map(|p| num(&p["Value"])).unwrap_or(0.0);
            link(v, &segs, (t - from).clamp(0.0, len));
        }
    }
    let mut gone = Vec::new();
    if let Some(ns) = prop_mut(d, "Notifies").and_then(|p| p["Value"].as_array_mut()) {
        for (i, n) in ns.iter_mut().enumerate() {
            let p = &mut n["Value"];
            let t0 = prop(p, "LinkValue").map(|p| num(&p["Value"])).unwrap_or(0.0);
            let t = t0 - from;
            let dur = prop(p, "Duration").map(|p| num(&p["Value"])).unwrap_or(0.0);
            // an instant notify at the montage's start (setup) stays at the start
            let at_start = dur <= 0.0 && t0 <= 1e-4;
            let out = if dur > 0.0 { t + dur <= 1e-5 || t >= len - 1e-5 } else { !at_start && (t < -1e-4 || t > len + 1e-4) };
            if out {
                gone.push(i);
                continue;
            }
            let a = t.clamp(0.0, len);
            let dur = if dur > 0.0 { ((t + dur).min(len) - a).max(0.0) } else { 0.0 };
            link(p, &segs, a);
            set(p, "Duration", fl(dur));
            if let Some(el) = prop_mut(p, "EndLink") {
                link(&mut el["Value"], &segs, a + dur);
            }
        }
        for i in gone.iter().rev() {
            ns.remove(*i);
        }
    }
    Ok(format!(
        "plays {from:.4}s to {to:.4}s of the {old_len:.4}s montage, now {len:.4}s{}",
        if gone.is_empty() { String::new() } else { format!("; {} notify(s) outside dropped", gone.len()) }
    ))
}

/// the anim table's name -> montage map
fn table_map(j: &mut Value) -> Result<&mut Vec<Value>> {
    for e in j["Exports"].as_array_mut().context("no Exports")? {
        for p in e["Data"].as_array_mut().into_iter().flatten() {
            if p["$type"].as_str().is_some_and(|t| t.contains("MapPropertyData")) {
                let soft = p["Value"].as_array().and_then(|a| a.first()).and_then(|kv| kv[1]["$type"].as_str()).is_some_and(|t| t.contains("SoftObject"));
                if soft {
                    return p["Value"].as_array_mut().context("map");
                }
            }
        }
    }
    bail!("not an anim table (no name -> montage map)")
}

fn table_row(j: &mut Value, key: &str) -> Option<String> {
    table_map(j).ok()?.iter().find(|kv| kv[0]["Value"] == key).and_then(|kv| kv[1]["Value"]["AssetPath"]["PackageName"].as_str().map(String::from))
}

/// point `key` at `montage` (a new row copies the first one's layout); returns the old montage
fn set_row(j: &mut Value, key: &str, montage: &str) -> Result<Option<String>> {
    let m = table_map(j)?;
    let (i, added) = match m.iter().position(|kv| kv[0]["Value"] == key) {
        Some(i) => (i, false),
        None => {
            let mut kv = m.first().context("empty anim table")?.clone();
            kv[0]["Value"] = Value::String(key.into());
            m.push(kv);
            (m.len() - 1, true)
        }
    };
    let ap = &mut m[i][1]["Value"]["AssetPath"];
    let old = if added { None } else { ap["PackageName"].as_str().map(String::from) };
    *ap = serde_json::json!({ "$type": "UAssetAPI.PropertyTypes.Objects.FTopLevelAssetPath, UAssetAPI", "PackageName": montage, "AssetName": short(montage) });
    add_name(j, key);
    add_name(j, montage);
    add_name(j, short(montage));
    Ok(old)
}

#[cfg(test)]
mod montage_op_tests {
    use super::*;
    #[test]
    fn parse_put_text() {
        let mut ops = parse_montage_ops("# c\nnew /Game/a/AM_x /Game/a/AM_y /Game/a/at/at1 1.5\nrow /Game/T k /Game/a/AM_x\n");
        assert_eq!(ops.len(), 2);
        assert_eq!(ops[0], MontageOp::New { path: "/Game/a/AM_x".into(), from: "/Game/a/AM_y".into(), clip: "/Game/a/at/at1".into(), len: Some(1.5) });
        put_montage_op(&mut ops, MontageOp::Row { table: "/Game/T".into(), key: "k".into(), montage: "/Game/a/AM_z".into() });
        assert_eq!(ops.len(), 2);
        let back = parse_montage_ops(&montage_ops_text(&ops));
        assert_eq!(back, ops);
        let kv = |k: &str, m: &str| serde_json::json!([{"Value": k}, {"$type": "SoftObjectPropertyData", "Value": {"AssetPath": {"PackageName": m, "AssetName": "x"}}}]);
        let mut j = serde_json::json!({"NameMap": [], "Exports": [{"Data": [{"$type": "MapPropertyData", "Value": [kv("a", "/Game/A")]}]}]});
        assert_eq!(set_row(&mut j, "a", "/Game/B").unwrap().as_deref(), Some("/Game/A"));
        assert_eq!(set_row(&mut j, "n", "/Game/C").unwrap(), None);
        assert_eq!(table_row(&mut j, "n").as_deref(), Some("/Game/C"));
        assert_eq!(table_row(&mut j, "a").as_deref(), Some("/Game/B"));
    }

    #[test]
    fn trim_line() {
        let mut ops = parse_montage_ops("trim /Game/a/AM_x 0.05 0.75\n");
        assert_eq!(ops, vec![MontageOp::Trim { montage: "/Game/a/AM_x".into(), from: 0.05, to: 0.75 }]);
        put_montage_op(&mut ops, MontageOp::Trim { montage: "/Game/a/AM_x".into(), from: 0.1, to: 0.7 });
        assert_eq!(ops.len(), 1);
        assert_eq!(parse_montage_ops(&montage_ops_text(&ops)), ops);
    }

    #[test]
    fn trim_montage_json() {
        let f = |n: &str, v: f64| serde_json::json!({"Name": n, "Value": fl(v)});
        let link = |t: f64| vec![f("SegmentIndex", 0.0), f("SegmentBeginTime", 0.0), f("SegmentLength", 1.0), f("LinkValue", t)];
        let notify = |t: f64, d: f64| {
            let mut v = link(t);
            v.push(serde_json::json!({"Name": "NotifyName", "Value": "N"}));
            v.push(f("Duration", d));
            v.push(serde_json::json!({"Name": "EndLink", "Value": link(t + d)}));
            serde_json::json!({"Value": v})
        };
        let seg = serde_json::json!([f("StartPos", 0.0), f("AnimStartTime", 0.0), f("AnimEndTime", 1.0), f("AnimPlayRate", 1.0)]);
        let track = serde_json::json!([{"Name": "AnimTrack", "Value": [{"Name": "AnimSegments", "Value": [{"Value": seg}]}]}]);
        let mut j = serde_json::json!({"Exports": [{"Data": [
            {"Name": "SlotAnimTracks", "Value": [{"Value": track}]},
            {"Name": "CompositeSections", "Value": [{"Value": link(0.0)}, {"Value": link(1.0)}]},
            {"Name": "Notifies", "Value": [notify(0.0, 0.0), notify(0.05, 0.0), notify(0.1, 0.3), notify(0.5, 0.0), notify(0.7, 0.3)]},
            {"Name": "SequenceLength", "Value": 1.0}
        ]}]});
        trim_montage(&mut j, 0.2, 0.8).unwrap();
        let back = read_back(&j).unwrap();
        // the instant at 0 stays at the start, the one at 0.05 is cut; the window 0.1+0.3 loses its head,
        // 0.7+0.3 its tail
        let want = [(0.0, 0.0), (0.0, 0.2), (0.3, 0.0), (0.5, 0.1)];
        assert_eq!(back.len(), 4);
        for (g, w) in back.iter().zip(want) {
            assert!((g.1 - w.0).abs() < 1e-9 && (g.2 - w.1).abs() < 1e-9, "{back:?}");
        }
        let d = montage_props(&mut j).unwrap();
        assert!((num(&prop(d, "SequenceLength").unwrap()["Value"]) - 0.6).abs() < 1e-9);
        let s = segments(d);
        assert!((s[0].len - 0.6).abs() < 1e-9);
        let mut v = Vec::new();
        scalars_mut(d, "AnimStartTime", &mut v);
        assert!((num(&v[0]["Value"]) - 0.2).abs() < 1e-9);
    }
}
