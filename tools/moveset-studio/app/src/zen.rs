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
pub fn export(p: &Project, fm: &crate::import::Fmcli, z: &ZenTools, cache: &Path, cs: &[Container], name: &str, log: &dyn Fn(String)) -> Result<(PathBuf, String)> {    let work = p.dir.join("zen");
    let _ = std::fs::remove_dir_all(&work);
    let content = work.join("content");
    std::fs::create_dir_all(&content)?;
    let outd = p.dir.join("out");
    std::fs::create_dir_all(&outd)?;
    let mut by: BTreeMap<&str, BTreeMap<&str, Vec<&Timing>>> = BTreeMap::new();
    for t in &p.timing {
        by.entry(t.montage.as_str()).or_default().entry(t.clip.as_str()).or_default().push(t);
    }
    // moves that play an effect copy: their montage (or clip copy) is repointed below
    for c in &p.fx_copies {
        by.entry(c.montage.as_str()).or_default().entry(c.clip.as_str()).or_default();
    }
    let copies_in = |m: &str, clip: &str| p.fx_copies.iter().filter(move |c| c.montage == m && c.clip == clip).collect::<Vec<_>>();
    let mut report = String::new();
    let mut above = 0;
    let mut based: Vec<String> = Vec::new();
    for (m, assets) in &by {
        for a in std::iter::once(*m).chain(assets.keys().copied().filter(|c| !c.is_empty())) {
            if let Some(c) = crate::modpaks::owner(cs, a) {
                above = above.max(c.order());
                based.push(format!("{} ({})", a.rsplit('/').next().unwrap_or(a), c.name));
            }
        }
    }
    // package -> (expected notifies, expected package imports)
    let mut expect: Vec<(String, Vec<(String, f64, f64)>, Vec<String>)> = Vec::new();
    for (m, assets) in &by {
        let short = m.rsplit('/').next().unwrap_or(m);
        log(format!("montage {short}"));
        let mut mj = tojson(z, &legacy(z, cache, cs, m)?, &work.join(format!("{short}.json")))?;
        for (clip, edits) in assets {
            if clip.is_empty() {
                apply(&mut mj, edits).with_context(|| short.to_string())?;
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
    // effect edits: systems patched in their cooked bytes, material instances through UAssetAPI (fxexport.rs);
    // a system or instance a mod carries is patched from the mod's copy, and the container loads after that mod
    let mi_of = |e: &crate::fxedit::FxEdit| match &e.target {
        crate::fxedit::Target::Mi { mi, .. } => Some(mi.clone()),
        _ => None,
    };
    let pkgs = p.fx.iter().map(|e| crate::fxedit::source(&p.fx_copies, &e.system).to_string()).chain(p.fx.iter().filter_map(mi_of)).chain(p.fx_copies.iter().map(|c| c.from.clone()));
    for pkg in pkgs {
        if let Some(c) = crate::modpaks::owner(cs, &pkg) {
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
    report.push_str(&crate::fxexport::check(&written, &back)?);
    report.push_str(&format!(
        "checked {} package(s) read back exactly\n{} montage(s), {} effect package(s) in {}\n",
        expect.len() + written.len(),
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
