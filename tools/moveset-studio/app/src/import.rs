//! Reads the user's own game through fmcli (FModel's headless CLI) into a local cache.
//! Nothing is written to the game folder. The cache is per fighter: <cache>/<PlNN>/...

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
}

impl Fmcli {
    pub fn from_env() -> Self {
        let exe = std::env::var_os("FMCLI").map(PathBuf::from).unwrap_or_else(|| "fmcli".into());
        let cache = std::env::var_os("MS_CACHE")
            .map(PathBuf::from)
            .unwrap_or_else(|| dirs::cache_dir().unwrap_or_else(|| ".".into()).join("moveset-studio"));
        Fmcli { exe, game: "aj".into(), cache, mem_max: "6G".into() }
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
        let out = cmd.output().with_context(|| format!("run {}", self.exe.display()))?;
        if !out.status.success() {
            let e = String::from_utf8_lossy(&out.stderr);
            bail!("fmcli {} failed: {}", args.iter().take(2).copied().collect::<Vec<_>>().join(" "), &e[e.len().saturating_sub(600)..]);
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    pub fn dir(&self, pl: &str) -> PathBuf {
        self.cache.join(pl)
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
    fm.export(pl, "raw", &format!("{C}/DB/Character/Player/{pl}/Attack/**"), "db", force)?;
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
    let paks = crate::roster::paks_dir(&fm.exe);
    match crate::roster::clone_base(paks.as_deref(), pl) {
        Some(base) if base != pl => {
            log(format!("{pl}: using {base}'s model (Deluxe clone)"));
            if let Err(e) = ensure_mesh(fm, &base, force, log) {
                log(format!("{base}: {e:#}"));
            }
            base
        }
        _ => pl.to_string(),
    }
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
