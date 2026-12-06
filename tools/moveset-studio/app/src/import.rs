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
        let mut cmd;
        if cfg!(target_os = "linux") && !self.mem_max.is_empty() && which("systemd-run") {
            cmd = Command::new("systemd-run");
            cmd.args(["--user", "--scope", "-q", "-p", &format!("MemoryMax={}", self.mem_max)]).arg(&self.exe);
        } else {
            cmd = Command::new(&self.exe);
        }
        cmd.arg(&self.game).args(args);
        let out = cmd.output().with_context(|| format!("run {}", self.exe.display()))?;
        if !out.status.success() {
            let e = String::from_utf8_lossy(&out.stderr);
            bail!("fmcli {} failed: {}", args.join(" "), &e[e.len().saturating_sub(600)..]);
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
    log(format!("{pl}: attack Lua"));
    fm.export(pl, "raw", &format!("{C}/Script/Character/Player/{pl}/Battle/Action/Attack/**"), "lua", force)?;
    log(format!("{pl}: anim table"));
    fm.export(pl, "json", &format!("{C}/Character/Common/AnimTable/DA_AnimTable_{pl}.uasset"), "table", force)?;
    log(format!("{pl}: model"));
    let mesh_dir = fm.dir(pl).join("mesh");
    if force || find_files(&mesh_dir, ".uemodel").next().is_none() {
        let low = pl.to_lowercase();
        let main = format!("{C}/Character/Player/{pl}/Model/{pl}_100/Mesh/SK_{low}_100.uasset");
        let path = if fm.ls(&main).map(|v| !v.is_empty()).unwrap_or(false) {
            main
        } else {
            // _000/_001 are skeleton carriers (a 24-vertex cube): take another costume
            fm.ls(&format!("{C}/Character/Player/{pl}/Model/**/Mesh/SK_*.uasset"))?
                .into_iter()
                .find(|p| !p.ends_with("_000.uasset") && !p.ends_with("_001.uasset"))
                .context("no skeletal mesh found")?
        };
        fm.export(pl, "export", &path, "mesh", true)?;
    }
    Ok(())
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
