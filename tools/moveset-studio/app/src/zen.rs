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

/// RETOC / UATOOL as given: the executable, or a folder holding it (`<dir>/<exe>`, `<dir>/<name>/<exe>`). Windows
/// can't run a folder ("Access is denied")
fn tool_at(p: &Path, name: &str, exe: &str) -> Option<PathBuf> {
    if p.is_file() {
        return Some(p.to_path_buf());
    }
    if p.is_dir() {
        return [p.join(exe), p.join(name).join(exe)].into_iter().find(|c| c.is_file());
    }
    None
}

/// where retoc and uatool sit when nothing names them: tools/bin (and bin/uatool) of the tools folder, of every folder
/// above the running executable (a copy run from elsewhere in the repo), of the repo this was built from; and the
/// executable's own folder (a shipped bundle)
fn tool_dirs(tools: Option<&Path>) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = tools.into_iter().map(Path::to_path_buf).collect();
    let exe = std::env::current_exe().ok();
    if let Some(e) = &exe {
        roots.extend(e.ancestors().skip(1).map(|a| a.join("tools")));
    }
    roots.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    let mut dirs: Vec<PathBuf> = roots.iter().flat_map(|t| [t.join("bin"), t.join("bin/uatool")]).collect();
    if let Some(d) = exe.as_ref().and_then(|e| e.parent()) {
        dirs.push(d.to_path_buf());
        dirs.push(d.join("uatool"));
    }
    dirs
}

/// where retoc / uatool are looked for: tool_dirs, Studio's own tool folder (Settings > Setup downloads), PATH
fn search_dirs(tools: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = tool_dirs(tools);
    let own = crate::settings::tool_dir();
    dirs.extend([own.join("retoc"), own.join("uatool"), own]);
    dirs.extend(std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default());
    dirs
}

/// `var` (RETOC / UATOOL: the executable or its folder; env or Settings), else the uatool built into this Studio
/// (release builds, embedded.rs), else `name` on the search dirs
fn pick_tool(dirs: &[PathBuf], var: &str, name: &str) -> Result<PathBuf> {
    let setting = crate::settings::var(var).map(PathBuf::from);
    // only unpacked when nothing names one
    let builtin = || if name == "uatool" { crate::embedded::uatool() } else { None };
    choose_tool(dirs, var, name, setting, builtin)
}

/// pick_tool's order, with the setting and the built-in copy passed in (unit-tested)
fn choose_tool(dirs: &[PathBuf], var: &str, name: &str, setting: Option<PathBuf>, builtin: impl FnOnce() -> Option<Result<PathBuf>>) -> Result<PathBuf> {
    let x = if cfg!(windows) { ".exe" } else { "" };
    let exe = format!("{name}{x}");
    match setting {
        // the user's own wins; a bare name (`retoc`) is looked up on the dirs and PATH
        Some(p) => tool_at(&p, name, &exe).or_else(|| (p.components().count() == 1).then(|| exe_in(dirs, &[&p.to_string_lossy(), &format!("{}{x}", p.to_string_lossy())])).flatten()).with_context(|| format!("{var} {}: no {exe} there (give the executable or the folder holding it)", p.display())),
        None => match builtin() {
            Some(r) => r,
            None => exe_in(dirs, &[&exe]).with_context(|| format!("{name} not found (set {var} in Settings, or put it in AJ-ModTools/tools/bin{})", if name == "uatool" { "/uatool" } else { "" })),
        },
    }
}

/// retoc / uatool as export would find them (Settings > Setup shows this)
pub fn locate_tool(var: &str, name: &str) -> Result<PathBuf> {
    pick_tool(&search_dirs(crate::project::tools_dir().as_deref()), var, name)
}

impl ZenTools {
    /// RETOC / UATOOL (the executable or its folder; env or Settings) / MS_AES (Settings) / the game's Paks (roster::paks_dir), else AJ-ModTools/tools/bin
    /// (beside the tools folder, the executable, the repo it sits in, or the one it was built from) and PATH
    pub fn find(fmcli: &Path, tools: Option<&Path>) -> Result<ZenTools> {
        let dirs = search_dirs(tools);
        let retoc = pick_tool(&dirs, "RETOC", "retoc")?;
        let uatool = pick_tool(&dirs, "UATOOL", "uatool")?;
        let (aes, paks) = (crate::settings::aes(), crate::roster::paks_dir(fmcli));
        Ok(ZenTools {
            retoc,
            uatool,
            aes: aes.context("no AES key: set it in Settings > Setup")?,
            paks: paks.context("AJ Paks folder not found: set the game folder in Settings > Setup")?,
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
    // v2: the mount holds every installed mod container (imports into other mods resolve); the sigs of all of them,
    // since a change in any can change the import names
    let want = format!("v2\n{}\n{}", c.sig(), cs.iter().filter(|o| o.utoc != c.utoc).map(|o| o.sig()).collect::<Vec<_>>().join("\n"));
    if !p.is_file() || std::fs::read_to_string(&stamp).ok().as_deref() != Some(want.as_str()) {
        let _ = std::fs::remove_file(&p);
        to_legacy(z, &crate::modpaks::full_mount(cache, &z.paks, c, cs)?, &root, &r, &file)?;
        // the export data must be the mod's (only the import names differ on the container's own mount)
        let alone = cache.join("legacy-mods").join(format!("{}.alone", c.stem()));
        let _ = std::fs::remove_dir_all(&alone);
        to_legacy(z, &crate::modpaks::mod_mount(cache, &z.paks, c)?, &alone, &r, &file)?;
        let uexp = |root: &Path| std::fs::read(root.join(&file).with_extension("uexp")).ok();
        if uexp(&root).is_none() || uexp(&root) != uexp(&alone) {
            bail!("{r}: could not read {}'s copy apart from the game's (retoc kept another one)", c.name);
        }
        let _ = std::fs::remove_dir_all(&alone);
        let _ = std::fs::remove_dir_all(cache.join("_iostore/full").join(c.stem()));
        std::fs::write(&stamp, &want)?;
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
    let Some(notifies) = prop_mut(d, "Notifies").and_then(|p| p["Value"].as_array_mut()) else {
        // a montage with no notifies (the game leaves the list out): nothing to time, new ones make the list
        return if edits.is_empty() { Ok(()) } else { bail!("asset has no Notifies") };
    };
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

/// every FName a UAssetAPI property tree uses (property, struct, type-node and enum names, name values) into the NameMap
fn names_of(j: &mut Value, v: &Value) {
    match v {
        Value::Object(o) => {
            let t = o.get("$type").and_then(|t| t.as_str()).unwrap_or("");
            for (k, x) in o {
                match (k.as_str(), x) {
                    ("Name" | "StructType" | "ArrayType" | "EnumType" | "EnumValue" | "InnerType" | "ValueType", Value::String(n)) => add_name(j, n),
                    ("Value", Value::String(n)) if t.contains("NamePropertyData") || t.contains("EnumPropertyData") => add_name(j, n),
                    _ => names_of(j, x),
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| names_of(j, x)),
        _ => {}
    }
}

/// make sure `name` (and its base when it ends in _N, as FNames store it) is in the asset's NameMap
pub(crate) fn add_name(j: &mut Value, name: &str) {
    let mut want = vec![name.to_string()];
    if let Some((base, n)) = name.rsplit_once('_') {
        // (UE reads a trailing _N as a number when N has no leading zero; "_0" is the number 0)
        if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) && (n == "0" || !n.starts_with('0')) {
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

pub(crate) fn package_imports(j: &Value) -> Vec<String> {
    j["Imports"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| i["ClassName"] == "Package")
        .filter_map(|i| i["ObjectName"].as_str().map(String::from))
        .collect()
}

/// the full name of import `i` (< 0): its outers' names and its own, joined by '.' (`/Game/X/P_y.P_y`)
fn import_path(j: &Value, i: i64) -> String {
    let mut parts = Vec::new();
    let mut at = i;
    for _ in 0..16 {
        let Some(x) = (at < 0).then(|| j["Imports"].get((-at - 1) as usize)).flatten() else { break };
        parts.push(x["ObjectName"].as_str().unwrap_or("?").to_string());
        at = x["OuterIndex"].as_i64().unwrap_or(0);
    }
    parts.reverse();
    parts.join(".")
}

/// retoc writes an import it can't resolve (its package is in no container it read) as `UnknownExport` under
/// `/Engine/UnknownPackage`: the imports that hang under one, by index. Such an asset loses those references in game
/// (a notify's effect never spawns), and import_into would merge all of them into one
pub(crate) fn unresolved(j: &Value) -> Vec<i64> {
    let n = j["Imports"].as_array().map(|a| a.len()).unwrap_or(0) as i64;
    (1..=n).map(|k| -k).filter(|&i| import_path(j, i).starts_with("/Engine/UnknownPackage.")).collect()
}

/// (export name, EffectName, PSTemplate import's full name) of every export that points a PSTemplate at an import
pub(crate) fn effect_refs(j: &Value) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for e in j["Exports"].as_array().into_iter().flatten() {
        let d = &e["Data"];
        let Some(ps) = prop(d, "PSTemplate").and_then(|p| p["Value"].as_i64()).filter(|&i| i < 0) else { continue };
        let en = prop(d, "EffectName").and_then(|p| p["Value"].as_str()).unwrap_or("").to_string();
        out.push((e["ObjectName"].as_str().unwrap_or("").to_string(), en, import_path(j, ps)));
    }
    out
}

pub(crate) fn write_asset(z: &ZenTools, work: &Path, content: &Path, pkg: &str, mut j: Value) -> Result<()> {
    let bad = unresolved(&j);
    if !bad.is_empty() {
        bail!(
            "{pkg}: {} import(s) don't resolve (read as /Engine/UnknownPackage: their package is in neither the game nor \
             the installed mods Studio read), so the game would lose them. Install the mods it needs and export with mods",
            bad.len()
        );
    }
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
/// after the dx rows went in (in memory): the table grew by exactly the new keys, each dx key names its montage, and
/// none of its dx keys shares a DXP_ package with another row (each dx row owns one). Rows this export doesn't add
/// may share one: an installed mod can point two of its own rows at one montage
fn dx_readback(tj: &mut Value, want_len: usize, dx: &[(String, String)]) -> Result<()> {
    let n = table_map(tj)?.len();
    if n != want_len {
        bail!("{n} rows, expected {want_len}");
    }
    for (k, m) in dx {
        let got = table_row(tj, k);
        if got.as_deref() != Some(m.as_str()) {
            bail!("{k} -> {got:?}, expected {m}");
        }
    }
    let mut seen = std::collections::BTreeMap::new();
    for kv in table_map(tj)?.iter() {
        if let (Some(k), Some(m)) = (kv[0]["Value"].as_str(), kv[1]["Value"]["AssetPath"]["PackageName"].as_str()) {
            if m.rsplit('/').next().is_some_and(|s| s.starts_with("DXP_")) {
                if let Some(o) = seen.insert(m.to_string(), k.to_string()) {
                    // a dm row (the valid-name row the game plays) may share a montage with the keyed dx copy
                    let dm = |x: &str| x.rsplit("::").next().unwrap_or(x).starts_with("dm");
                    if dx.iter().any(|d| d.0 == k || d.0 == o) && !dm(k) && !dm(&o) {
                        bail!("{o} and {k} both play {m}");
                    }
                }
            }
        }
    }
    Ok(())
}

/// one installed copy of a table this export adds dx rows to (DX_ENTRIES_PLAN.md): one that loads at or after this
/// export (`their_order >= ours`) and lacks any of our dx rows wins the table in game, so the export is refused
/// (Err: the message); a lower one's own dx rows that our table (`have`: the export's rows) lacks are returned, to warn
/// that its move loses them while this export is installed. `vanilla_base`: the project builds on vanilla
#[allow(clippy::too_many_arguments)]
pub(crate) fn shipper_check(ts: &str, stem: &str, ours: u32, name: &str, their_order: u32, theirs: &[(String, Option<String>)], dx: &[(String, String)], have: &[&str], vanilla_base: bool) -> std::result::Result<Vec<String>, String> {
    if their_order >= ours {
        let lacks: Vec<&str> = dx.iter().filter(|(k, m)| !theirs.iter().any(|(tk, tm)| tk == k && tm.as_deref() == Some(m.as_str()))).map(|d| d.0.as_str()).collect();
        if lacks.is_empty() {
            return Ok(Vec::new());
        }
        return Err(format!(
            "not exported: {name} also ships {ts} and loads after this export ({stem}), so the game uses its table, which lacks {}.\nRebuild with the other project installed: {}, so this export builds on its table and loads after it",
            lacks.join(", "),
            if vanilla_base { format!("set the base to the installed mods (not vanilla) with {name} in") } else { format!("keep {name} installed and export again") }
        ));
    }
    Ok(theirs
        .iter()
        .filter(|(k, _)| crate::dx_num(k).is_some() && !dx.iter().any(|d| d.0 == *k) && !have.contains(&k.as_str()))
        .map(|(k, _)| format!("{k} ({name})"))
        .collect())
}

/// known_tables.txt (`<pak> <PlNN>` lines, .pak/.utoc optional) entries for fighter `pl` not among the installed stems
pub(crate) fn known_missing(known: &str, pl: &str, installed: &[&str]) -> Vec<String> {
    known
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            let (pak, lpl) = (w.next()?, w.next()?);
            let st = pak.trim_end_matches(".pak").trim_end_matches(".utoc");
            (lpl.eq_ignore_ascii_case(pl) && !installed.iter().any(|i| i.eq_ignore_ascii_case(st))).then(|| pak.to_string())
        })
        .collect()
}

/// dx_rows.txt lines for table `t`: `row <table> <key> <montage>` then `package <montage> <container stem>`
pub(crate) fn dx_rows_lines(t: &str, dx: &[(String, String)], stem: &str) -> String {
    let mut s = String::new();
    for (k, m) in dx {
        s.push_str(&format!("row\t{t}\t{k}\t{m}\n"));
    }
    for (_, m) in dx {
        s.push_str(&format!("package\t{m}\t{stem}\n"));
    }
    s
}

/// does the montage end itself: an AN_AnimEnd linked inside (0, length]. sim.rs ends a move on it, and the game's
/// Lua waits on animation.IsFinished(), which a montage without one only reaches if the Lua's own time limit ends it
fn has_anim_end(j: &Value) -> Result<bool> {
    let mut jj = j.clone();
    let len = prop(montage_props(&mut jj)?, "SequenceLength").map(|p| num(&p["Value"])).unwrap_or(f64::INFINITY);
    Ok(read_back(j)?.iter().any(|(n, t, _)| n == "AN_AnimEnd" && *t > 1e-6 && *t <= len + 1e-4))
}

/// does Studio make or cut montage `m` (the AN_AnimEnd rule refuses these without one): a new montage, a DXP_ (dx row)
/// package, or a trimmed one. An existing game or mod montage that is only touched (an effect-placement copy adds a
/// notify; an anim-table row repointed at it) is not: loops and Lua-ended pieces never had an AN_AnimEnd
/// (Deluxe's review of the dx branch)
fn studio_made(m: &str, new: bool, trimmed: bool) -> bool {
    new || trimmed || m.rsplit('/').next().is_some_and(|n| n.starts_with("DXP_"))
}

/// the AN_AnimEnd rule (DX_ENTRIES_PLAN.md, Deluxe's Q2): a montage Studio makes or cuts (studio_made) must end
/// itself, and no edit may lose the AN_AnimEnd the game's copy had; a part the user ticked "ended by Lua" is let
/// through. A touched game montage that never had one is only a warning
fn anim_end_rule(short: &str, made: bool, lua_ended: bool, had: bool, has: bool) -> Result<Option<String>, String> {
    if has || lua_ended {
        return Ok(None);
    }
    if had {
        return Err(format!("{short}: the edit lost its AN_AnimEnd (the game's copy has one)"));
    }
    if made {
        return Err(format!("{short}: no AN_AnimEnd, so the move never ends itself"));
    }
    Ok(Some(format!("{short}: has no AN_AnimEnd (the game's copy has none either; left as it is)")))
}

/// the project's `clip` lines
pub fn clip_ops(ops: &[MontageOp]) -> Vec<crate::animseq::ClipOp> {
    ops.iter().filter_map(|o| if let MontageOp::Clip(c) = o { Some(c.clone()) } else { None }).collect()
}

/// a new montage playing a project clip, with no length given: the clip's
fn fit_news(news: &mut News, lens: &BTreeMap<String, f64>) {
    for n in news.values_mut() {
        if n.2.is_none() {
            if let Some(l) = lens.get(n.1) {
                n.2 = Some(*l);
            }
        }
    }
}

type By<'a> = BTreeMap<&'a str, BTreeMap<&'a str, Vec<&'a Timing>>>;
type News<'a> = BTreeMap<&'a str, (&'a str, &'a str, Option<f64>)>;

/// what export writes, by package: montages (with their edited clips), anim table rows, trims
struct Plan<'a> {
    by: By<'a>,
    news: News<'a>,
    rows: BTreeMap<&'a str, Vec<(&'a str, &'a str)>>,
    trims: BTreeMap<&'a str, (f64, f64)>,
}

fn plan<'a>(p: &'a Project, ops: &'a [MontageOp]) -> Plan<'a> {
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
    let news: BTreeMap<&str, (&str, &str, Option<f64>)> = ops
        .iter()
        .filter_map(|o| match o {
            MontageOp::New { path, from, clip, len } => Some((path.as_str(), (from.as_str(), clip.as_str(), *len))),
            _ => None,
        })
        .collect();
    let mut rows: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for o in ops {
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
    Plan { by, news, rows, trims }
}

/// one montage as export writes it: from the game (or the winning mod's copy), or a new one; the project's timing
/// edits, added notifies and effect repoints; its clips' edited copies (handed to `clip_out`); the trim last.
/// And whether the montage it starts from had an AN_AnimEnd (the AN_AnimEnd rule)
#[allow(clippy::too_many_arguments)]
fn build_montage(
    p: &Project,
    fm: &crate::import::Fmcli,
    z: &ZenTools,
    cache: &Path,
    cs: &[Container],
    work: &Path,
    m: &str,
    assets: &BTreeMap<&str, Vec<&Timing>>,
    news: &News,
    trims: &BTreeMap<&str, (f64, f64)>,
    report: &mut String,
    clip_out: &mut dyn FnMut(String, Value) -> Result<()>,
    log: &dyn Fn(String),
) -> Result<(Value, bool)> {
    let short = m.rsplit('/').next().unwrap_or(m);
    let work = work.to_path_buf();
    let copies_in = |m: &str, clip: &str| p.fx_copies.iter().filter(move |c| c.montage == m && c.clip == clip).collect::<Vec<_>>();
    let mut mj = match news.get(m) {
        Some((from, clip, len)) => new_montage(z, cache, cs, &work, m, from, clip, *len, report).with_context(|| format!("new montage {short}"))?,
        None => tojson(z, &legacy(z, cache, cs, m)?, &work.join(format!("{short}.json")))?,
    };
    let had_end = has_anim_end(&mj)?;
    for (clip, edits) in assets {
        if clip.is_empty() {
            apply(&mut mj, edits).with_context(|| short.to_string())?;
            for nn in p.notifies.iter().filter(|n| n.montage == *m) {
                // a notify copied from a montage this project makes (Duplicate in it): that montage is a copy of
                // the one it was made from, notify for notify, and only that one is in the files export reads
                let mut donor = nn.donor.as_str();
                while let Some((from, clip, _)) = news.get(donor) {
                    if !(clip.is_empty() || *clip == "-") {
                        break;
                    }
                    donor = from;
                }
                let ds = donor.rsplit('/').next().unwrap_or(donor);
                let dj = tojson(z, &legacy(z, cache, cs, donor)?, &work.join(format!("{ds}.donor.json")))?;
                let mut borrowed: Borrowed = Vec::new();
                let mut synth: Vec<(String, Value)> = Vec::new();
                for (k, _) in &nn.params {
                    let Some(crate::project::Seg::Key(top)) = crate::project::parse_path(k).into_iter().next() else { continue };
                    if nn.props.get(&top).is_some() || borrowed.iter().any(|b| b.0 == top) {
                        continue;
                    }
                    let Some(d) = crate::borrow_donor(crate::catalog(&fm.cache), nn, &top) else {
                        if let Some(def) = crate::effect_field(nn, &top).filter(|_| !synth.iter().any(|x| x.0 == top)) {
                            report.push_str(&format!("{short}  {} {top}: written from UE's effect notify fields\n", nn.name));
                            synth.push((top, def));
                        }
                        continue;
                    };
                    let bs = d.asset.rsplit('/').next().unwrap_or(&d.asset);
                    let bj = tojson(z, &legacy(z, cache, cs, &d.asset)?, &work.join(format!("{bs}.borrow.json")))?;
                    report.push_str(&format!("{short}  {} {top}: from {bs} #{} at its class default\n", nn.name, d.idx));
                    borrowed.push((top, bj, d.idx, d.asset.clone()));
                }
                insert_notify(&mut mj, &dj, nn, &borrowed, &synth).with_context(|| format!("{short}: add {} (copy of {ds} #{})", nn.name, nn.donor_idx))?;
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
        clip_out(copy.clone(), cj)?;
        report.push_str(&format!("{short}: clip {cshort} -> own copy {copy}\n"));
    }
    if let Some((from, to)) = trims.get(m) {
        let r = trim_montage(&mut mj, *from, *to).with_context(|| format!("trim {short}"))?;
        report.push_str(&format!("{short}: trimmed: {r}\n"));
    }
    Ok((mj, had_end))
}

/// the open montage `m` exactly as export would write it (--show --exported): built in `<project>/zen-show`, which
/// is removed after. `cs`: the mod containers the export reads (empty for a vanilla-base project)
pub fn exported_montage(p: &Project, fm: &crate::import::Fmcli, z: &ZenTools, cache: &Path, cs: &[Container], m: &str) -> Result<Value> {
    let ops = p.montage_ops();
    let mut pl = plan(p, &ops);
    let lens = crate::animseq::lengths(&p.dir, &clip_ops(&ops), fm)?;
    fit_news(&mut pl.news, &lens);
    let work = p.dir.join("zen-show");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    let none = BTreeMap::new();
    let assets = pl.by.get(m).unwrap_or(&none);
    let mut report = String::new();
    let r = build_montage(p, fm, z, cache, cs, &work, m, assets, &pl.news, &pl.trims, &mut report, &mut |_, _| Ok(()), &|_| {}).map(|r| r.0);
    let _ = std::fs::remove_dir_all(&work);
    r
}

/// a montage's notifies as written: (name, link time, duration), and its length
pub fn written_notifies(j: &Value) -> Result<(Vec<(String, f64, f64)>, f64)> {
    let mut jj = j.clone();
    let len = prop(montage_props(&mut jj)?, "SequenceLength").map(|p| num(&p["Value"])).unwrap_or(0.0);
    Ok((read_back(j)?, len))
}

/// `floor`: containers that only set the number (a hand-made layer's mods, whose packages are read from the layer)
pub fn export(p: &Project, fm: &crate::import::Fmcli, z: &ZenTools, cache: &Path, cs: &[Container], floor: &[Container], name: &str, min_n: u32, log: &dyn Fn(String)) -> Result<(PathBuf, String)> {
    // effect edits on packages the reads can't find are left out (and listed), with the copies made of them: a
    // move then keeps playing the original
    let mut skipped = Vec::new();
    let (fx, fx_copies) = crate::fxexport::resolvable(&p.fx, &p.fx_copies, fm, z, cache, cs, &mut skipped, log);
    let q = Project { fx, fx_copies, ..p.clone() };
    let p = &q;
    let work = p.dir.join("zen");
    let _ = std::fs::remove_dir_all(&work);
    let content = work.join("content");
    std::fs::create_dir_all(&content)?;
    let outd = p.dir.join("out");
    std::fs::create_dir_all(&outd)?;
    let ops = p.montage_ops();
    let Plan { by, mut news, rows, trims } = plan(p, &ops);
    // new clips first: the montages that play them take their lengths
    let clips = crate::animseq::write(&p.dir, &clip_ops(&ops), fm, z, cache, cs, &work, &content, log)?;
    fit_news(&mut news, &clips.iter().map(|c| (c.pkg.clone(), c.seconds)).collect());
    let lua_ended: std::collections::BTreeSet<&str> = ops
        .iter()
        .filter_map(|o| match o {
            MontageOp::LuaEnded { montage } => Some(montage.as_str()),
            _ => None,
        })
        .collect();
    let (mut end_bad, mut end_warn) = (Vec::new(), Vec::new());
    let mut report: String = clips.iter().map(|c| c.report.as_str()).collect();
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
    let mut expect: Vec<(String, Vec<(String, f64, f64)>, Vec<String>, Vec<(String, String, String)>)> = Vec::new();
    for c in &clips {
        expect.push((c.pkg.clone(), Vec::new(), c.imports.clone(), Vec::new()));
    }
    for (m, assets) in &by {
        let short = m.rsplit('/').next().unwrap_or(m);
        log(format!("montage {short}"));
        let mut clip_out = |copy: String, cj: Value| -> Result<()> {
            expect.push((copy.clone(), read_back(&cj)?, package_imports(&cj), effect_refs(&cj)));
            write_asset(z, &work, &content, &copy, cj)
        };
        let (mj, had_end) = build_montage(p, fm, z, cache, cs, &work, m, assets, &news, &trims, &mut report, &mut clip_out, log)?;
        let made = studio_made(m, news.contains_key(m), trims.contains_key(m));
        match anim_end_rule(short, made, lua_ended.contains(m), had_end, has_anim_end(&mj)?) {
            Err(e) => end_bad.push(e),
            Ok(Some(w)) => end_warn.push(w),
            Ok(None) => {}
        }
        expect.push((m.to_string(), read_back(&mj)?, package_imports(&mj), effect_refs(&mj)));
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
    if !end_bad.is_empty() {
        bail!(
            "not exported: these montages would never end the move:\n  {}\nGive each an AN_AnimEnd at its end (Changes: \"Repair end markers\"), or tick \"ended by Lua (time limit)\" on the part when its Lua ends it",
            end_bad.join("\n  ")
        );
    }
    for w in &end_warn {
        report.insert_str(0, &format!("WARNING {w}\n"));
    }
    // anim table rows; the ones with dx keys (new rows, DX_ENTRIES_PLAN.md) are checked against every installed copy
    // of their table below
    let mut dx_tables: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for (t, rs) in &rows {
        let ts = short(t);
        log(format!("anim table {ts}"));
        let mut tj = tojson(z, &legacy(z, cache, cs, t)?, &work.join(format!("{ts}.json")))?;
        let before = table_map(&mut tj).map(|m| m.len()).unwrap_or(0);
        let mut added = 0;
        for (key, m) in rs {
            if !news.contains_key(m) && !p.timing.iter().any(|e| e.montage == *m) && crate::modpaks::owner(cs, m).is_none() && crate::modpaks::owner(floor, m).is_none() {
                log(format!("{ts} {key}: {m} is not new in this project; it must already be in the game or a mod"));
            }
            let old = set_row(&mut tj, key, m).with_context(|| format!("{ts} {key}"))?;
            added += old.is_none() as usize;
            report.push_str(&match old {
                Some(o) => format!("{ts}: {key} -> {} (was {})\n", short(m), short(&o)),
                None => format!("{ts}: + {key} -> {} (new key)\n", short(m)),
            });
        }
        let dx: Vec<(String, String)> = rs.iter().filter(|r| crate::dx_num(r.0).is_some()).map(|r| (r.0.to_string(), r.1.to_string())).collect();
        if !dx.is_empty() {
            dx_readback(&mut tj, before + added, &dx).with_context(|| format!("{ts}: dx rows read back wrong"))?;
            dx_tables.push((t.to_string(), dx));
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
    for pkg in crate::aura::packages(&p.aura).into_iter().chain(crate::camedit::packages(&p.cam)) {
        if let Some(c) = crate::modpaks::owner(cs, &pkg).or_else(|| crate::modpaks::owner(floor, &pkg)) {
            above = above.max(c.order());
            let b = format!("{} ({})", pkg.rsplit('/').next().unwrap_or(&pkg), c.name);
            if !based.contains(&b) {
                based.push(b);
            }
        }
    }
    let mut written = crate::fxexport::write(&p.fx, &p.fx_copies, fm, z, cache, cs, &work, &content, log)?;
    written.extend(crate::aura::write(&p.aura, z, cache, cs, &work, &content, log)?);
    written.extend(crate::camedit::write(&p.cam, z, cache, cs, &work, &content, log)?);
    for w in &written {
        report.push_str(&w.report);
    }
    let n = if above == 0 { 0 } else { crate::modpaks::patch_number_above(above) }.max(min_n);
    let stem = if n == 0 { format!("zzz_{name}_P") } else { format!("zzz_{name}_{n}_P") };
    for f in p.lua_files(None) {
        let t = std::fs::read_to_string(&f).unwrap_or_default();
        for (ln, why) in crate::steps::dx_lint(&t) {
            report.insert_str(0, &format!("WARNING {}:{ln}: {why}\n", f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
        }
    }
    for w in crate::dx_victim_rows(&p.montage_ops()) {
        report.insert_str(0, &format!("WARNING {w}\n"));
    }
    if !dx_tables.is_empty() {
        let all = crate::modpaks::containers(fm, Some(&p.name), log);
        let ours = crate::modpaks::patch_order(&format!("{stem}.pak"));
        let known = std::fs::read_to_string(crate::known_tables_file()).unwrap_or_default();
        let mut dx_txt = String::from("# dx rows this export adds (row <table> <key> <montage>) and where each DXP_ package goes (package <montage> <container>)\n");
        for (t, dx) in &dx_tables {
            let ts = short(t);
            let mut lower_missing = Vec::new();
            for c in all.iter().filter(|c| c.holds(t)) {
                let mut cj = tojson(z, &legacy(z, cache, std::slice::from_ref(c), t)?, &work.join(format!("{ts}.{}.json", c.stem())))?;
                let theirs: Vec<(String, Option<String>)> = table_map(&mut cj)?
                    .iter()
                    .filter_map(|kv| Some((kv[0]["Value"].as_str()?.to_string(), kv[1]["Value"]["AssetPath"]["PackageName"].as_str().map(String::from))))
                    .collect();
                let have: Vec<&str> = rows.get(t.as_str()).map(|r| r.iter().map(|r| &*r.0).collect()).unwrap_or_default();
                match shipper_check(&ts, &stem, ours, &c.name, c.order(), &theirs, dx, &have, cs.is_empty()) {
                    Err(e) => bail!(e),
                    Ok(lost) => lower_missing.extend(lost),
                }
                report.push_str(&format!("{ts}: also shipped by {} (order {}, this export {ours})\n", c.name, c.order()));
            }
            // our table starts from the winning copy, so a lower mod's dx rows are only kept if the winner has them
            for k in &lower_missing {
                report.insert_str(0, &format!("WARNING {ts}: this export's table lacks the dx row {k}; that mod's move loses it while this export is installed\n"));
            }
            let stems: Vec<&str> = all.iter().map(|c| c.stem()).collect();
            for pak in known_missing(&known, ts.rsplit('_').next().unwrap_or(""), &stems) {
                report.insert_str(0, &format!("WARNING {ts}: {pak} (known_tables.txt) also ships this table and isn't installed here; with it installed, rebuild so neither loses the other's rows\n"));
            }
            dx_txt.push_str(&dx_rows_lines(t, dx, &stem));
        }
        std::fs::write(outd.join("dx_rows.txt"), dx_txt)?;
        report.push_str("dx rows listed in out/dx_rows.txt\n");
    }
    let mut seen = std::collections::HashSet::new();
    based.retain(|b| seen.insert(b.clone()));
    if !based.is_empty() {
        report.push_str(&format!("From the installed mods: {}. The container is numbered to load after them.\n", based.join(", ")));
    }
    if !skipped.is_empty() {
        report.insert_str(0, &format!("WARNING: effect edits left out (Studio can't find these in the files it reads now; picked with another Paks folder or mod set?):\n  {}\n\n", skipped.join("\n  ")));
    }
    if crate::import::find_files(&content, "").next().is_none() {
        if skipped.is_empty() {
            bail!("nothing to put in the container");
        }
        // only effect edits, all left out: no container (the DB/Lua pak, if any, still goes)
        report.push_str("No IoStore container: every change it would hold was left out.\n");
        return Ok((PathBuf::new(), report));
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
    for (pkg, want, imports, _) in &expect {
        let short = pkg.rsplit('/').next().unwrap_or(pkg);
        let f = back.join(rel(pkg)?.1);
        if !f.is_file() {
            bail!("{pkg} is missing from the container");
        }
        let bj = tojson(z, &f, &work.join(format!("{short}.back.json")))?;
        let got = if clips.iter().any(|c| c.pkg == *pkg) { Vec::new() } else { read_back(&bj)? };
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
    report.push_str(&crate::animseq::check(&clips, z, &work, &back)?);
    report.push_str(&resolve_check(z, &work, &utoc, &stem, cs, floor, &expect, &back, log)?);
    report.push_str(&format!(
        "checked {} package(s) read back exactly\n{} montage(s), {} effect package(s) in {}\n",
        expect.len() + written.len() + rows.len(),
        by.len(),
        written.len(),
        utoc.display()
    ));
    Ok((utoc, report))
}

/// the readback the game does: the container converted back on a mount of the game + every installed mod + it, so
/// imports into other packages resolve through its header's imported packages as in game. Every import of each
/// montage/clip must resolve, and every notify's PSTemplate must read back as the import the edited asset points
/// it at (the donor's, or the one the edit set)
#[allow(clippy::too_many_arguments)]
fn resolve_check(
    z: &ZenTools,
    work: &Path,
    utoc: &Path,
    stem: &str,
    cs: &[Container],
    floor: &[Container],
    expect: &[(String, Vec<(String, f64, f64)>, Vec<String>, Vec<(String, String, String)>)],
    back: &Path,
    log: &dyn Fn(String),
) -> Result<String> {
    if expect.is_empty() {
        return Ok(String::new());
    }
    log("checking imports against the game and mods".into());
    let mnt = work.join("resolve");
    crate::modpaks::link_game(&z.paks, &mnt)?;
    for c in cs.iter().chain(floor) {
        if c.stem() != stem && !mnt.join(c.utoc.file_name().unwrap_or_default()).exists() {
            crate::modpaks::link_mod(c, &mnt)?;
        }
    }
    for ext in ["utoc", "ucas", "pak"] {
        link_or_copy(&std::fs::canonicalize(utoc.with_extension(ext))?, &mnt.join(format!("{stem}.{ext}")))?;
    }
    let out = work.join("back-full");
    let mut cmd = Command::new(&z.retoc);
    cmd.args(["-a", &z.aes, "to-legacy", "--version", "UE5_4"]);
    for (pkg, ..) in expect {
        cmd.arg("-f").arg(rel(pkg)?.0);
    }
    run(cmd.arg(&mnt).arg(&out)).context("retoc import check")?;
    let mut n = 0;
    for (pkg, _, _, refs) in expect {
        let short = pkg.rsplit('/').next().unwrap_or(pkg);
        let f = rel(pkg)?.1;
        let uexp = |root: &Path| std::fs::read(root.join(&f).with_extension("uexp")).ok();
        if uexp(&out).is_none() || uexp(&out) != uexp(back) {
            bail!("{short}: another installed mod's copy loads above this export's (the game would not use this one)");
        }
        let bj = tojson(z, &out.join(&f), &work.join(format!("{short}.full.json")))?;
        let bad = unresolved(&bj);
        if !bad.is_empty() {
            bail!(
                "{short}: {} import(s) don't resolve in game (the container header's imported packages miss their package); \
                 first: {}",
                bad.len(),
                import_path(&bj, bad[0])
            );
        }
        let got = effect_refs(&bj);
        let diff: Vec<String> = refs
            .iter()
            .filter(|r| !got.contains(r))
            .map(|(e, en, ps)| {
                let now = got.iter().find(|g| g.0 == *e).map(|g| g.2.as_str()).unwrap_or("nothing");
                format!("{e} (EffectName {en}): PSTemplate should be {ps}, reads back as {now}")
            })
            .collect();
        if !diff.is_empty() {
            bail!("{short}: effect notifies read back with the wrong PSTemplate:\n  {}", diff.join("\n  "));
        }
        n += refs.len();
    }
    Ok(format!("imports: every import of the {} package(s) resolves with the game and mods; {n} effect notify PSTemplate(s) read back as set\n", expect.len()))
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
    // an unticked cancel: the list entry goes
    if val == crate::project::DROP {
        let Some((crate::project::Seg::Idx(i), head)) = segs.split_last() else { bail!("{path}: drop needs a list entry ([N])") };
        let a = prop_path(data, head)?["Value"].as_array_mut().context("not a list")?;
        if *i >= a.len() {
            bail!("{path}: no entry [{i}] to drop");
        }
        a.remove(*i);
        return Ok(());
    }
    // a field of a Vector / Rotator struct (LocationOffset.X, RotationOffset.Yaw): UAssetAPI keeps the fields in
    // one FVector / FRotator value, not as properties
    if let Some((crate::project::Seg::Key(f), head)) = segs.split_last() {
        if !head.is_empty() {
            if let Ok(sp) = prop_path(data, head) {
                if let Some(inner) = sp["Value"].get_mut(0).map(|x| &mut x["Value"]).filter(|x| x.get(f.as_str()).is_some() && x.get("$type").is_some()) {
                    inner[f.as_str()] = fl(val.parse::<f64>().with_context(|| format!("{path}: not a number"))?);
                    return Ok(());
                }
            }
        }
    }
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
            let pkg = val.split('.').next().unwrap_or(val);
            if !pkg.starts_with("/Game/") {
                bail!("{path}: give a /Game/... path");
            }
            let (cpkg, cname) = match j["Imports"].get((-cur - 1).max(0) as usize).filter(|_| cur < 0) {
                Some(ci) => (ci["ClassPackage"].as_str().unwrap_or("").to_string(), ci["ClassName"].as_str().unwrap_or("").to_string()),
                // an empty slot (an effect notify with no effect yet): the class from the asset's name
                None => {
                    let name = pkg.rsplit('/').next().unwrap_or(pkg);
                    if name.starts_with("NS_") {
                        ("/Script/Niagara".to_string(), "NiagaraSystem".to_string())
                    } else if name.starts_with("P_") || name.starts_with("PS_") {
                        ("/Script/Engine".to_string(), "ParticleSystem".to_string())
                    } else {
                        bail!("{path}: the copied notify names no asset here, and {name} isn't an effect (NS_ / P_ / PS_)");
                    }
                }
            };
            p["Value"] = serde_json::json!(object_import(j, pkg, &cpkg, &cname)?);
        }
        "VectorPropertyData" | "StructPropertyData" => bail!("{path}: set its fields (e.g. {path}.X)"),
        _ => bail!("{path}: {short} values can't be set yet"),
    }
    Ok(())
}

/// append notify `nn` to the montage `j`: a copy of the donor asset's notify object (its class and template imported
/// when the montage lacks them) and a Notifies entry linked at nn.t
/// a borrowed property put back to its class default (UE saves only non-default properties, so the one it was taken
/// from differs): floats 0 (1 for a scale), bools flipped, names None, objects null
fn to_default(v: &mut Value, scale: bool) {
    let scale = scale || v.get("Name").and_then(|n| n.as_str()).is_some_and(|n| n.contains("Scale"));
    let ty = v.get("$type").and_then(|t| t.as_str()).unwrap_or("").to_string();
    let short = ty.split(',').next().unwrap_or("").rsplit('.').next().unwrap_or("").to_string();
    match short.as_str() {
        "FVector" | "FRotator" | "FVector2D" | "FVector4" => {
            for f in ["X", "Y", "Z", "W", "Pitch", "Yaw", "Roll"] {
                if v.get(f).is_some() {
                    v[f] = if scale { serde_json::json!(1.0) } else { fl(0.0) };
                }
            }
            return;
        }
        "FloatPropertyData" | "DoublePropertyData" => v["Value"] = if scale { serde_json::json!(1.0) } else { fl(0.0) },
        "IntPropertyData" | "Int8PropertyData" | "Int16PropertyData" | "Int64PropertyData" | "UInt32PropertyData" => v["Value"] = serde_json::json!(0),
        "BoolPropertyData" => v["Value"] = Value::Bool(!v["Value"].as_bool().unwrap_or(false)),
        "NamePropertyData" => v["Value"] = Value::String("None".into()),
        "ObjectPropertyData" | "SoftObjectPropertyData" => {
            if v["Value"].is_i64() {
                v["Value"] = serde_json::json!(0);
            }
        }
        _ => {}
    }
    match v {
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                if k != "PropertyTypeName" {
                    to_default(x, scale);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| to_default(x, scale)),
        _ => {}
    }
}

/// the notify object (export) behind notify `idx` of an anim asset's json
fn notify_object(donor: &Value, idx: usize, what: &str) -> Result<Value> {
    let mut dj = donor.clone();
    let dd = montage_props(&mut dj)?;
    let dentry = prop(dd, "Notifies").and_then(|p| p["Value"].as_array()).and_then(|a| a.get(idx)).cloned().with_context(|| format!("{what}: no notify #{idx}"))?;
    let r = |k: &str| prop(&dentry["Value"], k).and_then(|p| p["Value"].as_i64()).unwrap_or(0);
    let ei = if r("NotifyStateClass") > 0 { r("NotifyStateClass") } else { r("Notify") };
    if ei <= 0 {
        bail!("{what} #{idx}: the notify has no object to copy");
    }
    donor["Exports"].get((ei - 1) as usize).cloned().with_context(|| format!("{what} #{idx}: notify object missing"))
}

/// properties of `nn` its donor doesn't save, each from another cached notify of its class (crate::borrow_donor):
/// (property, that asset's json, its notify index, where from)
pub(crate) type Borrowed = Vec<(String, Value, usize, String)>;

/// a new UAssetAPI property `key` from its class default in fmcli form (crate::effect_field): a Vector / Rotator
/// struct, a bool or a name
fn synth_prop(j: &mut Value, key: &str, def: &Value) -> Result<Value> {
    use serde_json::json;
    let node = |n: &str, c: i64| json!({"$type": "UAssetAPI.UnrealTypes.FPropertyTypeNameNode, UAssetAPI", "Name": n, "InnerCount": c});
    let head = |ty: &str, tn: Vec<Value>| {
        json!({"$type": format!("UAssetAPI.PropertyTypes.{ty}, UAssetAPI"), "Name": key, "ArrayIndex": 0, "PropertyGuid": null, "IsZero": false,
               "PropertyTagFlags": "None", "PropertyTypeName": tn, "PropertyTagExtensions": "NoExtension"})
    };
    add_name(j, key);
    let p = match def {
        Value::Object(o) => {
            let (st, inner, fty) = if o.contains_key("Pitch") { ("Rotator", "RotatorPropertyData", "FRotator") } else { ("Vector", "VectorPropertyData", "FVector") };
            for n in ["StructProperty", st, "/Script/CoreUObject"] {
                add_name(j, n);
            }
            let mut fv = json!({"$type": format!("UAssetAPI.UnrealTypes.{fty}, UAssetAPI")});
            for (k, v) in o {
                fv[k] = fl(v.as_f64().unwrap_or(0.0));
            }
            let mut iv = head(&format!("Structs.{inner}"), vec![]);
            iv["PropertyTypeName"] = Value::Null;
            iv["Value"] = fv;
            let mut p = head("Structs.StructPropertyData", vec![node("StructProperty", 1), node(st, 1), node("/Script/CoreUObject", 0)]);
            let o = p.as_object_mut().unwrap();
            o.insert("StructType".into(), json!(st));
            o.insert("SerializeNone".into(), json!(true));
            o.insert("StructGUID".into(), json!("{00000000-0000-0000-0000-000000000000}"));
            o.insert("SerializationControl".into(), json!("NoExtension"));
            o.insert("Operation".into(), json!("None"));
            o.insert("PropertyTagFlags".into(), json!("HasBinaryOrNativeSerialize"));
            o.insert("Value".into(), json!([iv]));
            p
        }
        Value::Bool(b) => {
            add_name(j, "BoolProperty");
            let mut p = head("Objects.BoolPropertyData", vec![node("BoolProperty", 0)]);
            p["Value"] = json!(b);
            p
        }
        Value::String(s) => {
            add_name(j, "NameProperty");
            add_name(j, s);
            let mut p = head("Objects.NamePropertyData", vec![node("NameProperty", 0)]);
            p["Value"] = json!(s);
            p
        }
        _ => bail!("{key}: can't write a {def} yet"),
    };
    Ok(p)
}

fn insert_notify(j: &mut Value, donor: &Value, nn: &crate::project::NewNotify, borrowed: &Borrowed, synth: &[(String, Value)]) -> Result<()> {
    let names: std::collections::HashSet<String> = donor["NameMap"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
    // donor entry and its notify object
    let mut dj = donor.clone();
    let dd = montage_props(&mut dj)?;
    let dentry = prop(dd, "Notifies")
        .and_then(|p| p["Value"].as_array())
        .and_then(|a| a.get(nn.donor_idx))
        .cloned()
        .with_context(|| format!("{}: no notify #{}", nn.donor, nn.donor_idx))?;
    // a montage with no notifies has no Notifies list (the game's AM_co023_Fall): the donor's, emptied, after the
    // property it follows in the donor
    let order: Vec<String> = dd.as_array().into_iter().flatten().filter_map(|p| p["Name"].as_str().map(String::from)).collect();
    let tmpl = prop(dd, "Notifies").cloned();
    let made = {
        let d = montage_props(j)?;
        if prop(d, "Notifies").is_none() {
            let mut np = tmpl.context("the donor has no Notifies list")?;
            np["Value"] = serde_json::json!([]);
            let list = d.as_array_mut().context("montage has no properties")?;
            let at = order
                .iter()
                .position(|n| n == "Notifies")
                .and_then(|i| order[..i].iter().rev().find_map(|n| list.iter().position(|p| p["Name"] == n.as_str())))
                .map(|i| i + 1)
                .unwrap_or(0);
            list.insert(at, np);
            true
        } else {
            false
        }
    };
    if made {
        // the list's tag and the entry it starts from (the donor's) name properties this montage never had
        let list = prop(montage_props(j)?, "Notifies").cloned().unwrap_or(Value::Null);
        names_of(j, &list);
        names_of(j, &dentry);
    }
    let r = |k: &str| prop(&dentry["Value"], k).and_then(|p| p["Value"].as_i64()).unwrap_or(0);
    let (state, ei) = if r("NotifyStateClass") > 0 { (true, r("NotifyStateClass")) } else { (false, r("Notify")) };
    if ei <= 0 {
        bail!("{} #{}: the notify has no object to copy", nn.donor, nn.donor_idx);
    }
    let dexp = donor["Exports"].get((ei - 1) as usize).cloned().context("donor notify object missing")?;
    // the donor montage the game loads must still have this notify at that index (another mod's version of it can
    // differ): never copy some other notify in its place
    let dc = dexp["ClassIndex"].as_i64().filter(|c| *c < 0).and_then(|c| donor["Imports"][(-c - 1) as usize]["ObjectName"].as_str()).unwrap_or("");
    let notify_class = |s: &str| s.starts_with("AN_") || s.starts_with("ANS_");
    if notify_class(dc) && notify_class(&nn.name) && dc != nn.name {
        bail!(
            "{} #{} is a {dc} in the version of it the game loads, not the {} this was copied from (a mod changed that montage): add it again from a notify of this move or a class name",
            nn.donor,
            nn.donor_idx,
            nn.name
        );
    }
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
    let class_of = |doc: &Value, e: &Value| -> String {
        let c = e["ClassIndex"].as_i64().unwrap_or(0);
        if c < 0 { doc["Imports"][(-c - 1) as usize]["ObjectName"].as_str().unwrap_or("").to_string() } else { String::new() }
    };
    let want = class_of(donor, &dexp);
    for (key, bj, bidx, from) in borrowed {
        if prop(&data, key).is_some() {
            continue;
        }
        let bexp = notify_object(bj, *bidx, from)?;
        if class_of(bj, &bexp) != want {
            bail!("{key}: {from} is a {}, not a {want}", class_of(bj, &bexp));
        }
        let mut p = prop(&bexp["Data"], key).cloned().with_context(|| format!("{from} #{bidx} doesn't set {key}"))?;
        let bnames: std::collections::HashSet<String> = bj["NameMap"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
        carry(j, bj, &bnames, &mut p, mexp)?;
        to_default(&mut p, false);
        if p["$type"].as_str().is_some_and(|t| t.contains("NamePropertyData")) {
            add_name(j, "None");
        }
        data.as_array_mut().context("notify object has no properties")?.push(p);
    }
    for (key, def) in synth {
        if prop(&data, key).is_none() {
            let p = synth_prop(j, key, def)?;
            data.as_array_mut().context("notify object has no properties")?.push(p);
        }
    }
    for (k, v) in &nn.params {
        set_param(j, &mut data, k, v).with_context(|| format!("{}: {k}={v}", nn.name))?;
    }
    // the copy plays the donor's effect unless the edit set or borrowed PSTemplate
    let ps = |doc: &Value, d: &Value| prop(d, "PSTemplate").and_then(|p| p["Value"].as_i64()).filter(|&i| i < 0).map(|i| import_path(doc, i));
    if !nn.params.iter().any(|(k, _)| k == "PSTemplate") && !borrowed.iter().any(|b| b.0 == "PSTemplate") {
        let (was, now) = (ps(donor, &dexp["Data"]), ps(j, &data));
        if was != now {
            bail!("{} #{}: the copy's PSTemplate is {now:?}, the donor's {was:?}", nn.donor, nn.donor_idx);
        }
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
///   clip <package> <file.ueanim> [<donor clip>|-] [root|noroot]   (a new clip, animseq.rs)
#[derive(Clone, Debug, PartialEq)]
pub enum MontageOp {
    New { path: String, from: String, clip: String, len: Option<f64> },
    Row { table: String, key: String, montage: String },
    Trim { montage: String, from: f64, to: f64 },
    /// the user's tick "ended by Lua (time limit)": the montage may go out without an AN_AnimEnd (export checks it)
    LuaEnded { montage: String },
    /// a new clip written without Unreal from a project .ueanim (animseq.rs)
    Clip(crate::animseq::ClipOp),
}

impl MontageOp {
    pub fn line(&self) -> String {
        match self {
            MontageOp::New { path, from, clip, len } => {
                format!("new\t{path}\t{from}\t{}{}", if clip.is_empty() { "-" } else { clip }, len.map(|l| format!("\t{l}")).unwrap_or_default())
            }
            MontageOp::Row { table, key, montage } => format!("row\t{table}\t{key}\t{montage}"),
            MontageOp::Trim { montage, from, to } => format!("trim\t{montage}\t{from}\t{to}"),
            MontageOp::LuaEnded { montage } => format!("luaend\t{montage}"),
            MontageOp::Clip(c) => format!("clip\t{}\t{}\t{}\t{}", c.path, c.file, if c.donor.is_empty() { "-" } else { &c.donor }, if c.root_motion { "root" } else { "noroot" }),
        }
    }
    fn same_slot(&self, o: &MontageOp) -> bool {
        match (self, o) {
            (MontageOp::New { path: a, .. }, MontageOp::New { path: b, .. }) => a == b,
            (MontageOp::Row { table: a, key: k, .. }, MontageOp::Row { table: b, key: l, .. }) => a == b && k == l,
            (MontageOp::Trim { montage: a, .. }, MontageOp::Trim { montage: b, .. }) => a == b,
            (MontageOp::LuaEnded { montage: a }, MontageOp::LuaEnded { montage: b }) => a == b,
            (MontageOp::Clip(a), MontageOp::Clip(b)) => a.path == b.path,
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
                ["luaend", montage] => Some(MontageOp::LuaEnded { montage: montage.to_string() }),
                ["clip", path, file, rest @ ..] => Some(MontageOp::Clip(crate::animseq::ClipOp {
                    path: path.to_string(),
                    file: file.to_string(),
                    donor: rest.first().filter(|d| **d != "-").map(|d| d.to_string()).unwrap_or_default(),
                    root_motion: rest.get(1) != Some(&"noroot"),
                })),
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
    let mut s = String::from("# new <path> <from montage> <clip|-> [<clip seconds>]   |   row <anim table> <key> <montage>   |   trim <montage> <from s> <to s>   |   luaend <montage> (ended by Lua, no AN_AnimEnd needed)   |   clip <package> <file.ueanim> [<donor clip>|-] [root|noroot] (a new clip, no Unreal)\n");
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
/// dropped, as are instant notifies outside, except those at the montage's start, and AN_AnimEnd, which moves to the
/// end: it finishes the part in the game). The same rules as data::Notify::trim, so the app shows what this writes.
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
    let mut ended = false;
    if let Some(np) = prop_mut(d, "Notifies") {
        // uatool writes an empty struct array from its DummyStruct (the element type): keep one entry for it
        if np["DummyStruct"].is_null() {
            if let Some(first) = np["Value"].as_array().and_then(|a| a.first()).cloned() {
                np["DummyStruct"] = first;
            }
        }
    }
    if let Some(ns) = prop_mut(d, "Notifies").and_then(|p| p["Value"].as_array_mut()) {
        for (i, n) in ns.iter_mut().enumerate() {
            let p = &mut n["Value"];
            let t0 = prop(p, "LinkValue").map(|p| num(&p["Value"])).unwrap_or(0.0);
            let t = t0 - from;
            let dur = prop(p, "Duration").map(|p| num(&p["Value"])).unwrap_or(0.0);
            // an instant notify at the montage's start (setup) stays at the start
            let at_start = dur <= 0.0 && t0 <= 1e-4;
            let out = if dur > 0.0 { t + dur <= 1e-5 || t >= len - 1e-5 } else { !at_start && (t < -1e-4 || t > len + 1e-4) };
            let end_marker = dur <= 0.0 && prop(p, "NotifyName").and_then(|v| v["Value"].as_str()) == Some("AN_AnimEnd");
            if out && end_marker {
                // the part's end in the game: keep it, at the new end
                link(p, &segs, len);
                ended = true;
                continue;
            }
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
        if gone.is_empty() { String::new() } else { format!("; {} notify(s) outside dropped", gone.len()) },
    ) + if ended { "; AN_AnimEnd moved to the end" } else { "" })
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
    fn dx_rows_and_end_rule() {
        let mut ops = parse_montage_ops("luaend /Game/a/DXP_Pl02_dx000_Melee2\n");
        assert_eq!(ops, vec![MontageOp::LuaEnded { montage: "/Game/a/DXP_Pl02_dx000_Melee2".into() }]);
        put_montage_op(&mut ops, MontageOp::LuaEnded { montage: "/Game/a/DXP_Pl02_dx000_Melee2".into() });
        assert_eq!(parse_montage_ops(&montage_ops_text(&ops)), ops);
        // made or cut and no AN_AnimEnd: refused; lost one: refused; ticked: through; untouched-style warning
        assert!(anim_end_rule("x", true, false, false, false).is_err());
        assert!(anim_end_rule("x", false, false, true, false).is_err());
        assert_eq!(anim_end_rule("x", true, true, true, false), Ok(None));
        assert_eq!(anim_end_rule("x", true, false, false, true), Ok(None));
        assert!(matches!(anim_end_rule("x", false, false, false, false), Ok(Some(_))));
        // read back: the table grew by the new key, which names its montage; two keys on one DXP_ package fail
        let kv = |k: &str, m: &str| serde_json::json!([{"Value": k}, {"$type": "SoftObjectPropertyData", "Value": {"AssetPath": {"PackageName": m, "AssetName": "x"}}}]);
        let mut j = serde_json::json!({"NameMap": [], "Exports": [{"Data": [{"$type": "MapPropertyData", "Value": [kv("at000", "/Game/A")]}]}]});
        let d = "/Game/a/DXP_Pl02_dx000_Melee2";
        set_row(&mut j, "dx000_Melee2", d).unwrap();
        let dx = vec![("dx000_Melee2".to_string(), d.to_string())];
        dx_readback(&mut j, 2, &dx).unwrap();
        assert!(dx_readback(&mut j, 3, &dx).is_err());
        set_row(&mut j, "dx001_Melee3", d).unwrap();
        assert!(dx_readback(&mut j, 3, &dx).unwrap_err().to_string().contains("both play"));
        // two rows the export doesn't add may share one (an installed mod's rows)
        set_row(&mut j, "dx001_Melee3", "/Game/a/DXP_Pl02_victim").unwrap();
        set_row(&mut j, "dm200", "/Game/a/DXP_Pl02_victim").unwrap();
        dx_readback(&mut j, 4, &dx).unwrap();
        // a dx row this export adds and a dm row on the same montage is the keyed-copy pattern: allowed
        let v = "/Game/a/DXP_Pl02_dx004_RisingPU_Victim";
        set_row(&mut j, "dx004_RisingPU_Victim", v).unwrap();
        set_row(&mut j, "dm200_Confirm", v).unwrap();
        let dx2 = vec![("dx004_RisingPU_Victim".to_string(), v.to_string())];
        dx_readback(&mut j, 6, &dx2).unwrap();
    }

    #[test]
    fn anim_end_rule_cases_from_review() {
        let game = "/Game/Character/Player/Pl02/Animation/AM_pu000_Loop";
        // an effect-placement copy only: a game montage that never had AN_AnimEnd is touched, not made: a warning
        let made = studio_made(game, false, false);
        assert!(!made);
        assert!(matches!(anim_end_rule("pu000", made, false, false, false), Ok(Some(w)) if w.contains("has none either")));
        // an anim-table row repointed at an existing, untouched game montage with no AN_AnimEnd: a warning too
        assert!(matches!(anim_end_rule("pu000", studio_made(game, false, false), false, false, false), Ok(Some(_))));
        // new, DXP_ or trimmed with no AN_AnimEnd: refused
        for (m, new, trim) in [(game, true, false), (game, false, true), ("/Game/Character/Player/Pl02/Animation/DXP_Pl02_dx000_Melee2", false, false)] {
            let made = studio_made(m, new, trim);
            assert!(made);
            assert!(anim_end_rule("x", made, false, false, false).is_err());
        }
        // an edit that loses the game's AN_AnimEnd stays refused, made or not (an fx copy on a montage that had one)
        let e = anim_end_rule("at000", studio_made(game, false, false), false, true, false).unwrap_err();
        assert!(e.contains("lost its AN_AnimEnd"), "{e}");
    }

    #[test]
    fn dx_table_shippers_known_list_and_rows() {
        use crate::modpaks::{owner, winner_first, Container};
        // the table the export starts from: the installed copy that loads last (owner of the winner-first list)
        let t = "/Game/Character/Common/AnimTable/DA_AnimTable_Pl02";
        let mut cs = vec![Container::for_test("zzz_Lo_P.pak", &[t], "a"), Container::for_test("zzz_Hi_2_P.pak", &[t], "b"), Container::for_test("zzz_Other_9_P.pak", &["/Game/X"], "c")];
        winner_first(&mut cs);
        assert_eq!(owner(&cs, t).map(|c| c.name.as_str()), Some("zzz_Hi_2_P.pak"));
        // a shipper at or above this export that lacks our dx row: refused; one that has it: fine
        let dx = vec![("dx000_Melee2".to_string(), "/Game/P/DXP_Pl02_dx000_Melee2".to_string())];
        let none: Vec<(String, Option<String>)> = vec![("at000".into(), Some("/Game/A".into()))];
        for order in [300, 400] {
            let e = shipper_check("DA_AnimTable_Pl02", "zzz_Me_2_P", 300, "zzz_Hi_2_P", order, &none, &dx, &[], false).unwrap_err();
            assert!(e.contains("loads after this export") && e.contains("dx000_Melee2") && e.contains("keep zzz_Hi_2_P installed"), "{e}");
        }
        assert!(shipper_check("t", "s", 300, "zzz_Hi_2_P", 300, &none, &dx, &[], true).unwrap_err().contains("not vanilla"));
        let has = vec![("dx000_Melee2".to_string(), Some(dx[0].1.clone()))];
        assert_eq!(shipper_check("t", "s", 300, "n", 300, &has, &dx, &[], false), Ok(vec![]));
        // the same key on another montage is not ours
        let other = vec![("dx000_Melee2".to_string(), Some("/Game/P/Else".to_string()))];
        assert!(shipper_check("t", "s", 300, "n", 300, &other, &dx, &[], false).is_err());
        // a lower shipper's own dx rows that our table lacks: warned, unless the export keeps them
        let lower = vec![("dx005_Jab2".to_string(), Some("/Game/P/DXP_x".to_string())), ("at000".to_string(), None)];
        assert_eq!(shipper_check("t", "s", 300, "zzz_Lo_P", 100, &lower, &dx, &[], false), Ok(vec!["dx005_Jab2 (zzz_Lo_P)".to_string()]));
        assert_eq!(shipper_check("t", "s", 300, "zzz_Lo_P", 100, &lower, &dx, &["dx005_Jab2"], false), Ok(vec![]));
        // known_tables.txt: shippers of this fighter that aren't installed
        let known = "# header\nzzz_A_P Pl02\nzzz_B_9_P.pak pl02\nzzz_C_P Pl13\n\n";
        assert_eq!(known_missing(known, "Pl02", &["zzz_a_p"]), vec!["zzz_B_9_P.pak".to_string()]);
        assert!(known_missing(known, "Pl222", &[]).is_empty());
        // dx_rows.txt: the row, then the DXP_ package and the container it goes in
        assert_eq!(
            dx_rows_lines(t, &dx, "zzz_Me_2_P"),
            format!("row\t{t}\tdx000_Melee2\t/Game/P/DXP_Pl02_dx000_Melee2\npackage\t/Game/P/DXP_Pl02_dx000_Melee2\tzzz_Me_2_P\n")
        );
        // the real list parses (every line a <pak> <PlNN> pair)
        let real = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../known_tables.txt")).unwrap();
        let pairs: Vec<&str> = real.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')).collect();
        assert!(pairs.len() >= 200 && pairs.iter().all(|l| l.split_whitespace().nth(1).is_some_and(|p| p.starts_with("Pl"))));
    }

    #[test]
    fn montage_without_notifies() {
        // the game leaves an empty Notifies list out: timing nothing is fine, timing something isn't
        let mut j = serde_json::json!({"NameMap": ["SlotAnimTracks"], "Exports": [{"Data": [{"Name": "SlotAnimTracks", "Value": []}]}]});
        assert!(apply(&mut j, &[]).is_ok());
        // a new list's names: properties, struct and type-node names, enum and name values
        let entry = serde_json::json!({"$type": "StructPropertyData", "StructType": "AnimNotifyEvent", "Name": "Notifies", "Value": [
            {"$type": "BytePropertyData", "EnumType": "EMontageNotifyTickType", "EnumValue": "EMontageNotifyTickType::Queued", "Name": "MontageTickType", "PropertyTypeName": [{"Name": "ByteProperty"}]},
            {"$type": "NamePropertyData", "Name": "NotifyName", "Value": "ANS_X"},
            {"$type": "FloatPropertyData", "Name": "Duration", "Value": "+0"}]});
        names_of(&mut j, &entry);
        let map: Vec<&str> = j["NameMap"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        for n in ["AnimNotifyEvent", "Notifies", "EMontageNotifyTickType", "EMontageNotifyTickType::Queued", "MontageTickType", "ByteProperty", "NotifyName", "ANS_X", "Duration"] {
            assert!(map.contains(&n), "{n} missing: {map:?}");
        }
        assert!(!map.contains(&"+0") && !map.iter().any(|n| n.contains("PropertyData")));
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
        let named = |name: &str, t: f64, d: f64| {
            let mut v = link(t);
            v.push(serde_json::json!({"Name": "NotifyName", "Value": name}));
            v.push(f("Duration", d));
            v.push(serde_json::json!({"Name": "EndLink", "Value": link(t + d)}));
            serde_json::json!({"Value": v})
        };
        let notify = |t: f64, d: f64| named("N", t, d);
        let seg = serde_json::json!([f("StartPos", 0.0), f("AnimStartTime", 0.0), f("AnimEndTime", 1.0), f("AnimPlayRate", 1.0)]);
        let track = serde_json::json!([{"Name": "AnimTrack", "Value": [{"Name": "AnimSegments", "Value": [{"Value": seg}]}]}]);
        let mut j = serde_json::json!({"Exports": [{"Data": [
            {"Name": "SlotAnimTracks", "Value": [{"Value": track}]},
            {"Name": "CompositeSections", "Value": [{"Value": link(0.0)}, {"Value": link(1.0)}]},
            {"Name": "Notifies", "Value": [notify(0.0, 0.0), notify(0.05, 0.0), notify(0.1, 0.3), notify(0.5, 0.0), notify(0.7, 0.3), named("AN_AnimEnd", 0.95, 0.0)]},
            {"Name": "SequenceLength", "Value": 1.0}
        ]}]});
        assert!(has_anim_end(&j).unwrap());
        let msg = trim_montage(&mut j, 0.2, 0.8).unwrap();
        // still ends itself after the cut (the marker moved to the new end, 0.6)
        assert!(has_anim_end(&j).unwrap());
        assert!(msg.contains("AN_AnimEnd moved to the end"), "{msg}");
        let back = read_back(&j).unwrap();
        // the instant at 0 stays at the start, the one at 0.05 is cut; the window 0.1+0.3 loses its head,
        // 0.7+0.3 its tail; AN_AnimEnd at 0.95 (past the new end) moves to the end
        let want = [(0.0, 0.0), (0.0, 0.2), (0.3, 0.0), (0.5, 0.1), (0.6, 0.0)];
        assert_eq!(back.len(), 5);
        assert_eq!(back[4].0, "AN_AnimEnd");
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

#[cfg(test)]
mod niagara_copy_tests {
    use super::*;
    use serde_json::json;

    /// a copied AN_PlayEffect_Niagara whose donor doesn't save RotationOffset (the class default, so UE left it out)
    /// still takes `RotationOffset.Yaw`: the property is written from the class's placement fields first
    #[test]
    fn a_donor_without_rotation_offset_takes_a_yaw() {
        let nn = crate::project::NewNotify {
            montage: "/Game/Synthetic/AM_Test".into(),
            donor: "/Game/Synthetic/AM_Donor".into(),
            donor_idx: 15,
            name: "AN_PlayEffect_Niagara".into(),
            t: 0.1,
            dur: 0.0,
            props: json!({"NiagaraTemplate": {"ObjectName": "NiagaraSystem'NS_Synthetic'", "ObjectPath": "/Game/Effect/NS_Synthetic.1"}, "LocationOffset": {"X": 1.0, "Y": 0.0, "Z": 0.0}, "SocketName": "R_hand"}),
            params: vec![("RotationOffset.Yaw".into(), "30".into())],
        };
        let def = crate::effect_field(&nn, "RotationOffset").expect("the game's Niagara notify has a RotationOffset");
        assert!(crate::effect_field(&nn, "Scale").is_none(), "no fields the class isn't known to have");
        let mut j = json!({"NameMap": [], "Imports": []});
        let mut data = json!([]);
        let p = synth_prop(&mut j, "RotationOffset", &def).unwrap();
        data.as_array_mut().unwrap().push(p);
        set_param(&mut j, &mut data, "RotationOffset.Yaw", "30").unwrap();
        let yaw = data[0]["Value"][0]["Value"]["Yaw"].as_f64().or_else(|| data[0]["Value"][0]["Value"]["Yaw"]["Value"].as_f64());
        assert_eq!(yaw, Some(30.0), "{data}");
    }
}

#[cfg(test)]
mod import_tests {
    use super::*;

    /// retoc's stand-in for an import it couldn't resolve is found, and each effect notify's PSTemplate is named by
    /// its full import path (what the readback compares); an EffectName that differs from the PS name is fine (vanilla
    /// has `atk01` -> P_ef_..._attack_ano_001)
    #[test]
    fn unresolved_imports_and_effect_refs() {
        let imp = |cp: &str, c: &str, o: &str, outer: i64| serde_json::json!({"ClassPackage": cp, "ClassName": c, "ObjectName": o, "OuterIndex": outer});
        let j = serde_json::json!({
            "Imports": [
                imp("/Script/CoreUObject", "Package", "/Game/Effect/P_a", 0),
                imp("/Script/Engine", "ParticleSystem", "P_a", -1),
                imp("/Script/CoreUObject", "Package", "/Engine/UnknownPackage", 0),
                imp("/Script/CoreUObject", "Object", "UnknownExport", -3),
            ],
            "Exports": [
                {"ObjectName": "ANS_PlayEffect_0", "Data": [
                    {"Name": "EffectName", "Value": "atk01"},
                    {"Name": "PSTemplate", "Value": -2}]},
                {"ObjectName": "ANS_PlayEffect_1", "Data": [
                    {"Name": "EffectName", "Value": "W04"},
                    {"Name": "PSTemplate", "Value": -4}]},
                {"ObjectName": "AN_Other_0", "Data": [{"Name": "PSTemplate", "Value": 0}]},
            ],
        });
        assert_eq!(import_path(&j, -2), "/Game/Effect/P_a.P_a");
        assert_eq!(unresolved(&j), vec![-4]);
        let r = effect_refs(&j);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0], ("ANS_PlayEffect_0".into(), "atk01".into(), "/Game/Effect/P_a.P_a".into()));
        assert_eq!(r[1].2, "/Engine/UnknownPackage.UnknownExport");
        // two unresolved imports look the same, so copying both into another asset merges them into one: why an
        // unresolved import is refused before writing
        let mut donor = j.clone();
        donor["Imports"].as_array_mut().unwrap().push(imp("/Script/CoreUObject", "Object", "UnknownExport", -3));
        let mut to = serde_json::json!({"Imports": [], "NameMap": []});
        let a = import_into(&mut to, &donor, -4).unwrap();
        let b = import_into(&mut to, &donor, -5).unwrap();
        assert_eq!(a, b);
    }
}

#[cfg(test)]
mod tool_order_tests {
    use super::*;

    /// the user's UATOOL wins over the built-in uatool; the built-in one wins over the search dirs; without either,
    /// the search dirs (tools/bin, Setup's Download folder, PATH)
    #[test]
    fn setting_then_builtin_then_search_dirs() {
        let d = std::env::temp_dir().join(format!("ms-toolorder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let exe = if cfg!(windows) { "uatool.exe" } else { "uatool" };
        let (own, found, builtin) = (d.join("own"), d.join("bin"), d.join("cache"));
        for f in [&own, &found, &builtin] {
            std::fs::create_dir_all(f).unwrap();
            std::fs::write(f.join(exe), b"x").unwrap();
        }
        let dirs = vec![found.clone()];
        let b = || Some(Ok(builtin.join(exe)));
        assert_eq!(choose_tool(&dirs, "UATOOL", "uatool", Some(own.clone()), b).unwrap(), own.join(exe), "the setting (a folder) wins");
        assert_eq!(choose_tool(&dirs, "UATOOL", "uatool", Some(own.join(exe)), || panic!("not unpacked when a setting names one")).unwrap(), own.join(exe));
        assert!(choose_tool(&dirs, "UATOOL", "uatool", Some(d.join("nope")), b).is_err(), "a wrong setting is an error, not a silent fallback");
        assert_eq!(choose_tool(&dirs, "UATOOL", "uatool", None, b).unwrap(), builtin.join(exe), "built in beats the search dirs");
        assert!(choose_tool(&dirs, "UATOOL", "uatool", None, || Some(Err(anyhow::anyhow!("disk full")))).unwrap_err().to_string().contains("disk full"));
        assert_eq!(choose_tool(&dirs, "UATOOL", "uatool", None, || None).unwrap(), found.join(exe), "no built-in copy: the search dirs");
        assert!(choose_tool(&[], "UATOOL", "uatool", None, || None).unwrap_err().to_string().contains("uatool not found"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
