//! Settings > Setup: each thing Studio needs at run time (fmcli, retoc, uatool, the Oodle library, the game folder,
//! the AES key), whether it is found and where, and how to fix it: Browse (an in-app picker, Linux and Windows
//! paths), Download where setup-sources.txt names a source with its sha256 (retoc; the Oodle build FModel itself
//! downloads), "copy from my game install" for the Oodle library, and Re-check. Found paths and the AES key are
//! saved in settings.txt (settings.rs); when the launcher's env file sets the same name, that line is updated too,
//! since the environment wins. Studio hands fmcli the game folder, key and version itself (no games.json). The key
//! is never shown, printed or logged.
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use crate::settings;

/// where Download may fetch a helper from (built in from setup-sources.txt)
pub const SOURCES: &str = include_str!("../setup-sources.txt");

#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub tool: String,
    pub platform: String,
    pub url: String,
    pub sha256: String,
    pub licence: String,
}

impl Source {
    /// a source Download may use: an https URL and a sha256 to check it with
    pub fn usable(&self) -> bool {
        self.url.starts_with("https://") && crate::net::is_sha256(&self.sha256)
    }
}

/// `tool | platform | url | sha256 | licence` lines
pub fn parse_sources(text: &str) -> Vec<Source> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let f: Vec<&str> = l.split('|').map(str::trim).collect();
            (f.len() >= 4).then(|| Source {
                tool: f[0].to_string(),
                platform: f[1].to_string(),
                url: if f[2].eq_ignore_ascii_case("todo") { String::new() } else { f[2].to_string() },
                sha256: f[3].to_ascii_lowercase(),
                licence: f.get(4).map(|s| s.to_string()).unwrap_or_default(),
            })
        })
        .collect()
}

pub fn source_for(tool: &str) -> Option<Source> {
    let plat = crate::update::platform()?;
    parse_sources(SOURCES).into_iter().find(|s| s.tool == tool && s.platform == plat && s.usable())
}

/// the library folders in Steam's libraryfolders.vdf (`"path"  "..."` lines; Windows paths escape `\` as `\\`)
pub fn steam_libraries(vdf: &str) -> Vec<PathBuf> {
    vdf.lines()
        .filter_map(|l| {
            let l = l.trim();
            let rest = l.strip_prefix("\"path\"")?.trim();
            let v = rest.strip_prefix('"')?.strip_suffix('"')?;
            Some(PathBuf::from(v.replace("\\\\", "\\")))
        })
        .collect()
}

fn steam_roots() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if cfg!(windows) {
        for k in ["ProgramFiles(x86)", "ProgramFiles"] {
            if let Some(p) = std::env::var_os(k) {
                v.push(PathBuf::from(p).join("Steam"));
            }
        }
        v.push(PathBuf::from(r"C:\Program Files (x86)\Steam"));
    } else if let Some(h) = dirs::home_dir() {
        v.push(h.join(".local/share/Steam"));
        v.push(h.join(".steam/steam"));
        v.push(h.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"));
    }
    v
}

/// is this a folder name of the game (not its predecessors)?
pub fn is_game_dir_name(name: &str) -> bool {
    let n = name.to_lowercase().replace('’', "'");
    n.contains("all's justice") || n.contains("alls justice")
}

/// the game folder (holding HeroGame) in any Steam library
pub fn find_game_in_steam() -> Option<PathBuf> {
    let mut libs: Vec<PathBuf> = Vec::new();
    for r in steam_roots() {
        libs.push(r.clone());
        if let Ok(t) = std::fs::read_to_string(r.join("steamapps/libraryfolders.vdf")) {
            libs.extend(steam_libraries(&t));
        }
    }
    libs.iter().find_map(|l| {
        let common = l.join("steamapps").join("common");
        std::fs::read_dir(&common).ok()?.flatten().map(|e| e.path()).find(|p| p.file_name().is_some_and(|n| is_game_dir_name(&n.to_string_lossy())) && p.join("HeroGame").is_dir())
    })
}

/// an Oodle library's file name (the game's oo2core, CUE4Parse's oodle-data-shared)
pub fn is_oodle_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    (n.starts_with("oo2core") || n.starts_with("liboo2core") || n.contains("oodle-data-shared") || n.contains("oo2corelinux"))
        && (n.ends_with(".dll") || n.ends_with(".so") || n.contains(".so."))
}

/// Oodle libraries in the game folder (a few levels down: Engine/Binaries/ThirdParty/..., HeroGame/Binaries/...)
pub fn oodle_in_game(game: &Path) -> Vec<PathBuf> {
    fn walk(d: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                // the paks are huge and hold no libraries
                if depth > 0 && p.file_name().is_none_or(|n| n != "Content") {
                    walk(&p, depth - 1, out);
                }
            } else if p.file_name().is_some_and(|n| is_oodle_name(&n.to_string_lossy())) {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(game, 6, &mut out);
    out.sort();
    out
}

/// can this build load the library? (a .dll on Linux can't be)
fn loadable_here(p: &Path) -> bool {
    let n = p.to_string_lossy().to_ascii_lowercase();
    if cfg!(windows) { n.ends_with(".dll") } else { !n.ends_with(".dll") }
}

/// `KEY=value` lines in the launcher's env file (`export KEY="..."`): update that line when it is there, so a value
/// the launcher sets does not hide the new one. Returns whether the file had the line.
pub fn env_file() -> PathBuf {
    settings::path().with_file_name("env")
}

pub fn set_in_env_text(text: &str, key: &str, value: &str) -> Option<String> {
    let mut found = false;
    let out: Vec<String> = text
        .lines()
        .map(|l| {
            let t = l.trim_start();
            let t = t.strip_prefix("export ").unwrap_or(t).trim_start();
            if t.strip_prefix(key).is_some_and(|r| r.starts_with('=')) {
                found = true;
                format!("export {key}=\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\"").replace('$', "\\$").replace('`', "\\`"))
            } else {
                l.to_string()
            }
        })
        .collect();
    found.then(|| out.join("\n") + "\n")
}

/// save `key` = `value` in settings.txt (and in the launcher's env file when it sets the key). The note never
/// carries the value (it may be the AES key).
pub fn persist(key: &str, value: &str) -> Result<String> {
    settings::save_one(key, value).with_context(|| format!("save {}", settings::path().display()))?;
    let mut note = if key == "MS_AES" { "AES key saved".to_string() } else { format!("{key} saved") };
    let ef = env_file();
    if let Ok(t) = std::fs::read_to_string(&ef) {
        if let Some(new) = set_in_env_text(&t, key, value) {
            std::fs::write(&ef, new).with_context(|| format!("update {}", ef.display()))?;
            note += &format!(" (also in {})", ef.display());
        }
    }
    if settings::from_env(key).is_some() {
        note += &format!("; this run still has {key} from the environment: restart Studio to use the new value");
    }
    Ok(note)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Item {
    Fmcli,
    Retoc,
    Uatool,
    Oodle,
    Game,
    Aes,
}

pub const ITEMS: [Item; 6] = [Item::Fmcli, Item::Retoc, Item::Uatool, Item::Oodle, Item::Game, Item::Aes];

impl Item {
    pub fn key(self) -> &'static str {
        match self {
            Item::Fmcli => "FMCLI",
            Item::Retoc => "RETOC",
            Item::Uatool => "UATOOL",
            Item::Oodle => "MS_OODLE",
            Item::Game => "MS_GAME",
            Item::Aes => "MS_AES",
        }
    }
    fn tool(self) -> &'static str {
        match self {
            Item::Fmcli => "fmcli",
            Item::Retoc => "retoc",
            Item::Uatool => "uatool",
            Item::Oodle => "oodle",
            _ => "",
        }
    }
    /// the file a download must hold
    fn file_name(self) -> String {
        match self {
            Item::Oodle => if cfg!(windows) { "oodle-data-shared.dll" } else { "liboodle-data-shared.so" }.to_string(),
            _ => exe(self.tool()),
        }
    }
    fn title(self) -> &'static str {
        match self {
            Item::Fmcli => "fmcli",
            Item::Retoc => "retoc",
            Item::Uatool => "uatool",
            Item::Oodle => "Oodle library",
            Item::Game => "game folder",
            Item::Aes => "AES key",
        }
    }
    fn what(self) -> &'static str {
        match self {
            Item::Fmcli => "FModel's headless exporter (our FModel fork's FModel.Cli): Studio reads the game's files (meshes, montages, effects) through it, handing it the game folder and key from here.",
            Item::Retoc => "packs and unpacks IoStore containers (.utoc/.ucas): Export writes your edited montages back into a mod pak with it.",
            Item::Uatool => "a UAssetAPI command-line tool: Export reads and writes the montage assets with it. Release builds carry it built in; Browse to use your own instead (your setting wins).",
            Item::Oodle => "the compression library the game's files use: effect shaders decompress with it (without it effects draw with stand-ins). fmcli fetches its own copy beside it; Download gets the same build (WorkingRobot/OodleUE, as FModel does).",
            Item::Game => "the installed game, the folder holding HeroGame: Export + install copies your paks into it, and mods are read from it.",
            Item::Aes => "the game's pak key (required: fmcli, retoc and export all need it). Saved in settings.txt on this machine, never shown.",
        }
    }
    fn browse_dir(self) -> bool {
        matches!(self, Item::Game | Item::Retoc | Item::Uatool)
    }
}

#[derive(Clone, Debug)]
pub struct Check {
    pub item: Item,
    pub ok: bool,
    /// where it was found, or why not
    pub detail: String,
    /// the value comes from the environment
    pub env: bool,
}

fn exe(name: &str) -> String {
    format!("{name}{}", if cfg!(windows) { ".exe" } else { "" })
}

fn fmcli_path() -> Option<PathBuf> {
    match settings::var("FMCLI").map(PathBuf::from) {
        Some(p) if p.components().count() > 1 => p.is_file().then_some(p),
        p => {
            let n = p.map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| exe("fmcli"));
            std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(&n)).find(|p| p.is_file())
        }
    }
}

fn fm_now() -> crate::import::Fmcli {
    let exe = fmcli_path().unwrap_or_else(|| "fmcli".into());
    let cache = settings::var("MS_CACHE").map(PathBuf::from).unwrap_or_else(|| dirs::cache_dir().unwrap_or_else(|| ".".into()).join("moveset-studio"));
    // the Paks setting as it is (no mirror of the mods: this is only a lookup)
    let paks = settings::var("MS_LAYER").map(PathBuf::from).filter(|p| !p.as_os_str().is_empty());
    crate::import::Fmcli { exe, game: "aj".into(), cache, mem_max: String::new(), paks }
}

/// the game folder (above HeroGame), as install finds it
pub fn game_dir() -> Option<PathBuf> {
    crate::install::game_hero(&fm_now()).ok().and_then(|h| h.parent().map(Path::to_path_buf))
}

pub fn check(item: Item) -> Check {
    let env = settings::from_env(item.key()).is_some();
    let (ok, detail) = match item {
        Item::Fmcli => match fmcli_path() {
            Some(p) => (true, p.display().to_string()),
            None => (false, match settings::var("FMCLI") {
                Some(v) => format!("FMCLI {}: no such file", v.to_string_lossy()),
                None => "not set and not on PATH".into(),
            }),
        },
        Item::Retoc | Item::Uatool => match crate::zen::locate_tool(item.key(), item.tool()) {
            Ok(p) if crate::embedded::is_builtin(&p) => (true, format!("built into Studio (unpacked to {})", p.display())),
            Ok(p) => (true, p.display().to_string()),
            Err(e) => (false, format!("{e:#}")),
        },
        Item::Oodle => match crate::matshader::oodle_path(&fm_now()) {
            Some(p) if p.is_file() => (true, p.display().to_string()),
            Some(p) => (false, format!("MS_OODLE {}: no such file", p.display())),
            None => (false, "not found next to fmcli, next to Studio or in Studio's tool folder".into()),
        },
        Item::Game => match crate::install::game_hero(&fm_now()) {
            Ok(h) => (true, h.parent().unwrap_or(&h).display().to_string()),
            Err(e) => (false, format!("{e:#}")),
        },
        Item::Aes => {
            match settings::aes() {
                Some(k) if !looks_like_aes(&k) => (false, "set, but not a 64-digit hex key (0x…)".into()),
                Some(_) if settings::from_env("MS_AES").is_some() => (true, "set by the environment (MS_AES)".into()),
                Some(_) => (true, format!("saved in {}", settings::path().display())),
                None => (false, "not set".into()),
            }
        }
    };
    Check { item, ok, detail, env }
}

/// download a helper from its source into Studio's tool folder; the setting's new value
fn download(item: Item, src: &Source) -> Result<(String, String)> {
    let data = crate::net::get_bytes(&src.url)?;
    crate::net::check_sha256(&data, &src.sha256, &src.url)?;
    let name = src.url.rsplit('/').next().unwrap_or("download").split('?').next().unwrap_or("download").to_string();
    let dest = settings::tool_dir().join(item.tool());
    let file = item.file_name();
    crate::net::unpack_into(&name, &data, &dest, &file)?;
    let found = crate::net::find_file(&dest, &file, 3).with_context(|| format!("the download has no {file}"))?;
    if item != Item::Oodle {
        crate::net::make_executable(&found)?;
    }
    // each setting is the file itself (retoc / uatool also accept a folder)
    Ok((item.key().to_string(), found.display().to_string()))
}

/// where uatool's Download comes from: the latest Moveset Studio release (release-studio.sh builds it)
fn uatool_origin() -> String {
    format!("github.com/{}/releases (latest)", crate::update::REPO)
}

/// uatool from the latest Studio release, checked against its SHA256SUMS, into Studio's tool folder; UATOOL's new value
fn download_uatool() -> Result<(String, String)> {
    let (name, data, _tag) = crate::update::fetch_uatool()?;
    let item = Item::Uatool;
    let dest = settings::tool_dir().join(item.tool());
    let file = item.file_name();
    crate::net::unpack_into(&name, &data, &dest, &file)?;
    let found = crate::net::find_file(&dest, &file, 3).with_context(|| format!("{name} has no {file}"))?;
    crate::net::make_executable(&found)?;
    Ok((item.key().to_string(), found.display().to_string()))
}

/// copy the game's own Oodle library into Studio's tool folder; MS_OODLE's new value
fn copy_oodle(game: &Path) -> Result<(String, String)> {
    let found = oodle_in_game(game);
    if found.is_empty() {
        bail!(
            "no Oodle library in {} (this game links Oodle into its exe): use Download, or the {} fmcli fetches beside itself",
            game.display(),
            if cfg!(windows) { "oodle-data-shared.dll" } else { "liboodle-data-shared.so" }
        );
    }
    let Some(src) = found.iter().find(|p| loadable_here(p)) else {
        bail!(
            "the game has only {} here, which this {} build can't load; use the one next to fmcli, or Browse to a {}",
            found.iter().map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned()).collect::<Vec<_>>().join(", "),
            if cfg!(windows) { "Windows" } else { "Linux" },
            if cfg!(windows) { ".dll" } else { ".so" }
        )
    };
    let dir = settings::tool_dir();
    std::fs::create_dir_all(&dir)?;
    let dst = dir.join(src.file_name().context("no file name")?);
    std::fs::copy(src, &dst).with_context(|| format!("copy {} to {}", src.display(), dst.display()))?;
    Ok(("MS_OODLE".into(), dst.display().to_string()))
}

/// the in-app file / folder picker behind Browse
pub struct Picker {
    pub item: Item,
    pub dir: PathBuf,
    pub typed: String,
    pub want_dir: bool,
    pub filter: String,
}

impl Picker {
    fn new(item: Item, start: Option<PathBuf>) -> Picker {
        let dir = start
            .and_then(|p| if p.is_dir() { Some(p) } else { p.parent().map(Path::to_path_buf) })
            .filter(|p| p.is_dir())
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("/"));
        Picker { item, typed: dir.display().to_string(), dir, want_dir: item.browse_dir(), filter: String::new() }
    }

    fn go(&mut self, p: PathBuf) {
        self.typed = p.display().to_string();
        self.dir = p;
    }

    /// Some(path) once picked, Some(None) on cancel
    fn ui(&mut self, ctx: &egui::Context) -> Option<Option<PathBuf>> {
        let mut out = None;
        let mut open = true;
        let title = format!("Choose {}{}", self.item.title(), if self.want_dir { " (a folder)" } else { "" });
        egui::Window::new(title).id(egui::Id::new("setup-picker")).open(&mut open).default_width(560.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button("⬆").on_hover_text("up a folder").clicked() {
                    if let Some(p) = self.dir.parent() {
                        self.go(p.to_path_buf());
                    }
                }
                let r = ui.add(egui::TextEdit::singleline(&mut self.typed).desired_width(400.0));
                if ui.button("Go").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                    let p = PathBuf::from(self.typed.trim());
                    if p.is_dir() {
                        self.dir = p;
                    } else if p.is_file() && !self.want_dir {
                        out = Some(Some(p));
                    }
                }
            });
            if cfg!(windows) {
                ui.horizontal(|ui| {
                    for c in b'C'..=b'Z' {
                        let d = PathBuf::from(format!("{}:\\", c as char));
                        if d.is_dir() && ui.small_button(format!("{}:", c as char)).clicked() {
                            self.go(d);
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.label("filter");
                ui.add(egui::TextEdit::singleline(&mut self.filter).desired_width(160.0));
            });
            let mut entries: Vec<(bool, PathBuf)> = std::fs::read_dir(&self.dir)
                .map(|rd| rd.flatten().map(|e| e.path()).map(|p| (p.is_dir(), p)).collect())
                .unwrap_or_default();
            let f = self.filter.to_lowercase();
            entries.retain(|(d, p)| (*d || !self.want_dir) && (f.is_empty() || p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains(&f))));
            entries.sort_by_key(|(d, p)| (!*d, p.file_name().map(|n| n.to_string_lossy().to_lowercase())));
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for (is_dir, p) in entries {
                    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    if ui.selectable_label(false, if is_dir { format!("📁 {name}") } else { name }).clicked() {
                        if is_dir {
                            self.go(p);
                        } else {
                            out = Some(Some(p));
                        }
                    }
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                if self.want_dir && ui.button("Use this folder").clicked() {
                    out = Some(Some(self.dir.clone()));
                }
                if ui.button("Cancel").clicked() {
                    out = Some(None);
                }
            });
        });
        if !open {
            out = Some(None);
        }
        out
    }
}

/// the Setup page's state
#[derive(Default)]
pub struct SetupUi {
    checks: Vec<Check>,
    picker: Option<Picker>,
    aes_typed: String,
    note: Option<(bool, String)>,
    job: Option<(Item, mpsc::Receiver<Result<(String, String)>>)>,
}

impl SetupUi {
    pub fn recheck(&mut self) {
        self.checks = ITEMS.iter().map(|i| check(*i)).collect();
    }

    /// is anything required missing?
    pub fn missing() -> bool {
        ITEMS.iter().any(|i| !check(*i).ok)
    }

    fn apply(&mut self, r: Result<(String, String)>, changed: &mut Option<(String, String)>) {
        self.note = Some(match r.and_then(|(k, v)| persist(&k, &v).map(|n| (k, v, n))) {
            Ok((k, v, n)) => {
                *changed = Some((k, v));
                (true, n)
            }
            Err(e) => (false, format!("{e:#}")),
        });
        self.recheck();
    }

    /// the page; returns a setting it changed (key, value) so the Settings window's fields follow
    pub fn ui(&mut self, ui: &mut egui::Ui) -> Option<(String, String)> {
        let mut changed = None;
        if self.checks.is_empty() {
            self.recheck();
        }
        if let Some((item, rx)) = &self.job {
            if let Ok(r) = rx.try_recv() {
                let _ = item;
                self.job = None;
                self.apply(r, &mut changed);
            }
        }
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(format!("found paths are saved in {}", settings::path().display())).small().weak());
            if ui.button("Re-check all").clicked() {
                self.recheck();
                self.note = None;
            }
        });
        if let Some((ok, n)) = &self.note {
            ui.colored_label(if *ok { egui::Color32::from_rgb(120, 200, 120) } else { egui::Color32::from_rgb(230, 110, 90) }, n);
        }
        let mut act: Option<(Item, &'static str)> = None;
        let mut aes_save: Option<String> = None;
        for c in self.checks.clone() {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (mark, col) = if c.ok {
                        ("✔", egui::Color32::from_rgb(120, 200, 120))
                    } else {
                        ("✖", egui::Color32::from_rgb(230, 110, 90))
                    };
                    ui.colored_label(col, mark);
                    ui.strong(c.item.title());
                    if c.env && c.item != Item::Aes {
                        ui.label(egui::RichText::new(format!("from env {}", c.item.key())).small().color(egui::Color32::from_rgb(230, 190, 90)));
                    }
                });
                ui.label(egui::RichText::new(c.item.what()).small().weak());
                ui.label(egui::RichText::new(&c.detail).monospace().small());
                if c.item == Item::Aes {
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.aes_typed).password(true).hint_text("0x… (64 hex digits)").desired_width(360.0));
                        let typed = self.aes_typed.trim().to_string();
                        if ui.add_enabled(looks_like_aes(&typed), egui::Button::new("Save key")).on_hover_text("saved in settings.txt on this machine; never shown").clicked() {
                            self.aes_typed.clear();
                            aes_save = Some(typed);
                        }
                    });
                    return;
                }
                if !c.ok {
                    ui.label(egui::RichText::new(guidance(c.item)).small());
                }
                ui.horizontal(|ui| {
                    let busy = self.job.is_some();
                    if ui.add_enabled(!busy, egui::Button::new("Browse…")).clicked() {
                        act = Some((c.item, "browse"));
                    }
                    if c.item == Item::Uatool && crate::embedded::has_uatool() {
                        // built in: Browse (above) still overrides it
                    } else if c.item == Item::Uatool && crate::update::platform().is_some() {
                        let dl = self.job.as_ref().is_some_and(|j| j.0 == c.item);
                        if ui
                            .add_enabled(!busy, egui::Button::new(if dl { "Downloading…" } else { "Download" }))
                            .on_hover_text(format!("the self-contained uatool (no .NET install needed) in {}\nchecked against the release's SHA256SUMS, unpacked into {}", uatool_origin(), settings::tool_dir().display()))
                            .clicked()
                        {
                            act = Some((c.item, "download"));
                        }
                        ui.label(egui::RichText::new("from the Moveset Studio release; UAssetAPI, MIT licence").small().weak());
                    } else if !c.item.tool().is_empty() {
                        match source_for(c.item.tool()) {
                            Some(s) => {
                                let dl = self.job.as_ref().is_some_and(|j| j.0 == c.item);
                                if ui.add_enabled(!busy, egui::Button::new(if dl { "Downloading…" } else { "Download" })).on_hover_text(format!("{}\n{}\nchecked against its sha256, unpacked into {}", s.url, s.licence, settings::tool_dir().display())).clicked() {
                                    act = Some((c.item, "download"));
                                }
                                ui.label(egui::RichText::new(&s.licence).small().weak());
                            }
                            None => {
                                ui.add_enabled(false, egui::Button::new("Download")).on_disabled_hover_text("no confirmed download source yet (setup-sources.txt): Browse to your copy");
                            }
                        }
                    }
                    if c.item == Item::Oodle && ui.add_enabled(!busy, egui::Button::new("Copy from my game install")).on_hover_text("copies the game's own Oodle library (oo2core) into Studio's tool folder").clicked() {
                        act = Some((c.item, "copy"));
                    }
                    if c.item == Item::Game && ui.add_enabled(!busy, egui::Button::new("Find in Steam")).clicked() {
                        act = Some((c.item, "steam"));
                    }
                    if ui.button("Re-check").clicked() {
                        act = Some((c.item, "recheck"));
                    }
                });
            });
        }
        if let Some(k) = aes_save {
            // the key itself never goes into `changed` text or the note
            self.apply(Ok(("MS_AES".into(), k)), &mut changed);
        }
        if let Some((item, what)) = act {
            match what {
                "browse" => {
                    let cur = self.checks.iter().find(|c| c.item == item).filter(|c| c.ok).map(|c| PathBuf::from(&c.detail));
                    self.picker = Some(Picker::new(item, cur.or_else(|| (item == Item::Oodle).then(game_dir).flatten())));
                }
                "download" if item == Item::Uatool => {
                    let (tx, rx) = mpsc::channel();
                    let ctx = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(download_uatool());
                        ctx.request_repaint();
                    });
                    self.job = Some((item, rx));
                    self.note = Some((true, format!("downloading uatool from {}…", uatool_origin())));
                }
                "download" => {
                    if let Some(s) = source_for(item.tool()) {
                        let (tx, rx) = mpsc::channel();
                        let ctx = ui.ctx().clone();
                        std::thread::spawn(move || {
                            let _ = tx.send(download(item, &s));
                            ctx.request_repaint();
                        });
                        self.job = Some((item, rx));
                        self.note = Some((true, format!("downloading {}…", item.title())));
                    }
                }
                "copy" => match game_dir() {
                    Some(g) => {
                        let r = copy_oodle(&g);
                        self.apply(r, &mut changed);
                    }
                    None => self.note = Some((false, "set the game folder first".into())),
                },
                "steam" => match find_game_in_steam() {
                    Some(g) => self.apply(Ok(("MS_GAME".into(), g.display().to_string())), &mut changed),
                    None => self.note = Some((false, "no Steam library holds the game; Browse to the folder holding HeroGame".into())),
                },
                _ => self.recheck(),
            }
        }
        if let Some(p) = &mut self.picker {
            if let Some(r) = p.ui(ui.ctx()) {
                let item = p.item;
                self.picker = None;
                if let Some(path) = r {
                    let r = validate(item, &path).map(|v| (item.key().to_string(), v));
                    self.apply(r, &mut changed);
                }
            }
        }
        changed
    }
}

/// a browsed path for `item`, checked: the setting's value
/// an AES key as UE takes it: 64 hex digits, with or without 0x
pub fn looks_like_aes(k: &str) -> bool {
    let k = k.trim();
    let h = k.strip_prefix("0x").or_else(|| k.strip_prefix("0X")).unwrap_or(k);
    h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())
}

fn validate(item: Item, p: &Path) -> Result<String> {
    let s = p.display().to_string();
    match item {
        Item::Game => {
            let g = if p.ends_with("HeroGame") { p.parent().unwrap_or(p) } else { p };
            if !g.join("HeroGame").is_dir() {
                bail!("{} has no HeroGame folder: pick the game's own folder (the one holding HeroGame)", p.display());
            }
            Ok(g.display().to_string())
        }
        Item::Retoc | Item::Uatool => {
            let e = exe(item.tool());
            if p.is_file() || p.join(&e).is_file() || p.join(item.tool()).join(&e).is_file() {
                Ok(s)
            } else {
                bail!("no {e} in {}: pick the executable or the folder holding it", p.display())
            }
        }
        Item::Fmcli => {
            if !p.is_file() {
                bail!("pick the fmcli executable itself");
            }
            Ok(s)
        }
        Item::Oodle => {
            if !p.is_file() {
                bail!("pick the library file itself");
            }
            if !loadable_here(p) {
                bail!("{} can't be loaded by this {} build", p.display(), if cfg!(windows) { "Windows" } else { "Linux" });
            }
            Ok(s)
        }
        Item::Aes => bail!("the AES key is typed in, not browsed"),
    }
}

fn guidance(item: Item) -> &'static str {
    match item {
        Item::Fmcli => "Download gets fmcli from our FModel fork's release (self-contained, no .NET install needed). Or build FModel.Cli from the fork (github.com/DirectalArrowYT/FModel, branch linux-custom, with its CUE4Parse submodule: dotnet build -c Release in FModel.Cli) and Browse to bin/Release/net10.0/fmcli. No games.json is needed.",
        Item::Retoc => "Download gets retoc's release from github.com/trumank/retoc; or Browse to your own retoc (the executable or its folder).",
        Item::Uatool => "Release builds of Studio carry uatool built in (no .NET install needed). This build has none: Download gets the self-contained uatool from the latest Moveset Studio release when it has one, or Browse to your own: the executable or its folder (built from AJ-ModTools/tools/moveset-studio/uatool with build.sh).",
        Item::Oodle => "Download gets the OodleUE build FModel uses; fmcli also fetches one beside itself on its first run (then Re-check). \"Copy from my game install\" copies a game's own oo2core library when it ships one.",
        Item::Game => "\"Find in Steam\" looks in your Steam libraries; or Browse to the game's folder (the one holding HeroGame).",
        Item::Aes => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// network: the real fmcli Download (fetch, sha256, unpack, find). Run alone with a throwaway config folder:
    /// XDG_CONFIG_HOME=<tmp> cargo test --release -- --ignored live_
    #[test]
    #[ignore]
    fn live_fmcli_download() {
        assert!(std::env::var_os("XDG_CONFIG_HOME").is_some(), "set XDG_CONFIG_HOME to a throwaway folder");
        let src = source_for("fmcli").expect("an fmcli source for this platform");
        let (key, path) = download(Item::Fmcli, &src).unwrap();
        assert_eq!(key, "FMCLI");
        assert!(Path::new(&path).is_file() && path.starts_with(&*settings::tool_dir().to_string_lossy()), "{path}");
        println!("fmcli at {path}");
    }

    /// network: uatool's Download against today's latest release (`alpha`, no uatool): a clear error, no panic
    #[test]
    #[ignore]
    fn live_uatool_download() {
        assert!(std::env::var_os("XDG_CONFIG_HOME").is_some(), "set XDG_CONFIG_HOME to a throwaway folder");
        match download_uatool() {
            Ok((_, p)) => println!("uatool at {p}"),
            Err(e) => println!("uatool: {e:#}"),
        }
    }

    #[test]
    fn parses_the_sources_list() {
        let h = "c".repeat(64);
        let t = format!("# c\nretoc | linux-x86_64 | https://example.invalid/retoc.tar.gz | {h} | MIT\nretoc | windows-x86_64 | TODO | | MIT\nbad line\n");
        let s = parse_sources(&t);
        assert_eq!(s.len(), 2);
        assert!(s[0].usable() && s[0].licence == "MIT");
        assert!(!s[1].usable() && s[1].url.is_empty());
        // the shipped list parses, and nothing in it points at the Oodle library or game files
        for s in parse_sources(SOURCES) {
            assert!(["fmcli", "retoc", "uatool", "oodle"].contains(&s.tool.as_str()), "{s:?}");
            assert!(s.url.is_empty() || s.usable(), "a source with a URL needs its sha256: {s:?}");
        }
    }

    #[test]
    fn reads_steam_library_paths() {
        let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"/home/u/.local/share/Steam\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n\t\t\"label\"\t\t\"\"\n\t}\n}\n";
        assert_eq!(steam_libraries(vdf), vec![PathBuf::from("/home/u/.local/share/Steam"), PathBuf::from("D:\\SteamLibrary")]);
        assert!(is_game_dir_name("MY HERO ACADEMIA All's Justice"));
        assert!(!is_game_dir_name("My Hero Ones Justice 2"));
    }

    #[test]
    fn knows_oodle_names() {
        for n in ["oo2core_9_win64.dll", "liboo2corelinux64.so.9", "oodle-data-shared.dll", "liboodle-data-shared.so"] {
            assert!(is_oodle_name(n), "{n}");
        }
        for n in ["Oodle.NET.dll", "OodleSharp.dll", "oo2core.txt", "tbb.dll"] {
            assert!(!is_oodle_name(n), "{n}");
        }
    }

    #[test]
    fn updates_an_env_file_line() {
        let t = "# c\nexport FMCLI=\"/old\"\nexport MS_CACHE=/c\n";
        assert_eq!(set_in_env_text(t, "FMCLI", "/new path").unwrap(), "# c\nexport FMCLI=\"/new path\"\nexport MS_CACHE=/c\n");
        assert_eq!(set_in_env_text(t, "MS_CACHE", "C:\\x").unwrap(), "# c\nexport FMCLI=\"/old\"\nexport MS_CACHE=\"C:\\\\x\"\n");
        assert_eq!(set_in_env_text(t, "RETOC", "/r"), None, "only lines that are there");
        assert_eq!(set_in_env_text("export FMCLI_X=1\n", "FMCLI", "/r"), None, "not a longer name");
        assert!(looks_like_aes(&format!("0x{}", "aB".repeat(32))) && looks_like_aes(&"0".repeat(64)));
        assert!(!looks_like_aes("0x1234") && !looks_like_aes(&"g".repeat(64)));
    }

    #[test]
    fn validates_a_game_folder() {
        let d = std::env::temp_dir().join(format!("ms-setup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Game/HeroGame/Binaries")).unwrap();
        let g = d.join("Game");
        assert_eq!(validate(Item::Game, &g).unwrap(), g.display().to_string());
        assert_eq!(validate(Item::Game, &g.join("HeroGame")).unwrap(), g.display().to_string());
        assert!(validate(Item::Game, &d).is_err());
        std::fs::write(d.join("Game/HeroGame/Binaries/oo2core_9_win64.dll"), b"").unwrap();
        assert_eq!(oodle_in_game(&g), vec![g.join("HeroGame/Binaries/oo2core_9_win64.dll")]);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
