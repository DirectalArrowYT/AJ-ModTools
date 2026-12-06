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
    let lua = format!("HeroGame/Content/Script/Character/Player/{pl}/Battle/Action/Attack/");
    if path.len() > db.len() && path[..db.len()].eq_ignore_ascii_case(&db) {
        Some(("db", path.to_string()))
    } else if path.len() > lua.len() && path[..lua.len()].eq_ignore_ascii_case(&lua) {
        Some(("lua", path.to_string()))
    } else {
        None
    }
}

/// every legacy pak below the game's Paks folder that isn't the game's own or an IoStore stub, in load order
/// (lowest priority first). `skip` drops paks whose name starts with it (the project's own export).
pub fn scan(paks: &Path, skip: &str) -> Vec<ModPak> {
    let mut out = Vec::new();
    for p in crate::import::find_files(paks, ".pak") {
        let name = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        if p.parent() == Some(paks) || p.with_extension("utoc").exists() || (!skip.is_empty() && name.starts_with(skip)) {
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
    let sig: String = used
        .iter()
        .map(|m| {
            let md = std::fs::metadata(&m.path).ok();
            let t = md.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
            format!("{}\t{}\t{t}\n", m.path.display(), md.map(|m| m.len()).unwrap_or(0))
        })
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
            let dst = dir.join(sub).join(&rel);
            std::fs::create_dir_all(dst.parent().unwrap())?;
            std::fs::write(&dst, m.read(f)?)?;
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
    let Some(paks) = crate::roster::paks_dir(&fm.exe) else { return (dir, Vec::new()) };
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
