//! The GUI side of new clips (animseq.rs): "Replace... > A clip from Blender" on a step's animation. The .psa (or
//! .ueanim) goes into <project>/clips/<name>.ueanim with a `<name>.source.txt` beside it (where it came from, so
//! Re-import picks up a new Blender export), montages.txt gets its `clip` line, and the step plays it through a new
//! montage copying its current one (replace_anim), so the move's timeline stays.

use crate::animseq::{self, ClipOp};
use crate::pskpsa;
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

struct St {
    open: bool,
    /// the anim key the clip replaces, and the montage folder new clips go under
    key: String,
    anim_dir: String,
    file: String,
    /// the PSA's sequences, read for `read_for`
    seqs: Vec<String>,
    read_for: String,
    seq: usize,
    name: String,
    root: bool,
    keep_helpers: bool,
    status: String,
    /// press Use on the next frame (MS_AUTOSHOT_CLIP=<file>|use)
    auto_go: bool,
    /// the system file dialog, open on its own thread: its pick arrives here
    browse: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
}

/// the system's file dialog (Windows' own, or the desktop's through the XDG portal on Linux: KDE's or GNOME's), on a
/// thread so the window keeps drawing; the pick comes back through the receiver
fn browse(ctx: &egui::Context, start: &Path) -> std::sync::mpsc::Receiver<Option<PathBuf>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let (ctx, start) = (ctx.clone(), start.to_path_buf());
    std::thread::spawn(move || {
        let mut d = rfd::FileDialog::new().set_title("A clip from Blender").add_filter("Blender clip (.psa, .ueanim)", &["psa", "PSA", "ueanim"]).add_filter("All files", &["*"]);
        if start.is_dir() {
            d = d.set_directory(&start);
        }
        let _ = tx.send(d.pick_file());
        ctx.request_repaint();
    });
    rx
}

/// MS_AUTOSHOT_CLIP: the open window's file, and Use pressed on its next frame
pub fn autoshot(file: &str, go: bool) {
    if let Some(u) = UI.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        u.file = file.into();
        u.auto_go = go;
    }
}

static UI: Mutex<Option<St>> = Mutex::new(None);

/// where a project clip came from: source file, PSA sequence, whether the joint helpers keep their keys
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub file: PathBuf,
    pub seq: String,
    pub keep_helpers: bool,
}

fn source_file(project: &Path, name: &str) -> PathBuf {
    project.join("clips").join(format!("{name}.source.txt"))
}

pub fn read_source(project: &Path, name: &str) -> Option<Source> {
    let t = std::fs::read_to_string(source_file(project, name)).ok()?;
    let mut l = t.lines();
    Some(Source { file: PathBuf::from(l.next()?), seq: l.next().unwrap_or("").to_string(), keep_helpers: l.next() == Some("keep_helpers") })
}

/// the clip's name for its package and file: letters, digits and _ only, starting with a letter
pub fn clip_name(s: &str) -> String {
    let n: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    let n = n.trim_matches('_').to_string();
    match n.chars().next() {
        Some(c) if c.is_ascii_alphabetic() => n,
        Some(_) => format!("Clip_{n}"),
        None => "Clip".into(),
    }
}

/// the sequences of a .psa (empty for anything else)
pub fn psa_sequences(file: &Path) -> Result<Vec<String>> {
    if !is_psa(file) {
        return Ok(Vec::new());
    }
    let p = pskpsa::read_psa(&std::fs::read(file).with_context(|| format!("read {}", file.display()))?)?;
    Ok(p.seqs.iter().map(|s| s.name.clone()).collect())
}

fn is_psa(f: &Path) -> bool {
    f.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("psa"))
}

/// the source as the .ueanim the project keeps: a .psa converted (the joint helpers held at rest unless kept, as
/// `--psa-import` does), a .ueanim copied. -> notes
fn convert(src: &Source, dst: &Path, objpath: &str) -> Result<Vec<String>> {
    let mut notes = Vec::new();
    if is_psa(&src.file) {
        let p = pskpsa::read_psa(&std::fs::read(&src.file).with_context(|| format!("read {}", src.file.display()))?)?;
        let (_, mut a) = pskpsa::psa_to_anim(&p, &src.seq)?;
        if !src.keep_helpers {
            let d = pskpsa::rest_helper_tracks(&p, &mut a);
            if !d.is_empty() {
                notes.push(format!("{} joint helper(s) held at rest, the game drives them", d.len()));
            }
        }
        std::fs::write(dst, pskpsa::ueanim_bytes(dst.file_stem().and_then(|s| s.to_str()).unwrap_or("clip"), objpath, &a))?;
    } else if std::fs::canonicalize(&src.file).ok() != std::fs::canonicalize(dst).ok() {
        std::fs::copy(&src.file, dst).with_context(|| format!("copy {}", src.file.display()))?;
    }
    Ok(notes)
}

/// import `src` as project clip `name` under `anim_dir`/MovesetStudio: its .ueanim and source note in clips/, and
/// montages.txt's `clip` line (checked by loading it on the game skeleton). -> the op and a status line
pub fn import(project: &crate::project::Project, fm: &crate::import::Fmcli, src: &Source, name: &str, anim_dir: &str, root: bool) -> Result<(ClipOp, String)> {
    let name = clip_name(name);
    let path = format!("{anim_dir}/MovesetStudio/{name}");
    let rel = format!("clips/{name}.ueanim");
    std::fs::create_dir_all(project.dir.join("clips"))?;
    let mut notes = convert(src, &project.dir.join(&rel), &path)?;
    std::fs::write(source_file(&project.dir, &name), format!("{}\n{}\n{}\n", src.file.display(), src.seq, if src.keep_helpers { "keep_helpers" } else { "" }))?;
    // keep an existing line's donor and root motion choice when re-importing
    let old = project.montage_ops().into_iter().find_map(|o| match o {
        crate::zen::MontageOp::Clip(c) if c.path == path => Some(c),
        _ => None,
    });
    let op = ClipOp { path: path.clone(), file: rel, donor: old.as_ref().map(|c| c.donor.clone()).unwrap_or_default(), root_motion: old.as_ref().map(|c| c.root_motion).unwrap_or(root) };
    let (clip, more) = animseq::load(&project.dir, &op, &animseq::skeleton(fm)?)?;
    notes.extend(more);
    project.put_montage_op(crate::zen::MontageOp::Clip(op.clone()))?;
    let msg = format!(
        "clip {name}: {} tracks, {} frames, {:.3} s{}",
        clip.bones.len(),
        clip.frames,
        clip.seconds(),
        if notes.is_empty() { String::new() } else { format!(" ({})", notes.join("; ")) }
    );
    Ok((op, msg))
}

/// re-read a project clip from where it came from (a new Blender export of the same file)
pub fn reimport(project: &crate::project::Project, fm: &crate::import::Fmcli, op: &ClipOp) -> Result<String> {
    let name = op.path.rsplit('/').next().unwrap_or(&op.path);
    let Some(src) = read_source(&project.dir, name) else {
        bail!("{name}: no record of its source file (added with --clip?); replace the file {} instead", op.file);
    };
    if !src.file.is_file() {
        bail!("{name}: its source {} is gone", src.file.display());
    }
    let anim_dir = op.path.rsplit_once("/MovesetStudio/").map(|d| d.0).context("not a Studio clip path")?;
    Ok(import(project, fm, &src, name, anim_dir, op.root_motion)?.1)
}

/// the .psa / .ueanim files in a folder, newest first
fn candidates(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("psa") || e.eq_ignore_ascii_case("ueanim")))
        .map(|p| (std::fs::metadata(&p).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), p))
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().map(|x| x.1).collect()
}

impl crate::App {
    /// Replace... > "A clip from Blender": opens the window for anim `key`
    pub(crate) fn clip_import_open(&mut self, key: &str) {
        let Some(m) = self.mv.as_ref() else { return };
        let anim_dir = m.montage.path.rsplit_once('/').map(|d| d.0.to_string()).unwrap_or_else(|| "/Game".into());
        let clip = m.montage.segments.first().map(|s| s.clip_name().to_string()).unwrap_or_default();
        let blender = self.project.dir.join("blender");
        let file = candidates(&blender).into_iter().next().map(|p| p.display().to_string()).unwrap_or_else(|| blender.display().to_string());
        let mut g = UI.lock().unwrap_or_else(|e| e.into_inner());
        *g = Some(St {
            open: true,
            key: key.into(),
            anim_dir,
            file,
            seqs: Vec::new(),
            read_for: String::new(),
            seq: 0,
            name: format!("{}_new", clip_name(&clip)),
            root: true,
            keep_helpers: false,
            status: String::new(),
            auto_go: false,
            browse: None,
        });
    }

    pub(crate) fn clip_import_window(&mut self, ctx: &egui::Context) {
        let mut g = UI.lock().unwrap_or_else(|e| e.into_inner());
        let Some(u) = g.as_mut().filter(|u| u.open) else { return };
        // a pick from the system dialog
        if let Some(rx) = &u.browse {
            match rx.try_recv() {
                Ok(p) => {
                    if let Some(p) = p {
                        u.file = p.display().to_string();
                    }
                    u.browse = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => u.browse = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        // the PSA's sequences, re-read when the path changes
        if u.read_for != u.file {
            u.read_for = u.file.clone();
            let f = PathBuf::from(u.file.trim());
            u.seqs = if f.is_file() { psa_sequences(&f).unwrap_or_default() } else { Vec::new() };
            // a sequence named like the step's clip (a PSA exported from this move) is the default
            let want = u.name.trim_end_matches("_new").to_ascii_lowercase();
            u.seq = u.seqs.iter().position(|s| s.to_ascii_lowercase() == want).unwrap_or(0);
        }
        let mut open = true;
        let mut go = false;
        egui::Window::new("New clip from Blender").open(&mut open).default_width(520.0).collapsible(false).show(ctx, |ui| {
            ui.label(format!("Plays in {} instead of its clip. The move's timeline stays (hit windows, cancels, effects). Studio cooks the clip on export, no Unreal needed.", u.key));
            // the files in the folder typed (or the file's folder), to click instead of typing
            let typed = PathBuf::from(u.file.trim());
            let dir = if typed.is_dir() { typed.clone() } else { typed.parent().map(Path::to_path_buf).unwrap_or_default() };
            ui.horizontal(|ui| {
                ui.label("file");
                ui.add(egui::TextEdit::singleline(&mut u.file).desired_width(340.0).hint_text(".psa or .ueanim"));
                if u.browse.is_some() {
                    ui.spinner();
                    ui.label(egui::RichText::new("choose in the file dialog").small());
                } else if ui.button("Browse...").on_hover_text("pick the file in your system's file dialog").clicked() {
                    u.browse = Some(browse(ui.ctx(), &dir));
                }
            });
            let files = candidates(&dir);
            if !files.is_empty() {
                egui::ScrollArea::vertical().max_height(110.0).id_salt("clipfiles").show(ui, |ui| {
                    for p in files.iter().take(30) {
                        let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        if ui.selectable_label(*p == typed, n).clicked() {
                            u.file = p.display().to_string();
                        }
                    }
                });
            } else {
                ui.label(egui::RichText::new(format!("no .psa or .ueanim in {}", dir.display())).weak().small());
            }
            if !u.seqs.is_empty() {
                ui.horizontal(|ui| {
                    ui.label("sequence");
                    egui::ComboBox::from_id_salt("clipseq").selected_text(u.seqs.get(u.seq).cloned().unwrap_or_default()).show_ui(ui, |ui| {
                        for (i, s) in u.seqs.iter().enumerate() {
                            ui.selectable_value(&mut u.seq, i, s);
                        }
                    });
                });
                ui.checkbox(&mut u.keep_helpers, "keep the joint helpers' keys").on_hover_text("off (as the game's clips): the *_EX helper bones stay at rest and the game drives them from their joints");
            }
            ui.horizontal(|ui| {
                ui.label("name");
                ui.add(egui::TextEdit::singleline(&mut u.name).desired_width(240.0));
                ui.label(egui::RichText::new(format!("{}/MovesetStudio/{}", u.anim_dir, clip_name(&u.name))).weak().small().monospace());
            });
            ui.checkbox(&mut u.root, "root motion").on_hover_text("the root bone's travel moves the fighter, as attack clips do");
            let ok = typed.is_file();
            ui.horizontal(|ui| {
                if ui.add_enabled(ok, egui::Button::new(format!("Use for {}", u.key))).clicked() {
                    go = true;
                }
                if !u.status.is_empty() {
                    ui.label(egui::RichText::new(&u.status).small());
                }
            });
        });
        if !open {
            u.open = false;
        }
        go |= std::mem::take(&mut u.auto_go) && u.read_for == u.file;
        if !go {
            return;
        }
        let src = Source { file: PathBuf::from(u.file.trim()), seq: u.seqs.get(u.seq).cloned().unwrap_or_default(), keep_helpers: u.keep_helpers };
        let (name, anim_dir, root, key) = (u.name.clone(), u.anim_dir.clone(), u.root, u.key.clone());
        match import(&self.project, &self.fm, &src, &name, &anim_dir, root) {
            Ok((op, msg)) => {
                u.open = false;
                drop(g);
                self.replace_anim(true, &key, &op.path);
                self.status = format!("{key} plays the new {msg}; Re-import in Changes after a new Blender export");
            }
            Err(e) => u.status = format!("{e:#}"),
        }
    }

    /// Changes > a clip's "re-import"
    pub(crate) fn clip_reimport(&mut self, op: &ClipOp) {
        match reimport(&self.project, &self.fm, op) {
            Ok(msg) => {
                self.status = format!("re-imported {msg}");
                self.reload = true;
                self.dirty = true;
            }
            Err(e) => self.status = format!("re-import: {e:#}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(clip_name("at000_Attack1_0_new"), "at000_Attack1_0_new");
        assert_eq!(clip_name("my clip!"), "my_clip");
        assert_eq!(clip_name("01 swing"), "Clip_01_swing");
        assert_eq!(clip_name("--"), "Clip");
    }

    #[test]
    fn source_roundtrip() {
        let d = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("target/test-tmp/ms-clipui-{}", std::process::id()));
        std::fs::create_dir_all(d.join("clips")).unwrap();
        std::fs::write(source_file(&d, "a"), "/x/y.psa\nat000\nkeep_helpers\n").unwrap();
        assert_eq!(read_source(&d, "a"), Some(Source { file: "/x/y.psa".into(), seq: "at000".into(), keep_helpers: true }));
        let _ = std::fs::remove_dir_all(&d);
    }
}
