//! Machine settings (Settings panel): tool paths, the Paks folder, the game folder, the cache, the project folder.
//! Saved in `<config>/moveset-studio/settings.txt` (`<env name> <value>` per line; the config folder, not the cache,
//! since the cache folder is one of them). An environment variable of the same name wins over the file, so scripts
//! and the existing env setups keep working; the panel shows which values come from the environment.
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::RwLock;

/// (env name, label, what it is), in panel order
pub const KEYS: [(&str, &str, &str); 11] = [
    ("FMCLI", "fmcli", "the fmcli executable (FModel's exporter) that reads the game's files"),
    ("MS_LAYER", "Paks", "read this Paks folder instead of the game's: the game's own Paks (its mod folders are read too) or vanilla paks plus a mod's, hardlinked. Empty: the game folder's Paks"),
    ("MS_GAME", "game folder", "the installed game (the folder holding HeroGame), where Export + install copies the paks. Empty: found from the Paks folder"),
    ("MS_CACHE", "cache", "where Studio keeps its extracts and view.txt. Takes effect on the next start"),
    ("RETOC", "retoc", "retoc (IoStore containers): the executable or its folder. Empty: AJ-ModTools/tools/bin"),
    ("UATOOL", "uatool", "uatool (UAssetAPI): the executable or its folder. Empty: AJ-ModTools/tools/bin/uatool"),
    ("MS_TOOLS", "tools", "the AJ-ModTools tools folder (dbedit, pakbuild). Empty: found next to the executable"),
    ("MS_AES", "AES key", "the game's pak key (required). Set in Settings > Setup; never shown"),
    ("MS_OODLE", "Oodle", "the Oodle library fmcli and the effect shaders use (oo2core / oodle-data-shared). Empty: next to fmcli, then next to Studio"),
    ("MS_PROJECT", "project", "the project folder opened at start"),
    ("MS_UPDATE_CHECK", "update check", "1: check GitHub for a newer Studio at start (Settings > Updates). Off by default"),
];

/// keys the General page does not list as fields (the project has its own row, the update check is in Updates)
pub fn general_field(key: &str) -> bool {
    !matches!(key, "MS_PROJECT" | "MS_UPDATE_CHECK" | "MS_AES")
}

/// the game's AES key (required): env MS_AES, else the one saved from Settings > Setup in settings.txt.
/// Never print or log it.
pub fn aes() -> Option<String> {
    var("MS_AES").map(|v| v.to_string_lossy().trim().to_string()).filter(|v| !v.is_empty())
}

/// Studio's own tool folder (downloads, the copied Oodle library): `<config>/moveset-studio/tools`
pub fn tool_dir() -> PathBuf {
    path().with_file_name("tools")
}

/// the saved values with `key` set to `value` (empty clears it), written to the file
pub fn save_one(key: &str, value: &str) -> std::io::Result<()> {
    let mut v: Vec<(String, String)> = KEYS.iter().map(|k| (k.0.to_string(), saved(k.0).unwrap_or_default())).collect();
    if let Some(x) = v.iter_mut().find(|x| x.0 == key) {
        x.1 = value.to_string();
    }
    save(&v)
}

static FILE: RwLock<Option<Vec<(String, String)>>> = RwLock::new(None);

pub fn path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| ".".into()).join("moveset-studio").join("settings.txt")
}

pub fn parse(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let (k, v) = l.split_once(char::is_whitespace)?;
            KEYS.iter().any(|x| x.0 == k).then(|| (k.to_string(), v.trim().to_string()))
        })
        .collect()
}

fn with_file<T>(f: impl FnOnce(&[(String, String)]) -> T) -> T {
    if FILE.read().map(|g| g.is_none()).unwrap_or(true) {
        let v = parse(&std::fs::read_to_string(path()).unwrap_or_default());
        if let Ok(mut g) = FILE.write() {
            g.get_or_insert(v);
        }
    }
    let g = FILE.read().unwrap_or_else(|e| e.into_inner());
    f(g.as_deref().unwrap_or(&[]))
}

/// the file's value for `key` (no env)
pub fn saved(key: &str) -> Option<String> {
    with_file(|v| v.iter().find(|x| x.0 == key).map(|x| x.1.clone())).filter(|s| !s.is_empty())
}

/// the environment's value, when it sets `key` (it wins over the file)
pub fn from_env(key: &str) -> Option<OsString> {
    std::env::var_os(key).filter(|v| !v.is_empty())
}

/// `key` as Studio uses it: the environment, else the settings file
pub fn var(key: &str) -> Option<OsString> {
    from_env(key).or_else(|| saved(key).map(OsString::from))
}

/// write the file's values (empty ones dropped) and use them from now on
pub fn save(vals: &[(String, String)]) -> std::io::Result<()> {
    let vals: Vec<(String, String)> = vals.iter().filter(|x| !x.1.trim().is_empty()).map(|(k, v)| (k.clone(), v.trim().to_string())).collect();
    let p = path();
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut s = String::from("# Moveset Studio machine settings: <name> <value>. An environment variable of the same name wins.\n");
    for (k, v) in &vals {
        s.push_str(&format!("{k} {v}\n"));
    }
    std::fs::write(p, s)?;
    if let Ok(mut g) = FILE.write() {
        *g = Some(vals);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn parse_keeps_known_keys() {
        let v = super::parse("# c\nFMCLI /opt/fm cli\nNOPE x\nRETOC  C:/Tools/retoc dir \n\n");
        assert_eq!(v, vec![("FMCLI".into(), "/opt/fm cli".into()), ("RETOC".into(), "C:/Tools/retoc dir".into())]);
    }
}
