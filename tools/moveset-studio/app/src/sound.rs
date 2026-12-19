//! Sound preview: a sound notify's SoundName is a CRI cue. Each cue is a package next to its cue sheet
//! (`Sound/SePl02/SePl02_Attack1` in sheet `Sound/SePl02/SePl02`; voices under `Sound/<lang>/VoPl02/`). A sheet is
//! exported once into the cache (`fmcli audio`, one WAV per cue, variants `__1`.. `__N`) and the WAV is played by
//! the system's player (pw-play / paplay / aplay, afplay, PowerShell's SoundPlayer).

use crate::import::Fmcli;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

/// cue name -> its sheet's package path (no extension)
pub type Cues = HashMap<String, String>;

/// the voice language picked when a cue is in several (MS_SOUND_LANG, default en, then ja)
fn langs() -> Vec<String> {
    let first = crate::settings::var("MS_SOUND_LANG").map(|l| l.to_string_lossy().trim().to_string()).filter(|l| !l.is_empty()).unwrap_or_else(|| "en".into());
    let mut v = vec![first];
    for l in ["en", "ja"] {
        if !v.iter().any(|x| x == l) {
            v.push(l.into());
        }
    }
    v
}

/// the cues of a `fmcli ls` listing of HeroGame/Content/Sound: cue packages are the ones beside a sheet named after
/// their folder (`<folder>/<folder>.uasset`); a cue in several voice languages keeps the first of `langs`
pub fn cues_of(listing: &[String], langs: &[String]) -> Cues {
    let mut sheets = std::collections::HashSet::new();
    for l in listing {
        if let Some(p) = l.strip_suffix(".uasset") {
            if let Some((dir, name)) = p.rsplit_once('/') {
                if dir.rsplit('/').next() == Some(name) {
                    sheets.insert(p.to_string());
                }
            }
        }
    }
    let rank = |sheet: &str| {
        let lang = sheet.split("/Sound/").nth(1).and_then(|r| r.split('/').next()).unwrap_or("");
        langs.iter().position(|l| l == lang).unwrap_or(langs.len())
    };
    let mut out: Cues = HashMap::new();
    for l in listing {
        let Some(p) = l.strip_suffix(".uasset") else { continue };
        let Some((dir, name)) = p.rsplit_once('/') else { continue };
        let folder = dir.rsplit('/').next().unwrap_or("");
        let sheet = format!("{dir}/{folder}");
        if name == folder || !sheets.contains(&sheet) || name.starts_with("PA_") {
            continue;
        }
        match out.get(name) {
            Some(old) if rank(old) <= rank(&sheet) => {}
            _ => {
                out.insert(name.to_string(), sheet);
            }
        }
    }
    out
}

/// the game's cues, listed in the background (None while listing; an empty map if it failed)
pub fn cues(fm: &Fmcli, ctx: &egui::Context) -> Option<Arc<Cues>> {
    static LISTS: Mutex<Option<HashMap<String, Option<Arc<Cues>>>>> = Mutex::new(None);
    let layer = fm.layer().unwrap_or_default();
    let mut g = LISTS.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    if let Some(v) = m.get(&layer) {
        return v.clone();
    }
    m.insert(layer.clone(), None);
    let fm = fm.clone();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let listing = fm.ls("HeroGame/Content/Sound/**").unwrap_or_else(|e| {
            set_status(format!("listing the game's sounds failed: {e:#}"));
            Vec::new()
        });
        let c = cues_of(&listing, &langs());
        LISTS.lock().unwrap().get_or_insert_with(HashMap::new).insert(layer, Some(Arc::new(c)));
        ctx.request_repaint();
    });
    None
}

static STATUS: Mutex<String> = Mutex::new(String::new());

fn set_status(s: String) {
    *STATUS.lock().unwrap() = s;
}

/// what the last preview did ("" before any)
pub fn status() -> String {
    STATUS.lock().unwrap().clone()
}

/// the WAVs of `cue` in an exported sheet folder, from its `<sheet>.manifest.json` (`cues[].files`). A selector cue
/// (no waves of its own; the game picks one of `selector_variants`, e.g. by character size) plays its `_M` variant,
/// else its first. Without a manifest: `<sheet>__<cue>.wav` or its variants `<sheet>__<cue>__N.wav`.
pub fn wavs_of(dir: &Path, sheet: &str, cue: &str) -> Vec<PathBuf> {
    let manifest = std::fs::read_to_string(dir.join(format!("{sheet}.manifest.json"))).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    if let Some(cues) = manifest.as_ref().and_then(|m| m["cues"].as_array()) {
        let mut name = cue.to_string();
        for _ in 0..4 {
            let Some(c) = cues.iter().find(|c| c["cue"].as_str() == Some(name.as_str())) else { return Vec::new() };
            let files: Vec<PathBuf> = c["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).map(|f| dir.join(f)).filter(|p| p.is_file()).collect();
            if !files.is_empty() {
                return files;
            }
            let vars: Vec<&str> = c["selector_variants"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).collect();
            match vars.iter().find(|v| v.ends_with("_M")).or(vars.first()) {
                Some(v) => name = v.to_string(),
                None => return Vec::new(),
            }
        }
        return Vec::new();
    }
    let one = dir.join(format!("{sheet}__{cue}.wav"));
    if one.is_file() {
        return vec![one];
    }
    (1..)
        .map(|i| dir.join(format!("{sheet}__{cue}__{i}.wav")))
        .take_while(|p| p.is_file())
        .collect()
}

/// where a sheet is exported: <cache>/sound/<layer or game>/<lang or ->/<sheet>
fn sheet_dir(fm: &Fmcli, sheet_pkg: &str) -> (PathBuf, String) {
    let sheet = sheet_pkg.rsplit('/').next().unwrap_or("").to_string();
    // voice sheets sit in a language folder: Sound/<lang>/<sheet>/<sheet>
    let rest: Vec<&str> = sheet_pkg.split("/Sound/").nth(1).unwrap_or("").split('/').collect();
    let lang = if rest.len() == 3 { rest[0] } else { "-" };
    (fm.cache.join("sound").join(fm.layer().unwrap_or_else(|| "game".into())).join(lang), sheet)
}

fn sheet_cached(fm: &Fmcli, sheet_pkg: &str) -> bool {
    let (root, sheet) = sheet_dir(fm, sheet_pkg);
    root.join(&sheet).join(format!("{sheet}.manifest.json")).is_file()
}

/// the WAVs of `cue` in sheet `sheet_pkg`, exporting the sheet into the cache first if it isn't there
pub fn wavs(fm: &Fmcli, sheet_pkg: &str, cue: &str) -> anyhow::Result<Vec<PathBuf>> {
    let (root, sheet) = sheet_dir(fm, sheet_pkg);
    if !sheet_cached(fm, sheet_pkg) {
        std::fs::create_dir_all(&root)?;
        fm.run_pub(&["audio", &format!("{sheet_pkg}.uasset"), "-o", &root.to_string_lossy()])?;
    }
    let w = wavs_of(&root.join(&sheet), &sheet, cue);
    if w.is_empty() {
        anyhow::bail!("sheet {sheet} has no WAV for it");
    }
    Ok(w)
}

/// the game's cues, listed now (the CLI)
pub fn cues_now(fm: &Fmcli) -> anyhow::Result<Cues> {
    Ok(cues_of(&fm.ls("HeroGame/Content/Sound/**")?, &langs()))
}

/// play `cue` (in the background: the sheet is exported first if it isn't cached). Cues with variants play the
/// next one each time, as the game picks one per play.
pub fn play(fm: &Fmcli, ctx: &egui::Context, cue: &str) {
    let Some(cues) = cues(fm, ctx) else {
        set_status("listing the game's sounds...".into());
        return;
    };
    let Some(sheet_pkg) = cues.get(cue).cloned() else {
        set_status(format!("{cue}: no such cue in the game's Sound folder"));
        return;
    };
    let fm = fm.clone();
    let ctx = ctx.clone();
    let cue = cue.to_string();
    std::thread::spawn(move || {
        if !sheet_cached(&fm, &sheet_pkg) {
            set_status(format!("reading sheet {}...", sheet_pkg.rsplit('/').next().unwrap_or("")));
            ctx.request_repaint();
        }
        let w = match wavs(&fm, &sheet_pkg, &cue) {
            Ok(w) => w,
            Err(e) => {
                set_status(format!("{cue}: {e:#}"));
                ctx.request_repaint();
                return;
            }
        };
        {
            static NEXT: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);
            let i = {
                let mut g = NEXT.lock().unwrap();
                let n = g.get_or_insert_with(HashMap::new).entry(cue.clone()).or_default();
                *n += 1;
                (*n - 1) % w.len()
            };
            let what = if w.len() > 1 { format!("{cue} ({} of {})", i + 1, w.len()) } else { cue.clone() };
            match play_file(&w[i]) {
                Ok(p) => set_status(format!("{what} ({p})")),
                Err(e) => set_status(format!("{what}: {e}")),
            }
        }
        ctx.request_repaint();
    });
}

static PLAYING: Mutex<Vec<Child>> = Mutex::new(Vec::new());

/// wait for every sound playing to end
pub fn wait() {
    for mut c in PLAYING.lock().unwrap().drain(..) {
        let _ = c.wait();
    }
}

/// stop every sound playing
pub fn stop() {
    for mut c in PLAYING.lock().unwrap().drain(..) {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// play a WAV with the first player found; sounds overlap (as notifies do), finished players are reaped
pub fn play_file(p: &Path) -> Result<&'static str, String> {
    let s = p.to_string_lossy().into_owned();
    let players: Vec<(&'static str, Vec<String>)> = if cfg!(windows) {
        vec![("powershell", vec!["-NoProfile".into(), "-Command".into(), format!("(New-Object Media.SoundPlayer '{}').PlaySync()", s.replace('\'', "''"))])]
    } else if cfg!(target_os = "macos") {
        vec![("afplay", vec![s])]
    } else {
        vec![("pw-play", vec![s.clone()]), ("paplay", vec![s.clone()]), ("aplay", vec!["-q".into(), s])]
    };
    let mut list = PLAYING.lock().unwrap();
    list.retain_mut(|c| matches!(c.try_wait(), Ok(None)));
    for (exe, args) in players {
        if let Ok(c) = Command::new(exe).args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            list.push(c);
            return Ok(exe);
        }
    }
    Err(if cfg!(windows) { "PowerShell not found".into() } else { "no player found (pw-play, paplay or aplay)".into() })
}

/// the sound notifies (not removed by the project) the playhead passed going from `t0` to `t1` (montage seconds; a wrap to the start counts
/// from 0): their SoundNames, in time order
pub fn crossed(notifies: &[crate::data::Notify], t0: f32, t1: f32) -> Vec<String> {
    let hit = |t: f32| if t1 >= t0 { t > t0 && t <= t1 } else { t > t0 || t <= t1 };
    let mut v: Vec<(f32, String)> = notifies
        .iter()
        .filter(|n| !n.removed && hit(n.t))
        .filter_map(|n| n.props.get("SoundName").and_then(|s| s.as_str()).filter(|s| !s.is_empty()).map(|s| (n.t, s.to_string())))
        .collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v.into_iter().map(|x| x.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cues_and_their_sheets() {
        let l: Vec<String> = [
            "HeroGame/Content/Sound/SePl001/SePl001.uasset",
            "HeroGame/Content/Sound/SePl001/SePl001_Attack1.uasset",
            "HeroGame/Content/Sound/SePl001/PA_Pl001Sound.uasset",
            "HeroGame/Content/Sound/ja/VoPl001/VoPl001.uasset",
            "HeroGame/Content/Sound/ja/VoPl001/VoPl001Atk0_Attack1.uasset",
            "HeroGame/Content/Sound/en/VoPl001/VoPl001.uasset",
            "HeroGame/Content/Sound/en/VoPl001/VoPl001Atk0_Attack1.uasset",
            "HeroGame/Content/Sound/Loose/NoSheet_A.uasset",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let c = cues_of(&l, &["en".into(), "ja".into()]);
        assert_eq!(c.len(), 2, "{c:?}");
        assert_eq!(c["SePl001_Attack1"], "HeroGame/Content/Sound/SePl001/SePl001");
        assert_eq!(c["VoPl001Atk0_Attack1"], "HeroGame/Content/Sound/en/VoPl001/VoPl001");
        let c = cues_of(&l, &["ja".into(), "en".into()]);
        assert_eq!(c["VoPl001Atk0_Attack1"], "HeroGame/Content/Sound/ja/VoPl001/VoPl001");

        let d = std::env::temp_dir().join(format!("sound-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for f in ["S__A.wav", "S__B__1.wav", "S__B__2.wav"] {
            std::fs::write(d.join(f), b"").unwrap();
        }
        assert_eq!(wavs_of(&d, "S", "A").len(), 1);
        assert_eq!(wavs_of(&d, "S", "B").len(), 2);
        assert!(wavs_of(&d, "S", "C").is_empty());
        // with a manifest: its files, and a selector cue plays its _M variant
        std::fs::write(
            d.join("S.manifest.json"),
            r#"{"cues": [{"cue": "A", "files": ["S__A.wav"]}, {"cue": "Sel", "files": [], "selector_variants": ["B_S", "B_M"]}, {"cue": "B_M", "files": ["S__B__1.wav", "S__B__2.wav"]}]}"#,
        )
        .unwrap();
        assert_eq!(wavs_of(&d, "S", "A").len(), 1);
        assert_eq!(wavs_of(&d, "S", "Sel"), vec![d.join("S__B__1.wav"), d.join("S__B__2.wav")]);
        assert!(wavs_of(&d, "S", "B").is_empty());
        let _ = std::fs::remove_dir_all(&d);

        let n = |t: f32, s: &str| crate::data::Notify { t, props: serde_json::json!({ "SoundName": s }), ..Default::default() };
        let ns = vec![n(0.5, "B"), n(0.1, "A"), n(0.9, "C")];
        assert_eq!(crossed(&ns, 0.0, 0.6), vec!["A", "B"]);
        assert_eq!(crossed(&ns, 0.8, 0.2), vec!["A", "C"]);
    }
}
