//! Settings > Updates: the latest GitHub release of Studio (no token), compared with this build's version, and on
//! the user's click its asset for this platform (as tools/release-studio.sh names it) downloaded, checked against
//! the release's SHA256SUMS and put in place of the running exe, the old one kept as `<exe>.old`. Never without
//! that click. The HTTP is in net.rs; everything here but `latest` / `install` is pure and unit-tested.
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

pub const REPO: &str = "DirectalArrowYT/AJ-ModTools";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub tag: String,
    pub title: String,
    pub notes: String,
    pub page: String,
    pub assets: Vec<Asset>,
}

/// `v1.2.3`, `1.2`, `moveset-studio-v1.2.3-rc1` -> ([1, 2, 3], pre-release suffix). The number must start the
/// text or follow a `v`, `-` or `_` that does, so a word tag (`alpha`, `alpha2`, `release`) is no version.
pub fn parse_version(s: &str) -> Option<(Vec<u64>, Option<String>)> {
    let s = s.trim();
    let start = s.find(|c: char| c.is_ascii_digit())?;
    let pre = &s[..start];
    let sep = |p: &str| p.is_empty() || p.ends_with(['-', '_']);
    let ok = sep(pre) || (pre.ends_with(['v', 'V']) && sep(&pre[..pre.len() - 1]));
    if !ok {
        return None;
    }
    let s = &s[start..];
    let (core, pre) = match s.split_once(['-', '+']) {
        Some((c, p)) => (c, Some(p.to_string()).filter(|p| !p.is_empty())),
        None => (s, None),
    };
    let nums: Option<Vec<u64>> = core.split('.').map(|n| n.parse().ok()).collect();
    nums.filter(|n| !n.is_empty()).map(|n| (n, pre))
}

/// is the release `tag` newer than `current`? Missing parts count as 0 (1.2 == 1.2.0); a pre-release
/// (1.2.0-rc1) is older than its release (1.2.0). An unreadable tag is never newer.
pub fn is_newer(tag: &str, current: &str) -> bool {
    let (Some((a, ap)), Some((b, bp))) = (parse_version(tag), parse_version(current)) else { return false };
    let n = a.len().max(b.len());
    let get = |v: &Vec<u64>, i: usize| v.get(i).copied().unwrap_or(0);
    for i in 0..n {
        if get(&a, i) != get(&b, i) {
            return get(&a, i) > get(&b, i);
        }
    }
    match (ap, bp) {
        (None, Some(_)) => true,
        (Some(x), Some(y)) => x > y,
        _ => false,
    }
}

/// this build's platform as release-studio.sh names its assets
pub fn platform() -> Option<&'static str> {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("linux-x86_64")
    } else if cfg!(all(windows, target_arch = "x86_64")) {
        Some("windows-x86_64")
    } else {
        None
    }
}

/// the exe inside a platform's archive
pub fn exe_name(platform: &str) -> &'static str {
    if platform.starts_with("windows") { "moveset-studio.exe" } else { "moveset-studio" }
}

/// the release's archive for `platform`: moveset-studio-<tag>-linux-x86_64.tar.gz / ...-windows-x86_64.zip
pub fn pick_asset<'a>(assets: &'a [Asset], platform: &str) -> Option<&'a Asset> {
    let ext = if platform.starts_with("windows") { ".zip" } else { ".tar.gz" };
    let suffix = format!("-{platform}{ext}");
    assets.iter().find(|a| a.name.starts_with("moveset-studio-") && a.name.ends_with(&suffix))
}

/// the release's Studio version: its tag when that is a version (release-studio.sh tags v<version>), else the
/// version in this platform's Studio file name (a release tagged `alpha` holding moveset-studio-v0.1.0-...).
/// None: neither says
pub fn release_version(rel: &Release, platform: &str) -> Option<String> {
    if parse_version(&rel.tag).is_some() {
        return Some(rel.tag.clone());
    }
    let ext = if platform.starts_with("windows") { ".zip" } else { ".tar.gz" };
    let a = pick_asset(&rel.assets, platform)?;
    let v = a.name.strip_prefix("moveset-studio-")?.strip_suffix(&format!("-{platform}{ext}"))?;
    parse_version(v).is_some().then(|| v.to_string())
}

/// what the release is next to this build
#[derive(Debug, PartialEq)]
pub enum Standing {
    Newer(String),
    Same(String),
    Older(String),
    /// the tag and file names carry no version
    Unknown,
}

pub fn standing(rel: &Release, platform: &str, current: &str) -> Standing {
    match release_version(rel, platform) {
        None => Standing::Unknown,
        Some(v) if is_newer(&v, current) => Standing::Newer(v),
        Some(v) if is_newer(current, &v) => Standing::Older(v),
        Some(v) => Standing::Same(v),
    }
}

/// SHA256SUMS (sha256sum's output: `<hex>  <name>`, or `<hex> *<name>` for binary mode) -> (name, hex)
pub fn parse_sums(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let (hash, name) = l.split_once(char::is_whitespace)?;
            let name = name.trim_start().trim_start_matches('*').trim();
            (crate::net::is_sha256(hash) && !name.is_empty()).then(|| (name.to_string(), hash.to_ascii_lowercase()))
        })
        .collect()
}

/// a release from the GitHub API's JSON
pub fn parse_release(v: &Value) -> Result<Release> {
    let tag = v["tag_name"].as_str().context("the release has no tag")?.to_string();
    let assets = v["assets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    Some(Asset { name: x["name"].as_str()?.to_string(), url: x["browser_download_url"].as_str()?.to_string(), size: x["size"].as_u64().unwrap_or(0) })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Release {
        title: v["name"].as_str().filter(|s| !s.is_empty()).unwrap_or(&tag).to_string(),
        notes: v["body"].as_str().unwrap_or("").to_string(),
        page: v["html_url"].as_str().unwrap_or("").to_string(),
        tag,
        assets,
    })
}

/// the latest published release (GitHub skips drafts and pre-releases here)
pub fn latest() -> Result<Release> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    match crate::net::get_json(&url) {
        Err(e) if e.to_string().contains("404") => bail!("{REPO} has no published release yet"),
        r => parse_release(&r?),
    }
}

/// Studio running from a git checkout or a cargo target folder (a source build, or the main build installed
/// into tools/bin): updated by pulling and rebuilding, not by swapping the exe
pub fn source_build(exe: &Path) -> Option<PathBuf> {
    // cargo marks its target folders with CACHEDIR.TAG (a CARGO_TARGET_DIR outside the repo has no .git above it)
    exe.ancestors().skip(1).find(|a| a.join(".git").exists() || a.join("Cargo.toml").is_file() || a.join("CACHEDIR.TAG").is_file()).map(Path::to_path_buf)
}

/// `<exe>.new` / `<exe>.old` next to it
fn sibling(exe: &Path, ext: &str) -> PathBuf {
    let mut s = exe.as_os_str().to_owned();
    s.push(ext);
    PathBuf::from(s)
}

/// put `new` in place of `exe`, the old one kept as `<exe>.old` (a previous .old is replaced).
/// Linux: copy the old to .old, write `<exe>.new` and rename it over (the running process keeps its inode).
/// Windows: a running exe can be renamed but not overwritten, so it is renamed to .old and the new one written.
pub fn replace_exe(exe: &Path, new: &[u8]) -> Result<PathBuf> {
    let old = sibling(exe, ".old");
    if old.exists() {
        std::fs::remove_file(&old).with_context(|| format!("remove the previous backup {}", old.display()))?;
    }
    if cfg!(windows) {
        std::fs::rename(exe, &old).with_context(|| format!("rename {} to {}", exe.display(), old.display()))?;
        if let Err(e) = std::fs::write(exe, new) {
            let _ = std::fs::rename(&old, exe);
            return Err(e).with_context(|| format!("write {}", exe.display()));
        }
    } else {
        std::fs::copy(exe, &old).with_context(|| format!("back up {} to {}", exe.display(), old.display()))?;
        let tmp = sibling(exe, ".new");
        std::fs::write(&tmp, new).with_context(|| format!("write {}", tmp.display()))?;
        crate::net::make_executable(&tmp)?;
        if let Err(e) = std::fs::rename(&tmp, exe) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e).with_context(|| format!("rename {} over {}", tmp.display(), exe.display()));
        }
    }
    Ok(old)
}

/// a release asset's bytes, checked against the release's SHA256SUMS (a download that doesn't match is refused)
fn fetch_checked(rel: &Release, asset: &Asset, sums_asset: &Asset) -> Result<Vec<u8>> {
    let sums = String::from_utf8_lossy(&crate::net::get_bytes(&sums_asset.url)?).into_owned();
    let want = parse_sums(&sums).into_iter().find(|s| s.0 == asset.name).map(|s| s.1).with_context(|| format!("release {}'s SHA256SUMS has no line for {}", rel.tag, asset.name))?;
    let data = crate::net::get_bytes(&asset.url)?;
    crate::net::check_sha256(&data, &want, &asset.name)?;
    Ok(data)
}

/// the uatool archive release-studio.sh adds to a release: uatool-<tag>-linux-x64.tar.gz / ...-windows-x64.zip
/// (.NET's platform names, as dotnet publish -r calls them)
pub fn pick_uatool_asset<'a>(assets: &'a [Asset], platform: &str) -> Option<&'a Asset> {
    let suffix = if platform.starts_with("windows") { "-windows-x64.zip" } else { "-linux-x64.tar.gz" };
    assets.iter().find(|a| a.name.starts_with("uatool-") && a.name.ends_with(suffix))
}

/// uatool from the latest Studio release (the same release the updater reads): the archive's name and its
/// checked bytes, and the release's tag
pub fn fetch_uatool() -> Result<(String, Vec<u8>, String)> {
    let plat = platform().context("no uatool build for this platform (Linux / Windows x86_64 only)")?;
    let rel = latest()?;
    let (asset, sums_asset) = uatool_in(&rel, plat)?;
    let data = fetch_checked(&rel, asset, sums_asset)?;
    Ok((asset.name.clone(), data, rel.tag.clone()))
}

/// the release's uatool for `platform` and its SHA256SUMS, or why not
pub fn uatool_in<'a>(rel: &'a Release, platform: &str) -> Result<(&'a Asset, &'a Asset)> {
    let Some(asset) = pick_uatool_asset(&rel.assets, platform) else {
        if rel.assets.iter().any(|a| a.name.starts_with("uatool-")) {
            bail!("the latest Moveset Studio release ({}) has no uatool for {platform} yet: Browse to your own uatool", rel.tag);
        }
        bail!("the latest Moveset Studio release ({}) has no uatool yet: Browse to your own uatool", rel.tag);
    };
    let sums = rel.assets.iter().find(|a| a.name == "SHA256SUMS").with_context(|| format!("release {} has no SHA256SUMS; not installing an unchecked download", rel.tag))?;
    Ok((asset, sums))
}

/// download this platform's asset, check it against SHA256SUMS, take the exe out and put it in place
pub fn install(rel: &Release) -> Result<String> {
    let plat = platform().context("no release build for this platform (Linux / Windows x86_64 only)")?;
    let asset = pick_asset(&rel.assets, plat).with_context(|| format!("release {} has no {plat} download", rel.tag))?;
    let sums_asset = rel.assets.iter().find(|a| a.name == "SHA256SUMS").with_context(|| format!("release {} has no SHA256SUMS; not installing an unchecked download", rel.tag))?;
    let exe = std::env::current_exe().context("where is this Studio?")?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    if let Some(d) = source_build(&exe) {
        bail!("this Studio is a source build ({}): update it with git pull and a rebuild, not from a release", d.display());
    }
    let data = fetch_checked(rel, asset, sums_asset)?;
    let new = crate::net::read_member(&asset.name, &data, exe_name(plat))?;
    let old = replace_exe(&exe, &new)?;
    Ok(format!("updated to {}: restart Studio to use it (the previous one is kept as {})", rel.tag, old.display()))
}

enum Msg {
    Checked(Result<Release>),
    Installed(Result<String>),
}

/// the Updates page's state
#[derive(Default)]
pub struct UpdateUi {
    rx: Option<mpsc::Receiver<Msg>>,
    checking: bool,
    installing: bool,
    release: Option<Release>,
    error: Option<String>,
    done: Option<String>,
    /// the start check found a newer release: say so once in the status line
    pub notice: Option<String>,
    from_start: bool,
}

impl UpdateUi {
    pub fn check(&mut self, ctx: &egui::Context, from_start: bool) {
        if self.checking || self.installing {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Checked(latest()));
            ctx.request_repaint();
        });
        self.rx = Some(rx);
        self.checking = true;
        self.from_start = from_start;
        self.error = None;
    }

    /// the default-off check at start (MS_UPDATE_CHECK=1)
    pub fn start_check_on() -> bool {
        crate::settings::var("MS_UPDATE_CHECK").is_some_and(|v| v.to_string_lossy().trim() == "1")
    }

    /// take finished work; call every frame
    pub fn poll(&mut self) {
        let Some(rx) = &self.rx else { return };
        let Ok(m) = rx.try_recv() else { return };
        self.rx = None;
        match m {
            Msg::Checked(r) => {
                self.checking = false;
                match r {
                    Ok(rel) => {
                        if let (true, Some(Standing::Newer(v))) = (self.from_start, platform().map(|p| standing(&rel, p, VERSION))) {
                            self.notice = Some(format!("Moveset Studio {v} is out (this is v{VERSION}): Settings > Updates"));
                        }
                        self.release = Some(rel);
                    }
                    // a failed start check stays quiet (offline at start is normal); the page shows it
                    Err(e) => self.error = Some(format!("{e:#}")),
                }
            }
            Msg::Installed(r) => {
                self.installing = false;
                match r {
                    Ok(s) => self.done = Some(s),
                    Err(e) => self.error = Some(format!("update failed: {e:#}")),
                }
            }
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label(format!("This is Moveset Studio v{VERSION}. Releases: github.com/{REPO}/releases"));
        let mut start = Self::start_check_on();
        let env = crate::settings::from_env("MS_UPDATE_CHECK").is_some();
        if ui
            .add_enabled(!env, egui::Checkbox::new(&mut start, "check for updates at start"))
            .on_hover_text(if env { "set by the environment (MS_UPDATE_CHECK)" } else { "off by default; only checks, never installs" })
            .changed()
        {
            if let Err(e) = crate::settings::save_one("MS_UPDATE_CHECK", if start { "1" } else { "" }) {
                self.error = Some(format!("setting not saved: {e}"));
            }
        }
        ui.horizontal(|ui| {
            let busy = self.checking || self.installing;
            if ui.add_enabled(!busy, egui::Button::new(if self.checking { "Checking…" } else { "Check for updates" })).clicked() {
                self.check(ui.ctx(), false);
            }
            if self.installing {
                ui.spinner();
                ui.label("downloading and checking…");
            }
        });
        if let Some(e) = &self.error {
            ui.colored_label(egui::Color32::from_rgb(230, 110, 90), e);
        }
        if let Some(d) = &self.done {
            ui.colored_label(egui::Color32::from_rgb(120, 200, 120), d);
        }
        let Some(rel) = self.release.clone() else { return };
        ui.separator();
        let stand = platform().map(|p| standing(&rel, p, VERSION)).unwrap_or(Standing::Unknown);
        // an unknown version may still be installed, on the user's click (nothing to compare against)
        let newer = matches!(stand, Standing::Newer(_) | Standing::Unknown);
        ui.horizontal(|ui| {
            ui.strong(&rel.title);
            let weak = |s: String| egui::RichText::new(s).weak();
            ui.label(match &stand {
                Standing::Newer(v) => egui::RichText::new(format!("{v}: newer than this build")).color(egui::Color32::from_rgb(230, 190, 90)),
                Standing::Same(v) => weak(format!("{v}: you have the latest")),
                Standing::Older(v) => weak(format!("{v}: older than this build (v{VERSION})")),
                Standing::Unknown => egui::RichText::new(format!("can't tell its version (tag \"{}\", no version in its file names)", rel.tag)).color(egui::Color32::from_rgb(230, 190, 90)),
            });
        });
        if !rel.page.is_empty() {
            ui.hyperlink_to("release page", &rel.page);
        }
        if !rel.notes.trim().is_empty() {
            egui::ScrollArea::vertical().id_salt("release-notes").max_height(180.0).show(ui, |ui| {
                ui.label(egui::RichText::new(&rel.notes).small());
            });
        }
        let Some(plat) = platform() else {
            ui.label("no release build for this platform");
            return;
        };
        match pick_asset(&rel.assets, plat) {
            None => {
                ui.label(format!("this release has no {plat} download"));
            }
            Some(a) => {
                ui.label(egui::RichText::new(format!("{} ({:.1} MB)", a.name, a.size as f64 / 1048576.0)).monospace());
                let src = std::env::current_exe().ok().and_then(|e| source_build(&std::fs::canonicalize(&e).unwrap_or(e)));
                if let Some(d) = &src {
                    ui.label(egui::RichText::new(format!("this Studio is a source build ({}): update with git pull and a rebuild", d.display())).small().weak());
                }
                let can = newer && !self.installing && self.done.is_none() && src.is_none();
                if ui
                    .add_enabled(can, egui::Button::new(format!("Download and install {}", rel.tag)))
                    .on_hover_text("downloads it, checks it against the release's SHA256SUMS and replaces this exe; the old one is kept as .old. Restart afterwards")
                    .clicked()
                {
                    let (tx, rx) = mpsc::channel();
                    let ctx = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(Msg::Installed(install(&rel)));
                        ctx.request_repaint();
                    });
                    self.rx = Some(rx);
                    self.installing = true;
                    self.error = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(n: &str) -> Asset {
        Asset { name: n.into(), url: format!("https://example.invalid/{n}"), size: 1 }
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer("v0.2.0", "0.1.0"));
        assert!(is_newer("v0.1.1", "0.1.0"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(is_newer("v0.10.0", "0.9.0"), "numeric, not text");
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("v0.1", "0.1.0"), "missing parts are 0");
        assert!(!is_newer("v0.0.9", "0.1.0"));
        assert!(!is_newer("v0.2.0-rc1", "0.2.0"), "a pre-release is older than its release");
        assert!(is_newer("v0.2.0", "0.2.0-rc1"));
        assert!(is_newer("v0.2.0-rc2", "0.2.0-rc1"));
        assert!(!is_newer("nightly", "0.1.0"), "an unreadable tag is never newer");
        assert!(is_newer("moveset-studio-v0.3.0", "0.2.0"));
        assert_eq!(parse_version("v1.2.3"), Some((vec![1, 2, 3], None)));
        // word tags are no version, even with a digit in them
        for t in ["alpha", "alpha2", "release", "beta-test", "dev10"] {
            assert_eq!(parse_version(t), None, "{t}");
            assert!(!is_newer(t, "0.1.0"), "{t}");
        }
        assert_eq!(parse_version("V2"), Some((vec![2], None)));
        assert_eq!(parse_version("studio_1.4"), Some((vec![1, 4], None)));
    }

    /// the AJ-ModTools release tagged `alpha`: its version comes from the Studio file names, and it has no uatool
    #[test]
    fn reads_a_release_tagged_alpha() {
        let rel = Release {
            tag: "alpha".into(),
            title: "alpha".into(),
            notes: String::new(),
            page: String::new(),
            assets: vec![asset("moveset-studio-v0.1.0-linux-x86_64.tar.gz"), asset("moveset-studio-v0.1.0-windows-x86_64.zip"), asset("SHA256SUMS")],
        };
        for p in ["linux-x86_64", "windows-x86_64"] {
            assert_eq!(release_version(&rel, p).as_deref(), Some("v0.1.0"));
            assert_eq!(standing(&rel, p, "0.1.0"), Standing::Same("v0.1.0".into()));
            assert_eq!(standing(&rel, p, "0.0.9"), Standing::Newer("v0.1.0".into()));
            assert_eq!(standing(&rel, p, "0.2.0"), Standing::Older("v0.1.0".into()));
            let e = uatool_in(&rel, p).unwrap_err().to_string();
            assert!(e.contains("has no uatool yet") && e.contains("(alpha)"), "{e}");
        }
        // no version anywhere: Unknown, not "you have the latest"
        let bare = Release { assets: vec![asset("SHA256SUMS")], ..rel.clone() };
        assert_eq!(standing(&bare, "linux-x86_64", "0.1.0"), Standing::Unknown);
        // a vX.Y.Z tag wins over the file names
        let tagged = Release { tag: "v0.3.0".into(), ..rel.clone() };
        assert_eq!(standing(&tagged, "linux-x86_64", "0.1.0"), Standing::Newer("v0.3.0".into()));
        // with uatool for one platform only
        let mut one = rel.clone();
        one.assets.push(asset("uatool-v0.1.0-linux-x64.tar.gz"));
        assert_eq!(uatool_in(&one, "linux-x86_64").unwrap().0.name, "uatool-v0.1.0-linux-x64.tar.gz");
        assert!(uatool_in(&one, "windows-x86_64").unwrap_err().to_string().contains("no uatool for windows-x86_64 yet"));
        let mut nosums = one.clone();
        nosums.assets.retain(|a| a.name != "SHA256SUMS");
        assert!(uatool_in(&nosums, "linux-x86_64").unwrap_err().to_string().contains("no SHA256SUMS"));
    }

    #[test]
    fn picks_the_platforms_asset() {
        let a = vec![asset("SHA256SUMS"), asset("moveset-studio-v0.2.0-windows-x86_64.zip"), asset("moveset-studio-v0.2.0-linux-x86_64.tar.gz"), asset("other-linux-x86_64.tar.gz")];
        assert_eq!(pick_asset(&a, "linux-x86_64").unwrap().name, "moveset-studio-v0.2.0-linux-x86_64.tar.gz");
        assert_eq!(pick_asset(&a, "windows-x86_64").unwrap().name, "moveset-studio-v0.2.0-windows-x86_64.zip");
        assert_eq!(pick_asset(&a[..1], "linux-x86_64"), None);
        assert_eq!(pick_asset(&[asset("moveset-studio-v0.2.0-linux-x86_64.zip")], "linux-x86_64"), None, "Linux ships a tar.gz");
        // uatool rides in the same release, named by .NET's platform ids
        let u = vec![asset("SHA256SUMS"), asset("uatool-v0.2.0-windows-x64.zip"), asset("uatool-v0.2.0-linux-x64.tar.gz"), asset("moveset-studio-v0.2.0-linux-x86_64.tar.gz")];
        assert_eq!(pick_uatool_asset(&u, "linux-x86_64").unwrap().name, "uatool-v0.2.0-linux-x64.tar.gz");
        assert_eq!(pick_uatool_asset(&u, "windows-x86_64").unwrap().name, "uatool-v0.2.0-windows-x64.zip");
        assert_eq!(pick_uatool_asset(&a, "linux-x86_64"), None, "a release without uatool");
        assert_eq!(pick_asset(&u[1..3], "linux-x86_64"), None, "uatool is not Studio");
        assert_eq!(exe_name("windows-x86_64"), "moveset-studio.exe");
        assert_eq!(exe_name("linux-x86_64"), "moveset-studio");
    }

    #[test]
    fn parses_sha256sums() {
        let h1 = "a".repeat(64);
        let h2 = "B".repeat(64);
        let text = format!("{h1}  moveset-studio-v0.2.0-linux-x86_64.tar.gz\n{h2} *moveset-studio-v0.2.0-windows-x86_64.zip\n\nnot a line\nabc  short.txt\n");
        let s = parse_sums(&text);
        assert_eq!(s, vec![("moveset-studio-v0.2.0-linux-x86_64.tar.gz".into(), h1), ("moveset-studio-v0.2.0-windows-x86_64.zip".into(), "b".repeat(64))]);
    }

    #[test]
    fn reads_the_api_json() {
        let v: Value = serde_json::json!({
            "tag_name": "v0.2.0", "name": "Moveset Studio v0.2.0", "body": "notes", "html_url": "https://github.com/x/y/releases/tag/v0.2.0",
            "assets": [{"name": "SHA256SUMS", "browser_download_url": "https://github.com/x/y/releases/download/v0.2.0/SHA256SUMS", "size": 200}]
        });
        let r = parse_release(&v).unwrap();
        assert_eq!((r.tag.as_str(), r.title.as_str(), r.assets.len()), ("v0.2.0", "Moveset Studio v0.2.0", 1));
        assert!(parse_release(&serde_json::json!({})).is_err());
    }

    #[test]
    fn replaces_an_exe_and_keeps_a_backup() {
        let d = std::env::temp_dir().join(format!("ms-update-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let exe = d.join("moveset-studio");
        std::fs::write(&exe, b"old").unwrap();
        let old = replace_exe(&exe, b"new").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(std::fs::read(&old).unwrap(), b"old");
        // a second update replaces the previous backup
        replace_exe(&exe, b"newer").unwrap();
        assert_eq!((std::fs::read(&exe).unwrap(), std::fs::read(&old).unwrap()), (b"newer".to_vec(), b"new".to_vec()));
        assert!(!sibling(&exe, ".new").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
