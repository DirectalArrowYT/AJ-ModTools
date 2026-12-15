//! Moveset Studio, phase 1: read-only viewer. Open a fighter, pick a move, scrub its timeline,
//! see the model animate with hit windows and hitboxes. See ../DESIGN.md.

mod cli;
mod data;
mod png;
mod project;
mod import;
mod dxbc;
mod fx;
mod fxedit;
mod fxexport;
mod gifout;
mod fxmat;
mod matshader;
mod wgsl;
mod niagara;
mod niagara_sim;
mod vvm;
mod render;
mod skel;
mod zen;
mod ueformat;

use data::{Attack, Montage, Notify, Segment};
use egui::{Color32, Sense, Stroke};
use glam::{Mat4, Vec4};
use import::Fmcli;
use project::{Project, Seg, Terms};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

struct Fighter {
    pl: String,
    attacks: Vec<Attack>,
    table: BTreeMap<String, String>,
    model: ueformat::Model,
    /// diffuse texture per model section (None: none found)
    textures: Vec<Option<import::Image>>,
    /// per model section: drawn by default (damage-costume pieces are not)
    visible: Vec<bool>,
    skel: skel::Skeleton,
    /// DB key -> the Japanese string values the fighter's DB uses for it (dropdown choices)
    choices: Choices,
}

fn collect_choices(v: &serde_json::Value, key: &str, out: &mut BTreeMap<String, std::collections::BTreeSet<String>>) {
    match v {
        serde_json::Value::Object(o) => o.iter().for_each(|(k, x)| collect_choices(x, k, out)),
        serde_json::Value::Array(a) => a.iter().for_each(|x| collect_choices(x, key, out)),
        serde_json::Value::String(s) if project::has_jp(s) => {
            out.entry(key.to_string()).or_default().insert(s.clone());
        }
        _ => {}
    }
}

struct Clip {
    seg: Segment,
    anim: Option<(ueformat::Anim, Vec<Option<usize>>)>,
}

struct Move {
    attack: usize,
    anim: usize,
    montage: Montage,
    notifies: Vec<Notify>,
    clips: Vec<Clip>,
    warnings: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Grab {
    Body,
    Start,
    End,
}

enum Msg {
    Log(String),
    Effect(String, Result<(Arc<niagara::System>, Arc<fx::FxAssets>), String>),
    Fighter(anyhow::Result<Fighter>),
    Move(anyhow::Result<Move>),
    Export(anyhow::Result<(PathBuf, String)>),
    /// a GIF export finished: its file, or why not
    Gif(Result<PathBuf, String>),
}

/// an effect system the Effects panel has loaded (or is loading)
enum FxEntry {
    Loading,
    Ready(Arc<niagara::System>, Arc<fx::FxAssets>),
    Failed(String),
}

struct App {
    fm: Fmcli,
    effects: BTreeMap<String, FxEntry>,
    fmcli_path: String,
    /// Paks layer folder ("" = the game's Paks)
    paks_path: String,
    pl: String,
    fighters: Vec<(String, String)>,
    fighter_q: String,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    busy: bool,
    status: String,
    fighter: Option<Arc<Fighter>>,
    mv: Option<Move>,
    t: f32,
    playing: bool,
    rate: f32,
    selected: Option<usize>,
    cam: render::Camera,
    viewport: Option<render::Viewport>,
    skinned: Vec<[f32; 6]>,
    mesh_for: String,
    show_hitboxes: bool,
    show_effects: bool,
    /// effect notifies' simulation runs, keyed by fighter, move, notify and its timing/props
    fx_runs: HashMap<String, fx::FxRun>,
    /// system path -> (edits hash, edited system, its assets with edited materials)
    fx_edited: HashMap<String, (u64, Arc<niagara::System>, Arc<fx::FxAssets>)>,
    project: Project,
    project_dir: String,
    dirty: bool,
    terms: Terms,
    export_status: String,
    /// timeline drag: (notify index in mv.notifies, what is dragged, grab offset in s)
    drag: Option<(usize, Grab, f32)>,
    /// timeline shows every raw notify row instead of the simple lanes
    tl_advanced: bool,
    /// MS_AUTOSHOT="Attack:anim index:seconds:out.png": open, pick, screenshot, quit (for tests); out.gif records the
    /// move as a GIF instead (from `seconds`)
    autoshot: Option<(String, usize, f32, String, u32)>,
    /// a GIF being recorded (see record_gif)
    gif: Option<GifRec>,
    gif_fps: f32,
    /// GIF width in pixels (0 = the viewport's)
    gif_width: u32,
    gif_status: String,
    /// the last GIF written
    gif_last: Option<PathBuf>,
}

/// a GIF recording: the viewport renders the move frame by frame at `t`, and each frame is read back
struct GifRec {
    t: f32,
    end: f32,
    frames: Vec<gifout::Frame>,
    path: PathBuf,
    /// the playback state to put back
    t0: f32,
    playing: bool,
}

fn default_project_dir() -> PathBuf {
    std::env::var_os("MS_PROJECT")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::document_dir().unwrap_or_else(|| ".".into()).join("MovesetStudio").join("MyMoveset"))
}

fn fmt_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{v:.0}")
    } else {
        let s = format!("{v:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// label + value widget for one DB scalar; records the change in the project. `speed` 0 = auto.
type Choices = BTreeMap<String, Vec<String>>;

/// the field's name in English, Japanese (and vanilla when edited) on hover
fn field_label(ui: &mut egui::Ui, terms: &Terms, key: &str, edited: bool, van: &str) {
    let lab = terms.label(key);
    let tip = match (key != lab, edited) {
        (true, true) => format!("{key}\nvanilla: {}", terms.label(van)),
        (true, false) => key.to_string(),
        (false, true) => format!("vanilla: {}", terms.label(van)),
        (false, false) => String::new(),
    };
    let r = if edited { ui.colored_label(Color32::from_rgb(255, 200, 60), lab) } else { ui.label(lab) };
    if !tip.is_empty() {
        r.on_hover_text(tip);
    }
}

fn edit_field(ui: &mut egui::Ui, proj: &mut Project, terms: &Terms, ch: &Choices, file: &str, vanilla: &serde_json::Value, path: Vec<Seg>, speed: f64) -> bool {
    let key = match path.last() {
        Some(Seg::Key(k)) => k.clone(),
        Some(Seg::Idx(i)) => format!("[{i}]"),
        None => String::new(),
    };
    let Some(van) = project::get(vanilla, &path).and_then(project::scalar_text) else { return false };
    let edited = proj.edit_for(file, &path).map(|e| e.new.clone());
    let cur = edited.clone().unwrap_or_else(|| van.clone());
    field_label(ui, terms, &key, edited.is_some(), &van);
    let mut new = None;
    let opts = ch.get(&key).filter(|o| o.len() > 1 || project::has_jp(&van));
    match (cur.parse::<f64>(), van.parse::<f64>()) {
        _ if opts.is_some() => {
            // Japanese values the game matches on: pick from the ones it uses, shown in English
            let r = egui::ComboBox::from_id_salt(("ch", file, project::path_text(&path))).selected_text(terms.label(&cur)).height(400.0).show_ui(ui, |ui| {
                for o in opts.unwrap() {
                    let r = ui.selectable_label(*o == cur, terms.label(o));
                    if r.clicked() {
                        new = Some(o.clone());
                    }
                    if terms.en(o).is_some() {
                        r.on_hover_text(o);
                    }
                }
            });
            if terms.en(&cur).is_some() {
                r.response.on_hover_text(&cur);
            }
        }
        (Ok(mut x), Ok(_)) => {
            let sp = if speed > 0.0 { speed } else { (x.abs() * 0.01).max(0.01) };
            if ui.add(egui::DragValue::new(&mut x).speed(sp).min_decimals(0).max_decimals(4)).changed() {
                new = Some(fmt_num(x));
            }
        }
        _ => {
            let mut t = cur.clone();
            if ui.add(egui::TextEdit::singleline(&mut t).desired_width(140.0)).changed() {
                new = Some(t);
            }
        }
    }
    let mut changed = false;
    if edited.is_some() {
        if ui.small_button("↺").on_hover_text(format!("back to vanilla ({van})")).clicked() {
            new = Some(van.clone());
        }
    } else {
        ui.label("");
    }
    ui.end_row();
    if let Some(n) = new {
        proj.set(file, &path, &van, &n);
        changed = true;
    }
    changed
}

/// a hitbox socket: pick a bone or socket of the skeleton
fn socket_field(ui: &mut egui::Ui, proj: &mut Project, terms: &Terms, sk: &skel::Skeleton, file: &str, vanilla: &serde_json::Value, path: Vec<Seg>) -> bool {
    let Some(van) = project::get(vanilla, &path).and_then(project::scalar_text) else { return false };
    let edited = proj.edit_for(file, &path).map(|e| e.new.clone());
    let cur = edited.clone().unwrap_or_else(|| van.clone());
    field_label(ui, terms, "ソケット", edited.is_some(), &van);
    let mut new = None;
    egui::ComboBox::from_id_salt(("sock", project::path_text(&path))).selected_text(&cur).height(400.0).show_ui(ui, |ui| {
        let mut names: Vec<&String> = sk.names.iter().collect();
        let socks: Vec<String> = sk.sockets.keys().cloned().collect();
        names.extend(socks.iter());
        for n in names {
            if ui.selectable_label(n.eq_ignore_ascii_case(&cur), n.as_str()).clicked() {
                new = Some(n.clone());
            }
        }
    });
    if edited.is_some() && ui.small_button("↺").clicked() {
        new = Some(van.clone());
    } else if edited.is_none() {
        ui.label("");
    }
    ui.end_row();
    if let Some(n) = new {
        proj.set(file, &path, &van, &n);
        return true;
    }
    false
}

/// the DB is in Japanese: add a system CJK font as a fallback (MS_CJK_FONT overrides)
fn add_cjk_font(ctx: &egui::Context) {
    let mut cands: Vec<PathBuf> = std::env::var_os("MS_CJK_FONT").map(PathBuf::from).into_iter().collect();
    for p in [
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
        "C:\\Windows\\Fonts\\YuGothM.ttc",
        "C:\\Windows\\Fonts\\msgothic.ttc",
    ] {
        cands.push(p.into());
    }
    let Some(bytes) = cands.iter().find_map(|p| std::fs::read(p).ok()) else { return };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("cjk".into(), Arc::new(egui::FontData::from_owned(bytes)));
    for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts.families.entry(fam).or_default().push("cjk".into());
    }
    ctx.set_fonts(fonts);
}

fn load_fighter(fm: &Fmcli, pl: &str, force: bool, log: &dyn Fn(String)) -> anyhow::Result<Fighter> {
    import::import_fighter(fm, pl, force, log)?;
    let dir = fm.dir(pl);
    log(format!("{pl}: reading"));
    let table = match import::find_files(&dir.join("table"), ".json").next() {
        Some(p) => data::read_anim_table(&p)?,
        None => BTreeMap::new(),
    };
    let luas: Vec<PathBuf> = import::find_files(&dir.join("lua"), ".lua").collect();
    let mut attacks = Vec::new();
    for ap in import::find_files(&dir.join("db"), "AttackParam.json") {
        let fname = ap.file_name().and_then(|f| f.to_str()).unwrap_or("");
        if fname != "AttackParam.json" {
            continue;
        }
        let adir = ap.parent().unwrap();
        let name = adir.file_name().unwrap().to_string_lossy().into_owned();
        let want = format!("ActionAttack{name}.lua");
        let lua = luas
            .iter()
            .find(|p| p.file_name().map(|f| f.to_string_lossy() == want).unwrap_or(false))
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        let db_rel = format!("Character/Player/{pl}/Attack/{name}");
        attacks.push(data::build_attack(&name, &db_rel, &lua, data::read_db(&ap), data::read_db(&adir.join("DamageParam.json"))));
    }
    attacks.sort_by(|a, b| a.name.cmp(&b.name));
    let mpath = import::find_files(&dir.join("mesh"), ".uemodel").next().ok_or_else(|| anyhow::anyhow!("no .uemodel"))?;
    let model = ueformat::read_model(&mpath)?;
    let st = import::section_textures(fm, pl, &mpath, &model.sections, log);
    let visible = st.iter().map(|x| x.1).collect();
    let textures = st
        .iter()
        .map(|(p, _)| p.as_ref().and_then(|p| import::read_png(p).map_err(|e| log(format!("texture: {e:#}"))).ok()))
        .collect();
    let skel = skel::Skeleton::new(&model);
    let mut ch = BTreeMap::new();
    for a in &attacks {
        collect_choices(&a.attack_param, "", &mut ch);
        collect_choices(&a.damage_param, "", &mut ch);
    }
    let choices = ch.into_iter().map(|(k, v)| (k, v.into_iter().collect())).collect();
    Ok(Fighter { pl: pl.into(), attacks, table, model, textures, visible, skel, choices })
}

fn load_move(fm: &Fmcli, f: &Fighter, attack: usize, anim: usize, log: &dyn Fn(String)) -> anyhow::Result<Move> {
    let key = &f.attacks[attack].anims[anim].key;
    let path = f.table.get(key).ok_or_else(|| anyhow::anyhow!("{key} is not in DA_AnimTable_{}", f.pl))?;
    log(format!("montage {}", import::slug(path)));
    let mut montage = data::read_montage(&import::montage_json(fm, &f.pl, path)?)?;
    montage.path = path.clone();
    let mut notifies = montage.notifies.clone();
    let mut clips = Vec::new();
    let mut warnings = Vec::new();
    for (si, seg) in montage.segments.iter().enumerate() {
        log(format!("clip {}", seg.clip_name()));
        match import::clip_files(fm, &f.pl, &seg.clip_path) {
            Ok((json, anim)) => {
                match data::read_clip_notifies(&json, seg, si) {
                    Ok(v) => notifies.extend(v),
                    Err(e) => warnings.push(format!("{}: {e:#}", seg.clip_name())),
                }
                let a = ueformat::read_anim(&anim).ok().map(|a| {
                    let m = f.skel.track_map(&a);
                    (a, m)
                });
                clips.push(Clip { seg: seg.clone(), anim: a });
            }
            Err(e) => {
                warnings.push(format!("{}: {e:#}", seg.clip_name()));
                clips.push(Clip { seg: seg.clone(), anim: None });
            }
        }
    }
    notifies.sort_by(|a, b| a.t.total_cmp(&b.t));
    if montage.unknown_speed() {
        warnings.push("some ANS_AnimSpeed values are the class default (unknown): counted as 1.0".into());
    }
    Ok(Move { attack, anim, montage, notifies, clips, warnings })
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        add_cjk_font(&cc.egui_ctx);
        let (tx, rx) = channel();
        let fm = Fmcli::from_env();
        App {
            fmcli_path: fm.exe.to_string_lossy().into_owned(),
            paks_path: fm.paks.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
            fm,
            pl: std::env::args().nth(1).unwrap_or_else(|| "Pl02".into()),
            fighters: Vec::new(),
            fighter_q: String::new(),
            tx,
            rx,
            busy: false,
            status: "Pick a fighter".into(),
            fighter: None,
            mv: None,
            t: 0.0,
            playing: false,
            rate: 1.0,
            selected: None,
            effects: BTreeMap::new(),
            cam: Default::default(),
            viewport: None,
            skinned: Vec::new(),
            mesh_for: String::new(),
            show_hitboxes: true,
            show_effects: true,
            gif: None,
            gif_fps: 30.0,
            gif_width: 480,
            gif_status: String::new(),
            gif_last: None,
            fx_runs: HashMap::new(),
            fx_edited: HashMap::new(),
            project_dir: default_project_dir().to_string_lossy().into_owned(),
            project: Project::open_or_new(&default_project_dir()).expect("project"),
            dirty: false,
            terms: Terms::load(),
            export_status: String::new(),
            drag: None,
            tl_advanced: false,
            autoshot: std::env::var("MS_AUTOSHOT").ok().and_then(|v| {
                let p: Vec<&str> = v.splitn(4, ':').collect();
                Some((p.first()?.to_string(), p.get(1)?.parse().ok()?, p.get(2)?.parse().ok()?, p.get(3)?.to_string(), 0))
            }),
        }
    }

    fn open(&mut self, ctx: &egui::Context, force: bool) {
        self.fm.exe = self.fmcli_path.clone().into();
        let paks = Some(self.paks_path.trim()).filter(|p| !p.is_empty()).map(|p| self.fm.resolve_paks(std::path::Path::new(p)));
        if paks != self.fm.paks {
            // another layer: other fighters, other effects
            self.fm.paks = paks;
            self.fighters.clear();
            self.effects.clear();
            self.fx_runs.clear();
        }
        let (fm, pl, tx, ctx) = (self.fm.clone(), self.pl.trim().to_string(), self.tx.clone(), ctx.clone());
        self.busy = true;
        self.mv = None;
        std::thread::spawn(move || {
            let log = |s: String| {
                let _ = tx.send(Msg::Log(s));
                ctx.request_repaint();
            };
            let r = load_fighter(&fm, &pl, force, &log);
            let _ = tx.send(Msg::Fighter(r));
            ctx.request_repaint();
        });
    }

    fn pick(&mut self, ctx: &egui::Context, attack: usize, anim: usize) {
        let Some(f) = self.fighter.clone() else { return };
        let (fm, tx, ctx) = (self.fm.clone(), self.tx.clone(), ctx.clone());
        self.busy = true;
        std::thread::spawn(move || {
            let log = |s: String| {
                let _ = tx.send(Msg::Log(s));
                ctx.request_repaint();
            };
            let r = load_move(&fm, &f, attack, anim, &log);
            let _ = tx.send(Msg::Move(r));
            ctx.request_repaint();
        });
    }

    fn save_project(&mut self) {
        if self.dirty {
            if let Err(e) = self.project.save() {
                self.status = format!("save failed: {e:#}");
            }
            self.dirty = false;
        }
    }

    fn export(&mut self, ctx: &egui::Context) {
        self.dirty = true;
        self.save_project();
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        let proj = Project::open_or_new(&self.project.dir);
        let fm = self.fm.clone();
        self.busy = true;
        std::thread::spawn(move || {
            let log = |s: String| {
                let _ = tx.send(Msg::Log(s));
                ctx.request_repaint();
            };
            let r = proj.and_then(|p| project::export(&p, &fm, &log));
            let _ = tx.send(Msg::Export(r));
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Log(s) => self.status = s,
                Msg::Gif(r) => {
                    match r {
                        Ok(p) => {
                            self.gif_status = format!("saved {}", p.display());
                            self.gif_last = Some(p.clone());
                            if self.autoshot.as_ref().is_some_and(|a| a.3.ends_with(".gif")) {
                                std::process::exit(0);
                            }
                        }
                        Err(e) => {
                            self.gif_status = format!("GIF failed: {e}");
                            if self.autoshot.is_some() {
                                eprintln!("{}", self.gif_status);
                                std::process::exit(1);
                            }
                        }
                    }
                }
                Msg::Effect(p, r) => {
                    self.effects.insert(p, r.map(|(s, a)| FxEntry::Ready(s, a)).unwrap_or_else(FxEntry::Failed));
                }
                Msg::Fighter(r) => {
                    self.busy = false;
                    match r {
                        Ok(f) => {
                            self.status = format!(
                                "{}: {} attacks, {} verts, {} bones",
                                f.pl,
                                f.attacks.len(),
                                f.model.positions.len(),
                                f.model.bones.len()
                            );
                            self.fighter = Some(Arc::new(f));
                        }
                        Err(e) => self.status = format!("error: {e:#}"),
                    }
                }
                Msg::Export(r) => {
                    self.busy = false;
                    match r {
                        Ok((pak, report)) => {
                            self.status = format!("exported to {}", pak.display());
                            self.export_status = report;
                        }
                        Err(e) => {
                            self.status = "export failed (see Export panel)".into();
                            self.export_status = format!("{e:#}");
                        }
                    }
                }
                Msg::Move(r) => {
                    self.busy = false;
                    match r {
                        Ok(m) => {
                            self.status = format!(
                                "{}: {:.3}s, {:.0} frames, {} notifies",
                                import::slug(&m.montage.path),
                                m.montage.length,
                                m.montage.frame(m.montage.length) - 1.0,
                                m.notifies.len()
                            );
                            self.t = 0.0;
                            self.selected = None;
                            self.mv = Some(m);
                            self.apply_timing();
                        }
                        Err(e) => self.status = format!("error: {e:#}"),
                    }
                }
            }
        }
    }

    /// put this project's timing edits on the open move
    fn apply_timing(&mut self) {
        if let Some(mv) = self.mv.as_mut() {
            apply_timing(&self.project, mv);
        }
    }

    /// retime notify `i` of the open move to montage time t + dur and record it in the project
    fn retime(&mut self, i: usize, t: f32, dur: f32) {
        let Some(mv) = self.mv.as_ref() else { return };
        let Some(e) = timing_for(mv, i, Some((t, dur))) else { return };
        self.project.set_timing(e);
        self.apply_timing();
        self.dirty = true;
    }

    /// remove notify `i` from the open move (or bring it back)
    fn set_removed(&mut self, i: usize, removed: bool) {
        let Some(mv) = self.mv.as_ref() else { return };
        let Some(mut e) = timing_for(mv, i, None) else { return };
        if !removed {
            // restoring keeps any retime; only drop the removal
            if let Some(n) = mv.notifies.get(i) {
                e.new = cur_raw(mv, n);
            }
        }
        e.removed = removed;
        self.project.set_timing(e);
        self.apply_timing();
        self.dirty = true;
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Fighter");
            let ctx = ui.ctx().clone();
            if self.fighters.is_empty() {
                self.fighters = project::fighters(&self.fm);
            }
            let cur = self.fighters.iter().find(|(k, _)| *k == self.pl).map(|(_, n)| n.as_str()).unwrap_or("");
            let label = if cur.is_empty() { self.pl.clone() } else { format!("{cur}  ({})", self.pl) };
            let mut pick = None;
            let r = ui.add_enabled(!self.busy, egui::Button::new(format!("{label}  ⏷")));
            egui::Popup::from_toggle_button_response(&r)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    ui.set_min_width(260.0);
                    let q = ui.add(egui::TextEdit::singleline(&mut self.fighter_q).hint_text("search name or Pl number"));
                    q.request_focus();
                    let ql = self.fighter_q.to_lowercase();
                    let hits: Vec<_> = self.fighters.iter()
                        .filter(|(k, n)| ql.is_empty() || k.to_lowercase().contains(&ql) || n.to_lowercase().contains(&ql))
                        .collect();
                    if q.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        // Enter: the only match, or a typed Pl id that isn't listed
                        if hits.len() == 1 {
                            pick = Some(hits[0].0.clone());
                        } else if ql.starts_with("pl") && ql.len() > 2 && ql[2..].chars().all(|c| c.is_ascii_digit()) {
                            pick = Some(format!("Pl{}", &ql[2..]));
                        }
                    }
                    egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                        for (k, n) in hits {
                            let t = if n.is_empty() { k.clone() } else { format!("{n}  ({k})") };
                            if ui.selectable_label(*k == self.pl, t).clicked() {
                                pick = Some(k.clone());
                            }
                        }
                    });
                });
            if let Some(k) = pick {
                self.pl = k;
                self.fighter_q.clear();
                egui::Popup::close_all(&ctx);
                self.open(&ctx, false);
            }
            if ui.add_enabled(!self.busy, egui::Button::new("Re-import")).on_hover_text("export again from the game").clicked() {
                self.open(&ctx, true);
            }
            ui.separator();
            ui.label("fmcli");
            ui.add(egui::TextEdit::singleline(&mut self.fmcli_path).desired_width(260.0));
            ui.label("Paks");
            ui.add(egui::TextEdit::singleline(&mut self.paks_path).hint_text("game's").desired_width(180.0)).on_hover_text(
                "read this Paks folder instead of the game's: vanilla paks plus a mod's (hardlinked), e.g. D:/AJTools/aj-layer-altafo.                  Fighters and effects then come from the mod. Press Open.",
            );
            ui.separator();
            ui.label("Project");
            ui.add(egui::TextEdit::singleline(&mut self.project_dir).desired_width(220.0));
            if ui.button("Open").on_hover_text("open (or start) the project in this folder").clicked() {
                self.save_project();
                match Project::open_or_new(std::path::Path::new(&self.project_dir)) {
                    Ok(p) => {
                        self.status = format!("project {}: {} changes", p.name, p.change_count());
                        self.project = p;
                        self.apply_timing();
                    }
                    Err(e) => self.status = format!("error: {e:#}"),
                }
            }
            let n = self.project.change_count();
            if ui.add_enabled(!self.busy && n > 0, egui::Button::new(format!("Export pak ({n})"))).clicked() {
                self.export(&ctx);
            }
            ui.separator();
            if self.busy {
                ui.spinner();
            }
            ui.label(&self.status);
        });
    }

    fn move_list(&mut self, ui: &mut egui::Ui) {
        let Some(f) = self.fighter.clone() else {
            ui.label("No fighter open.");
            return;
        };
        let cur = self.mv.as_ref().map(|m| (m.attack, m.anim));
        let mut clicked = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (ai, a) in f.attacks.iter().enumerate() {
                if a.anims.is_empty() {
                    continue;
                }
                egui::CollapsingHeader::new(&a.name).default_open(cur.map(|c| c.0 == ai).unwrap_or(false)).show(ui, |ui| {
                    for (ni, n) in a.anims.iter().enumerate() {
                        let step = n.step.map(|s| format!("  step {s}")).unwrap_or_default();
                        let missing = if f.table.contains_key(&n.key) { "" } else { "  (no montage)" };
                        let r = ui
                            .selectable_label(cur == Some((ai, ni)), format!("{}{step}{missing}", n.key))
                            .on_hover_text(format!("Lua {}", n.func));
                        if r.clicked() {
                            clicked = Some((ai, ni));
                        }
                    }
                });
            }
        });
        if let Some((a, n)) = clicked {
            if !self.busy {
                let ctx = ui.ctx().clone();
                self.pick(&ctx, a, n);
            }
        }
    }

    fn hitboxes(&self) -> (String, Vec<data::Hitbox>) {
        let (Some(f), Some(m)) = (&self.fighter, &self.mv) else { return Default::default() };
        let mut a = f.attacks[m.attack].clone();
        a.attack_param = self.project.apply(&format!("{}/AttackParam.json", a.db_rel), &a.attack_param);
        let ma = &a.anims[m.anim];
        match ma.step {
            Some(s) => a.hitboxes(s, ma.key.to_lowercase().contains("air")),
            None => Default::default(),
        }
    }

    fn properties(&mut self, ui: &mut egui::Ui) {
        let (Some(f), Some(m)) = (self.fighter.clone(), self.mv.as_ref()) else {
            ui.label("Pick a move.");
            self.changes_list(ui);
            return;
        };
        let (attack, anim, t) = (m.attack, m.anim, self.t);
        let a = &f.attacks[attack];
        let mut changed = false;
        let mut timing_set: Option<(usize, f32, f32)> = None;
        let mut remove_set: Option<(usize, bool)> = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            let m = self.mv.as_ref().unwrap();
            ui.heading(&a.anims[anim].key);
            ui.label(format!("montage {}", import::slug(&m.montage.path)));
            ui.label(format!("t {:.3}s  frame {:.1}", t, m.montage.frame(t)));
            for w in &m.warnings {
                ui.colored_label(Color32::YELLOW, w);
            }
            ui.separator();
            if let Some(i) = self.selected {
                if let Some(n) = m.notifies.get(i) {
                    ui.strong(&n.name);
                    let src = if n.clip.is_empty() { "montage".to_string() } else { format!("clip {}", n.clip) };
                    if n.removed {
                        ui.colored_label(Color32::from_rgb(230, 120, 90), "removed by this project");
                    }
                    ui.label(format!(
                        "{src}\n{:.3}s{}  f{:.1}{}",
                        n.t,
                        if n.dur > 0.0 { format!(" +{:.3}s", n.dur) } else { String::new() },
                        m.montage.frame(n.t),
                        if n.dur > 0.0 { format!("-{:.1}", m.montage.frame(n.t + n.dur)) } else { String::new() }
                    ));
                    if n.idx.is_some() && !n.removed {
                        let (mut t0, mut d0) = (n.t, n.dur);
                        let edited = (n.t - n.v_t).abs() > 1e-6 || (n.dur - n.v_dur).abs() > 1e-6;
                        let mut revert = false;
                        let mut ch = false;
                        ui.horizontal(|ui| {
                            let c = if edited { Color32::YELLOW } else { ui.visuals().text_color() };
                            ui.colored_label(c, "start");
                            ch |= ui.add(egui::DragValue::new(&mut t0).speed(1.0 / 600.0).max_decimals(4).suffix(" s")).changed();
                            if n.dur > 0.0 || n.v_dur > 0.0 {
                                ui.colored_label(c, "length");
                                ch |= ui.add(egui::DragValue::new(&mut d0).speed(1.0 / 600.0).max_decimals(4).suffix(" s")).changed();
                            }
                            if edited && ui.small_button("↺").on_hover_text(format!("vanilla {:.4}s +{:.4}s", n.v_t, n.v_dur)).clicked() {
                                revert = true;
                            }
                        });
                        if ch {
                            timing_set = Some((i, t0, d0));
                        }
                        if revert {
                            timing_set = Some((i, n.v_t, n.v_dur));
                        }
                    }
                    if n.idx.is_some() {
                        ui.horizontal(|ui| {
                            if n.removed {
                                if ui.button("Restore").clicked() {
                                    remove_set = Some((i, false));
                                }
                            } else if ui.button("Remove").on_hover_text("drop this notify from this move (Delete key)").clicked() {
                                remove_set = Some((i, true));
                            }
                        });
                        if !n.clip.is_empty() {
                            ui.label(
                                egui::RichText::new("clip notify: edits go into a copy of the clip that only this montage plays").weak().size(11.0),
                            );
                        }
                    }
                    if let Some((kind, path)) = data::effect_of(&n.props) {
                        // a copy of the effect for this move: edits to it change only the moves that play it
                        let (mon, clip) = notify_home(m, n);
                        let id = fxedit::shown(&self.project.fx_copies, &mon, &clip, &path).to_string();
                        if kind == "Niagara" && n.idx.is_some() {
                            if id == path {
                                ui.horizontal_wrapped(|ui| {
                                    if ui.button("Copy for this move").on_hover_text("this move plays its own copy of the effect; edits then change only the copy").clicked() {
                                        // every notify of this move that plays the effect (montage and clip can both)
                                        let mut homes: Vec<(String, String)> = m
                                            .notifies
                                            .iter()
                                            .filter(|o| o.idx.is_some() && data::effect_of(&o.props).is_some_and(|e| e.1 == path))
                                            .map(|o| notify_home(m, o))
                                            .collect();
                                        homes.sort();
                                        homes.dedup();
                                        for (hm, hc) in homes {
                                            if fxedit::shown(&self.project.fx_copies, &hm, &hc, &path) == path {
                                                if let Some(c) = fxedit::new_copy(&self.project.fx_copies, &self.project.name, &path, &hm, &hc) {
                                                    self.project.fx_copies.push(c);
                                                    self.dirty = true;
                                                }
                                            }
                                        }
                                    }
                                    let others = self.project.fx_copies.iter().filter(|c| c.from == path).count();
                                    ui.label(
                                        egui::RichText::new(if others > 0 {
                                            format!("edits here change every move that plays this effect ({others} move(s) of this project play a copy)")
                                        } else {
                                            "edits here change every move that plays this effect".to_string()
                                        })
                                        .weak()
                                        .size(11.0),
                                    );
                                });
                            } else {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(egui::RichText::new("this move plays a copy:").strong());
                                    let edits = self.project.fx.iter().filter(|e| e.system == id).count();
                                    if ui.button("Remove copy").on_hover_text(format!("play the original again and drop the copy's {edits} edit(s)")).clicked() {
                                        self.project.fx_copies.retain(|c| c.path != id);
                                        self.project.fx.retain(|e| e.system != id);
                                        self.dirty = true;
                                    }
                                });
                                ui.label(egui::RichText::new(format!("{id}\n(copy of {path})")).monospace().size(11.0));
                            }
                        }
                        let id = fxedit::shown(&self.project.fx_copies, &mon, &clip, &path).to_string();
                        if Self::effect_panel(&mut self.effects, &self.fm, &self.tx, ui, kind, &path, &id, &mut self.project.fx) {
                            self.dirty = true;
                        }
                    }
                    if !n.props.is_null() {
                        ui.add(egui::Label::new(
                            egui::RichText::new(serde_json::to_string_pretty(&n.props).unwrap_or_default()).monospace().size(11.0),
                        ));
                    }
                    ui.separator();
                }
            }
            // hitboxes of the step (AttackParam), editable
            let ap_file = format!("{}/AttackParam.json", a.db_rel);
            let dp_file = format!("{}/DamageParam.json", a.db_rel);
            let ma = &a.anims[anim];
            let (key, hb) = match ma.step {
                Some(s) => a.hitboxes(s, ma.key.to_lowercase().contains("air")),
                None => Default::default(),
            };
            if key.is_empty() {
                ui.strong("No AttackParam step");
            } else {
                ui.strong(format!("Hitboxes: AttackParam {key}"));
            }
            // the damage row a hitbox uses: one of this attack's DamageParam rows
            let mut ch_ap = f.choices.clone();
            ch_ap.insert("ダメージ設定".into(), a.damage_param.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default());
            let mut rows: Vec<String> = Vec::new();
            for (i, h) in hb.iter().enumerate() {
                let base = vec![Seg::Key(key.clone()), Seg::Key("コリジョン".into()), Seg::Idx(i)];
                let at = |k: &str| [base.clone(), vec![Seg::Key(k.into())]].concat();
                egui::CollapsingHeader::new(format!("#{i} {} {}", h.socket, self.terms.label(&h.shape))).id_salt(("hb", i)).default_open(true).show(ui, |ui| {
                    egui::Grid::new(("hbg", i)).num_columns(3).show(ui, |ui| {
                        let obj = project::get(&a.attack_param, &base).and_then(|v| v.as_object()).cloned().unwrap_or_default();
                        for (k, v) in &obj {
                            if k == "ソケット" {
                                changed |= socket_field(ui, &mut self.project, &self.terms, &f.skel, &ap_file, &a.attack_param, at(k));
                            } else if let Some(o) = v.as_object() {
                                for kk in o.keys() {
                                    let mut p = at(k);
                                    p.push(Seg::Key(kk.clone()));
                                    changed |= edit_field(ui, &mut self.project, &self.terms, &ch_ap, &ap_file, &a.attack_param, p, 0.5);
                                }
                            } else if project::scalar_text(v).is_some() {
                                changed |= edit_field(ui, &mut self.project, &self.terms, &ch_ap, &ap_file, &a.attack_param, at(k), 0.5);
                            }
                        }
                    });
                });
                let row = self.project.edit_for(&ap_file, &at("ダメージ設定")).map(|e| e.new.clone()).unwrap_or_else(|| h.damage_row.clone());
                if !rows.contains(&row) {
                    rows.push(row);
                }
            }
            for row in rows {
                ui.separator();
                let Some(rv) = a.damage_param.get(&row) else {
                    ui.colored_label(Color32::YELLOW, format!("DamageParam row {row} not found"));
                    continue;
                };
                ui.strong(format!("Damage: {}", self.terms.label(&row)));
                for (g, gv) in rv.as_object().into_iter().flatten() {
                    let Some(obj) = gv.as_object() else { continue };
                    egui::CollapsingHeader::new(self.terms.label(g.strip_prefix("Group_").unwrap_or(g))).id_salt(("dg", &row, g)).default_open(g == "Group_Basic").show(ui, |ui| {
                        egui::Grid::new(("dgg", &row, g)).num_columns(3).show(ui, |ui| {
                            for (k, v) in obj {
                                let path = vec![Seg::Key(row.clone()), Seg::Key(g.clone()), Seg::Key(k.clone())];
                                if project::scalar_text(v).is_some() {
                                    changed |= edit_field(ui, &mut self.project, &self.terms, &f.choices, &dp_file, &a.damage_param, path, 0.0);
                                } else {
                                    ui.label(self.terms.label(k));
                                    ui.label(egui::RichText::new(v.to_string()).weak());
                                    ui.end_row();
                                }
                            }
                        });
                    });
                }
            }
            ui.separator();
            ui.collapsing("Lua plan", |ui| {
                for (func, evs) in &a.plan {
                    ui.label(egui::RichText::new(format!("{func}: {evs:?}")).monospace().size(11.0));
                }
            });
            ui.separator();
            self.changes_list(ui);
        });
        if changed {
            self.dirty = true;
        }
        if let Some((i, r)) = remove_set {
            self.set_removed(i, r);
        }
        if let Some((i, t0, d0)) = timing_set {
            self.retime(i, t0, d0);
        }
    }

    fn changes_list(&mut self, ui: &mut egui::Ui) {
        let n = self.project.change_count();
        egui::CollapsingHeader::new(format!("Changes ({n})")).id_salt("changes").default_open(true).show(ui, |ui| {
            let mut revert = None;
            for (i, e) in self.project.edits.iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button("revert").clicked() {
                        revert = Some(i);
                    }
                    let file = e.file.rsplit('/').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("/");
                    let path = project::path_text(&e.path);
                    let t = &self.terms;
                    ui.label(egui::RichText::new(format!("{file}  {}  {} -> {}", t.label(&path), t.label(&e.old), t.label(&e.new))).monospace().size(11.0))
                        .on_hover_text(format!("{path}  {} -> {}", e.old, e.new));
                });
            }
            if let Some(i) = revert {
                self.project.edits.remove(i);
                self.dirty = true;
            }
            let mut revert_t = None;
            for (i, e) in self.project.timing.iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button("revert").clicked() {
                        revert_t = Some(i);
                    }
                    let am = e.montage.rsplit('/').next().unwrap_or(&e.montage);
                    let clip = e.clip.rsplit('/').next().map(|c| format!(" [{c}]")).filter(|_| !e.clip.is_empty()).unwrap_or_default();
                    let what = if e.removed {
                        "removed".to_string()
                    } else {
                        format!("{:.3}+{:.3}s -> {:.3}+{:.3}s", e.old.0, e.old.1, e.new.0, e.new.1)
                    };
                    ui.label(egui::RichText::new(format!("{am}{clip}  {}  {what}", e.name)).monospace().size(11.0));
                });
            }
            if let Some(i) = revert_t {
                self.project.timing.remove(i);
                self.dirty = true;
                self.apply_timing();
            }
            let mut revert_fx = None;
            for (i, e) in self.project.fx.iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button("revert").clicked() {
                        revert_fx = Some(i);
                    }
                    ui.label(egui::RichText::new(format!("{}  {}", import::slug(&e.system), e.describe())).monospace().size(11.0)).on_hover_text(e.line());
                });
            }
            if let Some(i) = revert_fx {
                self.project.fx.remove(i);
                self.dirty = true;
            }
            let mut revert_c = None;
            for (i, c) in self.project.fx_copies.iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button("revert").on_hover_text("play the original again; drops the copy's edits").clicked() {
                        revert_c = Some(i);
                    }
                    let clip = if c.clip.is_empty() { String::new() } else { format!(" [{}]", import::slug(&c.clip)) };
                    ui.label(egui::RichText::new(format!("{}{clip}  plays a copy of {}", import::slug(&c.montage), import::slug(&c.from))).monospace().size(11.0))
                        .on_hover_text(c.line());
                });
            }
            if let Some(i) = revert_c {
                let c = self.project.fx_copies.remove(i);
                self.project.fx.retain(|e| e.system != c.path);
                self.dirty = true;
            }
            if n == 0 {
                ui.label(egui::RichText::new("Edit a hitbox or damage value, or drag a notify on the timeline, to start.").weak());
            }
        });
    }

    fn timeline(&mut self, ui: &mut egui::Ui) {
        let Some(m) = self.mv.as_ref() else {
            ui.label("Timeline");
            return;
        };
        let len = m.montage.length.max(1e-3);
        // the row's buttons change self (GIF recording too): it reads its own copy of the montage
        let mo = m.montage.clone();
        ui.horizontal(|ui| {
            if ui.button(if self.playing { "Pause" } else { "Play" }).clicked() {
                self.playing = !self.playing;
            }
            if ui.button("|<").clicked() {
                self.t = 0.0;
            }
            let step = |t: f32| -> f32 {
                // one game frame at the speed in force
                1.0 / data::FPS * mo.speed_at(t)
            };
            if ui.button("< frame").clicked() {
                self.t = (self.t - step(self.t)).max(0.0);
                self.playing = false;
            }
            if ui.button("frame >").clicked() {
                self.t = (self.t + step(self.t)).min(len);
                self.playing = false;
            }
            ui.add(egui::Slider::new(&mut self.rate, 0.05..=2.0).text("rate"));
            ui.checkbox(&mut self.show_hitboxes, "hitboxes");
            ui.checkbox(&mut self.show_effects, "effects")
                .on_hover_text("draw effect notifies' particles (Niagara CPU emitters, mesh renderers; materials approximate)");
            self.gif_controls(ui);
            ui.checkbox(&mut self.tl_advanced, "Advanced")
                .on_hover_text("show every notify as its own row, including engine bookkeeping (sections, anim end, camera)");
            ui.label(format!(
                "frame {:.1} / {:.0}   {:.3}s{}",
                mo.frame(self.t),
                mo.frame(len) - 1.0,
                self.t,
                if mo.hit_open(self.t) { "   HIT WINDOW" } else { "" }
            ));
        });
        let Some(m) = self.mv.as_ref() else { return };
        // rows: simple mode groups notifies into a few named lanes and hides engine
        // bookkeeping; Advanced shows one row per raw notify name, montage first
        let adv = self.tl_advanced;
        let lane = |n: &data::Notify| -> Option<String> {
            if adv {
                return Some(format!("{}{}", if n.clip.is_empty() { "0" } else { "1" }, n.name));
            }
            simple_lane(&n.name).map(|(o, l)| format!("{o}{l}"))
        };
        let mut rows: Vec<String> = Vec::new();
        for n in &m.notifies {
            if let Some(k) = lane(n) {
                if !rows.contains(&k) {
                    rows.push(k);
                }
            }
        }
        if adv {
            rows.sort_by_key(|r| r.starts_with('1'));
        } else {
            rows.sort();
        }
        let row_h = 16.0;
        let label_w = 190.0;
        let h = (rows.len() as f32 + 1.5) * row_h;
        let mut pending: Option<(usize, f32, f32)> = None;
        let mut drag = self.drag;
        egui::ScrollArea::vertical().show(ui, |ui| {
            let (resp, p) = ui.allocate_painter(egui::vec2(ui.available_width(), h), Sense::click_and_drag());
            let r = resp.rect;
            let x0 = r.left() + label_w;
            let w = (r.width() - label_w - 8.0).max(10.0);
            let tx = |t: f32| x0 + t / len * w;
            p.rect_filled(r, 0.0, Color32::from_gray(24));
            // frame ruler every 10 game frames
            let total = m.montage.frame(len);
            let mut fr = 1.0;
            let mut tt = 0.0f32;
            while tt <= len {
                let f = m.montage.frame(tt);
                if f >= fr {
                    let x = tx(tt);
                    p.line_segment([egui::pos2(x, r.top()), egui::pos2(x, r.bottom())], Stroke::new(1.0_f32, Color32::from_gray(38)));
                    p.text(egui::pos2(x + 2.0, r.top() + 1.0), egui::Align2::LEFT_TOP, format!("{fr:.0}"), egui::FontId::monospace(10.0), Color32::GRAY);
                    fr += 10.0;
                }
                tt += 1.0 / 240.0;
                if fr > total + 1.0 {
                    break;
                }
            }
            for (name, t, _) in &m.montage.sections {
                let x = tx(*t);
                p.line_segment([egui::pos2(x, r.top()), egui::pos2(x, r.bottom())], Stroke::new(1.0_f32, Color32::from_rgb(90, 90, 160)));
                p.text(egui::pos2(x + 2.0, r.bottom() - 2.0), egui::Align2::LEFT_BOTTOM, name, egui::FontId::proportional(10.0), Color32::from_rgb(140, 140, 220));
            }
            let mut hover: Option<(usize, egui::Rect)> = None;
            for (ri, key) in rows.iter().enumerate() {
                let y = r.top() + (ri as f32 + 1.0) * row_h;
                let (name, clip) = (&key[1..], adv && key.starts_with('1'));
                let col = if clip { Color32::from_rgb(120, 200, 140) } else { Color32::from_gray(200) };
                if ri % 2 == 1 {
                    p.rect_filled(egui::Rect::from_min_size(egui::pos2(r.left(), y), egui::vec2(r.width(), row_h)), 0.0, Color32::from_gray(28));
                }
                p.text(egui::pos2(r.left() + 4.0, y + row_h / 2.0), egui::Align2::LEFT_CENTER, name, egui::FontId::proportional(11.0), col);
                for (i, n) in m.notifies.iter().enumerate() {
                    if lane(n).as_ref() != Some(key) {
                        continue;
                    }
                    let c = match n.name.as_str() {
                        s if s.starts_with("ANS_AttackMelee") => Color32::from_rgb(220, 70, 60),
                        s if s.contains("Cancel") => Color32::from_rgb(70, 140, 220),
                        s if s.contains("Speed") => Color32::from_rgb(200, 170, 60),
                        s if s.contains("Combo") => Color32::from_rgb(170, 110, 220),
                        _ if !n.clip.is_empty() => Color32::from_rgb(90, 180, 110),
                        _ => Color32::from_gray(150),
                    };
                    let c = if self.selected == Some(i) { Color32::WHITE } else { c };
                    let edited = !n.removed && ((n.t - n.v_t).abs() > 1e-6 || (n.dur - n.v_dur).abs() > 1e-6);
                    let rect = if n.dur > 0.0 {
                        egui::Rect::from_min_max(egui::pos2(tx(n.t), y + 2.0), egui::pos2(tx(n.t + n.dur).max(tx(n.t) + 2.0), y + row_h - 2.0))
                    } else {
                        egui::Rect::from_center_size(egui::pos2(tx(n.t), y + row_h / 2.0), egui::vec2(5.0, row_h - 4.0))
                    };
                    if n.removed {
                        // removed: dim outline with a strike through, still clickable to restore
                        p.rect_stroke(rect, 2.0, Stroke::new(1.0_f32, c.gamma_multiply(0.6)), egui::StrokeKind::Inside);
                        p.line_segment([rect.left_bottom(), rect.right_top()], Stroke::new(1.0_f32, Color32::from_rgb(230, 120, 90)));
                    } else {
                        p.rect_filled(rect, 2.0, c);
                    }
                    if edited {
                        // vanilla outline under the edited bar
                        let vr = if n.v_dur > 0.0 {
                            egui::Rect::from_min_max(egui::pos2(tx(n.v_t), y + 1.0), egui::pos2(tx(n.v_t + n.v_dur).max(tx(n.v_t) + 2.0), y + row_h - 1.0))
                        } else {
                            egui::Rect::from_center_size(egui::pos2(tx(n.v_t), y + row_h / 2.0), egui::vec2(5.0, row_h - 2.0))
                        };
                        p.rect_stroke(vr, 2.0, Stroke::new(1.0_f32, Color32::from_gray(120)), egui::StrokeKind::Inside);
                        p.rect_stroke(rect, 2.0, Stroke::new(1.5_f32, Color32::YELLOW), egui::StrokeKind::Outside);
                    }
                    if let Some(pp) = resp.hover_pos() {
                        if rect.expand(2.0).contains(pp) {
                            hover = Some((i, rect));
                        }
                    }
                }
            }
            let x = tx(self.t);
            p.line_segment([egui::pos2(x, r.top()), egui::pos2(x, r.bottom())], Stroke::new(2.0_f32, Color32::from_rgb(255, 200, 40)));
            // which part of a montage notify the pointer is on: edges resize, the body moves
            let grab = hover.and_then(|(i, rect)| {
                let n = &m.notifies[i];
                n.idx?;
                if n.removed {
                    return None;
                }
                let pp = resp.hover_pos()?;
                Some(if n.dur > 0.0 && (pp.x - rect.right()).abs() < 4.0 {
                    Grab::End
                } else if n.dur > 0.0 && (pp.x - rect.left()).abs() < 4.0 {
                    Grab::Start
                } else {
                    Grab::Body
                })
            });
            if drag.is_none() {
                match grab {
                    Some(Grab::Start | Grab::End) => ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal),
                    Some(Grab::Body) => ui.ctx().set_cursor_icon(egui::CursorIcon::Grab),
                    None => {}
                }
            }
            if let Some((i, _)) = hover {
                let n = &m.notifies[i];
                let tip = if n.removed {
                    "\nremoved by this project: select it and press Restore"
                } else {
                    "\ndrag to move, drag an edge to resize (Alt: no frame snap), Delete removes it"
                };
                resp.clone().on_hover_text(format!(
                    "{}  f{:.1}{}\n{}{tip}",
                    n.name,
                    m.montage.frame(n.t),
                    if n.dur > 0.0 { format!("-{:.1}", m.montage.frame(n.t + n.dur)) } else { String::new() },
                    data::short_props(&n.props)
                ));
                if resp.clicked() {
                    self.selected = Some(i);
                }
            }
            let ptime = |pp: egui::Pos2| ((pp.x - x0) / w * len).clamp(0.0, len);
            if resp.drag_started() {
                if let (Some((i, _)), Some(g), Some(pp)) = (hover, grab, resp.interact_pointer_pos()) {
                    let n = &m.notifies[i];
                    drag = Some((i, g, ptime(pp) - n.t));
                    self.selected = Some(i);
                }
            }
            if let (Some((i, g, off)), true) = (drag, resp.dragged()) {
                if let (Some(pp), Some(n)) = (resp.interact_pointer_pos(), m.notifies.get(i)) {
                    let snap = |t: f32| if ui.input(|inp| inp.modifiers.alt) { t } else { m.montage.snap(t) };
                    let tp = ptime(pp);
                    let end = n.t + n.dur;
                    pending = Some(match g {
                        Grab::Body => (i, snap(tp - off).clamp(0.0, (len - n.dur).max(0.0)), n.dur),
                        Grab::End => (i, n.t, snap(tp) - n.t),
                        Grab::Start => {
                            let s = snap(tp).min(end - 1.0 / 240.0);
                            (i, s, end - s)
                        }
                    });
                }
            }
            if resp.drag_stopped() {
                drag = None;
            }
            if (resp.dragged() && drag.is_none()) || (resp.clicked() && hover.is_none()) {
                if let Some(pp) = resp.interact_pointer_pos() {
                    if pp.x >= x0 {
                        self.t = ((pp.x - x0) / w * len).clamp(0.0, len);
                        self.playing = false;
                    }
                }
            }
        });
        self.drag = drag;
        if let Some((i, t0, d0)) = pending {
            let same = self.mv.as_ref().and_then(|m| m.notifies.get(i)).map(|n| (n.t - t0).abs() < 1e-7 && (n.dur - d0).abs() < 1e-7);
            if same == Some(false) {
                self.retime(i, t0, d0);
            }
        }
        let del = ui.input(|i| i.key_pressed(egui::Key::Delete)) && !ui.ctx().egui_wants_keyboard_input();
        if let (true, Some(i)) = (del, self.selected) {
            if self.mv.as_ref().and_then(|m| m.notifies.get(i)).is_some_and(|n| !n.removed) {
                self.set_removed(i, true);
            }
        }
    }

    fn viewport(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame) {
        let Some(rs) = frame.wgpu_render_state() else {
            ui.label("wgpu is not available");
            return;
        };
        let hitboxes = self.hitboxes().1;
        let vp = self.viewport.get_or_insert_with(|| render::Viewport::new(&rs.device));
        let Some(f) = self.fighter.clone() else {
            ui.centered_and_justified(|ui| ui.label("Open a fighter"));
            return;
        };
        if self.mesh_for != f.pl {
            skel::skin(&f.model, &f.skel, &f.skel.bind_global, &mut self.skinned);
            vp.set_mesh(&rs.device, &self.skinned, &f.model.indices);
            let parts: Vec<_> = f.model.sections.iter().enumerate()
                .filter(|(i, _)| f.visible.get(*i).copied().unwrap_or(true))
                .map(|(i, s)| (s.first_index, s.tris * 3, f.textures.get(i).and_then(|t| t.as_ref())))
                .collect();
            if parts.iter().any(|p| p.2.is_some()) {
                vp.set_textures(&rs.device, &rs.queue, &f.model.uvs, &parts);
            }
            self.mesh_for = f.pl.clone();
        }
        if let Some(g) = &self.gif {
            self.t = g.t;
            self.playing = false;
        }
        // pose
        let mut pose = f.skel.bind_global.clone();
        let mut spheres = Vec::new();
        let mut fx_draws = Vec::new();
        if let Some(m) = &self.mv {
            pose = pose_at(&f, m, self.t);
            if self.show_effects {
                fx_draws = Self::effect_draws(&mut self.effects, &mut self.fx_runs, &mut self.fx_edited, &self.project.fx, &self.project.fx_copies, &self.fm, &self.tx, ui.ctx(), &f, m, self.t, vp, rs);
            }
            if self.show_hitboxes {
                let open = m.montage.hit_open(self.t);
                for h in hitboxes {
                    if let Some(x) = f.skel.locate(&pose, &h.socket) {
                        let c = if open { Vec4::new(1.0, 0.15, 0.1, 0.55) } else { Vec4::new(1.0, 0.6, 0.2, 0.12) };
                        spheres.push(render::sphere_instance(x.transform_point3(h.offset), h.radius, c));
                    }
                }
            }
        }
        skel::skin(&f.model, &f.skel, &pose, &mut self.skinned);
        vp.update_mesh(&rs.queue, &self.skinned);
        let size = ui.available_size();
        let ppp = ui.ctx().pixels_per_point();
        let px = [(size.x * ppp) as u32, (size.y * ppp) as u32];
        let vpm = self.cam.view_proj(size.x / size.y.max(1.0));
        let id = vp.render(rs, px, vpm, &spheres, &fx_draws, self.t);
        // GIF: keep this frame once the effects it shows have loaded, then step one GIF frame of game time
        if self.gif.is_some() {
            ui.ctx().request_repaint();
            let loading = self.show_effects && self.effects.values().any(|e| matches!(e, FxEntry::Loading));
            if !loading {
                if let (Some((w, h, px)), Some(m)) = (vp.read_pixels(rs), self.mv.as_ref()) {
                    let g = self.gif.as_mut().unwrap();
                    let (w, h, px) = gifout::scale(w, h, &px, self.gif_width);
                    // a resized viewport mid-recording: keep the first size's frames only
                    if g.frames.first().is_none_or(|f0| f0.w == w && f0.h == h) {
                        g.frames.push(gifout::Frame { w, h, rgba: px, delay: 0 });
                    }
                    // game time: the montage's speed in force (slow motion), as Play shows it
                    g.t += m.montage.speed_at(g.t) / self.gif_fps;
                    if g.t > g.end + 1e-4 || g.frames.len() >= 3000 {
                        let mut g = self.gif.take().unwrap();
                        self.t = g.t0;
                        self.playing = g.playing;
                        let d = gifout::delays(g.frames.len(), self.gif_fps);
                        for (f, d) in g.frames.iter_mut().zip(d) {
                            f.delay = d;
                        }
                        self.gif_status = format!("encoding {} frames", g.frames.len());
                        let (tx, ctx) = (self.tx.clone(), ui.ctx().clone());
                        std::thread::spawn(move || {
                            let r = gifout::write(&g.path, &mut g.frames).map(|_| g.path.clone()).map_err(|e| format!("{e:#}"));
                            let _ = tx.send(Msg::Gif(r));
                            ctx.request_repaint();
                        });
                    }
                }
            }
        }
        let resp = ui.add(egui::Image::new(egui::load::SizedTexture::new(id, size)).sense(Sense::click_and_drag()));
        if resp.dragged_by(egui::PointerButton::Primary) {
            let d = resp.drag_delta();
            self.cam.yaw -= d.x * 0.01;
            self.cam.pitch = (self.cam.pitch + d.y * 0.01).clamp(-1.5, 1.5);
        }
        if resp.dragged_by(egui::PointerButton::Secondary) || resp.dragged_by(egui::PointerButton::Middle) {
            let d = resp.drag_delta();
            self.cam.target.z += d.y * self.cam.dist * 0.002;
        }
        if resp.hovered() {
            let s = ui.input(|i| i.smooth_scroll_delta.y);
            self.cam.dist = (self.cam.dist * (1.0 - s * 0.002)).clamp(30.0, 5000.0);
        }
    }
}

impl App {
    /// start recording the open move as a GIF from montage time `from` to its end, from the viewport camera
    fn record_gif(&mut self, from: f32) {
        let (Some(f), Some(m)) = (self.fighter.as_ref(), self.mv.as_ref()) else { return };
        let atk = f.attacks.get(m.attack).map(|a| a.name.clone()).unwrap_or_default();
        let path = match self.autoshot.as_ref().filter(|a| a.3.ends_with(".gif")) {
            Some(a) => PathBuf::from(&a.3),
            None => {
                let base = format!("{}_{atk}_{}", f.pl, m.anim);
                let dir = self.project.dir.join("gifs");
                let mut p = dir.join(format!("{base}.gif"));
                let mut n = 2;
                while p.exists() {
                    p = dir.join(format!("{base}_{n}.gif"));
                    n += 1;
                }
                p
            }
        };
        self.gif = Some(GifRec { t: from, end: m.montage.length, frames: Vec::new(), path, t0: self.t, playing: self.playing });
        self.gif_status = "recording".into();
    }

    fn gif_controls(&mut self, ui: &mut egui::Ui) {
        if let Some(g) = &self.gif {
            let len = g.end.max(1e-3);
            ui.label(egui::RichText::new(format!("recording GIF {:.0}%", (g.t / len * 100.0).min(100.0))).color(Color32::from_rgb(240, 120, 90)));
            if ui.button("Cancel").clicked() {
                let g = self.gif.take().unwrap();
                self.t = g.t0;
                self.playing = g.playing;
                self.gif_status = "GIF cancelled".into();
            }
            return;
        }
        ui.menu_button("GIF", |ui| {
            ui.label("Record the move from the viewport camera, at game speed (slow motion included).");
            ui.horizontal(|ui| {
                ui.label("width");
                ui.add(egui::DragValue::new(&mut self.gif_width).range(0..=1920).speed(8.0).suffix(" px"))
                    .on_hover_text("0 = the viewport's size; smaller is a smaller file");
                ui.label("fps");
                for f in [20.0, 30.0, 50.0] {
                    ui.selectable_value(&mut self.gif_fps, f, format!("{f}"));
                }
            });
            ui.label(egui::RichText::new("hitboxes and effects follow their checkboxes; the camera is the viewport's").weak().size(11.0));
            if ui.button("Record whole move").clicked() {
                self.record_gif(0.0);
                ui.close();
            }
            if ui.button("Record from the playhead").clicked() {
                self.record_gif(self.t);
                ui.close();
            }
            if let Some(p) = self.gif_last.clone() {
                ui.separator();
                ui.label(egui::RichText::new(p.display().to_string()).monospace().size(11.0));
                if ui.button("Show in folder").clicked() {
                    let _ = std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).spawn();
                    ui.close();
                }
            }
        });
        if !self.gif_status.is_empty() {
            ui.label(egui::RichText::new(&self.gif_status).weak().size(11.0));
        }
    }

    fn autoshot_step(&mut self, ui: &mut egui::Ui) {
        let Some((atk, ni, t, out, n)) = self.autoshot.clone() else { return };
        let ctx = ui.ctx().clone();
        ctx.request_repaint();
        for e in ui.input(|i| i.raw.events.clone()) {
            if let egui::Event::Screenshot { image, .. } = e {
                let [w, h] = image.size;
                let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                let _ = std::fs::write(&out, png::encode(w as u32, h as u32, &rgba));
                std::process::exit(0);
            }
        }
        if self.busy {
            return;
        }
        if self.fighter.is_none() {
            if n == 0 {
                self.open(&ctx, false);
                self.autoshot.as_mut().unwrap().4 = 1;
            }
            return;
        }
        if self.mv.is_none() {
            if n == 1 {
                let f = self.fighter.clone().unwrap();
                if let Some(ai) = f.attacks.iter().position(|a| a.name == atk) {
                    self.pick(&ctx, ai, ni);
                }
                self.autoshot.as_mut().unwrap().4 = 2;
            }
            return;
        }
        self.t = t;
        // MS_AUTOSHOT_CAM=yaw,pitch,dist,target z
        if let Some(c) = std::env::var("MS_AUTOSHOT_CAM").ok() {
            let v: Vec<f32> = c.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if v.len() == 4 {
                self.cam.yaw = v[0];
                self.cam.pitch = v[1];
                self.cam.dist = v[2];
                self.cam.target.z = v[3];
            }
        }
        // MS_AUTOSHOT_NOTIFY=<n>: also select the move's notify n (as the timeline lists them), e.g. to show its effect
        if let Some(v) = std::env::var("MS_AUTOSHOT_NOTIFY").ok() {
            // a number, or text in the notify's name or properties (e.g. the effect's name)
            self.selected = v.parse().ok().or_else(|| {
                self.mv.as_ref()?.notifies.iter().position(|n| n.name.contains(&v) || n.props.to_string().contains(&v))
            });
        }
        if self.effects.values().any(|e| matches!(e, FxEntry::Loading)) {
            return;
        }
        let a = self.autoshot.as_mut().unwrap();
        a.4 += 1;
        if a.4 == 8 {
            if out.ends_with(".gif") {
                self.record_gif(t);
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
        }
    }
}

impl App {
    /// the effect notifies playing at montage time t, simulated from their start and drawn as mesh instances
    #[allow(clippy::too_many_arguments)]
    fn effect_draws(
        effects: &mut BTreeMap<String, FxEntry>,
        runs: &mut HashMap<String, fx::FxRun>,
        edited: &mut HashMap<String, (u64, Arc<niagara::System>, Arc<fx::FxAssets>)>,
        fx_edits: &[fxedit::FxEdit],
        fx_copies: &[fxedit::FxCopy],
        fm: &Fmcli,
        tx: &Sender<Msg>,
        ctx: &egui::Context,
        f: &Fighter,
        m: &Move,
        t: f32,
        vp: &mut render::Viewport,
        rs: &egui_wgpu::RenderState,
    ) -> Vec<render::FxDraw> {
        let mut out = Vec::new();
        let mut insts = Vec::new();
        for (i, n) in m.notifies.iter().enumerate() {
            if n.removed || t < n.t {
                continue;
            }
            let Some(("Niagara", path)) = data::effect_of(&n.props) else { continue };
            let (sys, assets) = match effects.get(&path) {
                None => {
                    Self::load_effect(effects, fm, tx, ctx, &path);
                    continue;
                }
                Some(FxEntry::Ready(s, a)) => (s.clone(), a.clone()),
                _ => continue,
            };
            // the project's edits to what this move plays (the system, or the project's copy of it for this move):
            // an edited copy, rebuilt when they change
            let (mon, clip) = notify_home(m, n);
            let id = fxedit::shown(fx_copies, &mon, &clip, &path).to_string();
            let mine: Vec<&fxedit::FxEdit> = fx_edits.iter().filter(|e| e.system == id).collect();
            let h = if mine.is_empty() { 0 } else { fxedit::hash(&mine) };
            let (sys, assets) = if h == 0 {
                (sys, assets)
            } else {
                match edited.get(&id).filter(|x| x.0 == h) {
                    Some(x) => (x.1.clone(), x.2.clone()),
                    None => {
                        let (s2, notes) = fxedit::apply(&sys, &mine);
                        let mut a2 = (*assets).clone();
                        a2.notes.extend(notes);
                        for (mp, m) in a2.materials.iter_mut() {
                            let over: Vec<(String, Vec<f32>)> = mine
                                .iter()
                                .filter_map(|e| match &e.target {
                                    fxedit::Target::Mi { mi, param } if mi == mp => Some((param.clone(), e.value.clone())),
                                    _ => None,
                                })
                                .collect();
                            if let (Ok(fm), false) = (m.as_ref(), over.is_empty()) {
                                *m = Ok(Arc::new(fm.with_params(&over)));
                            }
                        }
                        let x = (h, Arc::new(s2), Arc::new(a2));
                        edited.insert(id.clone(), x.clone());
                        (x.1, x.2)
                    }
                }
            };
            let key = format!("{}|{}|{}|{i}|{}|{}|{h:x}", f.pl, m.attack, m.anim, n.t, n.props);
            let run = runs.entry(key).or_insert_with(|| fx::FxRun::new(sys, fx::Attach::of(&n.props)));
            let k = ((t - n.t) * fx::FPS).floor() as usize;
            let attach = run.attach.clone();
            run.advance(k, &|s| {
                let pose = pose_at(f, m, n.t + s);
                let socket = f.skel.locate(&pose, &attach.socket).unwrap_or(Mat4::IDENTITY);
                attach.component(socket)
            });
            let from = insts.len();
            run.draw(k, &assets, &mut insts);
            // upload what this frame needs
            for d in &insts[from..] {
                if !vp.has_fx_mesh(&d.mesh) {
                    if let Some(Some(me)) = assets.meshes.get(&d.mesh) {
                        vp.add_fx_mesh(&rs.device, &d.mesh, &me.verts, &me.uvs, &me.indices);
                    }
                }
            }
            for d in insts.drain(from..) {
                let Some(Some(me)) = assets.meshes.get(&d.mesh) else { continue };
                let (first, count) = me.sections.get(d.section).map(|s| (s.0, s.1)).unwrap_or((0, me.indices.len() as u32));
                let tex = assets.material_tex.get(&d.material).cloned().flatten().unwrap_or_default();
                if !tex.is_empty() && !vp.has_fx_tex(&tex) {
                    if let Some(img) = assets.textures.get(&tex) {
                        vp.add_fx_tex(&rs.device, &rs.queue, &tex, img);
                    }
                }
                let mut mat = String::new();
                // MS_FX_STANDIN=1: draw every material with the stand-in (to compare)
                let standin = std::env::var_os("MS_FX_STANDIN").is_some();
                if let (Some(Ok(fm)), false) = (assets.materials.get(&d.material), standin) {
                    let own: Vec<&&fxedit::FxEdit> = mine.iter().filter(|e| matches!(&e.target, fxedit::Target::Mi { mi, .. } if *mi == d.material)).collect();
                    let mkey = if own.is_empty() { d.material.clone() } else { format!("{}#{:x}", d.material, fxedit::hash(&own.into_iter().copied().collect::<Vec<_>>())) };
                    if !vp.has_fx_mat(&mkey) {
                        vp.add_fx_mat(&rs.device, &rs.queue, &mkey, fm);
                    }
                    if matches!(vp.fx_mat_status(&mkey), Some(Ok(()))) {
                        mat = mkey;
                    }
                }
                out.push(render::FxDraw {
                    mesh: d.mesh,
                    first,
                    count,
                    mat,
                    tex,
                    dyn_mask: d.dyn_mask,
                    inst: render::FxInstance { model: d.model.to_cols_array_2d(), color: d.color, dyn0: d.dyn0 },
                });
            }
        }
        // keep the effect's draw order but group equal batches of one emitter together
        out
    }

    fn load_effect(effects: &mut BTreeMap<String, FxEntry>, fm: &Fmcli, tx: &Sender<Msg>, ctx: &egui::Context, path: &str) {
        effects.insert(path.to_string(), FxEntry::Loading);
        let (fm, tx, ctx, path) = (fm.clone(), tx.clone(), ctx.clone(), path.to_string());
        std::thread::spawn(move || {
            let r = import::effect_json(&fm, &path)
                .and_then(|j| niagara::load_system(&j, &path))
                .and_then(|s| {
                    // decode every script now, so a bad one shows up in the panel
                    niagara_sim::Sim::new(Arc::new(s.clone()), 1)?;
                    let assets = fx::load_assets(&fm, &s);
                    Ok((Arc::new(s), Arc::new(assets)))
                })
                .map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Effect(path, r));
            ctx.request_repaint();
        });
    }

    /// what an effect notify plays: emitters (CPU/GPU), renderers, materials, the data interfaces its scripts call
    /// the notify's effect; true when an edit changed
    #[allow(clippy::too_many_arguments)]
    fn effect_panel(
        effects: &mut BTreeMap<String, FxEntry>,
        fm: &Fmcli,
        tx: &Sender<Msg>,
        ui: &mut egui::Ui,
        kind: &str,
        path: &str,
        // what the edits are recorded against: `path`, or this move's copy of it
        id: &str,
        fx_edits: &mut Vec<fxedit::FxEdit>,
    ) -> bool {
        let mut changed = false;
        ui.separator();
        ui.strong(format!("Effect ({kind})"));
        ui.label(egui::RichText::new(path).monospace().size(11.0));
        if kind != "Niagara" {
            ui.colored_label(Color32::YELLOW, "Cascade systems are listed in a later phase");
            return false;
        }
        match effects.get(path) {
            None => {
                let ctx = ui.ctx().clone();
                Self::load_effect(effects, fm, tx, &ctx, path);
            }
            Some(FxEntry::Loading) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("loading effect");
                });
            }
            Some(FxEntry::Failed(e)) => {
                ui.colored_label(Color32::from_rgb(230, 120, 90), e);
                if ui.button("Retry").clicked() {
                    effects.remove(path);
                }
            }
            Some(FxEntry::Ready(sys, assets)) => {
                let assets = assets.clone();
                ui.label(
                    egui::RichText::new(format!(
                        "viewport: {} meshes, {} of {} materials with their own shader{}",
                        assets.meshes.values().filter(|m| m.is_some()).count(),
                        assets.materials.values().filter(|m| m.is_ok()).count(),
                        assets.materials.len(),
                        if assets.skipped.is_empty() { String::new() } else { format!("; {} distortion materials not drawn", assets.skipped.len()) }
                    ))
                    .weak()
                    .size(11.0),
                );
                for n in &assets.notes {
                    ui.colored_label(Color32::YELLOW, egui::RichText::new(n).size(11.0));
                }
                for m in assets.materials.values().flatten() {
                    ui.label(egui::RichText::new(crate::fxmat::summary(m)).weak().size(11.0)).on_hover_text(m.notes.join("
"));
                }
                let sys = sys.clone();
                let cpu = sys.emitters.iter().filter(|e| e.cpu).count();
                ui.label(format!("{} emitters: {cpu} CPU (game bytecode), {} GPU (approximated)", sys.emitters.len(), sys.emitters.len() - cpu));
                let mine = fx_edits.iter().filter(|e| e.system == id).count();
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("edits show in the viewport and save with the project").weak().size(11.0));
                    if mine > 0 && ui.button(format!("Revert {mine} edits")).clicked() {
                        fx_edits.retain(|e| e.system != id);
                        changed = true;
                    }
                });
                for (i, e) in sys.emitters.iter().enumerate() {
                    let tag = if e.cpu { "CPU" } else { "GPU" };
                    let title = format!("{} [{tag}{}]{}", e.name, if e.local_space { ", local" } else { ", world" }, if e.enabled { "" } else { " (disabled)" });
                    egui::CollapsingHeader::new(title).id_salt(("fx", path, i)).default_open(std::env::var_os("MS_FX_OPEN").is_some_and(|v| v.to_string_lossy() == e.name)).show(ui, |ui| {
                        let mut mats: Vec<String> = Vec::new();
                        for (ri, r) in e.renderers.iter().enumerate() {
                            ui.label(format!("{} renderer{}", r.kind, if r.enabled { "" } else { " (off)" }));
                            for (mi, me) in r.meshes.iter().enumerate() {
                                let t = fxedit::Target::Mesh { emitter: e.name.clone(), renderer: ri, entry: mi };
                                let base = me.scale.to_vec();
                                let mut v = fxedit::get(fx_edits, id, &t).map(|x| x.to_vec()).unwrap_or_else(|| base.clone());
                                ui.horizontal(|ui| {
                                    let was = v.iter().any(|x| *x != 0.0);
                                    let mut show = was;
                                    ui.checkbox(&mut show, "").on_hover_text("show this mesh (hidden is scale 0, which the game reads as not drawn)");
                                    ui.label(egui::RichText::new(import::slug(&me.mesh)).size(11.0));
                                    let mut ch = false;
                                    if show != was {
                                        v = if !show { vec![0.0; 3] } else if base.iter().any(|x| *x != 0.0) { base.clone() } else { vec![1.0; 3] };
                                        ch = true;
                                    }
                                    ui.label(egui::RichText::new("scale").weak().size(11.0));
                                    for x in v.iter_mut() {
                                        ch |= ui.add(egui::DragValue::new(x).speed(0.01).max_decimals(3)).changed();
                                    }
                                    if ch {
                                        fxedit::set(fx_edits, fxedit::FxEdit { system: id.to_string(), target: t.clone(), value: v.clone() }, &base);
                                        changed = true;
                                    }
                                });
                                if let Some(Some(mesh)) = assets.meshes.get(&me.mesh) {
                                    for sct in 0..mesh.sections.len().max(1) {
                                        let m = fx::section_material(r, mesh, sct);
                                        if !m.is_empty() && !mats.contains(&m) {
                                            mats.push(m);
                                        }
                                    }
                                }
                            }
                        }
                        for mp in &mats {
                            match assets.materials.get(mp) {
                                Some(Ok(mat)) => {
                                    egui::CollapsingHeader::new(format!("material {}", import::slug(mp))).id_salt(("fxm", path, i, mp.as_str())).show(ui, |ui| {
                                        for (name, base) in &mat.params {
                                            let t = fxedit::Target::Mi { mi: mp.clone(), param: name.clone() };
                                            let mut v = fxedit::get(fx_edits, id, &t).map(|x| x.to_vec()).unwrap_or_else(|| base.clone());
                                            ui.horizontal(|ui| {
                                                let edited = v != *base;
                                                ui.label(egui::RichText::new(name).size(11.0).color(if edited { Color32::from_rgb(240, 200, 90) } else { ui.visuals().text_color() }));
                                                let mut ch = false;
                                                if v.len() == 4 {
                                                    ch |= color_field(ui, ("mi", id, mp.as_str(), name.as_str()), &mut v[..3], true);
                                                    ui.add(egui::DragValue::new(&mut v[3]).speed(0.01).max_decimals(3).prefix("a ")).changed().then(|| ch = true);
                                                    ui.collapsing("rgb", |ui| {
                                                        for x in v[..3].iter_mut() {
                                                            ch |= ui.add(egui::DragValue::new(x).speed(0.01).max_decimals(3)).changed();
                                                        }
                                                    });
                                                } else {
                                                    for x in v.iter_mut() {
                                                        ch |= ui.add(egui::DragValue::new(x).speed(0.01).max_decimals(3)).changed();
                                                    }
                                                }
                                                if ch {
                                                    fxedit::set(fx_edits, fxedit::FxEdit { system: id.to_string(), target: t.clone(), value: v.clone() }, base);
                                                    changed = true;
                                                }
                                            });
                                        }
                                    });
                                }
                                _ => {
                                    ui.label(egui::RichText::new(format!("material {} (stand-in: not editable here)", import::slug(mp))).weak().size(11.0));
                                }
                            }
                        }
                        // colour curves the emitter's scripts call: their LUT is the colour the game reads
                        let mut curves: Vec<usize> = Vec::new();
                        for s in [&e.spawn, &e.update].into_iter().flatten() {
                            for f in &s.ext {
                                if let Some(d) = f.di {
                                    if !curves.contains(&d) && sys.dis.get(&d).is_some_and(|x| x.class() == "NiagaraDataInterfaceColorCurve") {
                                        curves.push(d);
                                    }
                                }
                            }
                        }
                        // spawn and update scripts each hold a copy of the same curve: one row per distinct curve, edited together
                        let mut groups: Vec<(Vec<String>, Vec<f32>)> = Vec::new();
                        for d in curves {
                            let Some(niagara::Di::Curve { lut, .. }) = sys.dis.get(&d) else { continue };
                            let name = fxedit::export_name(&sys, d);
                            match groups.iter_mut().find(|g| g.1 == *lut) {
                                Some(g) => g.0.push(name),
                                None => groups.push((vec![name], lut.clone())),
                            }
                        }
                        for (names, lut) in groups {
                            let t = fxedit::Target::Color { curve: names[0].clone() };
                            let base = fxedit::COLOR_IDENTITY.to_vec();
                            let mut v = fxedit::get(fx_edits, id, &t).map(|x| x.to_vec()).unwrap_or_else(|| base.clone());
                            let short = names[0].rsplit('.').next().unwrap_or("");
                            ui.label(egui::RichText::new(format!("colour curve {short}{}", if names.len() > 1 { format!(" ({} copies)", names.len()) } else { String::new() })).size(11.0))
                                .on_hover_text(names.join("
"));
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width().min(260.0), 12.0), egui::Sense::hover());
                            let n = lut.len() / 4;
                            for k in 0..n {
                                let c = fxedit::recolor([lut[k * 4], lut[k * 4 + 1], lut[k * 4 + 2]], &v);
                                let x0 = rect.left() + rect.width() * k as f32 / n as f32;
                                let x1 = rect.left() + rect.width() * (k + 1) as f32 / n as f32;
                                let r = egui::Rect::from_min_max(egui::pos2(x0, rect.top()), egui::pos2(x1 + 0.5, rect.bottom()));
                                // HDR: show the hue at full brightness when over 1
                                let m = c[0].max(c[1]).max(c[2]).max(1.0);
                                ui.painter().rect_filled(r, 0.0, Color32::from(egui::Rgba::from_rgb(c[0].max(0.0) / m, c[1].max(0.0) / m, c[2].max(0.0) / m)));
                            }
                            let mut ch = false;
                            // "make it this colour": the picked hue and saturation become the curve's main colour
                            let main = fxedit::curve_main(&lut);
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new("colour").size(11.0)).on_hover_text("the curve's main colour: pick one (or type a hex) and the whole gradient moves to that hue, saturation and brightness (black = off); glow over 1 is val x and tint");
                                // brightness: the swatch shows "val x" up to 1; a darker pick lowers it, the game's glow over 1
                                // stays unless the pick's brightness changes
                                let shown_v = v[2].clamp(0.0, 1.0);
                                let mut cur = fxedit::hsv(main.0 + v[0], (main.1 * v[1]).clamp(0.0, 1.0), shown_v);
                                if color_field(ui, ("curve", id, names[0].as_str()), &mut cur, false) {
                                    let m = fxedit::match_color(main, cur, [v[0], v[1], v[2]]);
                                    v[0] = m[0];
                                    v[1] = m[1];
                                    if (m[2] - shown_v).abs() > 0.002 {
                                        v[2] = m[2];
                                    }
                                    ch = true;
                                }
                                if v[..3] != fxedit::COLOR_IDENTITY[..3] && ui.small_button("↺").on_hover_text("back to the game's colours").clicked() {
                                    v[..3].copy_from_slice(&fxedit::COLOR_IDENTITY[..3]);
                                    ch = true;
                                }
                            });
                            ui.horizontal(|ui| {
                                ch |= ui.add(egui::DragValue::new(&mut v[0]).range(-180.0..=180.0).speed(1.0).prefix("hue ")).changed();
                                ch |= ui.add(egui::DragValue::new(&mut v[1]).range(0.0..=4.0).speed(0.01).prefix("sat x")).changed();
                                ch |= ui.add(egui::DragValue::new(&mut v[2]).range(0.0..=20.0).speed(0.01).prefix("val x")).changed();
                            });
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new("tint").size(11.0)).on_hover_text("multiplies the curve's colour (white = unchanged)");
                                ch |= color_field(ui, ("tint", id, names[0].as_str()), &mut v[3..6], true);
                            });
                            if ch {
                                for nm in &names {
                                    fxedit::set(fx_edits, fxedit::FxEdit { system: id.to_string(), target: fxedit::Target::Color { curve: nm.clone() }, value: v.clone() }, &base);
                                }
                                changed = true;
                            }
                        }
                        // script constants: the literal floats the game's bytecode reads (colours, speeds, sizes baked in)
                        for s in [&e.spawn, &e.update].into_iter().flatten() {
                            let lits: Vec<(usize, f32)> = (0..s.literals.len() / 4).filter_map(|k| fxedit::literal(s, k).map(|x| (k, x))).filter(|(_, x)| fxedit::plausible(*x)).collect();
                            if lits.is_empty() {
                                continue;
                            }
                            let uses = fxedit::literal_uses(s);
                            let script_id = fxedit::script_id(&sys, s);
                            // named by what each value feeds (fxedit::literal_uses); shared 0/1s and internals last
                            let mut rows: Vec<(usize, f32, String, String, String)> = lits
                                .iter()
                                .map(|(k, x)| {
                                    let (n, also) = fxedit::literal_label_parts(uses.get(k));
                                    let op = uses.get(k).map(|u| u.op.clone()).unwrap_or_default();
                                    (*k, *x, n, also, op)
                                })
                                .collect();
                            let minor = |n: &str| n.starts_with("shared constant") || n == "internal" || n == "not read" || n == "spawn/kill test";
                            rows.sort_by(|a, b| (minor(&a.2), a.2.as_str(), a.0).cmp(&(minor(&b.2), b.2.as_str(), b.0)));
                            let title = if s.usage.contains("Spawn") { "Spawn settings (set once per particle)" } else { "Per-frame settings (every frame)" };
                            let named = rows.iter().filter(|r| !minor(&r.2)).count();
                            egui::CollapsingHeader::new(format!("{title}: {named}")).id_salt(("fxl", path, i, s.name.as_str())).show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new("values the compiled script uses, named by the particle property each one sets (hover for details)")
                                        .weak()
                                        .size(11.0),
                                );
                                let mut row = |ui: &mut egui::Ui, (idx, base, name, also, op): &(usize, f32, String, String, String)| {
                                    let t = fxedit::Target::Literal { script: script_id.clone(), index: *idx };
                                    let cur = fxedit::get(fx_edits, id, &t).and_then(|x| x.first().copied());
                                    let mut v = cur.unwrap_or(*base);
                                    let hover = format!(
                                        "constant #{idx} of {script_id}
game value {base}
first read by: {op}{}",
                                        if also.is_empty() { String::new() } else { format!("
also changes: {also}") }
                                    );
                                    ui.label(if cur.is_some() { egui::RichText::new(name).strong() } else { egui::RichText::new(name) }).on_hover_text(&hover);
                                    if ui.add(egui::DragValue::new(&mut v).speed((base.abs() * 0.01).max(0.001)).max_decimals(4)).on_hover_text(&hover).changed() {
                                        fxedit::set(fx_edits, fxedit::FxEdit { system: id.to_string(), target: t.clone(), value: vec![v] }, &[*base]);
                                        changed = true;
                                    }
                                    if cur.is_some() {
                                        if ui.small_button("↺").on_hover_text(format!("back to the game's {base}")).clicked() {
                                            fxedit::set(fx_edits, fxedit::FxEdit { system: id.to_string(), target: t, value: vec![*base] }, &[*base]);
                                            changed = true;
                                        }
                                    } else {
                                        ui.label("");
                                    }
                                    ui.label(egui::RichText::new(if also.is_empty() { String::new() } else { format!("also {also}") }).weak().size(10.5));
                                    ui.end_row();
                                };
                                egui::Grid::new(("fxlg", path, i, s.name.as_str())).num_columns(4).show(ui, |ui| {
                                    for r in rows.iter().filter(|r| !minor(&r.2)) {
                                        row(ui, r);
                                    }
                                });
                                let rest: Vec<_> = rows.iter().filter(|r| minor(&r.2)).collect();
                                if !rest.is_empty() {
                                    egui::CollapsingHeader::new(format!("other ({}): shared 0/1 values and internals; changing one changes many things", rest.len()))
                                        .id_salt(("fxlo", path, i, s.name.as_str()))
                                        .show(ui, |ui| {
                                            egui::Grid::new(("fxlgo", path, i, s.name.as_str())).num_columns(4).show(ui, |ui| {
                                                for r in rest {
                                                    row(ui, r);
                                                }
                                            });
                                        });
                                }
                            });
                        }
                    });
                }
            }
        }
        changed
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.poll();
        if self.dirty && !ui.input(|i| i.pointer.any_down()) {
            self.save_project();
        }
        self.autoshot_step(ui);
        if self.playing {
            if let Some(m) = &self.mv {
                let dt = ui.input(|i| i.stable_dt).min(0.1);
                self.t += dt * self.rate * m.montage.speed_at(self.t);
                if self.t >= m.montage.length {
                    self.t = 0.0;
                }
            }
            ui.ctx().request_repaint();
        }
        egui::Panel::top("top").show_inside(ui, |ui| self.top_bar(ui));
        egui::Panel::left("moves").resizable(true).default_size(230.0).min_size(200.0).show_inside(ui, |ui| self.move_list(ui));
        egui::Panel::right("props").resizable(true).default_size(400.0).min_size(340.0).show_inside(ui, |ui| self.properties(ui));
        egui::Panel::bottom("timeline").resizable(true).default_size(260.0).min_size(220.0).show_inside(ui, |ui| self.timeline(ui));
        egui::CentralPanel::default().show_inside(ui, |ui| self.viewport(ui, frame));
        if !self.export_status.is_empty() {
            let mut open = true;
            egui::Window::new("Export").open(&mut open).default_width(560.0).show(ui.ctx(), |ui| {
                egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                    ui.label(egui::RichText::new(&self.export_status).monospace().size(11.0));
                });
            });
            if !open {
                self.export_status.clear();
            }
        }
    }
}

/// `moveset-studio --check Pl02 [Attack]`: load without a window and print what joined up
fn check(pl: &str, attack: Option<&str>) -> anyhow::Result<()> {
    let fm = Fmcli::from_env();
    let log = |s: String| eprintln!("{s}");
    let f = load_fighter(&fm, pl, false, &log)?;
    println!("{}: {} attacks, {} verts, {} tris, {} bones", f.pl, f.attacks.len(), f.model.positions.len(), f.model.indices.len() / 3, f.model.bones.len());
    // bind convention: a bone's global position should sit among the vertices weighted to it
    for b in ["R_hand", "L_ankle", "head"] {
        let Some(&i) = f.skel.index.get(&b.to_lowercase()) else { continue };
        let (mut c, mut n) = (glam::Vec3::ZERO, 0.0f32);
        for (v, w) in f.model.positions.iter().zip(&f.model.weights) {
            for &(bi, wt) in w {
                if bi as usize == i && wt > 0.5 {
                    c += *v;
                    n += 1.0;
                }
            }
        }
        let g = f.skel.bind_global[i].w_axis.truncate();
        println!("  {b}: bind global {g:.1}, weighted verts centroid {:.1} ({n} verts)", c / n.max(1.0));
    }
    for a in f.attacks.iter().filter(|a| attack.map(|x| x == a.name).unwrap_or(true)).take(if attack.is_some() { 1 } else { 3 }) {
        println!("{}: {}", a.name, a.anims.iter().map(|m| format!("{}{}", m.key, m.step.map(|s| format!("[{s}]")).unwrap_or_default())).collect::<Vec<_>>().join(" "));
        if attack.is_none() {
            continue;
        }
        for ai in 0..a.anims.len().min(2) {
            let ai_attack = f.attacks.iter().position(|x| x.name == a.name).unwrap();
            let m = load_move(&fm, &f, ai_attack, ai, &log)?;
            println!("  {} len {:.3}s frames {:.0}, {} notifies, clips {}", a.anims[ai].key, m.montage.length, m.montage.frame(m.montage.length) - 1.0, m.notifies.len(),
                m.clips.iter().map(|c| format!("{}{}", c.seg.clip_name(), if c.anim.is_some() { "" } else { "(no anim)" })).collect::<Vec<_>>().join(","));
            for n in m.notifies.iter().filter(|n| n.name.contains("AttackMelee") || n.name.contains("Effect")) {
                println!("    f{:5.1}{} {} {}", m.montage.frame(n.t), if n.dur > 0.0 { format!("-{:5.1}", m.montage.frame(n.t + n.dur)) } else { String::new() }, n.name, data::short_props(&n.props));
            }
            if let Some(c) = m.clips.first() {
                if let Some((an, map)) = &c.anim {
                    let pose = f.skel.pose(Some((an, map)), 0.0);
                    let mapped = map.iter().filter(|x| x.is_some()).count();
                    let dev: f32 = pose.iter().zip(&f.skel.bind_global).map(|(p, b)| (p.w_axis - b.w_axis).length()).fold(0.0, f32::max);
                    println!("    clip {}: {} frames @ {:.2} fps, {mapped}/{} bones keyed, max frame-0 bone offset from bind {dev:.1} cm", c.seg.clip_name(), an.frames, an.fps, map.len());
                    let (key, hb) = a.hitboxes(a.anims[ai].step.unwrap_or(0), false);
                    for h in hb {
                        if let Some(x) = f.skel.locate(&pose, &h.socket) {
                            println!("    hitbox {key} {} r{} at frame-0 {:.1}", h.socket, h.radius, x.transform_point3(h.offset));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    if let Some(code) = cli::run(&args) {
        std::process::exit(code);
    }
    let opts = eframe::NativeOptions {
        viewport: {
            let v = egui::ViewportBuilder::default().with_inner_size([1500.0, 950.0]).with_title("Moveset Studio").with_app_id("moveset-studio");
            // MS_AUTOSHOT_OFFSCREEN=1: test runs open their window off the desktop
            if std::env::var_os("MS_AUTOSHOT_OFFSCREEN").is_some() { v.with_position([-6000.0, -6000.0]).with_taskbar(false) } else { v }
        },
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native("Moveset Studio", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

/// Simple-timeline lane for a notify name: (sort order, English label), or None to hide it
/// outside Advanced (sections, anim end, camera presets and other engine bookkeeping).
pub fn simple_lane(name: &str) -> Option<(u8, &'static str)> {
    let n = name;
    Some(if n.starts_with("ANS_AttackMelee") || n.starts_with("ANS_Attack") && !n.contains("Cancel") {
        (0, "Hit window")
    } else if n.contains("Cancel") {
        (1, "Cancel window")
    } else if n.contains("NextEasyCombo") || n.contains("Combo") {
        (2, "Combo link")
    } else if n.contains("AnimSpeed") {
        (3, "Speed change")
    } else if n.contains("PlayEffect") || n.contains("Niagara") {
        (4, "Effects")
    } else if n.starts_with("Se") || n.starts_with("Vo") || n.contains("Sound") {
        (5, "Sounds")
    } else if n.contains("ChangeFace") {
        (6, "Face")
    } else {
        return None;
    })
}

/// the project's timing edits on a loaded move: retimes and removals, montage and clip notifies
fn apply_timing(p: &project::Project, m: &mut Move) {
    let segs = m.montage.segments.clone();
    let path = m.montage.path.clone();
    for list in [&mut m.notifies, &mut m.montage.notifies] {
        for n in list.iter_mut() {
            n.t = n.v_t;
            n.dur = n.v_dur;
            n.removed = false;
            let Some(idx) = n.idx else { continue };
            let seg = n.seg.and_then(|s| segs.get(s));
            let clip = seg.map(|s| s.clip_path.as_str()).unwrap_or("");
            let Some(e) = p.timing.iter().find(|e| e.is(&path, clip, idx) && e.name == n.name) else { continue };
            n.removed = e.removed;
            if e.removed {
                continue;
            }
            match seg {
                Some(s) => {
                    n.t = s.montage_time(e.new.0);
                    n.dur = e.new.1 / s.rate.abs().max(1e-6);
                }
                None => {
                    n.t = e.new.0;
                    n.dur = e.new.1;
                }
            }
        }
    }
    m.montage.refresh_speeds();
}

/// a notify's current timing as its asset stores it (clip seconds for clip notifies)
fn cur_raw(m: &Move, n: &data::Notify) -> (f32, f32) {
    match n.seg.and_then(|s| m.montage.segments.get(s)) {
        Some(s) => (s.clip_time(n.t), n.dur * s.rate.abs()),
        None => (n.t, n.dur),
    }
}

/// the project entry for notify `i` of a move: at montage time `to` (t, dur), or its current timing
fn timing_for(m: &Move, i: usize, to: Option<(f32, f32)>) -> Option<project::Timing> {
    let n = m.notifies.get(i)?;
    let idx = n.idx?;
    let seg = n.seg.and_then(|s| m.montage.segments.get(s));
    let (lo, hi) = match seg {
        Some(s) => (s.start_pos, s.start_pos + s.len()),
        None => (0.0, m.montage.length),
    };
    let mut new = match to {
        Some((t, dur)) => {
            let t = t.clamp(lo, hi);
            let dur = if n.v_dur > 0.0 || n.dur > 0.0 { dur.clamp(1.0 / 240.0, (hi - t).max(1.0 / 240.0)) } else { 0.0 };
            let mut moved = n.clone();
            moved.t = t;
            moved.dur = dur;
            cur_raw(m, &moved)
        }
        None => cur_raw(m, n),
    };
    // keep vanilla values exact when an edit lands on them
    for v in [&mut new.0, &mut new.1] {
        for o in [n.v_raw.0, n.v_raw.1] {
            if (*v - o).abs() < 1e-5 {
                *v = o;
            }
        }
    }
    Some(project::Timing {
        montage: m.montage.path.clone(),
        clip: seg.map(|s| s.clip_path.clone()).unwrap_or_default(),
        idx,
        name: n.name.clone(),
        old: n.v_raw,
        new,
        removed: n.removed,
    })
}

/// where a notify lives: (montage path, clip path or "" for a montage notify)
fn notify_home(m: &Move, n: &data::Notify) -> (String, String) {
    let clip = if n.clip.is_empty() { String::new() } else { n.seg.and_then(|s| m.montage.segments.get(s)).map(|s| s.clip_path.clone()).unwrap_or_default() };
    (m.montage.path.clone(), clip)
}

/// the fighter's global bone transforms at montage time t of a move
fn pose_at(f: &Fighter, m: &Move, t: f32) -> Vec<Mat4> {
    let ci = m
        .clips
        .iter()
        .position(|c| t >= c.seg.start_pos && t < c.seg.start_pos + c.seg.len())
        .or(if m.clips.is_empty() { None } else { Some(m.clips.len() - 1) });
    if let Some(c) = ci.map(|ci| &m.clips[ci]) {
        if let Some((a, map)) = &c.anim {
            let ct = c.seg.clip_time(t.min(c.seg.start_pos + c.seg.len()));
            return f.skel.pose(Some((a, map)), ct * a.fps);
        }
    }
    f.skel.bind_global.clone()
}

/// a colour in the effect panel: a swatch (click: colour picker), its hex (sRGB, editable: Enter or click away to
/// apply) and, with `hdr`, a glow factor for values over 1 (the game's effect colours often are). `rgb` is linear, as
/// the game stores it.
fn color_field(ui: &mut egui::Ui, salt: impl std::hash::Hash, rgb: &mut [f32], hdr: bool) -> bool {
    let mut ch = false;
    let m = rgb[..3].iter().cloned().fold(0.0f32, f32::max);
    let mut k = if m > 1.0 { m } else { 1.0 };
    let mut n = [rgb[0].max(0.0) / k, rgb[1].max(0.0) / k, rgb[2].max(0.0) / k];
    if ui.color_edit_button_rgb(&mut n).on_hover_text("pick a colour").changed() {
        ch = true;
    }
    let c = Color32::from(egui::Rgba::from_rgb(n[0], n[1], n[2]));
    let cur = format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b());
    let id = ui.make_persistent_id(("hex", salt));
    let mut text = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| cur.clone());
    let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(62.0).font(egui::TextStyle::Monospace)).on_hover_text("hex colour, e.g. #A040FF (Enter to apply)");
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    } else {
        if r.lost_focus() {
            let h = text.trim().trim_start_matches('#');
            let h = if h.len() == 3 { h.chars().flat_map(|c| [c, c]).collect::<String>() } else { h.to_string() };
            if h.len() == 6 {
                if let Ok(x) = u32::from_str_radix(&h, 16) {
                    let l = egui::Rgba::from(Color32::from_rgb((x >> 16) as u8, (x >> 8) as u8, x as u8));
                    n = [l.r(), l.g(), l.b()];
                    ch = true;
                }
            }
        }
        ui.data_mut(|d| d.remove::<String>(id));
    }
    if hdr {
        ch |= ui.add(egui::DragValue::new(&mut k).range(0.0..=100.0).speed(0.02).max_decimals(2).prefix("glow x")).on_hover_text("brightness over 1: how strongly it glows in game").changed();
    }
    if ch {
        for i in 0..3 {
            rgb[i] = n[i] * k;
        }
    }
    ch
}
