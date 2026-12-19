//! Reads the user's own game through fmcli (FModel's headless CLI) into a local cache.
//! Nothing is written to the game folder. The cache is per fighter: <cache>/<PlNN>/...

use std::collections::{BTreeMap, HashMap};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;
use serde_json::Value;

pub const C: &str = "HeroGame/Content";

#[derive(Clone, Debug)]
pub struct Fmcli {
    pub exe: PathBuf,
    pub game: String,
    pub cache: PathBuf,
    /// cgroup memory cap on Linux (wide fmcli globs can eat the desktop)
    pub mem_max: String,
    /// read this Paks folder instead of the game's (e.g. vanilla paks plus a mod's paks, hardlinked)
    pub paks: Option<PathBuf>,
}

impl Fmcli {
    pub fn from_env() -> Self {
        let exe = crate::settings::var("FMCLI").map(PathBuf::from).unwrap_or_else(|| "fmcli".into());
        let cache = crate::settings::var("MS_CACHE")
            .map(PathBuf::from)
            .unwrap_or_else(|| dirs::cache_dir().unwrap_or_else(|| ".".into()).join("moveset-studio"));
        // MS_LAYER: a Paks folder to read instead of fmcli's (vanilla + a mod's paks, hardlinked; or the game's own
        // Paks folder, whose mod subfolders are then read too, see resolve_paks)
        let paks = crate::settings::var("MS_LAYER").filter(|p| !p.to_string_lossy().trim().is_empty()).map(PathBuf::from);
        let mut f = Fmcli { exe, game: "aj".into(), cache, mem_max: "6G".into(), paks: None };
        f.paks = paks.map(|p| f.resolve_paks(&p));
        f
    }

    /// a game Paks folder with mod subfolders (~mods, ~deluxe_mods, ...) as the game loads it: vanilla and every mod
    /// hardlinked flat into `<cache>/paks-installed` (fmcli and retoc read one folder; the game folder is only read).
    /// Relinked on every call, so mods installed or removed since show up. Other folders are used as they are.
    pub fn resolve_paks(&self, p: &Path) -> PathBuf {
        match mirror_installed(p, &self.cache.join("paks-installed")) {
            Ok(Some(dst)) => dst,
            Ok(None) => p.to_path_buf(),
            Err(e) => {
                eprintln!("reading {} with its mods failed ({e:#}); reading it without them", p.display());
                p.to_path_buf()
            }
        }
    }

    /// the Paks layer's name (its folder name), None for the game's own Paks
    pub fn layer(&self) -> Option<String> {
        self.paks.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned())
    }

    fn run(&self, args: &[&str]) -> Result<String> {
        self.run_game(&self.game, args)
    }

    pub fn run_pub(&self, args: &[&str]) -> Result<String> {
        self.run(args)
    }

    /// fmcli on a folder of containers of our own (`custom --dir`), with the game's AES key and engine version
    pub fn run_dir(&self, dir: &Path, args: &[&str]) -> Result<String> {
        let cfg = crate::roster::aj_config(&self.exe);
        let aes = crate::settings::aes().or_else(|| cfg.as_ref().and_then(|c| c["aes"].as_str().map(String::from)));
        let ver = cfg.as_ref().and_then(|c| c["version"].as_str().map(String::from)).unwrap_or_else(|| crate::roster::AJ_VERSION.into());
        let d = dir.to_string_lossy().into_owned();
        let mut a: Vec<&str> = args.to_vec();
        a.extend(["--dir", &d, "--ver", &ver]);
        if let Some(k) = aes.as_deref() {
            a.extend(["--aes", k]);
        }
        self.run_game("custom", &a)
    }

    fn run_game(&self, game: &str, args: &[&str]) -> Result<String> {
        let mut cmd;
        if cfg!(target_os = "linux") && !self.mem_max.is_empty() && which("systemd-run") {
            cmd = Command::new("systemd-run");
            cmd.args(["--user", "--scope", "-q", "-p", &format!("MemoryMax={}", self.mem_max)]).arg(&self.exe);
        } else {
            cmd = Command::new(&self.exe);
        }
        // the game itself runs as fmcli's `custom` game with the folder, key and version from Studio's settings
        // (Settings > Setup), so fmcli needs no games.json: the Paks layer (MS_LAYER / the Paks field), else the
        // game's own Paks. Runs that name their own folder (run_dir) pass their own.
        if game == self.game {
            let dir = self.mount_dir().context("no game Paks folder: set the game folder in Settings > Setup")?;
            let aes = crate::settings::aes().context("no AES key: set it in Settings > Setup")?;
            cmd.arg("custom").args(args).arg("--dir").arg(dir).args(["--ver", crate::roster::AJ_VERSION, "--aes", &aes]);
        } else {
            cmd.arg(game).args(args);
        }
        // one fmcli at a time (each maps the whole game, ~1 GB; effects load on several threads)
        static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let t0 = std::time::Instant::now();
        let out = cmd.output().with_context(|| format!("run {}", self.exe.display()))?;
        // MS_FMCLI_TRACE=1: every fmcli call and its wall time on stderr (what a load costs, and in how many mounts)
        if std::env::var_os("MS_FMCLI_TRACE").is_some() {
            eprintln!("fmcli {:>6} ms  {}", t0.elapsed().as_millis(), args.iter().take(3).copied().collect::<Vec<_>>().join(" "));
        }
        if !out.status.success() {
            let e = String::from_utf8_lossy(&out.stderr);
            bail!("fmcli {} failed: {}", args.iter().take(2).copied().collect::<Vec<_>>().join(" "), &e[e.len().saturating_sub(600)..]);
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// a fighter's cache: <cache>/<pl> for the game's Paks, <cache>/layer-<name>/<pl> for a layer
    pub fn dir(&self, pl: &str) -> PathBuf {
        match self.layer() {
            Some(l) => self.cache.join(format!("layer-{l}")).join(pl),
            None => self.cache.join(pl),
        }
    }

    /// `kind` (raw/json/export) of `glob` into <cache>/<pl>/<sub>, skipped when already there
    pub fn export(&self, pl: &str, kind: &str, glob: &str, sub: &str, force: bool) -> Result<PathBuf> {
        let d = self.dir(pl).join(sub);
        if force || !has_files(&d) {
            let ds = d.to_string_lossy().into_owned();
            let mut a = vec![kind, glob, "-o", ds.as_str()];
            if kind == "export" {
                a.extend(["--mesh", "ueformat"]);
            }
            self.run(&a)?;
        }
        Ok(d)
    }

    /// the folder of containers fmcli reads: the layer (MS_LAYER / the Paks field), else the game's Paks folder
    pub fn mount_dir(&self) -> Option<PathBuf> {
        self.paks.clone().or_else(|| crate::roster::paks_dir(&self.exe))
    }

    /// a stamp for a game-wide extract (import::stamped): every container fmcli mounts, by path, size and mtime.
    /// It changes when any pak is added, removed, replaced or rebuilt, mods and game updates alike. Re-read at most
    /// every few seconds (effects ask for it once per asset).
    pub fn mount_sig(&self) -> String {
        let Some(d) = self.mount_dir() else { return "no-mount".into() };
        static MEMO: std::sync::Mutex<Option<(PathBuf, std::time::Instant, String)>> = std::sync::Mutex::new(None);
        let mut g = MEMO.lock().unwrap();
        if let Some((p, t, s)) = g.as_ref() {
            if *p == d && t.elapsed() < std::time::Duration::from_secs(3) {
                return s.clone();
            }
        }
        let s = mount_sig_of(&d);
        *g = Some((d, std::time::Instant::now(), s.clone()));
        s
    }

    pub fn ls(&self, glob: &str) -> Result<Vec<String>> {
        Ok(self.run(&["ls", glob])?.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
    }
}

/// see Fmcli::mount_sig: FNV-1a over (relative path, size, mtime) of every .utoc/.ucas/.pak below `d`
pub fn mount_sig_of(d: &Path) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut n = 0;
    for f in find_files(d, "") {
        if !f.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e, "utoc" | "ucas" | "pak")) {
            continue;
        }
        let md = std::fs::metadata(&f).ok();
        let t = md.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
        let rel = f.strip_prefix(d).unwrap_or(&f).to_string_lossy().into_owned();
        for b in format!("{rel}\0{}\0{t}\n", md.map(|m| m.len()).unwrap_or(0)).bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        n += 1;
    }
    format!("mount {n} {h:016x}")
}

fn which(p: &str) -> bool {
    std::env::var_os("PATH").map(|ps| std::env::split_paths(&ps).any(|d| d.join(p).is_file())).unwrap_or(false)
}

pub fn has_files(d: &Path) -> bool {
    find_files(d, "").next().is_some()
}

/// recursive file walk filtered by suffix
pub fn find_files(d: &Path, suffix: &str) -> impl Iterator<Item = PathBuf> {
    let mut stack = vec![d.to_path_buf()];
    let mut out = Vec::new();
    while let Some(p) = stack.pop() {
        if let Ok(rd) = std::fs::read_dir(&p) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.to_string_lossy().ends_with(suffix) {
                    out.push(p);
                }
            }
        }
    }
    out.sort();
    out.into_iter()
}

/// "/Game/Character/..." -> "HeroGame/Content/Character/..."
pub fn game_to_pak(p: &str) -> String {
    format!("{C}{}", p.strip_prefix("/Game").unwrap_or(p))
}

/// cache sub-folder name for an asset path
pub fn slug(p: &str) -> String {
    p.rsplit('/').next().unwrap_or(p).to_string()
}

/// Everything the move list needs, plus the main costume mesh. Slow the first time (a few fmcli runs).
pub fn import_fighter(fm: &Fmcli, pl: &str, force: bool, log: &dyn Fn(String)) -> Result<()> {
    log(format!("{pl}: attack DB"));
    let r = fm.export(pl, "raw", &format!("{C}/DB/Character/Player/{pl}/Attack/**"), "db", force);
    // a Deluxe clone may ship little or no DB of its own (the game falls back to its base's files, see clone_db)
    if let Err(e) = r {
        if crate::roster::clone_base_of(fm, pl).is_none() {
            return Err(match crate::roster::clone_fallback_off(fm, pl, "attack DB") {
                Some(w) => e.context(w),
                None => e,
            });
        }
        std::fs::create_dir_all(fm.dir(pl).join("db"))?;
        // marks the export as done, so it isn't retried on every load
        std::fs::write(fm.dir(pl).join("db/none.txt"), format!("{e:#}\n"))?;
    }
    // projectile files (`弾名` in ActionAttackParam); the marker keeps older caches from re-running it each time
    let prj_mark = fm.dir(pl).join("db/projectiles.txt");
    if force || !prj_mark.exists() {
        log(format!("{pl}: projectiles"));
        let d = fm.dir(pl).join("db").to_string_lossy().into_owned();
        // a fighter with no Projectile folder makes fmcli report no match: that's fine
        let _ = fm.run_pub(&["raw", &format!("{C}/DB/Character/Player/{pl}/Projectile/**"), "-o", &d]);
        std::fs::write(&prj_mark, "")?;
    }
    log(format!("{pl}: attack Lua"));
    fm.export(pl, "raw", &format!("{C}/Script/Character/Player/{pl}/Battle/Action/Attack/**"), "lua", force)?;
    log(format!("{pl}: battle scripts"));
    import_scripts(fm, pl, force)?;
    log(format!("{pl}: anim table"));
    fm.export(pl, "json", &format!("{C}/Character/Common/AnimTable/DA_AnimTable_{pl}.uasset"), "table", force)?;
    ensure_mesh(fm, pl, force, log)
}

/// the script trees the training-stage sim loads (DESIGN.md 9d): the fighter's whole Script folder, and the
/// shared Common ones in <cache>/_common
pub fn import_scripts(fm: &Fmcli, pl: &str, force: bool) -> Result<()> {
    fm.export(pl, "raw", &format!("{C}/Script/Character/Player/{pl}/**"), "scripts", force)?;
    fm.export("_common", "raw", &format!("{C}/Script/Character/Player/Common/**"), "scripts", force)?;
    fm.export("_common", "raw", &format!("{C}/Script/Common/**"), "basic", force)?;
    Ok(())
}

/// script roots for `pl`, highest priority first (each holds HeroGame/Content/Script/...)
pub fn script_roots(fm: &Fmcli, pl: &str, fighter_root: &Path) -> Vec<PathBuf> {
    let mut v = vec![fighter_root.join("lua"), fm.dir(pl).join("lua"), fm.dir(pl).join("scripts")];
    v.dedup();
    v.push(fm.dir("_common").join("scripts"));
    v.push(fm.dir("_common").join("basic"));
    v
}

/// export the fighter's main costume mesh once (or note in mesh/none.txt that it has none)
pub fn ensure_mesh(fm: &Fmcli, pl: &str, force: bool, log: &dyn Fn(String)) -> Result<()> {
    log(format!("{pl}: model"));
    let mesh_dir = fm.dir(pl).join("mesh");
    // v2: none.txt from before the _001 / clone fallbacks is retried once
    let none = mesh_dir.join("none.txt");
    if std::fs::read_to_string(&none).is_ok_and(|t| !t.starts_with("v2 ")) {
        let _ = std::fs::remove_dir_all(&mesh_dir);
    }
    // some modded fighters have no mesh of their own (they borrow another's); moves and values still work
    if force || (find_files(&mesh_dir, ".uemodel").next().is_none() && !none.exists()) {
        if let Err(e) = import_mesh(fm, pl) {
            log(format!("{pl}: no model ({e:#})"));
            std::fs::create_dir_all(&mesh_dir)?;
            std::fs::write(&none, format!("v2 {e:#}\n"))?;
        }
    }
    Ok(())
}

/// the fighter (not Pl00, not `pl`) whose /PlNN/Animation/ paths an anim table names most
fn borrowed_from(table: &Path, pl: &str) -> Option<String> {
    let mut n: HashMap<String, usize> = HashMap::new();
    for f in find_files(table, ".json") {
        let s = std::fs::read_to_string(f).ok()?;
        for (i, _) in s.match_indices("/Animation/") {
            let head = &s[..i];
            let Some(k) = head.rfind("/Pl") else { continue };
            let who = &head[k + 1..];
            if who.len() > 2 && who[2..].chars().all(|c| c.is_ascii_digit()) && who != "Pl00" && who != pl {
                *n.entry(who.to_string()).or_default() += 1;
            }
        }
    }
    n.into_iter().max_by_key(|x| x.1).map(|x| x.0)
}

fn import_mesh(fm: &Fmcli, pl: &str) -> Result<()> {
    let low = pl.to_lowercase();
    let main = format!("{C}/Character/Player/{pl}/Model/{pl}_100/Mesh/SK_{low}_100.uasset");
    let mut cands = if fm.ls(&main).map(|v| !v.is_empty()).unwrap_or(false) {
        vec![main]
    } else {
        fm.ls(&format!("{C}/Character/Player/{pl}/Model/**/Mesh/SK_*.uasset"))?
            .into_iter()
            .filter(|p| !p.contains("PhysicsAsset") && !p.contains("_Ragdoll"))
            .collect()
    };
    // _000/_001 are usually skeleton carriers (a 24-vertex cube), but some fighters' only real mesh is _001: try them last
    let carrier = |p: &String| p.ends_with("_000.uasset") || p.ends_with("_001.uasset");
    cands.sort_by_key(|p| (carrier(p), p.ends_with("_000.uasset")));
    let mesh_dir = fm.dir(pl).join("mesh");
    for path in cands {
        let _ = std::fs::remove_dir_all(&mesh_dir);
        fm.export(pl, "export", &path, "mesh", true)?;
        let ok = find_files(&mesh_dir, ".uemodel")
            .next()
            .and_then(|m| crate::ueformat::read_model(&m).ok())
            .is_some_and(|m| m.positions.len() > 100);
        if ok {
            return Ok(());
        }
    }
    let _ = std::fs::remove_dir_all(&mesh_dir);
    bail!("no skeletal mesh found")
}

/// the fighter whose model `pl` uses: its own, or for a Deluxe clone with none, the base fighter from clones.txt
pub fn model_owner(fm: &Fmcli, pl: &str, force: bool, log: &dyn Fn(String)) -> String {
    let own = fm.dir(pl).join("mesh");
    if find_files(&own, ".uemodel").next().is_some() {
        return pl.to_string();
    }
    if let Some(base) = crate::roster::clone_base_of(fm, pl).filter(|b| b != pl) {
        log(format!("{pl}: using {base}'s model (Deluxe clone)"));
        if let Err(e) = ensure_mesh(fm, &base, force, log) {
            log(format!("{base}: {e:#}"));
        }
        return base;
    }
    // not in clones.txt: a variant like Pl216 (AFO Rewind) plays on its base fighter's body (Pl16); a mod's clone
    // (Alt AFO, Pl170) on the body of the fighter its anim table borrows most from (MS_BODY=PlNN overrides)
    let variant = pl.get(2..).and_then(|n| n.parse::<u32>().ok()).filter(|n| *n >= 100).map(|n| format!("Pl{}", n % 100));
    let borrowed = || std::env::var("MS_BODY").ok().or_else(|| borrowed_from(&fm.dir(pl).join("table"), pl));
    for (base, why) in [(variant, "variant"), (borrowed(), "its anim table plays its animations")] {
        let Some(base) = base.filter(|b| b != pl) else { continue };
        match ensure_mesh(fm, &base, force, log) {
            Ok(()) if find_files(&fm.dir(&base).join("mesh"), ".uemodel").next().is_some() => {
                log(format!("{pl}: no body of its own, using {base}'s ({why})"));
                return base;
            }
            _ => {}
        }
    }
    pl.to_string()
}

/// the fighter whose cache holds an asset: the one its path names (/Game/Character/Player/PlNN/...), else `pl`.
/// Fighters name their anims alike (AM_sa021_AttackUnique2_1), so another fighter's montage played here must not be
/// read from this fighter's cache
fn owner<'a>(pl: &'a str, game_path: &'a str) -> &'a str {
    game_path.split("/Character/Player/").nth(1).and_then(|r| r.split('/').next()).filter(|o| o.starts_with("Pl")).unwrap_or(pl)
}

/// a montage's json (lazy, per montage)
pub fn montage_json(fm: &Fmcli, pl: &str, game_path: &str) -> Result<PathBuf> {
    let pl = owner(pl, game_path);
    let sub = format!("am/{}", slug(game_path));
    let file = format!("{}.uasset", game_to_pak(game_path));
    // stamped with the mount: a montage read before a mod changed it (new notifies, a rebuilt pak) is read again
    let d = stamped(&fm.dir(pl).join(&sub), &fm.mount_sig(), |_| fm.export(pl, "json", &file, &sub, true).map(|_| ()))?;
    find_files(&d, ".json").next().context("montage json missing")
}

/// a clip's json (notifies) and .ueanim (keys), lazy
/// a clip's fmcli JSON and .ueanim, cached per clip and stamped with the container that wins for it (`cs`, highest
/// priority first; modpaks::clip_stamp): when another pak wins, or the winning pak is rebuilt, it is re-extracted
pub fn clip_files(fm: &Fmcli, pl: &str, game_path: &str, cs: &[crate::modpaks::Container]) -> Result<(PathBuf, PathBuf)> {
    let pl = owner(pl, game_path);
    let pak = format!("{}.uasset", game_to_pak(game_path));
    let s = slug(game_path);
    // the winning mod container; with none indexed (mods off, or paks outside the scanned folders) the whole mount
    let stamp = match crate::modpaks::clip_stamp(cs, game_path) {
        s if s == "game" => fm.mount_sig(),
        s => s,
    };
    let j = stamped(&fm.dir(pl).join(format!("clip/{s}")), &stamp, |_| fm.export(pl, "json", &pak, &format!("clip/{s}"), true).map(|_| ()))?;
    let a = stamped(&fm.dir(pl).join(format!("clipanim/{s}")), &stamp, |_| fm.export(pl, "export", &pak, &format!("clipanim/{s}"), true).map(|_| ()))?;
    Ok((
        find_files(&j, ".json").next().context("clip json missing")?,
        find_files(&a, ".ueanim").next().context("clip .ueanim missing")?,
    ))
}

/// a cache folder filled by `extract` and stamped (`container.txt`) with what it was extracted from: refilled when the
/// stamp differs, or when the folder has no stamp yet (caches from before stamping)
pub fn stamped(d: &Path, stamp: &str, extract: impl FnOnce(&Path) -> Result<()>) -> Result<PathBuf> {
    let st = d.join("container.txt");
    if std::fs::read_to_string(&st).ok().as_deref() != Some(stamp) || !find_files(d, "").any(|f| f != st) {
        let _ = std::fs::remove_dir_all(d);
        extract(d)?;
        std::fs::create_dir_all(d)?;
        std::fs::write(&st, stamp)?;
    }
    Ok(d.to_path_buf())
}

/// RGBA8 image
#[derive(Clone)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

pub fn read_png(p: &Path) -> Result<Image> {
    let mut d = ::png::Decoder::new(std::io::BufReader::new(std::fs::File::open(p)?));
    d.set_transformations(::png::Transformations::EXPAND | ::png::Transformations::STRIP_16);
    let mut r = d.read_info()?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf)?;
    buf.truncate(info.buffer_size());
    let n = (info.width * info.height) as usize;
    let rgba = match info.color_type {
        ::png::ColorType::Rgba => buf,
        ::png::ColorType::Rgb => buf.chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        ::png::ColorType::GrayscaleAlpha => buf.chunks(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        ::png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        t => bail!("{}: png {t:?}", p.display()),
    };
    if rgba.len() != n * 4 {
        bail!("{}: png size mismatch", p.display());
    }
    Ok(Image { w: info.width, h: info.height, rgba })
}

/// Diffuse texture (cached PNG) per mesh section, None where there is none, and whether the section shows by default
/// (`*_Shide*` slots are damage-costume pieces that DA_CostumeArrange only shows when the costume breaks).
/// A base costume mesh (Pl02_100) leaves its `*_CV` slots empty; the game fills them from a colour variant, so those
/// come from the first variant's materials (Pl02_101: `MII_Pl02100_body_CV` -> `MII_Pl02101_body`).
pub fn section_textures(fm: &Fmcli, pl: &str, mesh: &Path, sections: &[crate::ueformat::Section], log: &dyn Fn(String)) -> Vec<(Option<PathBuf>, bool)> {
    let mesh_dir = fm.dir(pl).join("mesh");
    let cv_dir = fm.dir(pl).join("mesh_cv");
    let mut names: Vec<String> = sections.iter().map(|s| s.material.clone()).collect();
    if sections.iter().any(|s| s.path.is_empty() || s.material == "None") {
        if let Err(e) = (|| -> Result<()> {
            let rel = mesh.strip_prefix(&mesh_dir)?.with_extension("uasset");
            let rel = rel.to_string_lossy().replace('\\', "/");
            // slot names: the uemodel only has "None" for empty slots
            let d = fm.export(pl, "json", &rel, "meshjson", false)?;
            let j: serde_json::Value = serde_json::from_slice(&std::fs::read(find_files(&d, ".json").next().context("mesh json")?)?)?;
            let slots: Vec<String> = j.as_array().into_iter().flatten()
                .filter_map(|o| o.get("SkeletalMaterials")?.as_array())
                .flatten()
                .map(|m| m.get("MaterialSlotName").and_then(|v| v.as_str()).unwrap_or("").to_string())
                .collect();
            // .../Model/<pl>_<n>/Mesh/SK_*.uasset
            let model = Path::new(&rel).parent().and_then(|p| p.parent()).context("mesh path")?;
            let costume = model.file_name().context("costume")?.to_string_lossy().into_owned();
            let n: u32 = costume.rsplit('_').next().unwrap_or("").parse()?;
            let variant = format!("{pl}_{}", n + 1);
            let (from, to) = (format!("{pl}{n}").to_lowercase(), format!("{pl}{}", n + 1).to_lowercase());
            let mut want = false;
            for (i, s) in sections.iter().enumerate() {
                if s.material == "None" {
                    if let Some(slot) = slots.get(i).and_then(|x| x.strip_suffix("_CV")) {
                        names[i] = slot.to_lowercase().replace(&from, &to);
                        want = true;
                    }
                }
            }
            if want {
                log(format!("{pl}: costume colours ({variant})"));
                let glob = format!("{}/{variant}/Mat/**", model.parent().context("model")?.to_string_lossy());
                fm.export(pl, "export", &glob, "mesh_cv", false)?;
            }
            Ok(())
        })() {
            log(format!("{pl}: costume colours: {e:#}"));
        }
    }
    let mut jsons = std::collections::HashMap::new();
    for d in [&mesh_dir, &cv_dir] {
        for p in find_files(d, ".json") {
            if let Some(n) = p.file_stem() {
                jsons.entry(n.to_string_lossy().to_lowercase()).or_insert(p);
            }
        }
    }
    names
        .iter()
        .map(|n| {
            let Some((tex, blend)) = material_diffuse(&jsons, n) else { return (None, !n.to_lowercase().contains("_shide")) };
            // translucent layers (eyeshadow) need masks the viewer doesn't do; damage-only pieces stay hidden
            let show = !n.to_lowercase().contains("_shide") && blend != 2;
            let Some(tex) = tex else { return (None, show) };
            let rel = format!("{}.png", game_to_pak(&tex));
            let tex_dir = fm.dir(pl).join("mesh_tex").join(slug(&tex));
            let mut found = [&mesh_dir, &cv_dir, &tex_dir].iter().map(|d| d.join(&rel)).find(|p| p.is_file());
            if found.is_none() && show {
                // shared textures (Character/Common/...) aren't exported with the mesh
                match fm.export(pl, "export", &format!("{}.uasset", game_to_pak(&tex)), &format!("mesh_tex/{}", slug(&tex)), false) {
                    Ok(_) => found = Some(tex_dir.join(&rel)).filter(|p| p.is_file()),
                    Err(e) => log(format!("texture {tex}: {e:#}")),
                }
            }
            (found, show)
        })
        .collect()
}

/// a material's diffuse texture (game path, no ".0") and BlendMode (0 opaque, 1 masked, 2 translucent)
fn material_diffuse(jsons: &std::collections::HashMap<String, PathBuf>, n: &str) -> Option<(Option<String>, i64)> {
    let j: serde_json::Value = serde_json::from_slice(&std::fs::read(jsons.get(&n.to_lowercase())?).ok()?).ok()?;
    let blend = j.get("BlendMode").and_then(|b| b.as_i64()).unwrap_or(0);
    let tex = (|| {
        let t = j.get("Textures")?.as_object()?;
        let tex = ["ColorTexture", "PM_Diffuse"]
            .iter()
            .find_map(|k| t.get(*k))
            .or_else(|| t.iter().find(|(k, _)| k.ends_with("_D")).map(|x| x.1))?;
        let path = tex.get("ObjectPath")?.as_str()?;
        Some(path.rsplit_once('.').map(|x| x.0).unwrap_or(path).to_string())
    })();
    Some((tex, blend))
}

/// a Niagara/Cascade system's json (lazy, cached per paks layer): <cache>/fx/<layer>/<name>/...
pub fn effect_json(fm: &Fmcli, game_path: &str) -> Result<PathBuf> {
    let layer = fm.paks.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or("vanilla".into());
    let d = fm.cache.join("fx").join(layer).join(slug(game_path));
    // a system not read yet: it and everything it references in one fmcli run (each run maps the game for ~1.3 s)
    if is_system(game_path) && !cached(&d, &fm.mount_sig()) {
        if let Err(e) = effect_prefetch(fm, game_path) {
            eprintln!("effect prefetch {game_path}: {e:#} (loading its assets one by one)");
        }
    }
    // stamped with the mount, like montage_json: a pak rebuilt in place (same name) is read again
    stamped(&d, &fm.mount_sig(), |d| {
        let ds = d.to_string_lossy().into_owned();
        fm.run(&["json", &format!("{}.uasset", game_to_pak(game_path)), "-o", ds.as_str()]).map(|_| ())
    })?;
    find_files(&d, ".json").next().with_context(|| format!("{game_path}: no json (not in the paks?)"))
}

/// a Niagara / Cascade system (NS_ / P_): its references are worth fetching along with it
fn is_system(game_path: &str) -> bool {
    let n = slug(game_path);
    n.starts_with("NS_") || n.starts_with("P_")
}

/// the cache folder `d` holds a finished extract for mount stamp `sig`
fn cached(d: &Path, sig: &str) -> bool {
    std::fs::read_to_string(d.join("container.txt")).ok().as_deref() == Some(sig) && find_files(d, "").any(|f| f != d.join("container.txt"))
}

/// the system at `game_path` and every mesh, material, material instance and texture it references (fmcli `export
/// --props` follows references), in one fmcli run into a staging folder, then filed into the per-asset cache folders
/// effect_json / effect_export read. Per-asset runs cost ~1.5 s each: a system with 20 references took 38 s, this takes
/// ~3 s. Returns how many assets were filed. Whatever is missing (an older fmcli without --props) is read one by one.
pub fn effect_prefetch(fm: &Fmcli, game_path: &str) -> Result<usize> {
    let layer = fm.paks.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or("vanilla".into());
    let root = fm.cache.join("fx").join(layer);
    let stage = root.join(format!("_stage.{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&stage);
    let sig = fm.mount_sig();
    let r = fm
        .run(&["export", &format!("{}.uasset", game_to_pak(game_path)), "-o", &stage.to_string_lossy(), "--mesh", "ueformat", "--props"])
        .and_then(|_| distribute(&stage, &root, &sig));
    let _ = std::fs::remove_dir_all(&stage);
    r
}

/// file what an `export --props` run wrote under `stage` (HeroGame/Content/...) into `root`: .json into `<name>/`, .png
/// and .uemodel into `<name>.export/`, each folder stamped with `sig`. A folder already holding a finished extract for
/// `sig` is left as it is; one stamped for another mount is replaced.
pub fn distribute(stage: &Path, root: &Path, sig: &str) -> Result<usize> {
    let content = stage.join("HeroGame").join("Content");
    let mut by_dir: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    for f in find_files(&content, "") {
        let ext = f.extension().and_then(|e| e.to_str()).unwrap_or("");
        let Some(name) = f.file_stem().map(|s| s.to_string_lossy().into_owned()) else { continue };
        let dir = match ext {
            "json" => root.join(&name),
            "png" | "uemodel" => root.join(format!("{name}.export")),
            _ => continue,
        };
        by_dir.entry(dir).or_default().push(f);
    }
    let mut n = 0;
    for (dir, files) in by_dir {
        if cached(&dir, sig) {
            continue;
        }
        let _ = std::fs::remove_dir_all(&dir);
        for f in files {
            let to = dir.join("HeroGame").join("Content").join(f.strip_prefix(&content)?);
            std::fs::create_dir_all(to.parent().unwrap())?;
            std::fs::copy(&f, &to)?;
        }
        std::fs::write(dir.join("container.txt"), sig)?;
        n += 1;
    }
    Ok(n)
}

/// an effect's mesh or texture exported (`--mesh ueformat`, textures as png), lazily, cached per paks layer:
/// <cache>/fx/<layer>/<name>.export/...
pub fn effect_export(fm: &Fmcli, game_path: &str) -> Result<PathBuf> {
    let layer = fm.paks.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or("vanilla".into());
    let d = fm.cache.join("fx").join(layer).join(format!("{}.export", slug(game_path)));
    stamped(&d, &fm.mount_sig(), |d| {
        let ds = d.to_string_lossy().into_owned();
        fm.run(&["export", &format!("{}.uasset", game_to_pak(game_path)), "-o", ds.as_str(), "--mesh", "ueformat"]).map(|_| ())
    })
}

/// see Fmcli::resolve_paks; None when `src` has no mod subfolders
fn mirror_installed(src: &Path, dst: &Path) -> Result<Option<PathBuf>> {
    let pak = |p: &Path| p.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e, "utoc" | "ucas" | "pak" | "sig"));
    let mut subs: Vec<PathBuf> = std::fs::read_dir(src)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('~')))
        .collect();
    if subs.is_empty() || std::fs::canonicalize(src).ok() == std::fs::canonicalize(dst).ok() {
        return Ok(None);
    }
    subs.sort();
    // what Export + install put in the game is the project's own edits, not part of what they're based on
    let own = dst.parent().map(crate::install::own_names).unwrap_or_default();
    // name -> file; mod folders after the game's own files (a later folder wins a name clash)
    let mut want: BTreeMap<String, PathBuf> = BTreeMap::new();
    for d in std::iter::once(src.to_path_buf()).chain(subs) {
        for e in std::fs::read_dir(&d)?.flatten() {
            let p = e.path();
            if p.is_file() && pak(&p) && !own.iter().any(|o| *o == e.file_name().to_string_lossy()) {
                want.insert(e.file_name().to_string_lossy().into_owned(), p);
            }
        }
    }
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(dst)?.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if pak(&e.path()) && !want.contains_key(&n) {
            std::fs::remove_file(e.path())?;
        }
    }
    let same = |a: &Path, b: &Path| match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.len() == y.len() && x.modified().ok() == y.modified().ok(),
        _ => false,
    };
    for (n, from) in &want {
        let to = dst.join(n);
        if same(from, &to) {
            continue;
        }
        let _ = std::fs::remove_file(&to);
        std::fs::hard_link(from, &to).with_context(|| format!("hardlink {} (the cache must be on the game's drive)", from.display()))?;
    }
    // the folder this mirrors, so what sits beside the game's Paks (HeroGame/DeluxeEdition/clones.txt) is still found
    std::fs::write(dst.join(MIRROR_SOURCE), src.to_string_lossy().as_bytes())?;
    Ok(Some(dst.to_path_buf()))
}

/// one of a fighter's DB files (`CharacterParam.json`, `GaugeParam.json`), exported once into the cache; a Deluxe
/// clone without its own reads its base's, then Common's. Null when none has it
pub fn fighter_db_file(fm: &Fmcli, pl: &str, name: &str) -> Value {
    let read = |who: &str| -> Option<Value> {
        let file = format!("{C}/DB/Character/Player/{who}/{name}");
        let sub = format!("db_{}", name.trim_end_matches(".json").to_lowercase());
        let d = fm.export(who, "raw", &file, &sub, false).ok()?;
        find_files(&d, name).next().map(|p| crate::data::read_db(&p)).filter(|v| !v.is_null())
    };
    read(pl).or_else(|| crate::roster::clone_base_of(fm, pl).and_then(|b| read(&b))).or_else(|| read("Common")).unwrap_or(Value::Null)
}

/// what a hit's damage reads besides the row, for `pl` as the one hit (dummy::DamageRule): the two Common curves
/// (exported once), its GaugeParam ComboPower max and its ActionParam (over Common's) guard combo rate
pub fn damage_rule(fm: &Fmcli, pl: &str, char_param: &Value) -> crate::dummy::DamageRule {
    let curve = |name: &str| -> Option<crate::dummy::Curve> {
        let d = fm.export("_common", "json", &format!("{C}/Character/Common/Curve/FC_Damage*.uasset"), "curves", false).ok()?;
        let p = find_files(&d, &format!("{name}.json")).next()?;
        crate::dummy::Curve::from_asset(&serde_json::from_slice(&std::fs::read(p).ok()?).ok()?)
    };
    let num = |v: &Value| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).map(|x| x as f32);
    crate::dummy::DamageRule {
        combo_curve: curve("FC_DamageComboAdjust"),
        vital_curve: curve("FC_DamageVitalAdjust"),
        combo_max: num(&fighter_db_file(fm, pl, "GaugeParam.json")["ComboPower"]["ゲージ最大量"]),
        guard_combo_rate: num(&char_param["ダメージ"]["ガード時のコンボ補正増加倍率"]),
    }
}

/// the fighter's DB ActionParam.json laid over Common's (movement speeds and times, the damage reaction table),
/// exported once into the cache. A Deluxe clone without its own reads its base's.
pub fn char_param(fm: &Fmcli, pl: &str) -> Value {
    let read = |who: &str| -> Option<Value> {
        let file = format!("{C}/DB/Character/Player/{who}/ActionParam.json");
        let d = fm.export(who, "raw", &file, "charparam", false).ok()?;
        find_files(&d, "ActionParam.json").next().map(|p| crate::data::read_db(&p)).filter(|v| !v.is_null())
    };
    fn lay(base: &mut Value, top: &Value) {
        match (base, top) {
            (Value::Object(b), Value::Object(t)) => {
                for (k, v) in t {
                    match b.get_mut(k) {
                        Some(x) if x.is_object() && v.is_object() => lay(x, v),
                        _ => {
                            b.insert(k.clone(), v.clone());
                        }
                    }
                }
            }
            (b, t) => *b = t.clone(),
        }
    }
    let mut v = read("Common").unwrap_or(Value::Object(Default::default()));
    let own = read(pl).or_else(|| crate::roster::clone_base_of(fm, pl).and_then(|b| read(&b)));
    if let Some(o) = own {
        lay(&mut v, &o);
    }
    v
}

/// in a `paks-installed` mirror: the game Paks folder it mirrors
const MIRROR_SOURCE: &str = "source.txt";

/// the game's HeroGame folder for a Paks folder: an ancestor named HeroGame, or for a mirror of the installed game
/// (resolve_paks) the one above the folder it mirrors
pub fn hero_game(paks: &Path) -> Option<PathBuf> {
    let up = |p: &Path| p.ancestors().find(|a| a.ends_with("HeroGame")).map(Path::to_path_buf);
    up(paks).or_else(|| up(Path::new(std::fs::read_to_string(paks.join(MIRROR_SOURCE)).ok()?.trim())))
}

/// fighters the mods in a Paks folder add or change: PlNN -> the mods' names (zzz_AltAFO_P -> AltAFO), from each
/// mod container's directory index (retoc list). Cached in `<cache>/mods.tsv` per container and modification time.
pub fn mod_fighters(fm: &Fmcli) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let Some(paks) = fm.paks.clone() else { return out };
    let Ok(z) = crate::zen::ZenTools::find(&fm.exe, crate::project::tools_dir().as_deref()) else { return out };
    let cache_f = fm.dir("").join("mods.tsv");
    let old: HashMap<String, String> = std::fs::read_to_string(&cache_f)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('\t').map(|(a, b)| (a.to_string(), b.to_string())))
        .collect();
    let mut new = String::new();
    let Ok(rd) = std::fs::read_dir(&paks) else { return out };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "utoc") && p.file_name().is_some_and(|n| !n.to_string_lossy().starts_with("HeroGame") && n != "global.utoc"))
        .collect();
    files.sort();
    for f in files {
        let n = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let stamp = std::fs::metadata(&f).and_then(|m| m.modified()).map(|t| format!("{t:?}")).unwrap_or_default();
        let key = format!("{n}|{stamp}");
        let pls = match old.get(&key) {
            Some(v) => v.clone(),
            None => {
                let o = Command::new(&z.retoc).arg("-a").arg(&z.aes).args(["list", "--path"]).arg(&f).output();
                let txt = o.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
                let mut v: Vec<String> = txt
                    .split("Character/Player/")
                    .skip(1)
                    .filter_map(|r| r.split('/').next())
                    .filter(|p| p.starts_with("Pl") && p.len() > 2 && p[2..].chars().all(|c| c.is_ascii_digit()))
                    .map(String::from)
                    .collect();
                v.sort();
                v.dedup();
                v.join(" ")
            }
        };
        new += &format!("{key}\t{pls}\n");
        let name = n.trim_start_matches("zzz_").trim_end_matches("_P");
        let name = name.rsplit_once('_').filter(|(_, d)| d.chars().all(|c| c.is_ascii_digit())).map(|(a, _)| a).unwrap_or(name).to_string();
        for p in pls.split_whitespace() {
            out.entry(p.to_string()).or_default().push(name.clone());
        }
    }
    let _ = std::fs::create_dir_all(fm.dir(""));
    let _ = std::fs::write(&cache_f, new);
    out
}

/// A Deluxe clone's DB as the game ends up with it: `db` (the clone's own files) plus every base fighter file the
/// clone doesn't ship, under the clone's path (ajclone loads the base's file in its place, clones/README.md).
/// Built in `<cache>/<pl>/clone-db/` on every call; `db` itself when nothing is missing. An edit to a borrowed file
/// exports it as the clone's own file, with its DB/dblist.txt line.
pub fn clone_db(fm: &Fmcli, pl: &str, db: &Path, base: &str, base_db: &Path) -> Result<PathBuf> {
    let (mine, theirs) = (format!("/Player/{pl}/"), format!("/Player/{base}/"));
    let rel = |f: &Path, root: &Path| f.strip_prefix(root).map(|r| r.to_string_lossy().replace('\\', "/")).ok();
    let own: std::collections::HashSet<String> = find_files(db, ".json").filter_map(|f| rel(&f, db)).map(|r| r.to_lowercase()).collect();
    let missing: Vec<(PathBuf, String)> = find_files(base_db, ".json")
        .filter_map(|f| Some((f.clone(), rel(&f, base_db)?.replacen(&theirs, &mine, 1))))
        .filter(|(_, r)| r.contains(&mine) && !own.contains(&r.to_lowercase()))
        .collect();
    if missing.is_empty() {
        return Ok(db.to_path_buf());
    }
    let out = fm.dir(pl).join("clone-db");
    let _ = std::fs::remove_dir_all(&out);
    for f in find_files(db, "") {
        let to = out.join(f.strip_prefix(db)?);
        std::fs::create_dir_all(to.parent().unwrap())?;
        std::fs::copy(&f, &to)?;
    }
    for (f, r) in &missing {
        let to = out.join(r);
        std::fs::create_dir_all(to.parent().unwrap())?;
        std::fs::copy(f, &to)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a montage/effect extract stamped with the mount is read again when any pak changes, mod subfolders included
    #[test]
    fn mount_stamp_follows_paks() {
        let root = std::env::temp_dir().join(format!("ms-mount-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paks = root.join("Paks");
        std::fs::create_dir_all(paks.join("~deluxe_mods")).unwrap();
        std::fs::write(paks.join("pakchunk0-Windows.utoc"), b"game").unwrap();
        std::fs::write(paks.join("~deluxe_mods/zzz_Fx_9_P.ucas"), b"p4").unwrap();
        let cache = root.join("am/AM_at002_Attack1_2");
        let runs = std::cell::Cell::new(0);
        let get = |sig: &str| {
            stamped(&cache, sig, |d| {
                runs.set(runs.get() + 1);
                std::fs::create_dir_all(d)?;
                std::fs::write(d.join("AM_at002_Attack1_2.json"), "[]")?;
                Ok(())
            })
            .unwrap();
            runs.get()
        };
        let s1 = mount_sig_of(&paks);
        assert_eq!(get(&s1), 1);
        assert_eq!(get(&mount_sig_of(&paks)), 1, "nothing changed: cached");
        // a file that isn't a container doesn't count
        std::fs::write(paks.join("~deluxe_mods/readme.txt"), b"x").unwrap();
        assert_eq!(mount_sig_of(&paks), s1);
        // the mod's ucas rebuilt in place (same name, new contents)
        std::fs::write(paks.join("~deluxe_mods/zzz_Fx_9_P.ucas"), b"p5 build").unwrap();
        let s2 = mount_sig_of(&paks);
        assert_ne!(s2, s1);
        assert_eq!(get(&s2), 2, "rebuilt pak: re-extracted");
        // a pak added, then removed
        std::fs::write(paks.join("~deluxe_mods/zzz_Anim_9_P.utoc"), b"s6").unwrap();
        assert_eq!(get(&mount_sig_of(&paks)), 3);
        std::fs::remove_file(paks.join("~deluxe_mods/zzz_Anim_9_P.utoc")).unwrap();
        assert_eq!(get(&mount_sig_of(&paks)), 4);
        // an unstamped cache from an older Studio is read again once
        std::fs::remove_file(cache.join("container.txt")).unwrap();
        assert_eq!(get(&mount_sig_of(&paks)), 5);
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod prefetch_tests {
    use super::*;

    fn stage(dir: &Path, body: &str) {
        let c = dir.join("HeroGame/Content/Effect/Common");
        std::fs::create_dir_all(c.join("Texture")).unwrap();
        std::fs::create_dir_all(c.join("Mesh")).unwrap();
        std::fs::write(c.join("Texture/T_x.json"), body).unwrap();
        std::fs::write(c.join("Texture/T_x.png"), body).unwrap();
        std::fs::write(c.join("Mesh/SM_y.uemodel"), body).unwrap();
        // outside the game's content, and a kind nothing reads: not filed
        std::fs::create_dir_all(dir.join("Engine/Content")).unwrap();
        std::fs::write(dir.join("Engine/Content/E.json"), body).unwrap();
        std::fs::write(c.join("Mesh/SM_y.txt"), body).unwrap();
    }

    #[test]
    fn staged_files_are_filed_and_a_changed_mount_replaces_them() {
        let base = std::env::temp_dir().join(format!("ms-prefetch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (st, root) = (base.join("stage"), base.join("fx"));
        stage(&st, "one");
        assert_eq!(distribute(&st, &root, "mount-A").unwrap(), 3);
        let json = root.join("T_x/HeroGame/Content/Effect/Common/Texture/T_x.json");
        assert_eq!(std::fs::read_to_string(&json).unwrap(), "one");
        assert!(root.join("T_x.export/HeroGame/Content/Effect/Common/Texture/T_x.png").is_file());
        assert!(root.join("SM_y.export/HeroGame/Content/Effect/Common/Mesh/SM_y.uemodel").is_file());
        assert!(!root.join("E").exists() && !root.join("SM_y/HeroGame").exists());
        // the same mount again: what is cached stays (nothing is rewritten)
        stage(&st, "two");
        assert_eq!(distribute(&st, &root, "mount-A").unwrap(), 0);
        assert_eq!(std::fs::read_to_string(&json).unwrap(), "one");
        assert!(cached(&root.join("T_x"), "mount-A") && !cached(&root.join("T_x"), "mount-B"));
        // a pak changed (another mount stamp): the new run replaces it
        assert_eq!(distribute(&st, &root, "mount-B").unwrap(), 3);
        assert_eq!(std::fs::read_to_string(&json).unwrap(), "two");
        assert!(cached(&root.join("T_x"), "mount-B"));
        let _ = std::fs::remove_dir_all(&base);
    }
}
