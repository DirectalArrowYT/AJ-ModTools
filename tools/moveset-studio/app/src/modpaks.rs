//! Mods in the game's Paks folders (`~mods`, `~deluxe_mods`, ...): which legacy (loose-file) paks touch a fighter's
//! DB and attack Lua, and a "modded" copy of the fighter's cache with those files laid over vanilla, so you edit
//! what the game actually runs. Only reads the game folder.
//!
//! fmcli's raw export gives the vanilla file when a mod replaces one, so the overlay is done here from the paks.
//! Order follows UE's pak priority: `_P.pak` above plain paks, `_N_P.pak` above `_P.pak` (higher N wins), and
//! same-priority paks by name: the first by name (case-insensitive) wins, as the game mounts them (checked on a
//! Deluxe clone whose anim table is in three `_9_P` paks).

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
        if (p.parent() == Some(paks) && patch_order(&name) == 0) || skips(&name, skip) {
            continue;
        }
        if let Ok(files) = read_index(&p) {
            out.push(ModPak { path: p, name, files });
        }
    }
    out.sort_by(|a, b| a.order().cmp(&b.order()).then_with(|| name_rank(&b.name, &a.name)));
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

/// a per-character export's suffix (`_Pl160`) on a project name, if it has one
fn char_suffix(name: &str) -> Option<(&str, &str)> {
    let (base, pl) = name.rsplit_once('_')?;
    (pl.len() > 2 && pl.starts_with("Pl") && pl[2..].chars().all(|c| c.is_ascii_digit())).then_some((base, pl))
}

/// the project name as pak names carry it: its letters and digits, plus a per-character export's `_PlNNN`
/// (`MyMoveset_Pl160` -> `MyMoveset_Pl160`, `My Moveset` -> `MyMoveset`)
pub fn pak_name(project_name: &str) -> String {
    let (base, pl) = match char_suffix(project_name) {
        Some((b, pl)) => (b, Some(pl)),
        None => (project_name, None),
    };
    let n: String = base.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let n = if n.is_empty() { "MyMoveset".to_string() } else { n };
    match pl {
        Some(pl) => format!("{n}_{pl}"),
        None => n,
    }
}

/// the project a per-character export belongs to (`MyMoveset_Pl160` -> `MyMoveset`)
pub fn base_project(name: &str) -> &str {
    char_suffix(name).map(|(b, _)| b).unwrap_or(name)
}

/// the export pak's name prefix, so a pak the project exported earlier isn't read as a mod
pub fn export_prefix(project_name: &str) -> String {
    format!("zzz_{}loose", pak_name(project_name))
}

/// is `name` (a pak) one `skip` (an `export_prefix`) leaves out: the project's loose pak, combined or any
/// character's (`zzz_<Name>loose*`, `zzz_<Name>_PlNNNloose*`)? A character's prefix skips the whole project's.
pub fn skips(name: &str, skip: &str) -> bool {
    let Some(base) = skip.strip_suffix("loose") else { return !skip.is_empty() && name.starts_with(skip) };
    let base = char_suffix(base).map(|(b, _)| b).unwrap_or(base);
    if base.is_empty() {
        return false;
    }
    let Some(rest) = name.strip_prefix(base) else { return false };
    if rest.starts_with("loose") {
        return true;
    }
    rest.strip_prefix("_Pl").is_some_and(|r| {
        let d = r.chars().take_while(|c| c.is_ascii_digit()).count();
        d > 0 && r[d..].starts_with("loose")
    })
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

    #[cfg(test)]
    pub fn for_test(name: &str, game_paths: &[&str], sig: &str) -> Self {
        Container { name: name.into(), utoc: PathBuf::new(), files: game_paths.iter().map(|g| pkg_file(g)).collect(), sig: sig.into() }
    }

    /// the container carries this `/Game/...` package
    pub fn holds(&self, game_path: &str) -> bool {
        self.files.contains(&pkg_file(game_path))
    }

    /// the montage packages (`AM_*`) it carries, as `/Game/...` paths in lower case (the container lists them so)
    pub fn montages(&self) -> Vec<String> {
        self.files
            .iter()
            .filter_map(|f| f.strip_prefix("herogame/content/")?.strip_suffix(".uasset"))
            .filter(|r| r.rsplit('/').next().is_some_and(|n| n.starts_with("am_")))
            .map(|r| format!("/Game/{r}"))
            .collect()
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

/// what extracts from a container are stamped with. "m2": extracts made before mounts were relinked on a rebuilt pak
/// (link) may hold the old pak's data under the new pak's stamp, so they are all made again once
fn container_sig(utoc: &Path) -> String {
    format!("m2 {} {}", file_sig(utoc), file_sig(&utoc.with_extension("ucas")))
}

fn file_sig(p: &Path) -> String {
    let md = std::fs::metadata(p).ok();
    let t = md.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    format!("{}:{t}", md.map(|m| m.len()).unwrap_or(0))
}

/// `dst` reads as `src`: a symlink to it, or a hardlink/copy with its size and mtime. A link made before `src` was
/// replaced (a rebuilt mod pak is a new file) is made again: a hardlink or copy keeps the old bytes otherwise
/// (Windows has no symlinks here, so every mount there is hardlinks or copies)
fn link(src: &Path, dst: &Path) -> Result<()> {
    link_with(src, dst, true)
}

fn link_with(src: &Path, dst: &Path, symlinks: bool) -> Result<()> {
    if let Ok(md) = dst.symlink_metadata() {
        let fresh = if md.file_type().is_symlink() {
            std::fs::read_link(dst).ok().as_deref() == Some(src)
        } else {
            match std::fs::metadata(src) {
                Ok(s) => s.len() == md.len() && s.modified().ok() == md.modified().ok(),
                Err(_) => true,
            }
        };
        if fresh {
            return Ok(());
        }
        std::fs::remove_file(dst).with_context(|| format!("remove the stale {}", dst.display()))?;
    }
    #[cfg(unix)]
    if symlinks && std::os::unix::fs::symlink(src, dst).is_ok() {
        return Ok(());
    }
    if std::fs::hard_link(src, dst).is_ok() {
        return Ok(());
    }
    std::fs::copy(src, dst).with_context(|| format!("copy {}", src.display()))?;
    // the copy keeps src's mtime, so the next check sees it as fresh
    if let Ok(t) = std::fs::metadata(src).and_then(|m| m.modified()) {
        let _ = std::fs::File::options().write(true).open(dst).and_then(|f| f.set_modified(t));
    }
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

/// the game's own containers + `c` + every other mod container in `cs` (the installed mod set), linked flat so retoc
/// orders them by load order as the game does (`c` owns the package, so its copy wins). Without the others, imports
/// into another mod's packages (a clone montage's effects in another container) read as /Engine/UnknownPackage.
pub fn full_mount(cache: &Path, paks: &Path, c: &Container, cs: &[Container]) -> Result<PathBuf> {
    let d = cache.join("_iostore/full").join(c.stem());
    // rebuilt each time: a mod removed since must not stay in the mount
    let _ = std::fs::remove_dir_all(&d);
    link_container(c, &d)?;
    for o in cs.iter().filter(|o| o.utoc != c.utoc) {
        if !d.join(o.utoc.file_name().unwrap_or_default()).exists() {
            link_container(o, &d)?;
        }
    }
    link_game(paks, &d)?;
    Ok(d)
}

/// the game's own containers (the top level of its Paks folder) into `d`
pub fn link_game(paks: &Path, d: &Path) -> Result<()> {
    std::fs::create_dir_all(d)?;
    for e in std::fs::read_dir(paks)?.flatten() {
        let p = e.path();
        let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("");
        if p.is_file() && matches!(ext, "utoc" | "ucas" | "pak" | "sig") {
            link(&p, &d.join(e.file_name()))?;
        }
    }
    Ok(())
}

/// a mod container's .utoc/.ucas/.pak into `d`
pub fn link_mod(c: &Container, d: &Path) -> Result<()> {
    link_container(c, d)
}

/// is `name` (a .pak) one of the project's own exports? (`zzz_<Name>loose*` or the timing container `zzz_<Name>[_N]_P`,
/// combined or per character: `zzz_<Name>_PlNNNloose*`, `zzz_<Name>_PlNNN[_N]_P`). A per-character project name
/// (`<Name>_PlNNN`) counts the whole project's.
pub fn is_own_export(name: &str, project_name: &str) -> bool {
    let base_name = base_project(project_name);
    if skips(name, &export_prefix(base_name)) {
        return true;
    }
    let base = format!("zzz_{}", pak_name(base_name));
    let Some(mut r) = name.strip_prefix(base.as_str()).and_then(|r| r.strip_prefix('_')) else { return false };
    // a character's: `PlNNN_...`
    if let Some(t) = r.strip_prefix("Pl") {
        let d = t.chars().take_while(|c| c.is_ascii_digit()).count();
        if d > 0 && t[d..].starts_with('_') {
            r = &t[d + 1..];
        }
    }
    r == "P.pak" || r.strip_suffix("_P.pak").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// is `file` (a pak, utoc, ucas or sig name) one of this export's own: the combined export's when `project_name` is
/// the project, one character's when it is `<Name>_PlNNN`
pub fn is_export_file_of(file: &str, project_name: &str) -> bool {
    let Some((stem, ext)) = file.rsplit_once('.') else { return false };
    if !matches!(ext, "pak" | "utoc" | "ucas" | "sig") {
        return false;
    }
    let pak = format!("{stem}.pak");
    if !is_own_export(&pak, project_name) {
        return false;
    }
    let me = format!("zzz_{}", pak_name(project_name));
    let rest = &stem[me.len().min(stem.len())..];
    stem.starts_with(&me) && (rest.starts_with("loose") || rest == "_P" || rest.strip_prefix('_').is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit())))
}

/// every mod IoStore container below the game's Paks folder, highest priority first, with its package list
/// (read once per container with fmcli and cached under `<cache>/_iostore/`). `project`: the open project's name,
/// whose own exports are skipped.
/// highest load order first (the copy the game uses comes first, owner() picks it); at equal order the name decides
pub fn winner_first(cs: &mut [Container]) {
    cs.sort_by(|a, b| b.order().cmp(&a.order()).then_with(|| name_rank(&a.name, &b.name)));
}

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
    winner_first(&mut out);
    out
}

/// same-priority paks: the one that sorts first by name (ignoring case) wins, so it orders as the higher one
fn name_rank(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()).then_with(|| a.cmp(b))
}

/// the winning mod container for a `/Game/...` package, if a mod replaces or adds it
pub fn owner<'a>(cs: &'a [Container], game_path: &str) -> Option<&'a Container> {
    cs.iter().find(|c| c.holds(game_path))
}

/// what a game-wide extract of `/Game/...` package comes from, for import::stamped: the winning mod container (name and
/// size + mtime) or "game" when no mod has it
pub fn clip_stamp(cs: &[Container], game_path: &str) -> String {
    match owner(cs, game_path) {
        Some(c) => format!("{}\n{}", c.name, c.sig),
        None => "game".into(),
    }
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

/// a pak name Studio's DB export uses (`zzz_<Name>loose_P.pak`, `zzz_<Name>_PlNNNloose_9_P.pak`), any project's
pub fn studio_db_pak(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let Some(stem) = n.strip_prefix("zzz_").and_then(|s| s.strip_suffix("_p.pak")) else { return false };
    let stem = match stem.rsplit_once('_') {
        Some((a, d)) if !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()) => a,
        _ => stem,
    };
    stem.ends_with("loose")
}

/// which dblist the export starts from: the highest-priority shipper that isn't a Studio export (`ships`: load order,
/// lowest first, each (name, is a Studio export)). Studio exports never count: each carries the dblist it was built
/// with, which goes stale when the mod under it updates, and taking it as the base copies that forward. Also returns
/// the Studio exports that load above the base (they override it in game until re-exported or removed).
pub fn dblist_base(ships: &[(String, bool)]) -> (Option<usize>, Vec<usize>) {
    let base = ships.iter().rposition(|(_, studio)| !studio);
    let over = ships.iter().enumerate().filter(|(i, (_, studio))| *studio && base.is_none_or(|b| *i > b)).map(|(i, _)| i).collect();
    (base, over)
}

/// the DB/dblist.txt an export builds on: `path` (copied to `<cache>/_dblist/`), the mod it came from (None: the
/// game's), and warnings for the report
pub struct DbList {
    pub path: PathBuf,
    pub from: Option<String>,
    pub warn: Vec<String>,
}

/// DB/dblist.txt as the game has it without Studio's exports: the highest-priority mod pak's, else the game's (read
/// again every time, so a game update is picked up). `skip`: the project's own export prefix (always left out).
/// Other Studio exports that ship a dblist are left out too (dblist_base), with a warning when one loads above it.
pub fn dblist(fm: &crate::import::Fmcli, skip: &str) -> Result<DbList> {
    let d = fm.cache.join("_dblist");
    std::fs::create_dir_all(&d)?;
    let mut warn = Vec::new();
    let is_dbl = |f: &PakFile| f.path.eq_ignore_ascii_case("HeroGame/Content/DB/dblist.txt");
    if let Some(paks) = mods_dir(fm) {
        let own: Vec<String> = crate::install::own_names(&fm.cache).iter().map(|n| n.to_lowercase()).collect();
        for p in crate::import::find_files(&paks, ".pak") {
            let name = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            if (p.parent() == Some(paks.as_path()) && patch_order(&name) == 0) || skips(&name, skip) {
                continue;
            }
            if let Err(e) = read_index(&p) {
                warn.push(format!("{name}: its file list wasn't read ({e:#}); if it ships DB/dblist.txt, that one isn't the base"));
            }
        }
        let all = scan(&paks, skip);
        let ships: Vec<&ModPak> = all.iter().filter(|m| m.files.iter().any(is_dbl)).collect();
        let flags: Vec<(String, bool)> =
            ships.iter().map(|m| (m.name.clone(), studio_db_pak(&m.name) || own.contains(&m.name.to_lowercase()))).collect();
        let (base, over) = dblist_base(&flags);
        for i in over {
            let m = ships[i];
            let n = m.files.iter().find(|f| is_dbl(f)).and_then(|f| m.read(f).ok()).map(|b| String::from_utf8_lossy(&b).lines().count());
            warn.push(format!(
                "{} (a Studio export) ships its own DB/dblist.txt{} and loads above {}; it is not used as the base, but in \
                 game it overrides that one until it is re-exported or removed",
                m.name,
                n.map(|n| format!(" ({n} lines)")).unwrap_or_default(),
                base.map(|b| ships[b].name.as_str()).unwrap_or("the game's")
            ));
        }
        if let Some(b) = base {
            let m = ships[b];
            let f = m.files.iter().find(|f| is_dbl(f)).unwrap();
            let out = d.join(format!("{}.txt", m.name.trim_end_matches(".pak")));
            std::fs::write(&out, m.read(f).with_context(|| format!("DB/dblist.txt of {}", m.name))?)?;
            return Ok(DbList { path: out, from: Some(m.name.clone()), warn });
        }
    }
    let v = d.join("game");
    let _ = std::fs::remove_dir_all(&v);
    fm.run_pub(&["raw", &format!("{}/DB/dblist.txt", crate::import::C), "-o", &v.to_string_lossy()])?;
    let f = crate::import::find_files(&v, "dblist.txt").next().context("DB/dblist.txt not found in the game")?;
    Ok(DbList { path: f, from: None, warn })
}

/// lines of `base` (a dblist) that `ours` lacks, compared as DB paths (case and slashes ignored)
pub fn dblist_missing(ours: &str, base: &str) -> Vec<String> {
    let norm = |l: &str| l.trim().replace('\\', "/").to_lowercase();
    let have: std::collections::HashSet<String> = ours.lines().map(norm).collect();
    base.lines().filter(|l| !l.trim().is_empty() && !have.contains(&norm(l))).map(|l| l.trim().to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a Studio export's dblist is never the base, however high it loads: it was built on an older mod and would
    /// carry that mod's old dblist forward; one loading above the base is reported
    #[test]
    fn dblist_base_skips_studio_exports() {
        assert!(studio_db_pak("zzz_MyMoveset_Pl001loose_11_P.pak"));
        assert!(studio_db_pak("zzz_MyMovesetloose_P.pak"));
        assert!(!studio_db_pak("zzz_DeluxeEdition_P.pak"));
        assert!(!studio_db_pak("zzz_MyMoveset_Pl001_11_P.pak"));
        let s = |v: &[(&str, bool)]| v.iter().map(|(n, b)| (n.to_string(), *b)).collect::<Vec<_>>();
        // load order lowest first: the Deluxe pak wins although an old export sits above it
        assert_eq!(dblist_base(&s(&[("a_P.pak", false), ("dx_5_P.pak", false), ("zzz_Xloose_11_P.pak", true)])), (Some(1), vec![2]));
        // a Studio export below the base overrides nothing
        assert_eq!(dblist_base(&s(&[("zzz_Xloose_P.pak", true), ("dx_5_P.pak", false)])), (Some(1), vec![]));
        // only Studio exports: the game's is the base
        assert_eq!(dblist_base(&s(&[("zzz_Xloose_P.pak", true)])), (None, vec![0]));
        assert_eq!(dblist_base(&[]), (None, vec![]));
        let base = "A/x.json\r\nB\\y.json\r\nC/z.json\r\n";
        assert_eq!(dblist_missing("a/X.json\nb/y.json\nnew.json\n", base), vec!["C/z.json".to_string()]);
        assert!(dblist_missing(base, base).is_empty());
    }

    /// a mount made before a mod pak was rebuilt (replaced by a new file) reads the new pak: hardlinks (Windows), and
    /// symlinks pointing elsewhere, are made again
    #[test]
    fn mount_follows_replaced_pak() {
        let d = std::env::temp_dir().join(format!("ms-relink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("mount")).unwrap();
        let src = d.join("zzz_Mod_P.ucas");
        for symlinks in [false, true] {
            let dst = d.join("mount").join(format!("zzz_Mod_P.{symlinks}.ucas"));
            std::fs::write(&src, b"old montage").unwrap();
            link_with(&src, &dst, symlinks).unwrap();
            assert_eq!(std::fs::read(&dst).unwrap(), b"old montage");
            // rebuilt: delete + a new file, as an install does
            std::fs::remove_file(&src).unwrap();
            std::fs::write(&src, b"new montage, 27 notifies").unwrap();
            link_with(&src, &dst, symlinks).unwrap();
            assert_eq!(std::fs::read(&dst).unwrap(), b"new montage, 27 notifies", "symlinks {symlinks}");
            // unchanged: kept
            link_with(&src, &dst, symlinks).unwrap();
            assert_eq!(std::fs::read(&dst).unwrap(), b"new montage, 27 notifies");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// the clip cache re-extracts when another pak wins for the clip, the winner is rebuilt, or no mod has it any more
    #[test]
    fn clip_cache_follows_winning_pak() {
        use std::cell::Cell;
        let clip = "/Game/Character/Player/Pl160/Animation/at/clu_at004_Attack1_4";
        let d = std::env::temp_dir().join(format!("ms-clipstamp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let runs = Cell::new(0);
        let get = |cs: &[Container]| {
            crate::import::stamped(&d, &clip_stamp(cs, clip), |dir| {
                runs.set(runs.get() + 1);
                std::fs::create_dir_all(dir)?;
                Ok(std::fs::write(dir.join("clip.ueanim"), runs.get().to_string())?)
            })
            .unwrap()
        };
        let a = Container::for_test("zzz_A_9_P.pak", &[clip], "1\t10");
        let b = Container::for_test("zzz_B_9_P.pak", &[clip], "1\t20");
        get(&[a.clone(), b.clone()]);
        get(&[a.clone(), b.clone()]);
        assert_eq!(runs.get(), 1, "same winner: served from the cache");
        get(&[b.clone(), a.clone()]);
        assert_eq!(runs.get(), 2, "another pak wins: re-extracted");
        get(&[Container::for_test("zzz_B_9_P.pak", &[clip], "1\t21"), a.clone()]);
        assert_eq!(runs.get(), 3, "the winner rebuilt: re-extracted");
        get(&[]);
        assert_eq!(runs.get(), 4, "no mod has it: the game's copy");
        get(&[Container::for_test("zzz_C_9_P.pak", &["/Game/Other"], "x")]);
        assert_eq!(runs.get(), 4, "a pak without the clip changes nothing");
        assert_eq!(std::fs::read_to_string(d.join("clip.ueanim")).unwrap(), "4");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn order() {
        assert_eq!(patch_order("a.pak"), 0);
        assert_eq!(patch_order("zzz_X_P.pak"), 100);
        // same priority: the first name wins (it sorts as the higher one); case doesn't matter
        let mut v = vec!["zzz_Clone174Tbl2_9_P.pak", "zzz_Clone174AS3_9_P.pak", "zzz_Clone174C1f2_9_P.pak", "zzz_clone174b_9_P.pak"];
        v.sort_by(|a, b| name_rank(a, b));
        assert_eq!(v, ["zzz_Clone174AS3_9_P.pak", "zzz_clone174b_9_P.pak", "zzz_Clone174C1f2_9_P.pak", "zzz_Clone174Tbl2_9_P.pak"]);
        assert_eq!(patch_order("zzz_X_2_P.pak"), 300);
        assert_eq!(patch_order("zzz_DLCAnimTables_9_P.pak"), 1000);
        // an export named _N_P with N = patch_number_above(order) lands above
        assert!(patch_order(&format!("zzz_Me_{}_P.pak", patch_number_above(300))) > 300);
        assert!(patch_order(&format!("zzz_Me_{}_P.pak", patch_number_above(100))) > 100);
        assert!(is_own_export("zzz_Me_P.pak", "Me") && is_own_export("zzz_Me_3_P.pak", "Me") && is_own_export("zzz_Meloose_P.pak", "Me"));
        assert!(!is_own_export("zzz_Me_Extra_P.pak", "Me") && !is_own_export("zzz_Mega_P.pak", "Me"));
    }

    #[test]
    fn per_character_export_names() {
        assert_eq!(pak_name("My Moveset"), "MyMoveset");
        assert_eq!(pak_name("Me_Pl160"), "Me_Pl160");
        assert_eq!(export_prefix("Me_Pl160"), "zzz_Me_Pl160loose");
        assert_eq!(base_project("Me_Pl160"), "Me");
        assert_eq!(base_project("Me_Plx"), "Me_Plx");
        // the project owns every character's paks; a character's name counts the whole project's
        for n in ["zzz_Me_Pl160_10_P.pak", "zzz_Me_Pl160loose_11_P.pak", "zzz_Me_Pl02_P.pak", "zzz_Me_10_P.pak", "zzz_Meloose_11_P.pak"] {
            assert!(is_own_export(n, "Me"), "{n}");
            assert!(is_own_export(n, "Me_Pl166"), "{n}");
        }
        assert!(!is_own_export("zzz_Me_Plx_P.pak", "Me") && !is_own_export("zzz_Mega_Pl160_P.pak", "Me"));
        assert!(skips("zzz_Me_Pl160loose_11_P.pak", "zzz_Meloose") && skips("zzz_Meloose_1_P.pak", "zzz_Me_Pl160loose"));
        assert!(!skips("zzz_Me_Pl160_10_P.pak", "zzz_Meloose") && !skips("zzz_Mega_P.pak", "zzz_Meloose") && !skips("x", ""));
        // one character's files only
        assert!(is_export_file_of("zzz_Me_Pl160_10_P.utoc", "Me_Pl160") && is_export_file_of("zzz_Me_Pl160loose_11_P.sig", "Me_Pl160"));
        assert!(!is_export_file_of("zzz_Me_Pl02_10_P.pak", "Me_Pl160") && !is_export_file_of("zzz_Me_10_P.pak", "Me_Pl160"));
        assert!(is_export_file_of("zzz_Me_10_P.pak", "Me") && is_export_file_of("zzz_Meloose_P.sig", "Me"));
        assert!(!is_export_file_of("zzz_Me_Pl160_10_P.pak", "Me"));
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
    winner_first(&mut out);
    out
}

/// a lone container's package list (an installed Studio export, which the scans leave out), with retoc. None when
/// retoc isn't found or can't read it
pub fn index_utoc(fm: &crate::import::Fmcli, utoc: &Path, log: &dyn Fn(String)) -> Option<Container> {
    let z = crate::zen::ZenTools::find(&fm.exe, crate::project::tools_dir().as_deref()).ok()?;
    let name = format!("{}.pak", utoc.file_stem()?.to_string_lossy());
    retoc_index(fm, &z, utoc.to_path_buf(), name, log)
}

/// an anim table or a montage (`AM_`, a dx `DXP_` package): what a stale base gets wrong
fn anim_file(f: &str) -> bool {
    let n = f.rsplit('/').next().unwrap_or(f);
    n.starts_with("am_") || n.starts_with("dxp_") || n.contains("animtable")
}

/// `a` wins over `b` in the game (winner_first's order)
fn wins(a: &Container, b: &Container) -> bool {
    a.order() > b.order() || (a.order() == b.order() && name_rank(&a.name, &b.name) == std::cmp::Ordering::Less)
}

fn age(secs: u64) -> String {
    match secs.div_ceil(60) {
        m if m < 120 => format!("{m} min"),
        m if m < 48 * 60 => format!("{} h", m / 60),
        m => format!("{} days", m / 60 / 24),
    }
}

/// Studio exports installed on an older base: `ours` (each with its build time, installed.tsv's mtime) wins over
/// another mod pak (with its .utoc mtime) that ships the same anim table or montage and is newer than the build, so
/// the export hides that pak's newer copy. One line per pair
pub fn stale_bases(ours: &[(Container, u64)], others: &[(Container, u64)]) -> Vec<String> {
    let mut out = Vec::new();
    for (o, built) in ours {
        for (c, t) in others {
            if c.name.eq_ignore_ascii_case(&o.name) || t <= built || !wins(o, c) {
                continue;
            }
            let shared: Vec<&str> = o
                .files
                .intersection(&c.files)
                .filter(|f| anim_file(f))
                .map(|f| f.rsplit('/').next().unwrap_or(f).trim_end_matches(".uasset"))
                .collect();
            if shared.is_empty() {
                continue;
            }
            let more = if shared.len() > 3 { format!(" and {} more", shared.len() - 3) } else { String::new() };
            out.push(format!(
                "your export {} was built on an older base and overrides {}; re-export ({} is {} newer; both ship {}{more})",
                o.stem(),
                c.name,
                c.name,
                age(t - built),
                shared.iter().take(3).copied().collect::<Vec<_>>().join(", ")
            ));
        }
    }
    out
}

/// a container's package list from `retoc list --path`, cached under `<cache>/_iostore/`
fn retoc_index(fm: &crate::import::Fmcli, z: &crate::zen::ZenTools, utoc: PathBuf, name: String, log: &dyn Fn(String)) -> Option<Container> {
    let sig = container_sig(&utoc);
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
    let sig = container_sig(&utoc);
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

#[cfg(test)]
mod stale_tests {
    use super::*;

    #[test]
    fn stale_base_flags_a_newer_lower_pak_with_the_same_anims() {
        let t = "/Game/Character/Player/Pl02/DA_AnimTable_Pl02";
        let m = "/Game/Character/Player/Pl02/Animation/AM_at000";
        let ours = Container::for_test("zzz_Me_Pl02_11_P.pak", &[t, m], "");
        let built = 1000;
        // the incident: a lower pak with the same table installed 7 min after our build
        let newer = Container::for_test("zzz_Clone_9_P.pak", &[t, "/Game/Character/Player/Pl02/Tex/T_x"], "");
        let r = stale_bases(&[(ours.clone(), built)], &[(newer.clone(), built + 420)]);
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(r[0].starts_with("your export zzz_Me_Pl02_11_P was built on an older base and overrides zzz_Clone_9_P.pak; re-export"), "{}", r[0]);
        assert!(r[0].contains("da_animtable_pl02") && r[0].contains("7 min"), "{}", r[0]);
        // older than the build: our base had it
        assert!(stale_bases(&[(ours.clone(), built)], &[(newer.clone(), built)]).is_empty());
        // it loads after ours (wins), so ours doesn't hide it
        let higher = Container::for_test("zzz_Clone_12_P.pak", &[t], "");
        assert!(stale_bases(&[(ours.clone(), built)], &[(higher, built + 420)]).is_empty());
        // shares only a non-anim package
        let tex = Container::for_test("zzz_Tex_9_P.pak", &["/Game/Character/Player/Pl02/Tex/T_x", "/Game/Character/Player/Pl02/Mesh/SK_Pl02"], "");
        let ours_tex = Container::for_test("zzz_Me_Pl02_11_P.pak", &[m, "/Game/Character/Player/Pl02/Tex/T_x"], "");
        assert!(stale_bases(&[(ours_tex, built)], &[(tex, built + 420)]).is_empty());
        // a dx DXP_ montage counts; the same pak (another install copy) doesn't
        let dxp = "/Game/Character/Player/Pl02/Animation/DXP_Pl02_dx000_Melee2";
        let a = Container::for_test("zzz_Me_Pl02_11_P.pak", &[dxp], "");
        let b = Container::for_test("zzz_Deluxe_P.pak", &[dxp], "");
        assert_eq!(stale_bases(&[(a.clone(), built)], &[(b, built + 1)]).len(), 1);
        assert!(stale_bases(&[(a.clone(), built)], &[(a, built + 1)]).is_empty());
    }
}
