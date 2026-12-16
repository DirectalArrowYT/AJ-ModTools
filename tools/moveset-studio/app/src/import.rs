//! Reads the user's own game through fmcli (FModel's headless CLI) into a local cache.
//! Nothing is written to the game folder. The cache is per fighter: <cache>/<PlNN>/...

use std::collections::{BTreeMap, HashMap};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const C: &str = "HeroGame/Content";

#[derive(Clone, Debug)]
pub struct Fmcli {
    pub exe: PathBuf,
    pub game: String,
    pub cache: PathBuf,
    /// cgroup memory cap on Linux (wide fmcli globs can eat the desktop)
    pub mem_max: String,
    /// read this Paks folder instead of games.json's (e.g. vanilla paks plus a mod's paks, hardlinked)
    pub paks: Option<PathBuf>,
}

impl Fmcli {
    pub fn from_env() -> Self {
        let exe = std::env::var_os("FMCLI").map(PathBuf::from).unwrap_or_else(|| "fmcli".into());
        let cache = std::env::var_os("MS_CACHE")
            .map(PathBuf::from)
            .unwrap_or_else(|| dirs::cache_dir().unwrap_or_else(|| ".".into()).join("moveset-studio"));
        // MS_LAYER: a Paks folder to read instead of fmcli's (vanilla + a mod's paks, hardlinked; or the game's own
        // Paks folder, whose mod subfolders are then read too, see resolve_paks)
        let paks = std::env::var_os("MS_LAYER").filter(|p| !p.to_string_lossy().trim().is_empty()).map(PathBuf::from);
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
        let aes = std::env::var("MS_AES").ok().or_else(|| cfg.as_ref().and_then(|c| c["aes"].as_str().map(String::from)));
        let ver = cfg.as_ref().and_then(|c| c["version"].as_str().map(String::from)).unwrap_or_else(|| "GAME_UE5_4".into());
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
        cmd.arg(game).args(args);
        // the Paks layer (MS_LAYER / the Paks field), except for runs that name their own folder (run_dir)
        if game == self.game {
            if let Some(p) = &self.paks {
                cmd.arg("--dir").arg(p);
            }
        }
        let out = cmd.output().with_context(|| format!("run {}", self.exe.display()))?;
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

    pub fn ls(&self, glob: &str) -> Result<Vec<String>> {
        Ok(self.run(&["ls", glob])?.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
    }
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

/// a montage's json (lazy, per montage)
pub fn montage_json(fm: &Fmcli, pl: &str, game_path: &str) -> Result<PathBuf> {
    let d = fm.export(pl, "json", &format!("{}.uasset", game_to_pak(game_path)), &format!("am/{}", slug(game_path)), false)?;
    find_files(&d, ".json").next().context("montage json missing")
}

/// a clip's json (notifies) and .ueanim (keys), lazy
pub fn clip_files(fm: &Fmcli, pl: &str, game_path: &str) -> Result<(PathBuf, PathBuf)> {
    let pak = format!("{}.uasset", game_to_pak(game_path));
    let s = slug(game_path);
    let j = fm.export(pl, "json", &pak, &format!("clip/{s}"), false)?;
    let a = fm.export(pl, "export", &pak, &format!("clipanim/{s}"), false)?;
    Ok((
        find_files(&j, ".json").next().context("clip json missing")?,
        find_files(&a, ".ueanim").next().context("clip .ueanim missing")?,
    ))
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
    if !has_files(&d) {
        let ds = d.to_string_lossy().into_owned();
        fm.run(&["json", &format!("{}.uasset", game_to_pak(game_path)), "-o", ds.as_str()])?;
    }
    find_files(&d, ".json").next().with_context(|| format!("{game_path}: no json (not in the paks?)"))
}

/// an effect's mesh or texture exported (`--mesh ueformat`, textures as png), lazily, cached per paks layer:
/// <cache>/fx/<layer>/<name>.export/...
pub fn effect_export(fm: &Fmcli, game_path: &str) -> Result<PathBuf> {
    let layer = fm.paks.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or("vanilla".into());
    let d = fm.cache.join("fx").join(layer).join(format!("{}.export", slug(game_path)));
    if !has_files(&d) {
        let ds = d.to_string_lossy().into_owned();
        fm.run(&["export", &format!("{}.uasset", game_to_pak(game_path)), "-o", ds.as_str(), "--mesh", "ueformat"])?;
    }
    Ok(d)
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
    // name -> file; mod folders after the game's own files (a later folder wins a name clash)
    let mut want: BTreeMap<String, PathBuf> = BTreeMap::new();
    for d in std::iter::once(src.to_path_buf()).chain(subs) {
        for e in std::fs::read_dir(&d)?.flatten() {
            let p = e.path();
            if p.is_file() && pak(&p) {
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
    Ok(Some(dst.to_path_buf()))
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
