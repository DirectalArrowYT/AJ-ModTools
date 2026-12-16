//! Mods in the game's Paks folders (`~mods`, `~deluxe_mods`, ...): which legacy (loose-file) paks touch a fighter's
//! DB and attack Lua, and a "modded" copy of the fighter's cache with those files laid over vanilla, so you edit
//! what the game actually runs. Only reads the game folder.
//!
//! fmcli's raw export gives the vanilla file when a mod replaces one, so the overlay is done here from the paks.
//! Order follows UE's pak priority: `_P.pak` above plain paks, `_N_P.pak` above `_P.pak` (higher N wins), and
//! same-priority paks by name (later wins).

use anyhow::{bail, Context, Result};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const MAGIC: u32 = 0x5A6F12E1;
const FOOTER: u64 = 16 + 1 + 4 + 4 + 8 + 8 + 20 + 5 * 32;
/// FPakEntry header in front of each file's data
const HEADER: u64 = 8 + 8 + 8 + 4 + 20 + 1 + 4;

#[derive(Clone, Debug)]
pub struct PakFile {
    /// path from the game root, e.g. `HeroGame/Content/DB/Character/Player/Pl13/Attack/Unique2/DamageParam.json`
    pub path: String,
    offset: u64,
    size: u64,
    plain: bool,
}

#[derive(Clone, Debug)]
pub struct ModPak {
    pub path: PathBuf,
    pub name: String,
    pub files: Vec<PakFile>,
}

impl ModPak {
    /// UE pak priority from the name (see module doc)
    pub fn order(&self) -> u32 {
        patch_order(&self.name)
    }

    pub fn read(&self, f: &PakFile) -> Result<Vec<u8>> {
        if !f.plain {
            bail!("{} in {} is compressed or encrypted", f.path, self.name);
        }
        let mut h = std::fs::File::open(&self.path)?;
        h.seek(SeekFrom::Start(f.offset + HEADER))?;
        let mut b = vec![0; f.size as usize];
        h.read_exact(&mut b)?;
        Ok(b)
    }

    /// does this pak carry any of a fighter's DB or Lua?
    pub fn touches(&self, pl: &str) -> bool {
        self.files.iter().any(|f| fighter_rel(&f.path, pl).is_some())
    }
}

pub fn patch_order(name: &str) -> u32 {
    let Some(stem) = name.strip_suffix("_P.pak") else { return 0 };
    let n = stem.rsplit('_').next().and_then(|v| v.parse::<u32>().ok()).filter(|&v| v >= 1);
    100 * n.map(|v| v + 1).unwrap_or(1)
}

/// the `_N` an export needs to load after paks of order `order`
pub fn patch_number_above(order: u32) -> u32 {
    (order / 100).max(1)
}

fn rd_u32(b: &[u8], o: &mut usize) -> Result<u32> {
    let v = b.get(*o..*o + 4).context("pak index truncated")?;
    *o += 4;
    Ok(u32::from_le_bytes(v.try_into().unwrap()))
}

fn rd_u64(b: &[u8], o: &mut usize) -> Result<u64> {
    let v = b.get(*o..*o + 8).context("pak index truncated")?;
    *o += 8;
    Ok(u64::from_le_bytes(v.try_into().unwrap()))
}

fn rd_str(b: &[u8], o: &mut usize) -> Result<String> {
    let n = rd_u32(b, o)? as i32;
    if n < 0 {
        let len = (-n) as usize * 2;
        let s = b.get(*o..*o + len).context("pak index truncated")?;
        *o += len;
        let u: Vec<u16> = s.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        Ok(String::from_utf16_lossy(&u).trim_end_matches('\0').to_string())
    } else {
        let s = b.get(*o..*o + n as usize).context("pak index truncated")?;
        *o += n as usize;
        Ok(String::from_utf8_lossy(s).trim_end_matches('\0').to_string())
    }
}

/// pak v11 index (names, offsets, sizes); unencrypted indexes only
pub fn read_index(path: &Path) -> Result<Vec<PakFile>> {
    let mut h = std::fs::File::open(path)?;
    let len = h.metadata()?.len();
    if len < FOOTER {
        bail!("too small to be a pak");
    }
    let mut f = vec![0; FOOTER as usize];
    h.seek(SeekFrom::Start(len - FOOTER))?;
    h.read_exact(&mut f)?;
    let mut o = 17;
    let (magic, ver) = (rd_u32(&f, &mut o)?, rd_u32(&f, &mut o)?);
    if magic != MAGIC || ver != 11 {
        bail!("not a pak v11");
    }
    if f[16] != 0 {
        bail!("encrypted index");
    }
    let (io, isz) = (rd_u64(&f, &mut o)?, rd_u64(&f, &mut o)?);
    let mut p = vec![0; isz as usize];
    h.seek(SeekFrom::Start(io))?;
    h.read_exact(&mut p)?;
    let mut o = 0;
    let mount = rd_str(&p, &mut o)?;
    let _n = rd_u32(&p, &mut o)?;
    let _seed = rd_u64(&p, &mut o)?;
    if rd_u32(&p, &mut o)? != 0 {
        o += 8 + 8 + 20; // path hash index
    }
    if rd_u32(&p, &mut o)? == 0 {
        bail!("no full directory index");
    }
    let (fdoff, fdsz) = (rd_u64(&p, &mut o)?, rd_u64(&p, &mut o)?);
    o += 20;
    let esz = rd_u32(&p, &mut o)? as usize;
    let enc = p.get(o..o + esz).context("pak index truncated")?.to_vec();
    let mut fd = vec![0; fdsz as usize];
    h.seek(SeekFrom::Start(fdoff))?;
    h.read_exact(&mut fd)?;
    let root = mount.trim_start_matches("../").to_string();
    let mut q = 0;
    let mut out = Vec::new();
    for _ in 0..rd_u32(&fd, &mut q)? {
        let d = rd_str(&fd, &mut q)?;
        for _ in 0..rd_u32(&fd, &mut q)? {
            let name = rd_str(&fd, &mut q)?;
            let e = rd_u32(&fd, &mut q)? as i32;
            if e < 0 {
                continue;
            }
            let (offset, size, plain) = decode_entry(&enc, e as usize)?;
            let d = if d == "/" { "" } else { d.as_str() };
            out.push(PakFile { path: format!("{root}{d}{name}"), offset, size, plain });
        }
    }
    Ok(out)
}

/// compact v11 entry -> (offset, stored size, uncompressed and unencrypted)
fn decode_entry(enc: &[u8], e: usize) -> Result<(u64, u64, bool)> {
    let mut r = e;
    let fl = rd_u32(enc, &mut r)?;
    if fl & 0x3F == 0x3F {
        r += 4;
    }
    let off = if fl >> 31 & 1 == 1 { rd_u32(enc, &mut r)? as u64 } else { rd_u64(enc, &mut r)? };
    let usize_ = if fl >> 30 & 1 == 1 { rd_u32(enc, &mut r)? as u64 } else { rd_u64(enc, &mut r)? };
    let method = fl >> 23 & 0x3F;
    let encrypted = fl >> 22 & 1 == 1;
    Ok((off, usize_, method == 0 && !encrypted))
}

/// `HeroGame/Content/DB/Character/Player/Pl13/Attack/X.json` -> (`db`, path below the fighter's cache `db/`)
/// for the parts of a pak the move editor reads: the fighter's attack DB and attack Lua
pub fn fighter_rel(path: &str, pl: &str) -> Option<(&'static str, String)> {
    let db = format!("HeroGame/Content/DB/Character/Player/{pl}/Attack/");
    // the fighter's whole Script folder: the sim runs its Initial.lua and helpers too
    let lua = format!("HeroGame/Content/Script/Character/Player/{pl}/");
    let prj = format!("HeroGame/Content/DB/Character/Player/{pl}/Projectile/");
    let under = |d: &str| path.len() > d.len() && path[..d.len()].eq_ignore_ascii_case(d);
    if under(&db) || under(&prj) {
        Some(("db", path.to_string()))
    } else if under(&lua) {
        Some(("lua", path.to_string()))
    } else {
        None
    }
}

/// every mod pak below a Paks folder, in load order (lowest priority first): the paks in its mod folders (`~mods`...)
/// and the patch paks (`*_P.pak`) beside the game's own, which is how a flat layer (MS_LAYER) holds a mod. The .pak
/// beside a mod's .utoc counts too: IoStore keeps only packages in the container, so a mod's Lua and DB JSON are in
/// that .pak. `skip` drops paks whose name starts with it (the project's own export).
pub fn scan(paks: &Path, skip: &str) -> Vec<ModPak> {
    let mut out = Vec::new();
    for p in crate::import::find_files(paks, ".pak") {
        let name = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        if (p.parent() == Some(paks) && patch_order(&name) == 0) || (!skip.is_empty() && name.starts_with(skip)) {
            continue;
        }
        if let Ok(files) = read_index(&p) {
            out.push(ModPak { path: p, name, files });
        }
    }
    out.sort_by(|a, b| a.order().cmp(&b.order()).then_with(|| a.name.cmp(&b.name)));
    out
}

/// fighters whose attack DB or Lua some mod pak changes
pub fn modded_fighters(mods: &[ModPak]) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    for f in mods.iter().flat_map(|m| &m.files) {
        let rest = f.path.strip_prefix("HeroGame/Content/DB/Character/Player/").or_else(|| f.path.strip_prefix("HeroGame/Content/Script/Character/Player/"));
        if let Some((pl, tail)) = rest.and_then(|r| r.split_once('/')) {
            if fighter_rel(&f.path, pl).is_some() && !tail.is_empty() {
                out.insert(pl.to_string());
            }
        }
    }
    out
}

/// the export pak's name prefix, so a pak the project exported earlier isn't read as a mod
pub fn export_prefix(project_name: &str) -> String {
    let n: String = project_name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    format!("zzz_{}loose", if n.is_empty() { "MyMoveset" } else { &n })
}

/// Build `<cache>/<pl>/modded/{db,lua}`: the vanilla cache with every mod pak's files for this fighter laid on top
/// (rebuilt when the paks change). Returns the paks used, lowest priority first; none means no mod touches it.
fn modded_cache(fighter_dir: &Path, mods: &[ModPak], pl: &str) -> Result<Vec<String>> {
    let used: Vec<&ModPak> = mods.iter().filter(|m| m.touches(pl)).collect();
    let dir = fighter_dir.join("modded");
    // the first line changes when what's copied changes (v2: Projectile/, v3: the whole Script folder, IoStore paks)
    let sig: String = std::iter::once("v3\n".to_string())
        .chain(used.iter()
        .map(|m| {
            let md = std::fs::metadata(&m.path).ok();
            let t = md.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
            format!("{}\t{}\t{t}\n", m.path.display(), md.map(|m| m.len()).unwrap_or(0))
        }))
        .collect();
    let names = used.iter().map(|m| m.name.clone()).collect();
    if used.is_empty() {
        let _ = std::fs::remove_dir_all(&dir);
        return Ok(names);
    }
    if std::fs::read_to_string(dir.join("mods.txt")).ok().as_deref() == Some(sig.as_str()) {
        return Ok(names);
    }
    let _ = std::fs::remove_dir_all(&dir);
    for sub in ["db", "lua"] {
        copy_tree(&fighter_dir.join(sub), &dir.join(sub))?;
    }
    for m in &used {
        for f in &m.files {
            let Some((sub, rel)) = fighter_rel(&f.path, pl) else { continue };
            // a compressed or encrypted entry can't be read here: fmcli's copy stays
            let Ok(b) = m.read(f) else { continue };
            let dst = dir.join(sub).join(&rel);
            std::fs::create_dir_all(dst.parent().unwrap())?;
            std::fs::write(&dst, b)?;
        }
    }
    std::fs::write(dir.join("mods.txt"), sig)?;
    Ok(names)
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    for f in crate::import::find_files(from, "") {
        let dst = to.join(f.strip_prefix(from)?);
        std::fs::create_dir_all(dst.parent().unwrap())?;
        std::fs::copy(&f, &dst)?;
    }
    Ok(())
}

// ---- IoStore mods (.utoc/.ucas): montages, clips, anim tables ----
//
// fmcli mounts every container at once and, for a package a mod replaces, writes the vanilla one. So each mod
// container is read on its own mount: `<cache>/_iostore/mod/<stem>/` (global + the container) for its file list and
// JSON, and `<cache>/_iostore/full/<stem>/` (the game's own containers + the container) where retoc needs the
// game's packages to name a montage's imports.

/// a mod's IoStore container and the packages in it
#[derive(Clone, Debug)]
pub struct Container {
    pub name: String,
    pub utoc: PathBuf,
    /// lower-case `herogame/content/...uasset` paths
    files: std::collections::BTreeSet<String>,
    /// size + mtime of the .utoc and .ucas (cache key)
    sig: String,
}

fn pkg_file(game_path: &str) -> String {
    let r = game_path.strip_prefix("/Game/").unwrap_or(game_path);
    let r = r.split('.').next().unwrap_or(r);
    format!("herogame/content/{}.uasset", r.to_lowercase())
}

impl Container {
    pub fn stem(&self) -> &str {
        self.name.strip_suffix(".pak").unwrap_or(&self.name)
    }

    /// the container carries this `/Game/...` package
    pub fn holds(&self, game_path: &str) -> bool {
        self.files.contains(&pkg_file(game_path))
    }

    /// any package under this folder (`/Game/Character/Player/Pl249/`)
    pub fn holds_under(&self, game_dir: &str) -> bool {
        let d = pkg_file(&format!("{}/x", game_dir.trim_end_matches('/')));
        let d = &d[..d.len() - "x.uasset".len()];
        self.files.range(d.to_string()..).next().is_some_and(|f| f.starts_with(d))
    }

    pub fn order(&self) -> u32 {
        patch_order(&self.name)
    }

    /// size + mtime of its files: changes when the mod is rebuilt
    pub fn sig(&self) -> &str {
        &self.sig
    }
}

/// remove the project's earlier timing containers (`zzz_<Name>_P` / `zzz_<Name>_N_P` .utoc/.ucas/.pak) from `out`
pub fn remove_own_containers(out: &Path, project_name: &str) {
    let loose = export_prefix(project_name);
    for e in std::fs::read_dir(out).into_iter().flatten().flatten() {
        let f = e.file_name().to_string_lossy().into_owned();
        let Some((stem, ext)) = f.rsplit_once('.') else { continue };
        if matches!(ext, "utoc" | "ucas" | "pak") && !stem.starts_with(&loose) && is_own_export(&format!("{stem}.pak"), project_name) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn file_sig(p: &Path) -> String {
    let md = std::fs::metadata(p).ok();
    let t = md.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    format!("{}:{t}", md.map(|m| m.len()).unwrap_or(0))
}

fn link(src: &Path, dst: &Path) -> Result<()> {
    if dst.symlink_metadata().is_ok() {
        return Ok(());
    }
    #[cfg(unix)]
    if std::os::unix::fs::symlink(src, dst).is_ok() {
        return Ok(());
    }
    if std::fs::hard_link(src, dst).is_ok() {
        return Ok(());
    }
    std::fs::copy(src, dst).with_context(|| format!("copy {}", src.display()))?;
    Ok(())
}

/// the container's three files (.utoc/.ucas/.pak stub) linked into `dir`
fn link_container(c: &Container, dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    for ext in ["utoc", "ucas", "pak"] {
        let f = c.utoc.with_extension(ext);
        if f.is_file() {
            link(&f, &dir.join(f.file_name().unwrap()))?;
        }
    }
    Ok(())
}

/// global + the container
pub fn mod_mount(cache: &Path, paks: &Path, c: &Container) -> Result<PathBuf> {
    let d = cache.join("_iostore/mod").join(c.stem());
    link_container(c, &d)?;
    for g in ["global.utoc", "global.ucas"] {
        link(&paks.join(g), &d.join(g))?;
    }
    Ok(d)
}

/// the game's own containers + the container (sorts after them, so retoc keeps the mod's copy of a package)
pub fn full_mount(cache: &Path, paks: &Path, c: &Container) -> Result<PathBuf> {
    let d = cache.join("_iostore/full").join(c.stem());
    link_container(c, &d)?;
    for e in std::fs::read_dir(paks)?.flatten() {
        let p = e.path();
        let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("");
        if p.is_file() && matches!(ext, "utoc" | "ucas" | "pak" | "sig") {
            link(&p, &d.join(e.file_name()))?;
        }
    }
    Ok(d)
}

/// is `name` (a .pak) one of the project's own exports? (`zzz_<Name>loose*` or the timing container `zzz_<Name>[_N]_P`)
pub fn is_own_export(name: &str, project_name: &str) -> bool {
    let loose = export_prefix(project_name);
    if name.starts_with(&loose) {
        return true;
    }
    let base = loose.strip_suffix("loose").unwrap_or(&loose);
    match name.strip_prefix(base).and_then(|r| r.strip_prefix('_')) {
        Some(r) => r == "P.pak" || r.strip_suffix("_P.pak").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())),
        None => false,
    }
}

/// every mod IoStore container below the game's Paks folder, highest priority first, with its package list
/// (read once per container with fmcli and cached under `<cache>/_iostore/`). `project`: the open project's name,
/// whose own exports are skipped.
pub fn containers(fm: &crate::import::Fmcli, project: Option<&str>, log: &dyn Fn(String)) -> Vec<Container> {
    // the Paks field set to the installed game: its mods are mirrored flat beside the vanilla files (resolve_paks)
    let flat = fm.layer().as_deref() == Some("paks-installed");
    let paks = match &fm.paks {
        Some(p) if flat => p.clone(),
        _ => match crate::roster::paks_dir(&fm.exe) {
            Some(p) => p,
            None => return Vec::new(),
        },
    };
    let z = crate::zen::ZenTools::find(&fm.exe, crate::project::tools_dir().as_deref()).ok();
    let mut out = Vec::new();
    for utoc in crate::import::find_files(&paks, ".utoc") {
        let name = format!("{}.pak", utoc.file_stem().unwrap_or_default().to_string_lossy());
        if utoc.parent() == Some(paks.as_path()) && !(flat && patch_order(&name) > 0) {
            continue;
        }
        if project.is_some_and(|p| is_own_export(&name, p)) {
            continue;
        }
        let Some(c) = index_container(fm, z.as_ref(), &paks, utoc, name, log) else { continue };
        out.push(c);
    }
    out.sort_by(|a, b| b.order().cmp(&a.order()).then_with(|| b.name.cmp(&a.name)));
    out
}

/// the winning mod container for a `/Game/...` package, if a mod replaces or adds it
pub fn owner<'a>(cs: &'a [Container], game_path: &str) -> Option<&'a Container> {
    cs.iter().find(|c| c.holds(game_path))
}

/// fmcli JSON of a package as the winning mod has it, in `<cache>/<pl>/modded/<sub>/<container>/` (None: no mod has it).
/// Imports to packages outside the container read as null (e.g. a montage's AnimReference).
pub fn mod_json(fm: &crate::import::Fmcli, cs: &[Container], pl: &str, sub: &str, game_path: &str) -> Result<Option<PathBuf>> {
    let Some(c) = owner(cs, game_path) else { return Ok(None) };
    let paks = crate::roster::paks_dir(&fm.exe).context("game Paks folder not found")?;
    let d = fm.dir(pl).join("modded").join(sub).join(crate::import::slug(game_path)).join(c.stem());
    let stamp = d.join("container.txt");
    if std::fs::read_to_string(&stamp).ok().as_deref() != Some(c.sig.as_str()) {
        let _ = std::fs::remove_dir_all(&d);
        let ds = d.to_string_lossy().into_owned();
        let mount = mod_mount(&fm.cache, &paks, c)?;
        let file = format!("{}.uasset", crate::import::game_to_pak(game_path));
        fm.run_dir(&mount, &["json", &file, "-o", &ds])?;
        std::fs::write(&stamp, &c.sig)?;
    }
    Ok(crate::import::find_files(&d, ".json").next())
}

/// fmcli JSON of every montage (`AM_*`) in the mod containers that win for `paths`: one fmcli run per container,
/// cached in `<cache>/_iostore/am/<container>/` and shared by all fighters. Returns (game path, JSON) for each path.
pub fn mod_montages(fm: &crate::import::Fmcli, cs: &[Container], paths: &[&String]) -> Result<Vec<(String, PathBuf)>> {
    let mut by: Vec<(&Container, Vec<&String>)> = Vec::new();
    for p in paths {
        let Some(c) = owner(cs, p) else { continue };
        match by.iter_mut().find(|(x, _)| std::ptr::eq(*x, c)) {
            Some((_, v)) => v.push(p),
            None => by.push((c, vec![p])),
        }
    }
    let mut out = Vec::new();
    if by.is_empty() {
        return Ok(out);
    }
    let paks = crate::roster::paks_dir(&fm.exe).context("game Paks folder not found")?;
    for (c, ps) in by {
        let d = fm.cache.join("_iostore/am").join(c.stem());
        let stamp = d.join("container.txt");
        if std::fs::read_to_string(&stamp).ok().as_deref() != Some(c.sig.as_str()) {
            let _ = std::fs::remove_dir_all(&d);
            let ds = d.to_string_lossy().into_owned();
            let mount = mod_mount(&fm.cache, &paks, c)?;
            fm.run_dir(&mount, &["json", &format!("{}/**/AM_*", crate::import::C), "-o", &ds])?;
            std::fs::create_dir_all(&d)?;
            std::fs::write(&stamp, &c.sig)?;
        }
        for p in ps {
            let f = d.join(format!("{}.json", crate::import::game_to_pak(p)));
            if f.is_file() {
                out.push((p.clone(), f));
            }
        }
    }
    Ok(out)
}

/// DB/dblist.txt as the game ends up with it: the highest-priority mod pak's (skipping the project's own exports,
/// `skip`), else the game's. Copied to `<cache>/_dblist/`. Also returns the mod it came from.
pub fn dblist(fm: &crate::import::Fmcli, skip: &str) -> Result<(PathBuf, Option<String>)> {
    let d = fm.cache.join("_dblist");
    std::fs::create_dir_all(&d)?;
    if let Some(paks) = mods_dir(fm) {
        let all = scan(&paks, skip);
        let hit = all.iter().rev().find_map(|m| m.files.iter().find(|f| f.path.eq_ignore_ascii_case("HeroGame/Content/DB/dblist.txt")).map(|f| (m, f)));
        if let Some((m, f)) = hit {
            let out = d.join(format!("{}.txt", m.name.trim_end_matches(".pak")));
            std::fs::write(&out, m.read(f)?)?;
            return Ok((out, Some(m.name.clone())));
        }
    }
    let v = d.join("game");
    if !crate::import::has_files(&v) {
        fm.run_pub(&["raw", &format!("{}/DB/dblist.txt", crate::import::C), "-o", &v.to_string_lossy()])?;
    }
    let f = crate::import::find_files(&v, "dblist.txt").next().context("DB/dblist.txt not found in the game")?;
    Ok((f, None))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn order() {
        assert_eq!(patch_order("a.pak"), 0);
        assert_eq!(patch_order("zzz_X_P.pak"), 100);
        assert_eq!(patch_order("zzz_X_2_P.pak"), 300);
        assert_eq!(patch_order("zzz_DLCAnimTables_9_P.pak"), 1000);
        // an export named _N_P with N = patch_number_above(order) lands above
        assert!(patch_order(&format!("zzz_Me_{}_P.pak", patch_number_above(300))) > 300);
        assert!(patch_order(&format!("zzz_Me_{}_P.pak", patch_number_above(100))) > 100);
        assert!(is_own_export("zzz_Me_P.pak", "Me") && is_own_export("zzz_Me_3_P.pak", "Me") && is_own_export("zzz_Meloose_P.pak", "Me"));
        assert!(!is_own_export("zzz_Me_Extra_P.pak", "Me") && !is_own_export("zzz_Mega_P.pak", "Me"));
    }
}

/// Where a fighter's DB and Lua are read from: `<cache>/<pl>` (vanilla), or `<cache>/<pl>/modded` when `mods` is set
/// and a mod in the game's Paks folders touches the fighter. Also returns those mods (lowest priority first).
/// `skip`: the project's export prefix (see `export_prefix`). Errors fall back to vanilla with a log line.
pub fn fighter_root(fm: &crate::import::Fmcli, pl: &str, mods: bool, skip: &str, log: &dyn Fn(String)) -> (PathBuf, Vec<ModPak>) {
    let dir = fm.dir(pl);
    if !mods {
        return (dir, Vec::new());
    }
    let Some(paks) = mods_dir(fm) else { return (dir, Vec::new()) };
    let all = scan(&paks, skip);
    let used: Vec<ModPak> = all.iter().filter(|m| m.touches(pl)).cloned().collect();
    match modded_cache(&dir, &all, pl) {
        Ok(n) if !n.is_empty() => (dir.join("modded"), used),
        Ok(_) => (dir, Vec::new()),
        Err(e) => {
            log(format!("{pl}: mods not read ({e:#}); showing vanilla"));
            (dir, Vec::new())
        }
    }
}

/// the Paks folder whose mods count: the layer (MS_LAYER / the Paks field) when one is set, else the game's
pub fn mods_dir(fm: &crate::import::Fmcli) -> Option<PathBuf> {
    fm.paks.clone().or_else(|| crate::roster::paks_dir(&fm.exe))
}

/// a hand-made layer's mod containers (top-level `*_P.utoc` beside the game's), highest priority first, with their
/// package lists. Only for numbering an export above them: packages are still read from the layer as fmcli has it.
/// Indexed with `retoc list --path` (fmcli can't mount a lone mod container beside global on every setup).
pub fn layer_containers(fm: &crate::import::Fmcli, z: &crate::zen::ZenTools, layer: &Path, project: Option<&str>, log: &dyn Fn(String)) -> Vec<Container> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(layer).into_iter().flatten().flatten() {
        let utoc = e.path();
        let name = format!("{}.pak", utoc.file_stem().unwrap_or_default().to_string_lossy());
        if utoc.extension().is_none_or(|x| x != "utoc") || patch_order(&name) == 0 || project.is_some_and(|p| is_own_export(&name, p)) {
            continue;
        }
        if let Some(c) = retoc_index(fm, z, utoc, name, log) {
            out.push(c);
        }
    }
    out.sort_by(|a, b| b.order().cmp(&a.order()).then_with(|| b.name.cmp(&a.name)));
    out
}

/// a container's package list from `retoc list --path`, cached under `<cache>/_iostore/`
fn retoc_index(fm: &crate::import::Fmcli, z: &crate::zen::ZenTools, utoc: PathBuf, name: String, log: &dyn Fn(String)) -> Option<Container> {
    let sig = format!("{} {}", file_sig(&utoc), file_sig(&utoc.with_extension("ucas")));
    let mut c = Container { name, utoc, files: Default::default(), sig };
    let list = fm.cache.join("_iostore").join(format!("{}.retoc.txt", c.stem()));
    let text = match std::fs::read_to_string(&list).ok().filter(|t| t.lines().next() == Some(c.sig.as_str())) {
        Some(t) => t,
        None => {
            log(format!("indexing mod {}", c.name));
            let o = std::process::Command::new(&z.retoc).arg("-a").arg(&z.aes).args(["list", "--path"]).arg(&c.utoc).output();
            match o {
                Ok(o) if o.status.success() => {
                    let paths: Vec<String> = String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .filter_map(|l| l.split_whitespace().last())
                        .filter_map(|p| p.trim_start_matches("../").to_lowercase().strip_prefix("herogame/content/").map(|r| format!("herogame/content/{r}")))
                        .collect();
                    let t = format!("{}\n{}", c.sig, paths.join("\n"));
                    let _ = std::fs::create_dir_all(list.parent().unwrap());
                    let _ = std::fs::write(&list, &t);
                    t
                }
                Ok(o) => {
                    log(format!("mod {}: not read ({})", c.name, String::from_utf8_lossy(&o.stderr).trim()));
                    return None;
                }
                Err(e) => {
                    log(format!("mod {}: not read ({e})", c.name));
                    return None;
                }
            }
        }
    };
    c.files = text.lines().skip(1).map(|l| l.trim().to_string()).filter(|l| l.ends_with(".uasset")).collect();
    Some(c)
}

/// a container's package list, read once and cached under `<cache>/_iostore/`: with retoc when it's there (fmcli
/// can't mount a lone mod container beside global on every setup, e.g. Windows), else fmcli
fn index_container(fm: &crate::import::Fmcli, z: Option<&crate::zen::ZenTools>, paks: &Path, utoc: PathBuf, name: String, log: &dyn Fn(String)) -> Option<Container> {
    let sig = format!("{} {}", file_sig(&utoc), file_sig(&utoc.with_extension("ucas")));
    let mut c = Container { name, utoc, files: Default::default(), sig };
    let list = fm.cache.join("_iostore").join(format!("{}.txt", c.stem()));
    let cached = std::fs::read_to_string(&list).ok().filter(|t| t.lines().next() == Some(c.sig.as_str()));
    let text = match cached {
        Some(t) => t,
        None if z.is_some() => return retoc_index(fm, z.unwrap(), c.utoc, c.name, log),
        None => {
            log(format!("indexing mod {}", c.name));
            match mod_mount(&fm.cache, paks, &c).and_then(|d| fm.run_dir(&d, &["ls", "**"])) {
                Ok(ls) => {
                    let t = format!("{}\n{}", c.sig, ls.trim());
                    let _ = std::fs::write(&list, &t);
                    t
                }
                Err(e) => {
                    log(format!("mod {}: not read ({e:#})", c.name));
                    return None;
                }
            }
        }
    };
    c.files = text.lines().skip(1).map(|l| l.trim().to_lowercase()).filter(|l| l.ends_with(".uasset")).collect();
    Some(c)
}

/// the fighter's DB tree to read and edit: `fighter_root`'s db, and for a Deluxe clone the base's files it doesn't
/// ship laid in under its own path (import::clone_db)
pub fn fighter_db(fm: &crate::import::Fmcli, pl: &str, mods: bool, skip: &str, log: &dyn Fn(String)) -> PathBuf {
    let (root, _) = fighter_root(fm, pl, mods, skip, log);
    let db = root.join("db");
    let Some(cb) = crate::roster::clone_base_of(fm, pl).filter(|b| b != pl) else { return db };
    if let Err(e) = fm.export(&cb, "raw", &format!("{}/DB/Character/Player/{cb}/Attack/**", crate::import::C), "db", false) {
        log(format!("{cb}: DB not read ({e:#})"));
        return db;
    }
    let (broot, _) = fighter_root(fm, &cb, mods, skip, log);
    crate::import::clone_db(fm, pl, &db, &cb, &broot.join("db")).unwrap_or_else(|e| {
        log(format!("{pl}: {cb}'s DB not laid in ({e:#})"));
        db
    })
}
