//! Export + install: the project's export copied into the local game, where a test launch picks it up.
//!
//! - It goes into HeroGame/DeluxeEdition/Paks (a test launch restages ~deluxe_mods from there) and
//!   HeroGame/Content/Paks/~deluxe_mods (what a plain launch reads), each .pak with Deluxe's standard .sig.
//! - The paks are numbered to load after every installed mod (`_9_P` at least).
//! - Only files Studio installed are ever overwritten or removed: `<cache>/installed.tsv` lists each one (project,
//!   path, size, mtime), and a file that changed since is left alone.
//! - The game must be closed.
//! - The local game only (Settings > Setup's game folder / MS_PAKS); never a remote copy.

use crate::import::Fmcli;
use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// the lowest `_N_P` an installed export gets
pub const MIN_N: u32 = 9;

/// one installed file
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub project: String,
    pub path: PathBuf,
    pub size: u64,
    pub mtime: u64,
}

fn manifest(cache: &Path) -> PathBuf {
    cache.join("installed.tsv")
}

pub fn read_manifest(cache: &Path) -> Vec<Entry> {
    std::fs::read_to_string(manifest(cache))
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            Some(Entry { project: f.first()?.to_string(), path: PathBuf::from(f.get(1)?), size: f.get(2)?.parse().ok()?, mtime: f.get(3)?.parse().ok()? })
        })
        .collect()
}

fn write_manifest(cache: &Path, es: &[Entry]) -> Result<()> {
    let mut t = String::from("# files Moveset Studio installed into the game: project, path, size, mtime\n");
    for e in es {
        t += &format!("{}\t{}\t{}\t{}\n", e.project, e.path.display(), e.size, e.mtime);
    }
    std::fs::create_dir_all(cache)?;
    std::fs::write(manifest(cache), t)?;
    Ok(())
}

fn stat(p: &Path) -> Option<(u64, u64)> {
    let m = std::fs::metadata(p).ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some((m.len(), t))
}

/// still the file Studio wrote (same size and mtime)
fn unchanged(e: &Entry) -> bool {
    stat(&e.path) == Some((e.size, e.mtime))
}

/// installed.tsv rows whose file is gone (moved or deleted by hand): one "not installed (files missing)" line each,
/// and the rows are dropped. Never fails and never writes the files again
pub fn prune_missing(cache: &Path) -> Vec<String> {
    let all = read_manifest(cache);
    let (gone, keep): (Vec<Entry>, Vec<Entry>) = all.into_iter().partition(|e| !e.path.exists());
    if gone.is_empty() {
        return Vec::new();
    }
    let mut r: Vec<String> = gone.iter().map(|e| format!("not installed (files missing): {} ({})", e.path.display(), e.project)).collect();
    if let Err(e) = write_manifest(cache, &keep) {
        r.push(format!("installed.tsv not updated ({e:#}); the rows stay"));
    }
    r
}

/// the stale-base check over what's installed: each Studio export's .utoc in installed.tsv, built at its row's mtime,
/// against every other mod container the shipper scan finds (modpaks::containers, as dx uses), with its .utoc mtime
pub fn stale_check(fm: &Fmcli, log: &dyn Fn(String)) -> Vec<String> {
    let man = read_manifest(&fm.cache);
    let own: Vec<String> = man.iter().filter_map(|e| e.path.file_name().map(|n| n.to_string_lossy().to_lowercase())).collect();
    let mut out = dblist_check(fm, &man);
    let mut ours: Vec<(crate::modpaks::Container, u64)> = Vec::new();
    for e in man.iter().filter(|e| e.path.extension().is_some_and(|x| x == "utoc") && e.path.exists()) {
        let n = e.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if ours.iter().any(|(c, _)| c.utoc.file_name() == e.path.file_name()) {
            continue;
        }
        match crate::modpaks::index_utoc(fm, &e.path, log) {
            Some(c) => ours.push((c, e.mtime)),
            None => out.push(format!("{n}: not checked (its package list wasn't read; is retoc set in Settings?)")),
        }
    }
    if ours.is_empty() {
        return out;
    }
    let others: Vec<(crate::modpaks::Container, u64)> = crate::modpaks::containers(fm, None, log)
        .into_iter()
        .filter(|c| !c.utoc.file_name().is_some_and(|n| own.contains(&n.to_string_lossy().to_lowercase())))
        .filter_map(|c| {
            let t = stat(&c.utoc)?.1;
            Some((c, t))
        })
        .collect();
    out.extend(crate::modpaks::stale_bases(&ours, &others));
    out
}

/// installed Studio .paks (installed.tsv, or named like a Studio DB pak) that ship a DB/dblist.txt missing lines of the
/// dblist they would build on now (the highest non-Studio one, modpaks::dblist): built on an older base, they hide
/// the newer mod's files from the game
fn dblist_check(fm: &Fmcli, man: &[Entry]) -> Vec<String> {
    let mut out = Vec::new();
    let mut base: Option<Option<(String, String)>> = None;
    let mut seen = Vec::new();
    // what installed.tsv lists, and any Studio DB pak in the game's mod folders (installed by hand or another cache)
    let mut paks: Vec<PathBuf> = man.iter().filter(|e| e.path.extension().is_some_and(|x| x == "pak") && e.path.exists()).map(|e| e.path.clone()).collect();
    if let Some(d) = crate::modpaks::mods_dir(fm) {
        paks.extend(crate::import::find_files(&d, ".pak").filter(|p| p.file_name().is_some_and(|n| crate::modpaks::studio_db_pak(&n.to_string_lossy()))));
    }
    for path in paks {
        let Some(n) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        if seen.contains(&n) {
            continue;
        }
        seen.push(n.clone());
        let Ok(files) = crate::modpaks::read_index(&path) else { continue };
        let m = crate::modpaks::ModPak { path: path.clone(), name: n.clone(), files };
        let Some(f) = m.files.iter().find(|f| f.path.eq_ignore_ascii_case("HeroGame/Content/DB/dblist.txt")) else { continue };
        let Ok(ours) = m.read(f) else { continue };
        let b = base.get_or_insert_with(|| {
            let d = crate::modpaks::dblist(fm, "").ok()?;
            let t = std::fs::read(&d.path).ok()?;
            Some((d.from.unwrap_or_else(|| "the game".into()), String::from_utf8_lossy(&t).into_owned()))
        });
        let Some((from, bt)) = b else {
            out.push(format!("{n}: its DB/dblist.txt was not checked (the installed dblist wasn't read)"));
            continue;
        };
        let lost = crate::modpaks::dblist_missing(&String::from_utf8_lossy(&ours), bt);
        if !lost.is_empty() {
            out.push(format!(
                "{n} ships a DB/dblist.txt that lacks {} line(s) of {from}'s and overrides it, so the game skips those DB files; re-export (first missing: {})",
                lost.len(),
                lost[0]
            ));
        }
    }
    out
}

/// file names Studio installed (any project): the mod mirror leaves them out, so the game files Studio reads don't
/// include its own edits
pub fn own_names(cache: &Path) -> Vec<String> {
    read_manifest(cache).iter().filter_map(|e| e.path.file_name().map(|n| n.to_string_lossy().into_owned())).collect()
}

/// the folders an export installs into: [DeluxeEdition/Paks, Content/Paks/~deluxe_mods] of the local game
pub fn targets(fm: &Fmcli) -> Result<Vec<PathBuf>> {
    let hero = game_hero(fm)?;
    let deluxe = hero.join("DeluxeEdition").join("Paks");
    if !deluxe.is_dir() {
        bail!("{} not found: Export + install needs Deluxe Edition installed (else copy out/ into Paks/~mods yourself)", deluxe.display());
    }
    Ok(vec![deluxe, hero.join("Content").join("Paks").join("~deluxe_mods")])
}

/// the installed game's HeroGame folder (install targets, the mods' .sig): see hero_of
pub fn game_hero(fm: &Fmcli) -> Result<PathBuf> {
    let game = crate::settings::var("MS_GAME").filter(|p| !p.is_empty()).map(PathBuf::from);
    hero_of(game.as_deref(), fm.paks.as_deref(), crate::roster::paks_dir(&fm.exe).as_deref())
}

/// the installed game's HeroGame folder, from the first source that has one:
/// 1. MS_GAME: the game folder, its HeroGame, or any folder inside HeroGame;
/// 2. the Paks folder Studio reads (MS_LAYER / the Paks field) when it is the game's own (…/HeroGame/Content/Paks);
/// 3. the game Paks folder (MS_PAKS).
/// A standalone copy of the paks (a vanilla-paks folder) has no HeroGame above it and is skipped.
fn hero_of(game: Option<&Path>, layer: Option<&Path>, paks: Option<&Path>) -> Result<PathBuf> {
    if let Some(g) = game {
        let h = g.join("HeroGame");
        return if g.ends_with("HeroGame") && g.is_dir() {
            Ok(g.to_path_buf())
        } else if h.is_dir() {
            Ok(h)
        } else {
            crate::import::hero_game(g).with_context(|| format!("MS_GAME {}: no HeroGame folder in it or above it", g.display()))
        };
    }
    if let Some(h) = layer.and_then(crate::import::hero_game) {
        return Ok(h);
    }
    if let Some(h) = paks.and_then(crate::import::hero_game) {
        return Ok(h);
    }
    let seen: Vec<String> = [("the Paks field / MS_LAYER", layer), ("MS_PAKS", paks)]
        .iter()
        .filter_map(|(n, p)| p.map(|p| format!("{n}: {}", p.display())))
        .collect();
    bail!(
        "can't find the installed game (a HeroGame folder){}. Set MS_GAME to the game folder (the one holding HeroGame), \
         or the Paks field / MS_LAYER to …/HeroGame/Content/Paks",
        if seen.is_empty() { String::new() } else { format!(": none above {}", seen.join(", ")) }
    )
}

/// the game's process, when it runs
pub fn game_running() -> Option<String> {
    #[cfg(windows)]
    {
        let o = std::process::Command::new("tasklist").args(["/NH", "/FO", "CSV"]).output().ok()?;
        return String::from_utf8_lossy(&o.stdout).lines().map(|l| l.split(',').next().unwrap_or(l).trim_matches('"').to_string()).find(|n| is_exe(n));
    }
    #[cfg(not(windows))]
    {
        for e in std::fs::read_dir("/proc").ok()?.flatten() {
            if !e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            // the process name (Wine sets it to the exe's), or an argument that is the exe itself; a zombie (exited,
            // not reaped) holds no files and has an empty cmdline, so it doesn't count
            let comm = std::fs::read_to_string(e.path().join("comm")).unwrap_or_default();
            let cmd = std::fs::read(e.path().join("cmdline")).unwrap_or_default();
            let exe_arg = cmd.split(|&b| b == 0).any(|a| is_exe(&String::from_utf8_lossy(a)));
            if !cmd.is_empty() && (is_exe(comm.trim()) || exe_arg) {
                return Some(format!("pid {} ({})", e.file_name().to_string_lossy(), comm.trim()));
            }
        }
        None
    }
}

/// the game's exe, by its file name (a path's last part, either slash)
fn is_exe(s: &str) -> bool {
    let name = s.rsplit(['/', '\\']).next().unwrap_or(s).to_ascii_lowercase();
    name == "ajgame.exe" || name == "ajgame"
}

/// the `_N` an installed export needs: above every installed mod pak that isn't the project's own, at least MIN_N
pub fn number(fm: &Fmcli, project: &str) -> Result<u32> {
    let mut top = 0;
    for d in targets(fm)? {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.ends_with("_P.pak") && !crate::modpaks::is_own_export(&n, project) {
                top = top.max(crate::modpaks::patch_order(&n));
            }
        }
    }
    Ok(crate::modpaks::patch_number_above(top).max(MIN_N))
}

/// Deluxe's standard .sig, which every exported .pak gets: the bytes most installed mod paks' sigs share, read from
/// the local game (DeluxeEdition/Paks, else the `~` folders under Content/Paks). Returns a file holding them (the
/// source) and the bytes. Never kept in the repo.
pub fn standard_sig(fm: &Fmcli) -> Result<(PathBuf, Vec<u8>)> {
    let hero = game_hero(fm).context("export copies the installed mods' .sig")?;
    let content = hero.join("Content").join("Paks");
    let mut dirs = vec![hero.join("DeluxeEdition").join("Paks")];
    for e in std::fs::read_dir(&content).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with('~') && e.path().is_dir() {
            dirs.push(e.path());
        }
    }
    let own = own_names(&fm.cache);
    for d in &dirs {
        let mut count: BTreeMap<Vec<u8>, (usize, PathBuf)> = BTreeMap::new();
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if !n.ends_with(".sig") || own.contains(&n) {
                continue;
            }
            if let Ok(b) = std::fs::read(e.path()) {
                if !b.is_empty() {
                    count.entry(b).or_insert((0, e.path())).0 += 1;
                }
            }
        }
        if let Some((b, (_, f))) = count.into_iter().max_by_key(|(_, (n, _))| *n) {
            return Ok((f, b));
        }
    }
    bail!("no mod .sig to copy in {}: export gives every .pak the standard Deluxe .sig", dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(", "))
}

/// every export .pak in `out` of `project` (see modpaks::is_export_file_of) has a .sig holding `sig`'s bytes
pub fn check_sigs(out: &Path, project: &str, sig: &[u8]) -> Result<String> {
    let mut r = String::new();
    let mut bad = Vec::new();
    for f in export_files(out, project).iter().filter(|f| f.extension().is_some_and(|x| x == "pak")) {
        let s = f.with_extension("sig");
        let n = f.file_name().unwrap().to_string_lossy();
        match std::fs::read(&s) {
            Ok(b) if b.is_empty() => bad.push(format!("{n}: its .sig is empty")),
            Ok(b) if b != sig => bad.push(format!("{n}: its .sig differs from the game's standard one")),
            Ok(_) => r += &format!("{n}: .sig ok\n"),
            Err(_) => bad.push(format!("{n}: no .sig")),
        }
    }
    if !bad.is_empty() {
        bail!("export check failed:\n  {}", bad.join("\n  "));
    }
    Ok(r)
}

/// is a manifest entry's project `project`'s? The project's own name covers every character's export (`<Name>_PlNNN`),
/// a character's covers only its own
fn covers(entry_project: &str, project: &str) -> bool {
    entry_project == project || (crate::modpaks::base_project(entry_project) == project && entry_project != project)
}

/// remove the project's installed files (`<Name>_PlNNN`: that character's only); a file changed since it was
/// installed is kept and named
pub fn uninstall(cache: &Path, project: &str) -> Result<String> {
    uninstall_where(cache, |p| covers(p, project))
}

/// remove what the combined export of `project` installed (not its characters' exports)
pub fn uninstall_combined(cache: &Path, project: &str) -> Result<String> {
    uninstall_where(cache, |p| p == project)
}

fn uninstall_where(cache: &Path, mine: impl Fn(&str) -> bool) -> Result<String> {
    if let Some(g) = game_running() {
        bail!("the game is running ({g}); close it first");
    }
    let all = read_manifest(cache);
    let (mine, rest): (Vec<Entry>, Vec<Entry>) = all.into_iter().partition(|e| mine(&e.project));
    let mut keep = rest;
    let mut r = String::new();
    for e in &mine {
        if !e.path.exists() {
            r += &format!("gone already: {}\n", e.path.display());
        } else if unchanged(e) {
            std::fs::remove_file(&e.path).with_context(|| format!("remove {}", e.path.display()))?;
            r += &format!("removed {}\n", e.path.display());
        } else {
            r += &format!("kept {} (changed since Studio installed it)\n", e.path.display());
            keep.push(e.clone());
        }
    }
    write_manifest(cache, &keep)?;
    if mine.is_empty() {
        r += "nothing of this export's is installed\n";
    }
    Ok(r)
}

/// copy an export (`files` in `out`: paks with their .sig, containers) into the game. `project`: the project, or
/// `<Name>_PlNNN` for one character's export
pub fn install(fm: &Fmcli, project: &str, files: &[PathBuf]) -> Result<String> {
    if let Some(g) = game_running() {
        bail!("the game is running ({g}); close it first");
    }
    let dirs = targets(fm)?;
    let names: Vec<String> = files.iter().filter_map(|f| f.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
    for n in &names {
        let stem = n.rsplit_once('.').map(|x| x.0).unwrap_or(n);
        if !crate::modpaks::is_export_file_of(n, project) {
            bail!("{n} isn't one of this export's files ({project})");
        }
        if n.ends_with(".pak") && !names.contains(&format!("{stem}.sig")) {
            bail!("{n} has no .sig beside it");
        }
    }
    let manifest = read_manifest(&fm.cache);
    let mut plan: Vec<(PathBuf, &Path)> = Vec::new();
    for d in &dirs {
        for (f, n) in files.iter().zip(&names) {
            plan.push((d.join(n), f.as_path()));
        }
    }
    // nothing is written unless every destination is free or Studio's own unchanged file
    let blocked: Vec<String> = plan
        .iter()
        .filter(|(to, _)| to.exists() && !manifest.iter().any(|e| &e.path == to && unchanged(e)))
        .map(|(to, _)| to.display().to_string())
        .collect();
    if !blocked.is_empty() {
        bail!("not installed: these files exist and Moveset Studio didn't install them (or they changed since):\n  {}", blocked.join("\n  "));
    }
    // the project's earlier install goes first (an earlier number, or files the export no longer makes)
    let mut r = uninstall(&fm.cache, project)?;
    let mut es: Vec<Entry> = read_manifest(&fm.cache).into_iter().filter(|e| !plan.iter().any(|(to, _)| &e.path == to)).collect();
    for (to, from) in &plan {
        std::fs::create_dir_all(to.parent().unwrap())?;
        let _ = std::fs::remove_file(to);
        std::fs::copy(from, to)
        .with_context(|| format!("write {}", to.display()))?;
        let (size, mtime) = stat(to).context("stat")?;
        es.push(Entry { project: project.to_string(), path: to.clone(), size, mtime });
        r += &format!("installed {}\n", to.display());
    }
    write_manifest(&fm.cache, &es)?;
    Ok(r)
}

/// the export's files in `out` that an install copies: its legacy pak, its IoStore container and their sigs
/// (`project`: the project for the combined export, `<Name>_PlNNN` for one character's)
pub fn export_files(out: &Path, project: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(out)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            crate::modpaks::is_export_file_of(&n, project)
        })
        .collect();
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hero_from_each_source() {
        let t = std::env::temp_dir().join(format!("ms-hero-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let game = t.join("AJ");
        let hero = game.join("HeroGame");
        let paks = hero.join("Content").join("Paks");
        let vanilla = t.join("aj-vanilla-paks");
        std::fs::create_dir_all(&paks).unwrap();
        std::fs::create_dir_all(&vanilla).unwrap();
        // MS_GAME: the game folder, HeroGame itself, or a folder inside it; it wins over the others
        assert_eq!(hero_of(Some(&game), Some(&vanilla), Some(&vanilla)).unwrap(), hero);
        assert_eq!(hero_of(Some(&hero), None, None).unwrap(), hero);
        assert_eq!(hero_of(Some(&paks), None, None).unwrap(), hero);
        assert!(hero_of(Some(&vanilla), Some(&paks), None).unwrap_err().to_string().contains("MS_GAME"));
        // the layer (MS_LAYER) when it is the game's Paks, over a standalone paks copy (the laptop's case)
        assert_eq!(hero_of(None, Some(&paks), Some(&vanilla)).unwrap(), hero);
        // the paks setting when the layer is a hand-made one
        assert_eq!(hero_of(None, Some(&vanilla), Some(&paks)).unwrap(), hero);
        assert_eq!(hero_of(None, None, Some(&paks)).unwrap(), hero);
        // none: the error names what to set and what was looked at
        let e = hero_of(None, Some(&vanilla), Some(&vanilla)).unwrap_err().to_string();
        assert!(e.contains("MS_GAME") && e.contains("MS_LAYER") && e.contains("aj-vanilla-paks"), "{e}");
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn game_exe_names() {
        assert!(is_exe("Z:\\games\\AJ\\HeroGame\\Binaries\\Win64\\AJGAME.exe"));
        assert!(is_exe("AJGAME.exe"));
        assert!(!is_exe("grep AJGAME"));
        assert!(!is_exe("/usr/bin/zsh"));
    }

    #[test]
    fn per_character_installs_are_the_projects() {
        assert!(covers("Me", "Me") && covers("Me_Pl160", "Me") && covers("Me_Pl160", "Me_Pl160"));
        assert!(!covers("Me", "Me_Pl160") && !covers("Me_Pl02", "Me_Pl160") && !covers("Mega", "Me"));
    }

    #[test]
    fn export_check_wants_the_standard_sig_on_every_pak() {
        let d = std::env::temp_dir().join(format!("ms-sig-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let std_sig = b"standard".to_vec();
        std::fs::write(d.join("zzz_T_Pl02_9_P.pak"), b"p").unwrap();
        std::fs::write(d.join("zzz_T_Pl02loose_9_P.pak"), b"p").unwrap();
        // another character's pak isn't this export's
        std::fs::write(d.join("zzz_T_Pl03_9_P.pak"), b"p").unwrap();
        let e = check_sigs(&d, "T_Pl02", &std_sig).unwrap_err().to_string();
        assert!(e.contains("zzz_T_Pl02_9_P.pak: no .sig") && !e.contains("Pl03"), "{e}");
        std::fs::write(d.join("zzz_T_Pl02_9_P.sig"), b"").unwrap();
        std::fs::write(d.join("zzz_T_Pl02loose_9_P.sig"), b"other").unwrap();
        let e = check_sigs(&d, "T_Pl02", &std_sig).unwrap_err().to_string();
        assert!(e.contains("is empty") && e.contains("differs"), "{e}");
        std::fs::write(d.join("zzz_T_Pl02_9_P.sig"), &std_sig).unwrap();
        std::fs::write(d.join("zzz_T_Pl02loose_9_P.sig"), &std_sig).unwrap();
        assert!(check_sigs(&d, "T_Pl02", &std_sig).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn manifest_round_trip_and_uninstall_keeps_changed() {
        let root = std::env::temp_dir().join(format!("ms-install-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let (a, b) = (root.join("zzz_T_9_P.utoc"), root.join("zzz_T_9_P.ucas"));
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();
        let entry = |p: &Path| {
            let (size, mtime) = stat(p).unwrap();
            Entry { project: "T".into(), path: p.to_path_buf(), size, mtime }
        };
        write_manifest(&root, &[entry(&a), entry(&b)]).unwrap();
        assert_eq!(read_manifest(&root).len(), 2);
        // b changed after the install: kept
        std::fs::write(&b, b"bigger").unwrap();
        if game_running().is_none() {
            let r = uninstall(&root, "T").unwrap();
            assert!(!a.exists() && b.exists(), "{r}");
            assert_eq!(read_manifest(&root).len(), 1);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_rows_are_reported_and_dropped_never_recreated() {
        let root = std::env::temp_dir().join(format!("ms-prune-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let (a, b) = (root.join("zzz_T_11_P.utoc"), root.join("zzz_T_11_P.ucas"));
        std::fs::write(&a, b"a").unwrap();
        let (size, mtime) = stat(&a).unwrap();
        let ea = Entry { project: "T_Pl02".into(), path: a.clone(), size, mtime };
        let eb = Entry { project: "T_Pl02".into(), path: b.clone(), size: 1, mtime };
        write_manifest(&root, &[ea.clone(), eb]).unwrap();
        let r = prune_missing(&root);
        assert_eq!(r, vec![format!("not installed (files missing): {} (T_Pl02)", b.display())]);
        assert!(!b.exists(), "never recreated");
        assert_eq!(read_manifest(&root), vec![ea]);
        // nothing more to say the second time; a missing manifest is fine too
        assert!(prune_missing(&root).is_empty());
        assert!(prune_missing(&root.join("none")).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
