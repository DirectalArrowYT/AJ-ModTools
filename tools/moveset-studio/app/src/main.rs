//! Moveset Studio, phase 1: read-only viewer. Open a fighter, pick a move, scrub its timeline,
//! see the model animate with hit windows and hitboxes. See ../DESIGN.md.

mod clonereg;
mod bonecheck;
mod camedit;
mod camview;
mod cli;
mod data;
mod png;
mod project;
mod import;
mod dxbc;
mod fx;
mod cascade;
mod fxedit;
mod fxexport;
mod gifout;
mod gitsync;
mod fxmat;
mod matshader;
mod wgsl;
mod niagara;
mod niagara_sim;
mod vvm;
mod render;
mod tonemap;
mod animrow;
mod animseq;
mod clipui;
mod aura;
mod bloom;
mod modpaks;
mod roster;
mod skel;
mod zen;
mod ueformat;
mod sim;
mod dummy;
mod simcheck;
mod simview;
mod play;
mod combo;
mod comboui;
mod notifyui;
mod steps;
mod steptable;
mod luaedit;
mod stepcopy;
mod sound;
mod settings;
mod setup;
mod update;
mod embedded;
mod net;
mod movecopy;
mod install;
mod pskpsa;

use data::{Attack, Montage, Notify, Segment};
use egui::{Color32, Sense, Stroke};
use glam::{Mat4, Vec3, Vec4};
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
    /// command-list rows (TargetCombo, Unique1..) -> in-game move name + input
    moves: BTreeMap<String, roster::CmdMove>,
    /// montage name -> what its cancel windows go into
    cancels: BTreeMap<String, Vec<roster::CancelTo>>,
    /// montage names with a hit window (a multi-part step opens on the part that hits)
    hit_montages: std::collections::BTreeSet<String>,
    /// mod paks whose DB/Lua for this fighter are shown (lowest priority first); empty: vanilla
    mods: Vec<String>,
    /// with mods: every mod IoStore container (highest priority first), for montages and clips a mod replaces or adds
    containers: Arc<Vec<modpaks::Container>>,
    /// Lua script roots for the training-stage sim, highest priority first
    script_roots: Vec<PathBuf>,
    /// a Deluxe clone's base fighter (its scripts fill in the clone's missing ones)
    clone_base: Option<String>,
    /// the project's new montages (montages.txt `new`): path -> (the montage it copies, the clip it plays instead or
    /// "", length in s if given); the anim table above already points the project's rows (`row`) at them
    new_montages: BTreeMap<String, (String, String, Option<f64>)>,
    /// the project's new clips (montages.txt `clip`), by package, their file made absolute: previewed from that file
    studio_clips: BTreeMap<String, animseq::ClipOp>,
}

/// the top bar's Pull / Push (a project folder that is a git repo with a remote)
#[derive(Default)]
struct GitUi {
    /// (project folder, saves) the state was last asked for
    key: (PathBuf, u64),
    state: Option<Result<gitsync::State, String>>,
    checking: bool,
    /// "Pull" or "Push" while one runs: nothing else takes input
    running: Option<&'static str>,
}

/// one undo step: the project's edits plus the files it writes straight to disk (montages.txt, its Lua copies)
#[derive(Clone)]
struct Snap {
    p: Project,
    files: BTreeMap<PathBuf, String>,
}

impl Snap {
    fn take(p: &Project) -> Snap {
        let mut files = BTreeMap::new();
        if !p.dir.as_os_str().is_empty() {
            for f in p.lua_files(None).into_iter().chain([p.dir.join("montages.txt")]) {
                if let Ok(t) = std::fs::read_to_string(&f) {
                    files.insert(f, t);
                }
            }
        }
        Snap { p: p.clone(), files }
    }

    fn same(&self, o: &Snap) -> bool {
        let a = (&self.p.edits, &self.p.timing, &self.p.notifies, &self.p.adds, self.p.vanilla);
        let b = (&o.p.edits, &o.p.timing, &o.p.notifies, &o.p.adds, o.p.vanilla);
        a == b && self.p.aura == o.p.aura && self.p.cam == o.p.cam && self.p.fx == o.p.fx && self.p.fx_copies == o.p.fx_copies && self.files == o.files
    }

    /// put `p` back to this snapshot (`now`: its current one); true when files on disk changed (reload the fighter)
    fn restore(&self, p: &mut Project, now: &Snap) -> bool {
        let (dir, name) = (p.dir.clone(), p.name.clone());
        *p = self.p.clone();
        p.dir = dir;
        p.name = name;
        let mut changed = false;
        for (f, t) in &self.files {
            if now.files.get(f) != Some(t) {
                if let Some(d) = f.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                let _ = std::fs::write(f, t);
                changed = true;
            }
        }
        for f in now.files.keys().filter(|f| !self.files.contains_key(*f)) {
            let _ = std::fs::remove_file(f);
            changed = true;
        }
        changed
    }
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

pub struct Clip {
    pub seg: Segment,
    pub anim: Option<(ueformat::Anim, Vec<Option<usize>>)>,
}

struct Clipped<'a> {
    clips: &'a [Clip],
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
    Effect(String, Result<FxEntry, String>),
    Fighter(anyhow::Result<Fighter>),
    Move(anyhow::Result<Move>),
    Export(anyhow::Result<(PathBuf, String)>),
    Roster(Vec<(String, String)>),
    /// the project repo's state (folder, state or why not), and a Pull / Push that finished
    GitState(PathBuf, Result<gitsync::State, String>),
    GitDone(PathBuf, &'static str, Result<gitsync::Outcome, String>),
    /// fighters some installed mod changes
    Modded(std::collections::BTreeSet<String>),
    /// a training-stage run finished: (attack index, run)
    /// plus the frame data of the same run against the other dummy stance (stand <-> guard)
    Sim(anyhow::Result<(usize, sim::Run, Option<sim::FrameData>)>),
    /// a GIF export finished: its file, or why not
    Gif(Result<PathBuf, String>),
    /// a frame of the Play tab's live run
    Live(Box<play::Snap>),
    /// a Combo tab run finished: (its run number, the merged run and results)
    Combo(u64, Box<combo::Merged>),
    /// a Combo tab window sweep finished: (run number, row, connecting ranges, every try)
    ComboWindow(u64, usize, Vec<(u32, u32)>, Vec<combo::Try>),
    /// a fighter loaded as the source of a move copy
    Source(String, anyhow::Result<Fighter>),
    /// the installed-exports check (installed.tsv rows whose files are gone, stale bases): its lines
    InstallCheck(Vec<String>),
    /// the Quick panel's frame data: (its key, on hit and on block, or why not)
    QuickFd(String, Result<(sim::FrameData, Option<sim::FrameData>), String>),
    /// a step of the open move loaded for the Quick panel's step table: (its cache key, step, the move)
    StepMove((usize, usize, usize, usize), usize, Box<Result<Move, String>>),
    /// effect edits the files Studio reads can't resolve: (the check's key, result)
    StaleFx(String, Result<fxexport::Unresolved, String>),
    /// a face montage's clips read for the head preview: (its /Game path, the clips or why not)
    Face(String, Result<Vec<Clip>, String>),
    /// the montages the game and the installed mods have, for the anim-row control: (the mount it was read for, list)
    Known(String, animrow::Known),
    /// a Rising aura template table read for the Aura panel: (the template, its fields or why not)
    Aura(String, Result<Vec<(String, Vec<f32>)>, String>),
}

/// an effect system the Effects panel has loaded (or is loading)
enum FxEntry {
    Loading,
    Ready(Arc<niagara::System>, Arc<fx::FxAssets>),
    /// a Cascade system (cascade.rs)
    Cascade(Arc<cascade::System>, Arc<cascade::Assets>),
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
    modded: std::collections::BTreeSet<String>,
    /// a move with no readable anims, shown as its DB rows only
    db_view: Option<usize>,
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
    /// whose model the viewport's dummy mesh holds (the fighter id), and its skinned vertices
    victim_mesh_for: Option<String>,
    victim_skinned: Vec<[f32; 6]>,
    /// hitbox spheres (the fighter's and projectiles') in every tab and in GIFs; saved in <cache>/view.txt
    show_hitboxes: bool,
    /// the viewport's "game look"; saved in <cache>/view.txt
    game_look: bool,
    /// the Settings window, and its file values while open (settings.rs; the env's win)
    settings_open: bool,
    settings_vals: Vec<(String, String)>,
    /// the Settings window's page: 0 General, 1 Setup (setup.rs), 2 Updates (update.rs)
    settings_page: u8,
    setup: setup::SetupUi,
    updates: update::UpdateUi,
    /// the default-off update check at start has been started (or is off)
    update_start_done: bool,
    /// the installed-exports check: run at start and from Settings; None until it reports
    install_check: Option<Vec<String>>,
    install_check_started: bool,
    /// Montage tab: the camera follows the root bone (as Training follows the run); saved in <cache>/view.txt
    cam_follow: bool,
    /// the Quick panel's Changes list is open (closed by default); saved in <cache>/view.txt
    show_changes: bool,
    /// the Combo tab's Results panel is open; saved in <cache>/view.txt
    show_results: bool,
    /// the move the move list last opened and scrolled to; a new open move (from anywhere) is revealed once
    list_shown: Option<(usize, usize)>,
    /// follow off: the move the fixed camera was last put on the start spot of
    cam_anchor: Option<(usize, usize)>,
    view_saved: ViewPrefs,
    show_effects: bool,
    /// play sound notifies' cues as the playhead passes them
    play_sounds: bool,
    /// effect notifies' simulation runs, keyed by fighter, move, notify and its timing/props
    fx_runs: HashMap<String, fx::FxRun>,
    /// the same for Cascade systems
    casc_runs: HashMap<String, cascade::Run>,
    /// system path -> (edits hash, edited system, its assets with edited materials)
    fx_edited: HashMap<String, (u64, Arc<niagara::System>, Arc<fx::FxAssets>)>,
    project: Project,
    project_dir: String,
    dirty: bool,
    /// a projectile clone asked for in the right panel: (attack, projectile, new name)
    want_clone: Option<(String, String, String)>,
    /// an add or remove asked for in the right panel (Add::Row/Item/Key/Drop)
    want_add: Option<project::Add>,
    /// MS_AUTOSHOT_DO adds still to feed through want_add
    autoshot_do: Option<Vec<project::Add>>,
    /// what still names a removed row/file (adds.txt line -> warnings), shown under it in Changes
    drop_warn: HashMap<String, Vec<String>>,
    /// the project's adds changed: reload the fighter
    reload: bool,
    terms: Terms,
    export_status: String,
    /// timeline drag: (notify index in mv.notifies, what is dragged, grab offset in s)
    drag: Option<(usize, Grab, f32)>,
    /// timeline shows every raw notify row instead of the simple lanes
    tl_advanced: bool,
    /// timeline lanes folded onto one row (their notifies overlapping), by lane key
    tl_folded: std::collections::HashSet<String>,
    /// per effect path: whether a tint has colours to change (colour curves / modules / colour literals)
    tint_reach: HashMap<String, bool>,
    /// timeline zoom (1 = the whole move) and the first second shown
    tl_zoom: f32,
    tl_off: f32,
    /// Full: raw anim ids, every DB value, engine notifies. Off: the plain-language view
    full: bool,
    /// the Quick panel's step table: the open move's other steps
    step_tab: steptable::StepCache,
    /// MS_AUTOSHOT="Attack:anim index:seconds:out.png": open, pick, screenshot, quit (for tests); out.gif records the
    /// move as a GIF instead (from `seconds`)
    autoshot: Option<(String, usize, f32, String, u32)>,
    /// training stage (DESIGN.md 9d): the timeline plays the move's Lua run frame by frame
    sim_on: bool,
    sim: Option<(usize, sim::Run)>,
    /// counts runs: a new run's effects simulate from scratch
    sim_gen: u64,
    /// position in sim.frames (fraction = between frames while playing)
    sim_f: f32,
    /// loop points on the Training stage run (simview.rs)
    sim_loop: simview::SimLoop,
    sim_opts: sim::Opts,
    sim_dirty: bool,
    sim_busy: bool,
    /// frame data of the open run with the dummy's other stance (on block when it stands, on hit when it guards)
    sim_alt: Option<sim::FrameData>,
    /// Play tab: the training stage played live from the pad / keyboard
    play_on: bool,
    play: Option<play::Session>,
    /// Combo tab (comboui.rs): a scripted string through the Play session, shown like Training stage
    /// (sim_on stays true, play_on false)
    combo_on: bool,
    combo: comboui::ComboState,
    play_sync: f64,
    /// also draw a marker (socket + name) at each playing effect, beside its particles
    show_fx_markers: bool,
    /// the viewport handle being dragged on the selected effect: its axis (0 X, 1 Y, 2 Z) and whether it rotates
    fx_handle: Option<(usize, bool)>,
    /// the effect / sound / animation picker, while open
    picker: Option<notifyui::Picker>,
    /// a move to open again after the fighter reloads: (attack name, anim index)
    repick: Option<(String, usize)>,
    /// a report to show in its own window: (title, text)
    notice: Option<(String, String)>,
    /// the "copy a move into this slot" window, while open
    copy_ui: Option<CopyUi>,
    /// Full > Edit Lua...: the move's Lua in a code window (kept when closed: unsaved text comes back)
    lua_edit: Option<luaedit::LuaEdit>,
    /// the Changes list shows every change, not just the open move's
    changes_all: bool,
    /// Export: the characters picked (each its own pak pair), or one pak for the whole project
    export_chars: std::collections::BTreeSet<String>,
    export_one_pak: bool,
    /// the project's characters with changes, by (project dir, change count)
    chars_memo: (String, BTreeMap<String, usize>),
    /// effect edits on packages Studio can't find (a removed mod): the last check's key and result
    stale_fx: (String, Option<fxexport::Unresolved>),
    /// face montages read for the head preview (None while reading)
    face: HashMap<String, Option<Result<Arc<Vec<Clip>>, String>>>,
    /// Changes panel: point an anim-table key at a montage Studio didn't make (animrow.rs)
    animrow: AnimRowUi,
    /// the Aura panel's template table: (the template and layer it was read for, fields or why not; None while reading)
    aura_tpl: (String, Option<Result<Vec<(String, Vec<f32>)>, String>>),
    /// the Quick panel's frame data (a training-stage run in the background): its key (fighter, move, project
    /// save count) and result, and the key of the run in flight
    quick_fd: Option<(String, Result<(sim::FrameData, Option<sim::FrameData>), String>)>,
    quick_fd_want: String,
    saves: u64,
    /// the Trim menu's typed window (untrimmed seconds) while it is open
    trim_edit: Option<(f32, f32)>,
    /// split_trim_issues, as of save number .0
    split_issues: (u64, Vec<String>),
    git: GitUi,
    /// undo / redo over project edits: snapshots taken when an edit is saved (`undo_base` is the saved state)
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    undo_base: Option<Snap>,
    /// a GIF being recorded (see record_gif)
    gif: Option<GifRec>,
    gif_fps: f32,
    /// GIF width in pixels (0 = the viewport's)
    gif_width: u32,
    gif_status: String,
    /// the last GIF written
    gif_last: Option<PathBuf>,
}

/// copying a move into slot `dst` of the open fighter: the source fighter (loaded in the background) and move
struct CopyUi {
    dst: usize,
    src_pl: String,
    src: Option<Arc<Fighter>>,
    error: String,
    src_attack: Option<usize>,
    /// "copy a step": the kind (Ground / Air) of step to add; None copies a whole move into the slot
    step: Option<&'static str>,
    /// step mode: the picked move's steps of that kind (attack, [(function, part index for its title)]) and the pick
    steps: Option<(usize, Vec<(String, Option<usize>)>)>,
    src_step: Option<String>,
}

/// a GIF recording: the viewport renders the move frame by frame at `t`, and each frame is read back
struct GifRec {
    /// Training stage recording: t / end / t0 are sim frames (60 a second) instead of montage seconds
    sim: bool,
    t: f32,
    end: f32,
    frames: Vec<gifout::Frame>,
    path: PathBuf,
    /// the playback state to put back
    t0: f32,
    playing: bool,
}

/// a first run (no settings file yet, not a test shot) with something Studio needs missing: Settings opens on Setup
fn first_run_setup() -> bool {
    !settings::path().exists() && std::env::var_os("MS_AUTOSHOT").is_none() && setup::SetupUi::missing()
}

/// view settings that outlive a session (one per machine, in the cache folder)
#[derive(Clone, Copy, PartialEq, Debug)]
struct ViewPrefs {
    hitboxes: bool,
    follow: bool,
    changes: bool,
    /// the Combo tab's Results panel is open (open by default)
    results: bool,
    /// the viewport's "game look" (HDR, bloom, grade); MS_NO_FINISH sets the default to off
    look: bool,
}

impl ViewPrefs {
    fn path(cache: &std::path::Path) -> PathBuf {
        cache.join("view.txt")
    }
    fn parse(text: &str) -> Self {
        let mut v = ViewPrefs { hitboxes: true, follow: false, changes: false, results: true, look: std::env::var_os("MS_NO_FINISH").is_none() };
        for l in text.lines() {
            match l.split_whitespace().collect::<Vec<_>>()[..] {
                ["hitboxes", x] => v.hitboxes = x != "0",
                ["follow", x] => v.follow = x != "0",
                ["changes", x] => v.changes = x != "0",
                ["results", x] => v.results = x != "0",
                ["look", x] => v.look = x != "0",
                _ => {}
            }
        }
        v
    }
    fn load(cache: &std::path::Path) -> Self {
        Self::parse(&std::fs::read_to_string(Self::path(cache)).unwrap_or_default())
    }
    fn save(&self, cache: &std::path::Path) {
        let _ = std::fs::create_dir_all(cache);
        let _ = std::fs::write(Self::path(cache), format!("hitboxes {}\nfollow {}\nchanges {}\nresults {}\nlook {}\n", self.hitboxes as u8, self.follow as u8, self.changes as u8, self.results as u8, self.look as u8));
    }
}

fn default_project_dir() -> PathBuf {
    settings::var("MS_PROJECT")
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
    edit_field_l(ui, None, proj, terms, ch, file, vanilla, path, speed)
}

/// `label`: a plain name and what it does, shown instead of the DB key (Quick view)
#[allow(clippy::too_many_arguments)]
fn edit_field_l(
    ui: &mut egui::Ui,
    label: Option<(&str, &str)>,
    proj: &mut Project,
    terms: &Terms,
    ch: &Choices,
    file: &str,
    vanilla: &serde_json::Value,
    path: Vec<Seg>,
    speed: f64,
) -> bool {
    let key = match path.last() {
        Some(Seg::Key(k)) => k.clone(),
        Some(Seg::Idx(i)) => format!("[{i}]"),
        None => String::new(),
    };
    let Some(van) = project::get(vanilla, &path).and_then(project::scalar_text) else { return false };
    let edited = proj.edit_for(file, &path).map(|e| e.new.clone());
    let cur = edited.clone().unwrap_or_else(|| van.clone());
    match label {
        Some((l, tip)) => {
            let r = if edited.is_some() { ui.colored_label(Color32::from_rgb(255, 200, 60), l) } else { ui.label(l) };
            let mut t = format!("{tip}\n\n{}", project::path_text(&path));
            if edited.is_some() {
                t.push_str(&format!("\nvanilla: {}", terms.label(&van)));
            }
            r.on_hover_text(t);
        }
        None => field_label(ui, terms, &key, edited.is_some(), &van),
    }
    let mut new = None;
    let opts = ch.get(&key).filter(|o| o.len() > 1 || project::has_jp(&van));
    // enum-like fields (DamageType, DamageKind entries, ...): every value the cached DBs use, plus free typing
    let ekey = path.iter().rev().find_map(|s| if let Seg::Key(k) = s { Some(k.clone()) } else { None }).unwrap_or_default();
    let known = if opts.is_none() && van.parse::<f64>().is_err() && !matches!(van.to_ascii_lowercase().as_str(), "true" | "false") {
        db_cache().and_then(|c| project::db_choices(&c).get(&ekey))
    } else {
        None
    };
    match (cur.parse::<f64>(), van.parse::<f64>()) {
        _ if known.is_some() => {
            let known = known.unwrap();
            let mut sel = cur.clone();
            if let Some(h) = project::enum_hint(&ekey, &cur) {
                sel = format!("{cur}  ·  {h}");
            }
            let id = ("en", file, project::path_text(&path));
            let r = egui::ComboBox::from_id_salt(id).width(170.0).selected_text(sel).height(400.0).show_ui(ui, |ui| {
                let tid = egui::Id::new(("entype", file, project::path_text(&path)));
                let mut t: String = ui.data_mut(|d| d.get_temp::<String>(tid)).unwrap_or_default();
                let te = ui.add(egui::TextEdit::singleline(&mut t).hint_text("other value (Enter)").desired_width(160.0));
                if te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !t.trim().is_empty() {
                    new = Some(t.trim().to_string());
                    t.clear();
                }
                ui.data_mut(|d| d.insert_temp(tid, t));
                ui.separator();
                if !known.iter().any(|(v, _)| *v == cur) {
                    let _ = ui.selectable_label(true, format!("{cur}  (not used elsewhere)"));
                }
                for (v, n) in known {
                    let lab = match project::enum_hint(&ekey, v) {
                        Some(h) => format!("{v}  ·  {h}"),
                        None => v.clone(),
                    };
                    if ui.selectable_label(*v == cur, lab).on_hover_text(format!("used {n}x in the cached fighters' DBs")).clicked() {
                        new = Some(v.clone());
                    }
                }
            });
            r.response.on_hover_text(format!("{ekey}: pick a value the game uses, or type another at the top"));
        }
        _ if opts.is_some() => {
            // Japanese values the game matches on: pick from the ones it uses, shown in English
            let r = egui::ComboBox::from_id_salt(("ch", file, project::path_text(&path))).width(170.0).selected_text(terms.label(&cur)).height(400.0).show_ui(ui, |ui| {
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

/// damage-row values most edits need: (path under the row, plain name, what it does)
const QUICK_DAMAGE: &[(&[&str], &str, &str)] = &[
    (&["Group_Basic", "DamageValue"], "Damage", "health taken per hit"),
    (&["Group_Basic", "DamageType"], "Reaction", "how the target reacts: flinch, knockdown, launch..."),
    (&["Group_Basic", "DamagePower"], "Knockback power", "how far a hit pushes the target: scales the reaction's slide (its damage Lua's impact, e.g. 100 cm for a flinch, capped at 1x) and its animation's movement"),
    (&["Group_Basic", "KnockBackDistance"], "Guard push distance", "how far a blocked hit pushes the guard back (cm, x Knockback power); a hit that connects doesn't use it"),
    (&["Group_Basic", "KnockBackTime"], "Guard push time", "how long a blocked hit's push lasts (frames; seconds on hover); a hit that connects doesn't use it"),
    (&["Group_Basic", "AdditionalFrame"], "Hitstun (extra)", "frames the target stays stunned after the hitstop, on top of its reaction"),
    (&["Group_Direction", "DamageDirectionAdjustPitch"], "Launch angle", "pitch added to the hit direction (degrees)"),
    (&["Group_Basic", "StunValue"], "Stun build-up", "fills the target's stun gauge"),
    (&["Group_Basic", "GuardBreakValue"], "Guard damage", "how much it wears down a guard"),
    (&["Group_Basic", "GuardMitigationRate"], "Chip on block", "share of the damage that still goes through a guard"),
    (&["Group_Basic", "PlusUltraValue"], "Plus Ultra gain", "Plus Ultra gauge the attacker gains"),
    (&["Group_HitSlow", "HitSlowSecAttack"], "Hitstop (attacker)", "freeze on hit, attacker side (frames; seconds on hover)"),
    (&["Group_HitSlow", "HitSlowSecDamage"], "Hitstop (target)", "freeze on hit, target side (frames; seconds on hover)"),
    (&["連続ヒット", "ヒット回数"], "Hits", "number of hits"),
    (&["連続ヒット", "ヒット間隔時間"], "Time between hits", "seconds between multi-hits"),
    (&["属性", "受け身不可能"], "Untechable", "the target can't tech the landing"),
];

/// the Quick view: hit/cancel windows in frames, hitbox size/bone/offset, the main damage values
#[allow(clippy::too_many_arguments)]
/// every DamageParam row of an attack except `skip`, collapsed, editable (rows Lua applies by name have no hitbox)
/// Add/remove buttons for the DB object at `file`/`path` (`v`: its current value): a list entry gets
/// Duplicate/Remove, a top-level row Clone as/Remove, any object "+ key" (keys the same place has elsewhere)
fn struct_bar(ui: &mut egui::Ui, proj: &Project, terms: &Terms, cache: &std::path::Path, file: &str, path: &[Seg], v: &serde_json::Value, want: &mut Option<project::Add>) {
    ui.horizontal_wrapped(|ui| {
        match path.last() {
            Some(Seg::Idx(_)) => {
                // a combo step isn't duplicated: an extra entry is played by nothing. The By part view makes a part's own
                let step_entry = file.ends_with("/ActionAttackParam.json") && matches!(path, [_, Seg::Key(s), _] if s == "地上" || s == "空中");
                if !step_entry && ui.small_button("Duplicate").on_hover_text("a copy of this entry at the end of its list").clicked() {
                    *want = Some(project::Add::Item { file: file.into(), path: path.to_vec(), set: Vec::new() });
                }
                if ui.small_button("Remove").on_hover_text("drop this entry (the ones after it move up)").clicked() {
                    *want = Some(project::Add::Drop { file: file.into(), path: path.to_vec() });
                }
            }
            Some(Seg::Key(row)) if path.len() == 1 => {
                let id = egui::Id::new(("rowclone", file, row));
                let mut t: String = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_default();
                ui.add(egui::TextEdit::singleline(&mut t).hint_text("new row name").desired_width(130.0));
                if ui.small_button("Clone row").on_hover_text("a copy of this row under the new name").clicked() && !t.trim().is_empty() {
                    *want = Some(project::Add::Row { file: file.into(), row: row.clone(), new: t.trim().to_string() });
                }
                ui.data_mut(|d| d.insert_temp(id, t));
                if ui.small_button("Remove row").on_hover_text("drop this row; warns if a hitbox, DB value or the Lua still names it").clicked() {
                    *want = Some(project::Add::Drop { file: file.into(), path: path.to_vec() });
                }
                compare_menu(ui, terms, cache, file, row);
            }
            _ => {}
        }
        if v.is_object() {
            ui.menu_button("+ key", |ui| {
                let ks = project::known_keys(cache, file, path, v);
                if ks.is_empty() {
                    ui.label("no keys missing (none known from other rows)");
                }
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    for (rel, ex) in ks {
                        let (label, known) = terms.key_label(&rel);
                        let raw = project::path_text(&rel);
                        let tip = if known { format!("{raw}\nas other rows have it; edit the value after") } else { format!("{raw}\nno English term for this key yet (shown as the game names it); as other rows have it, edit the value after") };
                        let text = if known { format!("{label}  = {ex}") } else { format!("{label}  = {ex}  (JP)") };
                        if ui.button(text).on_hover_text(tip).clicked() {
                            *want = Some(project::Add::Key { file: file.into(), path: [path, &rel[..]].concat(), value: ex });
                            ui.close();
                        }
                    }
                });
            });
        }
    });
    if let (Some(Seg::Key(row)), 1) = (path.last(), path.len()) {
        row_compare(ui, proj, terms, cache, file, row, v);
    }
}

/// what a row is compared with: (fighter, row); fighter "" = this row as shipped (vanilla)
type CmpWith = Option<(String, String)>;

fn cmp_id(file: &str, row: &str) -> egui::Id {
    egui::Id::new(("rowcmp", file, row))
}

/// the fighter a DB file belongs to (`Character/Player/Pl02/...` -> Pl02)
fn file_pl(file: &str) -> Option<&str> {
    file.split('/').find(|s| s.len() >= 4 && s.starts_with("Pl") && s[2..].chars().all(|c| c.is_ascii_digit()))
}

/// fighter `pl`'s copy of DB file `file` (another fighter's own file: Pl02 -> pl in the path), vanilla, from the
/// cache; read once
fn cached_db(cache: &std::path::Path, file: &str, pl: &str) -> Option<std::sync::Arc<serde_json::Value>> {
    use std::sync::{Arc, Mutex, OnceLock};
    static MEMO: OnceLock<Mutex<std::collections::HashMap<std::path::PathBuf, Option<Arc<serde_json::Value>>>>> = OnceLock::new();
    let own = file_pl(file)?;
    let rel = file.replace(&format!("/{own}/"), &format!("/{pl}/"));
    let p = cache.join(pl).join("db/HeroGame/Content/DB").join(rel);
    let mut m = MEMO.get_or_init(Default::default).lock().unwrap();
    m.entry(p.clone()).or_insert_with(|| p.is_file().then(|| Arc::new(crate::data::read_db(&p)))).clone()
}

fn row_names(v: &serde_json::Value) -> Vec<String> {
    v.as_object().map(|o| o.keys().filter(|k| !k.starts_with("[コメント]")).cloned().collect()).unwrap_or_default()
}

/// "Compare...": pick what row `row` of `file` is shown beside: as shipped, another row of the file, or a row of
/// the same file of another cached fighter
fn compare_menu(ui: &mut egui::Ui, terms: &Terms, cache: &std::path::Path, file: &str, row: &str) {
    let id = cmp_id(file, row);
    let mut pick: CmpWith = None;
    ui.menu_button("Compare...", |ui| {
        if ui.button("as shipped (vanilla)").on_hover_text("this row with the project's edits beside the game's").clicked() {
            pick = Some((String::new(), row.to_string()));
        }
        let own = file_pl(file).unwrap_or("").to_string();
        let mut pls: Vec<String> = std::fs::read_dir(cache)
            .into_iter()
            .flatten()
            .flatten()
            .map(|d| d.file_name().to_string_lossy().to_string())
            .filter(|n| file_pl(&format!("/{n}/")).is_some())
            .collect();
        pls.sort();
        // this fighter first (its other rows), then the others that have the same file
        pls.retain(|p| *p != own);
        pls.insert(0, own.clone());
        for pl in pls {
            let Some(db) = cached_db(cache, file, &pl) else { continue };
            let rows = row_names(&db);
            let title = if pl == own { "another row here".to_string() } else { format!("{pl} ({} rows)", rows.len()) };
            ui.menu_button(title, |ui| {
                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    for r in rows.iter().filter(|r| !(pl == own && r.as_str() == row)) {
                        if ui.button(terms.label(r)).on_hover_text(r.as_str()).clicked() {
                            pick = Some((pl.clone(), r.clone()));
                        }
                    }
                });
            });
        }
    });
    if pick.is_some() {
        ui.data_mut(|d| d.insert_temp::<CmpWith>(id, pick));
    }
}

/// every scalar under `v`: (path, value text), in file order, comments left out
fn row_leaves(v: &serde_json::Value) -> Vec<(Vec<Seg>, String)> {
    fn go(v: &serde_json::Value, at: &mut Vec<Seg>, out: &mut Vec<(Vec<Seg>, String)>) {
        match v {
            serde_json::Value::Object(o) => {
                for (k, x) in o.iter().filter(|(k, _)| !k.starts_with("[コメント]")) {
                    at.push(Seg::Key(k.clone()));
                    go(x, at, out);
                    at.pop();
                }
            }
            serde_json::Value::Array(a) => {
                for (i, x) in a.iter().enumerate() {
                    at.push(Seg::Idx(i));
                    go(x, at, out);
                    at.pop();
                }
            }
            _ => out.push((at.clone(), project::scalar_text(v).unwrap_or_default())),
        }
    }
    let mut out = Vec::new();
    go(v, &mut Vec::new(), &mut out);
    out
}

/// the two rows side by side, by key: (path, this row's value, the other's); a key only one has gets None there
pub(crate) fn compare_rows(this: &serde_json::Value, other: &serde_json::Value) -> Vec<(Vec<Seg>, Option<String>, Option<String>)> {
    let a = row_leaves(this);
    let b = row_leaves(other);
    let mut out: Vec<(Vec<Seg>, Option<String>, Option<String>)> = a.iter().map(|(p, v)| (p.clone(), Some(v.clone()), b.iter().find(|x| x.0 == *p).map(|x| x.1.clone()))).collect();
    for (p, v) in b {
        if !a.iter().any(|x| x.0 == p) {
            out.push((p, None, Some(v)));
        }
    }
    out
}

/// the compare chosen in compare_menu, under the row's bar: this row (with the project's edits) beside the other
fn row_compare(ui: &mut egui::Ui, proj: &Project, terms: &Terms, cache: &std::path::Path, file: &str, row: &str, v: &serde_json::Value) {
    let id = cmp_id(file, row);
    // MS_AUTOSHOT_COMPARE=<row>=<fighter>:<other row> (fighter empty: as shipped): open that compare once
    if let Some((r, w)) = std::env::var("MS_AUTOSHOT_COMPARE").ok().and_then(|v| v.split_once('=').map(|(a, b)| (a.to_string(), b.to_string()))) {
        if r == row && !ui.data(|d| d.get_temp::<bool>(id.with("auto"))).unwrap_or(false) {
            let (pl, o) = w.split_once(':').unwrap_or(("", &w));
            ui.data_mut(|d| {
                d.insert_temp(id.with("auto"), true);
                d.insert_temp::<CmpWith>(id, Some((pl.to_string(), o.to_string())));
            });
        }
    }
    let Some((pl, other_row)) = ui.data(|d| d.get_temp::<CmpWith>(id)).flatten() else { return };
    let this = proj.apply(file, &serde_json::json!({ row: v })).get(row).cloned().unwrap_or_default();
    let other = if pl.is_empty() {
        Some(v.clone())
    } else {
        cached_db(cache, file, &pl).and_then(|db| db.get(&other_row).cloned())
    };
    let what = if pl.is_empty() { "as shipped".to_string() } else if Some(pl.as_str()) == file_pl(file) { terms.label(&other_row).to_string() } else { format!("{pl} {}", terms.label(&other_row)) };
    let only_id = id.with("only");
    let mut only = ui.data(|d| d.get_temp::<bool>(only_id)).unwrap_or(true);
    let mut close = false;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{} beside {what}", terms.label(row)));
            ui.checkbox(&mut only, "differences only");
            close = ui.small_button("Close").clicked();
        });
        let Some(other) = other else {
            ui.colored_label(Color32::YELLOW, format!("{other_row} not found in {pl}'s {}", file.rsplit('/').next().unwrap_or(file)));
            return;
        };
        let rows = compare_rows(&this, &other);
        let diff = rows.iter().filter(|r| r.1 != r.2).count();
        ui.label(egui::RichText::new(format!("{diff} of {} values differ", rows.len())).small().weak());
        egui::Grid::new(id.with("grid")).striped(true).num_columns(3).show(ui, |ui| {
            ui.label(egui::RichText::new("key").weak());
            ui.label(egui::RichText::new("this row").weak());
            ui.label(egui::RichText::new(&what).weak());
            ui.end_row();
            let show = |x: &Option<String>| x.as_deref().map(|s| terms.label(s).to_string()).unwrap_or("—".into());
            for (p, a, b) in &rows {
                let same = a == b;
                if only && same {
                    continue;
                }
                let (label, _) = terms.key_label(p);
                ui.label(label).on_hover_text(project::path_text(p));
                let edited = proj.edit_for(file, &[&[Seg::Key(row.to_string())][..], &p[..]].concat()).is_some();
                let ca = if edited { Color32::from_rgb(255, 200, 60) } else { ui.visuals().text_color() };
                let cb = if same { ui.visuals().text_color() } else { Color32::from_rgb(240, 150, 70) };
                ui.colored_label(ca, show(a));
                ui.colored_label(cb, show(b));
                ui.end_row();
            }
        });
    });
    ui.data_mut(|d| d.insert_temp(only_id, only));
    if close {
        ui.data_mut(|d| d.insert_temp::<CmpWith>(id, None));
    }
}

/// editable tree of a DB value (scalars as fields, objects/lists nested), with add/remove buttons on each list entry
#[allow(clippy::too_many_arguments)]
fn db_tree(
    ui: &mut egui::Ui,
    proj: &mut Project,
    terms: &Terms,
    f: &Fighter,
    cache: &std::path::Path,
    file: &str,
    root: &serde_json::Value,
    v: &serde_json::Value,
    path: Vec<Seg>,
    want: &mut Option<project::Add>,
) -> bool {
    let mut changed = false;
    let kids: Vec<(Seg, &serde_json::Value)> = match v {
        serde_json::Value::Object(o) => o.iter().filter(|(k, _)| !k.starts_with("[コメント]")).map(|(k, x)| (Seg::Key(k.clone()), x)).collect(),
        serde_json::Value::Array(a) => a.iter().enumerate().map(|(i, x)| (Seg::Idx(i), x)).collect(),
        _ => return false,
    };
    let (leaves, groups): (Vec<_>, Vec<_>) = kids.into_iter().partition(|(_, x)| project::scalar_text(x).is_some());
    if !leaves.is_empty() {
        egui::Grid::new(("dbt", file, format!("{path:?}"))).num_columns(3).show(ui, |ui| {
            for (s, _) in leaves {
                let mut p = path.clone();
                p.push(s);
                changed |= edit_field(ui, proj, terms, &f.choices, file, root, p, 0.0);
            }
        });
    }
    for (s, x) in groups {
        let mut p = path.clone();
        p.push(s.clone());
        let label = match &s {
            Seg::Key(k) => terms.label(k).to_string(),
            Seg::Idx(i) => format!("[{i}]"),
        };
        let comment = x.as_object().and_then(|o| o.get("[コメント]")).and_then(|c| c.as_str()).map(|c| format!("  {}", terms.label(c))).unwrap_or_default();
        egui::CollapsingHeader::new(format!("{label}{comment}")).id_salt(("dbth", file, format!("{p:?}"))).show(ui, |ui| {
            if matches!(s, Seg::Idx(_)) || x.is_object() {
                struct_bar(ui, proj, terms, cache, file, &p, x, want);
            }
            changed |= db_tree(ui, proj, terms, f, cache, file, root, x, p.clone(), want);
        });
    }
    changed
}

/// ActionAttackParam (the steps: tracking, turning, inertia, 弾 lists...) and CustomizeAttackParam, editable;
/// each step names the AttackParam row holding its hitboxes and the anims that play it (its links)
#[allow(clippy::too_many_arguments)]
fn step_params(ui: &mut egui::Ui, proj: &mut Project, terms: &Terms, f: &Fighter, a: &Attack, cache: &std::path::Path, want: &mut Option<project::Add>) -> bool {
    let mut changed = false;
    let file = format!("{}/ActionAttackParam.json", a.db_rel);
    let root = &a.action_param;
    for (row, rv) in root.as_object().into_iter().flatten().filter(|(k, _)| !k.starts_with("[コメント]")) {
        let Some(o) = rv.as_object() else { continue };
        for (side, list) in o {
            let Some(steps) = list.as_array() else { continue };
            let air = side == "空中";
            ui.horizontal(|ui| {
                ui.strong(format!("{} {} ({} step{})", terms.label(row), terms.label(side), steps.len(), if steps.len() == 1 { "" } else { "s" }));
            });
            for (i, st) in steps.iter().enumerate() {
                let path = vec![Seg::Key(row.clone()), Seg::Key(side.clone()), Seg::Idx(i)];
                let (key, hb) = a.hitboxes(i as i32, air);
                let anims: Vec<&str> = a.anims.iter().filter(|m| m.step == Some(i as i32) && m.key.to_lowercase().contains("air") == air).map(|m| m.key.as_str()).collect();
                let comment = st.get("[コメント]").and_then(|c| c.as_str()).map(|c| terms.label(c)).unwrap_or_default();
                egui::CollapsingHeader::new(format!("step {i}  {comment}")).id_salt(("aap", &a.name, row, side, i)).default_open(i == 0 && std::env::var_os("MS_OPEN_STEPS").is_some()).show(ui, |ui| {
                    let link = if key.is_empty() { "no AttackParam row".to_string() } else { format!("hitboxes: AttackParam {key} ({} hitbox{})", hb.len(), if hb.len() == 1 { "" } else { "es" }) };
                    ui.label(egui::RichText::new(format!("{link}; anims: {}", if anims.is_empty() { "-".into() } else { anims.join(", ") })).small().weak())
                        .on_hover_text("the step's links: the Lua plays the step's anims and opens AttackParam <Attack>_<Ground|Air>_<step+1>");
                    struct_bar(ui, proj, terms, cache, &file, &path, st, want);
                    changed |= db_tree(ui, proj, terms, f, cache, &file, root, st, path.clone(), want);
                });
            }
        }
    }
    changed |= customize_params(ui, proj, terms, f, a, cache, want);
    changed
}

/// the steps view by part: one header per part, named as the move list names it ("Jab 1b — at001_Attack1_1"), and
/// under it what that part plays with: its DB step's values (ActionAttackParam: tracking, turning, armor, return
/// to normal...), its AttackParam hitboxes and the DamageParam rows they use. A step that plays no anim of its own
/// (its Lua function plays none: the anim before keeps playing, e.g. a second hit of it) folds under that part;
/// values several parts share are marked so on each. Clicking a part's name opens it (timeline, Quick panel):
/// `open` gets its anim index
#[allow(clippy::too_many_arguments)]
fn part_params(
    ui: &mut egui::Ui,
    proj: &mut Project,
    terms: &Terms,
    f: &Fighter,
    a: &Attack,
    cache: &std::path::Path,
    cur: Option<usize>,
    open: &mut Option<usize>,
    unique: &mut Option<(usize, bool)>,
    want: &mut Option<project::Add>,
) -> bool {
    let mut changed = false;
    let file = format!("{}/ActionAttackParam.json", a.db_rel);
    let ap_file = format!("{}/AttackParam.json", a.db_rel);
    let dp_file = format!("{}/DamageParam.json", a.db_rel);
    let root = &a.action_param;
    // the attack's step lists: its own row, else the first one
    let rows: Vec<&String> = root.as_object().into_iter().flatten().filter(|(k, v)| !k.starts_with("[コメント]") && v.is_object()).map(|(k, _)| k).collect();
    let row = rows.iter().find(|r| r.as_str() == a.name).or(rows.first()).map(|r| r.to_string());
    let side_key = |air: bool| if air { "空中" } else { "地上" };
    let steps_of = |air: bool| row.as_ref().and_then(|r| root.get(r)).and_then(|v| v.get(side_key(air))).and_then(|l| l.as_array()).map(|l| l.len()).unwrap_or(0);
    let groups = roster::groups(&a.name, &a.anims);
    // (anim index, name) of every part, and the (air, step) each plays in
    let mut parts: Vec<(usize, String, bool)> = Vec::new();
    for g in &groups {
        for (n, letter) in &g.parts {
            let name = if g.parts.len() > 1 { format!("{}{letter}", g.label) } else { g.label.clone() };
            parts.push((*n, name, g.air));
        }
    }
    let name_of = |n: usize| parts.iter().find(|p| p.0 == n).map(|p| p.1.clone()).unwrap_or_default();
    // steps no part plays, folded under the part playing on that side with the nearest step before
    let mut folded: Vec<(usize, bool, usize)> = Vec::new(); // (step, air, anim index it folds under)
    let mut loose: Vec<(usize, bool)> = Vec::new();
    for air in [false, true] {
        for i in 0..steps_of(air) {
            if parts.iter().any(|&(n, _, pa)| pa == air && a.anims[n].step == Some(i as i32)) {
                continue;
            }
            let host = parts.iter().filter(|&&(n, _, pa)| pa == air && a.anims[n].step.is_some_and(|s| (s as usize) < i)).max_by_key(|&&(n, _, _)| (a.anims[n].step, n)).map(|p| p.0);
            match host {
                Some(h) => folded.push((i, air, h)),
                None => loose.push((i, air)),
            }
        }
    }
    // the Lua function that starts step `i` (InitializeActionAttack(i)), for a step with no anim of its own
    let func_of = |i: usize| a.plan.iter().find(|(_, evs)| evs.iter().any(|e| matches!(e, data::Ev::Step(n) if *n == i as i32))).map(|(f, _)| f.clone()).unwrap_or_default();
    let mut step_body = |ui: &mut egui::Ui, changed: &mut bool, i: usize, air: bool, shared: &[String], what: &str, part: Option<usize>| {
        let Some(r) = row.as_ref() else { return };
        let path = vec![Seg::Key(r.clone()), Seg::Key(side_key(air).into()), Seg::Idx(i)];
        let Some(st) = project::get(root, &path) else {
            ui.label(egui::RichText::new(format!("no {} step {i} in ActionAttackParam", terms.label(side_key(air)))).small().weak());
            return;
        };
        let comment = st.get("[コメント]").and_then(|c| c.as_str()).map(|c| format!("  {}", terms.label(c))).unwrap_or_default();
        egui::CollapsingHeader::new(format!("Step values: {} step {i}{comment}", terms.label(side_key(air)))).id_salt(("pp_st", &a.name, air, i, what)).default_open(true).show(ui, |ui| {
            if !shared.is_empty() {
                ui.label(egui::RichText::new(format!("shared with {}: editing here changes them too", shared.join(", "))).small().color(egui::Color32::from_rgb(220, 170, 60)));
            }
            if let Some(n) = part {
                let b = ui.add_enabled(!shared.is_empty(), egui::Button::new("Make Unique").small());
                let b = b.on_hover_text("give this part its own copy of these step values and hitboxes, so editing them leaves the other parts alone");
                if b.on_disabled_hover_text("no other part uses this step: it is already this part's own").clicked() {
                    *unique = Some((n, air));
                }
            }
            struct_bar(ui, proj, terms, cache, &file, &path, st, want);
            *changed |= db_tree(ui, proj, terms, f, cache, &file, root, st, path.clone(), want);
        });
        let (key, hb) = a.hitboxes(i as i32, air);
        if key.is_empty() {
            ui.label(egui::RichText::new("no AttackParam row (no hitboxes for this step)").small().weak());
        } else if let Some(hv) = a.attack_param.get(&key) {
            egui::CollapsingHeader::new(format!("Hitboxes: AttackParam {key} ({} hitbox{})", hb.len(), if hb.len() == 1 { "" } else { "es" })).id_salt(("pp_ap", &a.name, &key, what)).show(ui, |ui| {
                if !shared.is_empty() {
                    ui.label(egui::RichText::new(format!("shared with {}", shared.join(", "))).small().color(egui::Color32::from_rgb(220, 170, 60)));
                }
                let path = vec![Seg::Key(key.clone())];
                struct_bar(ui, proj, terms, cache, &ap_file, &path, hv, want);
                *changed |= db_tree(ui, proj, terms, f, cache, &ap_file, &a.attack_param, hv, path, want);
            });
        }
        let mut drows: Vec<String> = Vec::new();
        for h in &hb {
            if !h.damage_row.is_empty() && !drows.contains(&h.damage_row) {
                drows.push(h.damage_row.clone());
            }
        }
        for d in drows {
            let Some(rv) = a.damage_param.get(&d) else {
                ui.label(egui::RichText::new(format!("damage row {d}: not in DamageParam")).small().weak());
                continue;
            };
            egui::CollapsingHeader::new(format!("Damage: DamageParam {}", terms.label(&d))).id_salt(("pp_dp", &a.name, &d, what)).show(ui, |ui| {
                let path = vec![Seg::Key(d.clone())];
                struct_bar(ui, proj, terms, cache, &dp_file, &path, rv, want);
                *changed |= db_tree(ui, proj, terms, f, cache, &dp_file, &a.damage_param, rv, path, want);
            });
        }
    };
    for &(n, ref name, air) in &parts {
        let m = &a.anims[n];
        let id = ui.make_persistent_id(("pp_part", &a.name, n));
        let st = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, cur == Some(n));
        st.show_header(ui, |ui| {
            let r = ui.selectable_label(cur == Some(n), egui::RichText::new(name.as_str()).strong());
            if r.on_hover_text(format!("open this part (timeline, Quick panel)\nanim {}\nLua {}", m.key, m.func)).clicked() {
                *open = Some(n);
            }
        })
        .body(|ui| {
            ui.label(egui::RichText::new(format!("Lua {}{}", m.func, m.step.map(|s| format!(", DB step {s}")).unwrap_or_default())).small().weak());
            match m.step {
                Some(s) => {
                    let shared: Vec<String> = parts.iter().filter(|&&(o, _, oa)| o != n && oa == air && a.anims[o].step == Some(s)).map(|p| p.1.clone()).collect();
                    step_body(ui, &mut changed, s as usize, air, &shared, &format!("p{n}"), Some(n));
                }
                None => {
                    ui.label(egui::RichText::new("no DB step: the Lua plays it outside the combo steps (no ActionAttackParam / AttackParam step of its own)").small().weak());
                }
            }
            for &(i, fa, _) in folded.iter().filter(|x| x.2 == n) {
                ui.separator();
                let func = func_of(i);
                ui.label(egui::RichText::new(format!("{} step {i} ({func}) plays no anim of its own: {name}'s anim keeps playing (a later hit or section of it)", terms.label(side_key(fa)))).small());
                step_body(ui, &mut changed, i, fa, &[], &format!("f{n}_{i}"), None);
            }
        });
    }
    if !loose.is_empty() {
        ui.separator();
        ui.strong("Steps no part plays");
        for &(i, air) in &loose {
            let func = func_of(i);
            let what = if func.is_empty() { "no Lua function starts it (unused, or reached a way the plan doesn't show)".to_string() } else { format!("{func} starts it without playing an anim") };
            ui.label(egui::RichText::new(format!("{} step {i}: {what}", terms.label(side_key(air)))).small().weak());
            step_body(ui, &mut changed, i, air, &[], &format!("l{i}"), None);
        }
    }
    let _ = name_of;
    changed |= customize_params(ui, proj, terms, f, a, cache, want);
    changed
}

/// CustomizeAttackParam (attack priority...): values for the whole move, not one step
fn customize_params(ui: &mut egui::Ui, proj: &mut Project, terms: &Terms, f: &Fighter, a: &Attack, cache: &std::path::Path, want: &mut Option<project::Add>) -> bool {
    let mut changed = false;
    if a.customize.as_object().is_some_and(|o| !o.is_empty()) {
        ui.separator();
        ui.strong("CustomizeAttackParam (the whole move)");
        let cf = format!("{}/CustomizeAttackParam.json", a.db_rel);
        for (row, rv) in a.customize.as_object().into_iter().flatten() {
            let path = vec![Seg::Key(row.clone())];
            ui.label(terms.label(row));
            struct_bar(ui, proj, terms, cache, &cf, &path, rv, want);
            changed |= db_tree(ui, proj, terms, f, cache, &cf, &a.customize, rv, path, want);
        }
    }
    changed
}

/// the move's projectile files (`弾名` in ActionAttackParam), every value editable
fn projectile_rows(
    ui: &mut egui::Ui,
    proj: &mut Project,
    terms: &Terms,
    f: &Fighter,
    a: &Attack,
    clone: &mut Option<(String, String, String)>,
    want: &mut Option<project::Add>,
) -> bool {
    fn walk(ui: &mut egui::Ui, proj: &mut Project, terms: &Terms, f: &Fighter, file: &str, root: &serde_json::Value, v: &serde_json::Value, path: Vec<Seg>) -> bool {
        let mut changed = false;
        let kids: Vec<(Seg, &serde_json::Value)> = match v {
            serde_json::Value::Object(o) => o.iter().filter(|(k, _)| !k.starts_with("[コメント]")).map(|(k, x)| (Seg::Key(k.clone()), x)).collect(),
            serde_json::Value::Array(a) => a.iter().enumerate().map(|(i, x)| (Seg::Idx(i), x)).collect(),
            _ => return false,
        };
        let (leaves, groups): (Vec<_>, Vec<_>) = kids.into_iter().partition(|(_, x)| project::scalar_text(x).is_some());
        if !leaves.is_empty() {
            egui::Grid::new(("prj", file, format!("{path:?}"))).num_columns(3).show(ui, |ui| {
                for (s, _) in leaves {
                    let mut p = path.clone();
                    p.push(s);
                    changed |= edit_field(ui, proj, terms, &f.choices, file, root, p, 0.0);
                }
            });
        }
        for (s, x) in groups {
            let label = match &s {
                Seg::Key(k) => terms.label(k).to_string(),
                Seg::Idx(i) => format!("[{i}]"),
            };
            let mut p = path.clone();
            p.push(s);
            ui.label(egui::RichText::new(label).strong());
            ui.indent(("prji", file, format!("{p:?}")), |ui| changed |= walk(ui, proj, terms, f, file, root, x, p.clone()));
        }
        changed
    }
    let mut changed = false;
    for (name, file, v) in &a.projectiles {
        egui::CollapsingHeader::new(format!("Projectile {name}")).id_salt(("prjh", &a.name, name)).show(ui, |ui| {
            ui.horizontal(|ui| {
                let id = egui::Id::new(("prjclone", &a.name, name));
                let mut t: String = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_default();
                ui.add(egui::TextEdit::singleline(&mut t).hint_text("new projectile name").desired_width(170.0));
                let b = ui.button("Clone").on_hover_text(
                    "A new projectile file, a copy of this one, that this move fires as well (a copy of its 弾 entry). \
                     Export adds its DB/dblist.txt line.",
                );
                if b.clicked() && !t.trim().is_empty() {
                    *clone = Some((a.name.clone(), name.clone(), t.trim().to_string()));
                }
                ui.data_mut(|d| d.insert_temp(id, t));
                if ui.button("Remove file").on_hover_text("drop this projectile file (export takes it out of DB/dblist.txt); warns about 弾 entries and Lua still naming it. Remove a 弾 entry under Steps instead to stop just this move firing it").clicked() {
                    *want = Some(project::Add::Drop { file: file.clone(), path: Vec::new() });
                }
            });
            changed |= walk(ui, proj, terms, f, file, v, v, Vec::new());
        });
    }
    changed
}

#[allow(clippy::too_many_arguments)]
fn damage_rows(
    ui: &mut egui::Ui,
    proj: &mut Project,
    terms: &Terms,
    f: &Fighter,
    a: &Attack,
    skip: &[String],
    cache: &std::path::Path,
    want: &mut Option<project::Add>,
) -> bool {
    let mut changed = false;
    let dp_file = format!("{}/DamageParam.json", a.db_rel);
    for (row, rv) in a.damage_param.as_object().into_iter().flatten() {
        if skip.contains(row) {
            continue;
        }
        egui::CollapsingHeader::new(terms.label(row)).id_salt(("dr", &a.name, row)).show(ui, |ui| {
            struct_bar(ui, proj, terms, cache, &dp_file, &[Seg::Key(row.clone())], rv, want);
            for (g, gv) in rv.as_object().into_iter().flatten() {
                let Some(obj) = gv.as_object() else { continue };
                ui.label(egui::RichText::new(terms.label(g.strip_prefix("Group_").unwrap_or(g))).strong());
                egui::Grid::new(("drg", &a.name, row, g)).num_columns(3).show(ui, |ui| {
                    for (k, v) in obj {
                        if project::scalar_text(v).is_some() {
                            let path = vec![Seg::Key(row.clone()), Seg::Key(g.clone()), Seg::Key(k.clone())];
                            changed |= edit_field(ui, proj, terms, &f.choices, &dp_file, &a.damage_param, path, 0.0);
                        }
                    }
                });
            }
        });
    }
    changed
}

/// a "Cancels into" checklist edit (applied after the panel is drawn): the move / command, and its condition
#[derive(Clone, Debug, PartialEq)]
pub enum CancelAct {
    Tick(String, &'static str),
    Untick(String),
    When(String, &'static str),
}

/// a montage cancel window (ANS_AttackCancelFlag or another notify with a CancelParam list) of the part, in play
pub fn is_cancel_window(n: &data::Notify) -> bool {
    !n.removed && n.clip.is_empty() && (n.idx.is_some() || n.added.is_some()) && n.props.get("CancelParam").is_some_and(|c| c.is_array())
}

/// the part's "Cancels into:" checklist (under Timing): Dash / Jump / Guard / Dodge, the fighter's attacks, then
/// any other command its windows name (those the game gives no cancel bit flagged as no-ops); a when per tick, the
/// window's frames, its awakening limit, and what the move's Lua opens (read-only)
fn cancel_checklist(ui: &mut egui::Ui, f: &Fighter, m: &Move, lua: &[(String, &'static str)], act: &mut Option<CancelAct>) {
    let mo = &m.montage;
    let wins: Vec<(usize, &serde_json::Value)> = m.notifies.iter().enumerate().filter(|(_, n)| is_cancel_window(n)).map(|(i, n)| (i, &n.props)).collect();
    let folders: Vec<String> = f.attacks.iter().map(|a| a.name.clone()).collect();
    let rows = roster::cancel_rows(&folders, &wins);
    ui.separator();
    ui.strong("Cancels into:").on_hover_text("ticked: a press of it in the part's cancel window cancels this move into it. A tick goes into the part's cancel window; with none, a new one over the recovery (after the last hit window up to Free at)");
    // one wrapped line per row (a grid doesn't wrap, and its widest row would set the panel's minimum width)
    for r in &rows {
        ui.horizontal_wrapped(|ui| {
            let on = !r.by.is_empty();
            let label = roster::into_label(&r.into, &f.moves);
            let mut tick = on;
            let text = if r.noop { egui::RichText::new(&label).weak().strikethrough() } else { egui::RichText::new(&label) };
            let cb = ui.checkbox(&mut tick, text);
            let cb = if r.noop { cb.on_hover_text(format!("{}: no-op, the game gives this command no cancel bit, so the window opens nothing for it. Untick to remove it", r.into)) } else { cb.on_hover_text(&r.into) };
            if cb.changed() {
                *act = Some(if tick { CancelAct::Tick(r.into.clone(), roster::ON_CONTACT) } else { CancelAct::Untick(r.into.clone()) });
            }
            if on {
                let cur = r.by[0].1;
                let mixed = r.by.iter().any(|b| b.1 != cur);
                let mut sel = cur;
                let mut picked = false;
                egui::ComboBox::from_id_salt(("q_cwhen", &r.into)).selected_text(if mixed { "mixed" } else { cur }).show_ui(ui, |ui| {
                    for (_, w) in roster::PATTERNS {
                        picked |= ui.selectable_value(&mut sel, w, w).clicked();
                    }
                });
                if picked && (mixed || sel != cur) {
                    *act = Some(CancelAct::When(r.into.clone(), sel));
                }
                let fr: Vec<String> = r
                    .by
                    .iter()
                    .map(|(i, _, aw)| {
                        let n = &m.notifies[*i];
                        let a = if aw.is_empty() { String::new() } else { format!(" only {aw}") };
                        format!("f{}-f{}{a}", mo.frame(n.t).round(), mo.frame(n.t + n.dur).round())
                    })
                    .collect();
                let mut l = fr.join(", ");
                if r.noop {
                    l.push_str("  no-op");
                }
                ui.label(egui::RichText::new(l).weak()).on_hover_text("the cancel window's frames; \"only <state>\": the window is limited to that awakening state (ECancelAwakingPattern, read-only)");
            }
            let lw: Vec<&str> = lua.iter().filter(|c| c.0 == r.into).map(|c| c.1).collect();
            if !lw.is_empty() {
                ui.label(egui::RichText::new(format!("Lua: {}", lw.join(", "))).color(Color32::from_rgb(110, 160, 230))).on_hover_text("the move's Lua opens this too (action.Set*AttackCancel, from the last sim run); read-only");
            }
        });
    }
    let extra: Vec<String> = lua.iter().filter(|c| !rows.iter().any(|r| r.into == c.0)).map(|c| format!("{} ({})", roster::into_label(&c.0, &f.moves), c.1)).collect();
    if !extra.is_empty() {
        ui.label(egui::RichText::new(format!("Lua also opens: {}", extra.join(", "))).color(Color32::from_rgb(110, 160, 230)).small());
    }
    if lua.is_empty() {
        ui.label(egui::RichText::new("Lua cancels show after a Training run of this move").small().weak());
    }
}

fn quick_values(
    ui: &mut egui::Ui,
    proj: &mut Project,
    terms: &Terms,
    f: &Fighter,
    a: &Attack,
    m: &Move,
    key: &str,
    hb: &[data::Hitbox],
    timing_set: &mut Option<(usize, f32, f32)>,
    lua: &[(String, &'static str)],
    cancel_act: &mut Option<CancelAct>,
) -> bool {
    let mut changed = false;
    let mo = &m.montage;
    let total = (mo.frame(mo.length) - 1.0).round();
    ui.separator();
    ui.strong("Timing");
    let free_at = |n: &data::Notify| n.name == "AN_AnimEnd";
    let mut order: Vec<usize> = (0..m.notifies.len()).collect();
    order.sort_by(|&x, &y| (free_at(&m.notifies[x]), m.notifies[x].t).partial_cmp(&(free_at(&m.notifies[y]), m.notifies[y].t)).unwrap_or(std::cmp::Ordering::Equal));
    let last_hit_end = m.notifies.iter().filter(|n| !n.removed && matches!(notify_lane(n), Some((0, _)))).map(|n| n.t + n.dur).fold(None, |a: Option<f32>, x| Some(a.map_or(x, |a| a.max(x))));
    egui::Grid::new("q_timing").num_columns(4).show(ui, |ui| {
        for i in order {
            let n = &m.notifies[i];
            if !n.clip.is_empty() || (n.idx.is_none() && n.added.is_none()) || (n.v_dur <= 0.0 && !free_at(n)) {
                continue;
            }
            let (lane, tip) = if free_at(n) {
                ("Free at", "the frame the player can act again (AN_AnimEnd): the move's end lag")
            } else {
                match notify_lane(n) {
                    Some((0, _)) => ("Hit window", "frames the hitboxes are active"),
                    Some((1, _)) => ("Cancel window", "frames you can cancel into the moves below"),
                    Some((2, _)) => ("Combo link", "frames a press goes on to the next step"),
                    _ if n.name.contains("ShiftChangeAnimation") => ("Combo link", "press again in this window to go on to the next step (ANS_ShiftChangeAnimation)"),
                    _ => continue,
                }
            };
            if free_at(n) && !n.removed {
                let edited = (n.t - n.v_t).abs() > 1e-6;
                let r = if edited { ui.colored_label(Color32::from_rgb(255, 200, 60), lane) } else { ui.label(lane) };
                r.on_hover_text(format!("{tip}\n{}", n.name));
                let mut f0 = mo.frame(n.t).round();
                if ui.add(egui::DragValue::new(&mut f0).range(1.0..=total + 1.0).speed(0.2).max_decimals(0).prefix("f ")).changed() {
                    let t0 = mo.time_of_frame(f0);
                    *timing_set = Some((i, if (t0 - n.v_t).abs() < 1e-5 { n.v_t } else { t0 }, 0.0));
                }
                match last_hit_end {
                    Some(e) => ui.label(egui::RichText::new(format!("{} f after the hit window", (mo.frame(n.t) - mo.frame(e)).round())).weak()),
                    None => ui.label(""),
                };
                if edited && ui.small_button("↺").on_hover_text("back to vanilla").clicked() {
                    *timing_set = Some((i, n.v_t, 0.0));
                }
                ui.end_row();
                continue;
            }
            let edited = (n.t - n.v_t).abs() > 1e-6 || (n.dur - n.v_dur).abs() > 1e-6;
            let r = if edited { ui.colored_label(Color32::from_rgb(255, 200, 60), lane) } else { ui.label(lane) };
            r.on_hover_text(format!("{tip}\n{}", n.name));
            if n.removed {
                ui.label(egui::RichText::new(if n.cut { "outside the trim" } else { "removed" }).weak());
                ui.label("");
                ui.label("");
                ui.end_row();
                continue;
            }
            let (mut f0, mut f1) = (mo.frame(n.t).round(), mo.frame(n.t + n.dur).round());
            let c0 = ui.add(egui::DragValue::new(&mut f0).range(1.0..=total + 1.0).speed(0.2).max_decimals(0).prefix("f ")).changed();
            let c1 = ui.add(egui::DragValue::new(&mut f1).range(1.0..=total + 1.0).speed(0.2).max_decimals(0).prefix("to f ")).changed();
            if (c0 || c1) && f1 > f0 {
                let snap = |t: f32| [n.v_t, n.v_t + n.v_dur].into_iter().find(|v| (t - v).abs() < 1e-5).unwrap_or(t);
                let (t0, t1) = (snap(mo.time_of_frame(f0)), snap(mo.time_of_frame(f1)));
                *timing_set = Some((i, t0, t1 - t0));
            }
            if edited && ui.small_button("↺").on_hover_text("back to vanilla").clicked() {
                *timing_set = Some((i, n.v_t, n.v_dur));
            } else if !edited {
                ui.label("");
            }
            ui.end_row();
            let into = roster::cancel_targets(&n.props);
            if !into.is_empty() {
                ui.label("");
                let t: Vec<String> = into.iter().map(|c| format!("→ {} ({})", roster::into_label(&c.into, &f.moves), c.when)).collect();
                ui.label(egui::RichText::new(t.join("\n")).color(Color32::from_rgb(110, 160, 230)));
                ui.end_row();
            }
        }
        ui.label("Length");
        ui.label(format!("{total} frames"));
        ui.end_row();
    });
    cancel_checklist(ui, f, m, lua, cancel_act);
    let ap_file = format!("{}/AttackParam.json", a.db_rel);
    let dp_file = format!("{}/DamageParam.json", a.db_rel);
    let mut ch_ap = f.choices.clone();
    ch_ap.insert("ダメージ設定".into(), a.damage_param.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default());
    let mut rows: Vec<String> = Vec::new();
    ui.separator();
    if hb.is_empty() {
        ui.label(egui::RichText::new("No hitboxes on this part of the move.").weak());
    }
    for (i, h) in hb.iter().enumerate() {
        let base = vec![Seg::Key(key.to_string()), Seg::Key("コリジョン".into()), Seg::Idx(i)];
        let at = |k: &[&str]| [base.clone(), k.iter().map(|s| Seg::Key(s.to_string())).collect()].concat();
        ui.strong(if hb.len() > 1 { format!("Hitbox {}", i + 1) } else { "Hitbox".into() });
        egui::Grid::new(("q_hb", i)).num_columns(3).show(ui, |ui| {
            changed |= edit_field_l(ui, Some(("Size", "radius (cm)")), proj, terms, &ch_ap, &ap_file, &a.attack_param, at(&["半径"]), 0.5);
            changed |= socket_field(ui, proj, terms, &f.skel, &ap_file, &a.attack_param, at(&["ソケット"]));
            for (ax, tip) in [("X", "offset from the bone (cm)"), ("Y", "offset from the bone (cm)"), ("Z", "offset from the bone (cm)")] {
                let l = format!("Offset {ax}");
                changed |= edit_field_l(ui, Some((&l, tip)), proj, terms, &ch_ap, &ap_file, &a.attack_param, at(&["相対座標", ax]), 0.5);
            }
            changed |= edit_field_l(ui, Some(("Damage row", "which damage settings this hitbox uses")), proj, terms, &ch_ap, &ap_file, &a.attack_param, at(&["ダメージ設定"]), 0.0);
        });
        let row = proj.edit_for(&ap_file, &at(&["ダメージ設定"])).map(|e| e.new.clone()).unwrap_or_else(|| h.damage_row.clone());
        if !rows.contains(&row) {
            rows.push(row);
        }
    }
    for row in rows {
        ui.separator();
        if a.damage_param.get(&row).is_none() {
            ui.colored_label(Color32::YELLOW, format!("damage row {row} not found"));
            continue;
        }
        ui.strong(format!("Damage ({})", terms.label(&row))).on_hover_text(&row);
        egui::Grid::new(("q_dmg", &row)).num_columns(3).show(ui, |ui| {
            for (p, l, tip) in QUICK_DAMAGE {
                let path: Vec<Seg> = std::iter::once(Seg::Key(row.clone())).chain(p.iter().map(|s| Seg::Key(s.to_string()))).collect();
                if tip.contains("(frames; seconds on hover)") {
                    changed |= edit_secs_as_frames(ui, (l, tip), proj, &dp_file, &a.damage_param, path);
                    continue;
                }
                changed |= edit_field_l(ui, Some((l, tip)), proj, terms, &f.choices, &dp_file, &a.damage_param, path, if l.starts_with("Hitstun") { 1.0 } else { 0.0 });
            }
        });
    }
    ui.add_space(4.0);
    ui.label(egui::RichText::new("Everything else (every DB value, raw notifies): Full, at the top.").weak().size(11.0));
    changed
}

/// a DB value in seconds shown and dragged in frames (60 fps), the seconds on hover
fn edit_secs_as_frames(ui: &mut egui::Ui, (l, tip): (&str, &str), proj: &mut Project, file: &str, vanilla: &serde_json::Value, path: Vec<Seg>) -> bool {
    let Some(van) = project::get(vanilla, &path).and_then(project::scalar_text) else { return false };
    let Ok(vs) = van.parse::<f64>() else { return false };
    let edited = proj.edit_for(file, &path).map(|e| e.new.clone());
    let cur: f64 = edited.as_deref().and_then(|x| x.parse().ok()).unwrap_or(vs);
    let fps = data::FPS as f64;
    let r = if edited.is_some() { ui.colored_label(Color32::from_rgb(255, 200, 60), l) } else { ui.label(l) };
    let mut t = format!("{tip}\n{cur} s\n\n{}", project::path_text(&path));
    if edited.is_some() {
        t.push_str(&format!("\nvanilla: {van} s ({:.1} f)", vs * fps));
    }
    r.on_hover_text(t);
    let mut fr = cur * fps;
    let mut new = None;
    if ui.add(egui::DragValue::new(&mut fr).speed(0.1).range(0.0..=f64::MAX).max_decimals(1).suffix(" f")).on_hover_text(format!("{cur} s")).changed() {
        new = Some(fmt_num((fr / fps * 1e4).round() / 1e4));
    }
    if edited.is_some() {
        if ui.small_button("↺").on_hover_text(format!("back to vanilla ({van} s)")).clicked() {
            new = Some(van.clone());
        }
    } else {
        ui.label("");
    }
    ui.end_row();
    match new {
        Some(n) => {
            proj.set(file, &path, &van, &n);
            true
        }
        None => false,
    }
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

/// `base`: the project, whose `vanilla` setting decides whether installed mods are laid over the game's files
static DB_CACHE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// the fmcli cache, once a fighter has loaded (for the DB-wide enum choices)
fn db_cache() -> Option<PathBuf> {
    DB_CACHE.get().cloned()
}


/// MS_AUTOSHOT anim "gN" is stored as AUTOSHOT_GROUP + N
const AUTOSHOT_GROUP: usize = 1 << 40;

/// A multi-part step opens on the part with the hit window (a step-in part has none)
fn hit_part(f: &Fighter, a: &data::Attack, g: &roster::Group) -> usize {
    let hits = |n: usize| {
        f.table.get(&a.anims[n].key).is_some_and(|p| {
            let src = f.new_montages.get(p).map(|x| &x.0).unwrap_or(p);
            f.hit_montages.contains(&import::slug(p)) || f.hit_montages.contains(&import::slug(src))
        })
    };
    g.parts.iter().map(|x| x.0).find(|&n| hits(n)).unwrap_or(g.parts[0].0)
}

/// export, and with `install` copy the result into the game (install.rs)
/// `chars`: export these characters each as its own pak pair (Project::for_character); None: one pak for the whole
/// project, as before
pub(crate) fn export_install(p: &Project, fm: &Fmcli, chars: Option<&[String]>, install: bool, log: &dyn Fn(String)) -> anyhow::Result<(std::path::PathBuf, String)> {
    let issues = split_trim_issues(p);
    // installed.tsv rows whose files were moved out by hand: said once, and dropped (the files aren't made again)
    let missing = install::prune_missing(&fm.cache);
    for m in &missing {
        log(m.clone());
    }
    let (out, mut report) = export_install_all(p, fm, chars, install, log)?;
    if !missing.is_empty() {
        report = format!("{}\n(dropped from installed.tsv)\n\n{report}", missing.join("\n"));
    }
    if issues.is_empty() {
        return Ok((out, report));
    }
    for i in &issues {
        log(format!("WARNING: {i}"));
    }
    Ok((out, format!("WARNING: split parts to check (exported as they are):\n  {}\n\n{report}", issues.join("\n  "))))
}

fn export_install_all(p: &Project, fm: &Fmcli, chars: Option<&[String]>, install: bool, log: &dyn Fn(String)) -> anyhow::Result<(std::path::PathBuf, String)> {
    if let Some(chars) = chars {
        return export_characters(p, fm, chars, install, log);
    }
    if !install {
        return project::export(p, fm, 0, log);
    }
    // checked before the export, which takes a while
    if let Some(g) = install::game_running() {
        anyhow::bail!("the game is running ({g}); close it first");
    }
    let n = install::number(fm, &p.name)?;
    let (out, mut report) = project::export(p, fm, n, log)?;
    let files = install::export_files(&p.dir.join("out"), &p.name);
    log("installing".into());
    report.push_str(&format!("\nExport + install (_{n}_P, after every installed mod):\n"));
    report.push_str(&install::install(fm, &p.name, &files)?);
    Ok((out, report))
}

fn export_characters(p: &Project, fm: &Fmcli, chars: &[String], install: bool, log: &dyn Fn(String)) -> anyhow::Result<(std::path::PathBuf, String)> {
    use anyhow::Context;
    if chars.is_empty() {
        anyhow::bail!("no character picked to export");
    }
    if install {
        if let Some(g) = install::game_running() {
            anyhow::bail!("the game is running ({g}); close it first");
        }
    }
    p.save()?;
    let all = p.characters();
    let n = if install { install::number(fm, &p.name)? } else { 0 };
    let outd = p.dir.join("out");
    std::fs::create_dir_all(&outd)?;
    let mut report = String::new();
    // shared files sit in every character's pak: identical as exported together, but the higher-loading pak wins if
    // they were exported apart
    let shared = p.shared_changes();
    if !shared.is_empty() && all.len() + usize::from(all.is_empty()) > 1 {
        report += &format!(
            "WARNING: {} change(s) belong to no one character, so every character's pak carries them. When two such paks              differ (exported at different times) the one loading later wins; re-export every character after changing these:\n  {}\n\n",
            shared.len(),
            shared.join("\n  ")
        );
    }
    // one pak per character: the combined export's files (out/ and installed) would double up
    for f in std::fs::read_dir(&outd)?.flatten() {
        if modpaks::is_export_file_of(&f.file_name().to_string_lossy(), &p.name) {
            let _ = std::fs::remove_file(f.path());
        }
    }
    if install && install::read_manifest(&fm.cache).iter().any(|e| e.project == p.name) {
        report += "The project's earlier one-pak install is removed (the per-character paks replace it):\n";
        report += &install::uninstall_combined(&fm.cache, &p.name)?;
    }
    let mut dblists = Vec::new();
    let _ = std::fs::remove_file(outd.join("dx_rows.txt"));
    let mut dx_rows = String::new();
    for pl in chars {
        let sub = p.for_character(pl)?;
        if !all.contains_key(pl) {
            report += &format!("\n== {pl}: no changes of its own, skipped\n");
            continue;
        }
        log(format!("export {pl}"));
        let (sout, r) = project::export(&sub, fm, n, log).with_context(|| format!("export {pl}"))?;
        if r.contains("\nDB/dblist.txt:") {
            dblists.push(pl.clone());
        }
        for f in std::fs::read_dir(&outd)?.flatten() {
            if modpaks::is_export_file_of(&f.file_name().to_string_lossy(), &sub.name) {
                let _ = std::fs::remove_file(f.path());
            }
        }
        for f in install::export_files(&sout, &sub.name) {
            std::fs::rename(&f, outd.join(f.file_name().unwrap()))?;
        }
        // the character's dx rows (zen::export) go into the project's one out/dx_rows.txt
        if let Ok(t) = std::fs::read_to_string(sout.join("dx_rows.txt")) {
            dx_rows += &t;
            std::fs::write(outd.join("dx_rows.txt"), &dx_rows)?;
        }
        report += &format!("\n== {pl} ({} change(s))\n{r}", all[pl]);
        if install {
            log(format!("installing {pl}"));
            report += &format!("\nExport + install {pl} (_{n}_P, after every installed mod):\n");
            report += &install::install(fm, &sub.name, &install::export_files(&outd, &sub.name))?;
        }
    }
    if dblists.len() > 1 {
        report.insert_str(
            0,
            &format!(
                "WARNING: {} each carry DB/dblist.txt (new DB files). The game reads one dblist.txt, the highest-loading                  pak's, so the others' new files won't load. Export these characters as one pak (One pak) instead.\n\n",
                dblists.join(", ")
            ),
        );
    }
    let _ = std::fs::remove_dir_all(p.dir.join("chars"));
    Ok((outd, report))
}

fn load_fighter(fm: &Fmcli, pl: &str, force: bool, base: Option<&Project>, log: &dyn Fn(String)) -> anyhow::Result<Fighter> {
    // gather the enum choices off the UI thread, before any panel asks
    let _ = DB_CACHE.set(fm.cache.clone());
    project::db_choices(&fm.cache);
    import::import_fighter(fm, pl, force, log)?;
    let dir = fm.dir(pl);
    log(format!("{pl}: mods"));
    let (root, mods) = match base {
        Some(p) => modpaks::fighter_root(fm, pl, !p.vanilla, &modpaks::export_prefix(&p.name), log),
        None => modpaks::fighter_root(fm, pl, true, "", log),
    };
    let mut mods: Vec<String> = mods.into_iter().map(|m| m.name).collect();
    let with_mods = base.map(|p| !p.vanilla).unwrap_or(true);
    let containers = if with_mods { modpaks::containers(fm, base.map(|p| p.name.as_str()), log) } else { Vec::new() };
    log(format!("{pl}: reading"));
    let table_path = format!("/Game/Character/Common/AnimTable/DA_AnimTable_{pl}");
    let modded_table = modpaks::mod_json(fm, &containers, pl, "table", &table_path).unwrap_or_else(|e| {
        log(format!("{pl}: modded anim table not read ({e:#})"));
        None
    });
    let mut table = match modded_table.or_else(|| import::find_files(&dir.join("table"), ".json").next()) {
        Some(p) => data::read_anim_table(&p)?,
        None => BTreeMap::new(),
    };
    // the project's montages.txt: its anim table rows and new montages
    let mut new_montages = BTreeMap::new();
    let mut studio_clips = BTreeMap::new();
    for op in base.map(|p| p.montage_ops()).unwrap_or_default() {
        match op {
            zen::MontageOp::Row { table: t, key, montage } if t == table_path => {
                table.insert(key, montage);
            }
            zen::MontageOp::New { path, from, clip, len } => {
                new_montages.insert(path, (from, clip, len));
            }
            zen::MontageOp::Clip(mut c) => {
                if let Some(p) = base {
                    c.file = c.source(&p.dir).to_string_lossy().into_owned();
                }
                studio_clips.insert(c.path.clone(), c);
            }
            _ => {}
        }
    }
    // mod containers that change this fighter's montages or anim table, lowest priority first like `mods`
    for c in containers.iter().rev() {
        if c.holds(&table_path) || c.holds_under(&format!("/Game/Character/Player/{pl}/Animation")) {
            mods.push(c.name.clone());
        }
    }
    let mut luas: Vec<PathBuf> = import::find_files(&root.join("lua"), ".lua").collect();
    let mut script_roots = import::script_roots(fm, pl, &root);
    // the project's own Lua (<project>/lua/, game paths) comes before the game's and the mods'
    if let Some(p) = base.filter(|p| !p.dir.as_os_str().is_empty()) {
        let own = p.lua_files(Some(pl));
        if !own.is_empty() {
            log(format!("{pl}: {} Lua file(s) from the project", own.len()));
            luas.retain(|l| !own.iter().any(|o| o.file_name() == l.file_name()));
            luas.splice(0..0, own);
            script_roots.insert(0, p.lua_dir());
        }
    }
    let clone_base = roster::clone_base_of(fm, pl).filter(|b| b != pl);
    if clone_base.is_none() {
        // a fighter's own Initial script (its battle settings) and attack DB: a Deluxe clone ships neither and
        // borrows its base's, which needs clones.txt
        let tail = format!("Player/{pl}/Initial.lua");
        let no_init = !script_roots.iter().any(|r| import::find_files(r, "Initial.lua").any(|f| f.to_string_lossy().ends_with(&tail)));
        let db = root.join("db");
        let no_db = db.join("none.txt").is_file() || !import::find_files(&db, "AttackParam.json").any(|_| true);
        let what = match (no_db, no_init) {
            (true, true) => Some("attack DB or Initial script"),
            (true, false) => Some("attack DB"),
            (false, true) => Some("Initial script"),
            _ => None,
        };
        if let Some(w) = what.and_then(|w| roster::clone_fallback_off(fm, pl, w)) {
            log(w);
        }
    }
    // a Deluxe clone runs its base's Lua for every script it doesn't ship (ajclone falls back by file name)
    if let Some(cb) = clone_base.clone() {
        log(format!("{pl}: {cb}'s Lua (Deluxe clone base)"));
        match import::import_fighter(fm, &cb, force, log) {
            Ok(()) => {
                let skip = base.map(|p| modpaks::export_prefix(&p.name)).unwrap_or_default();
                let (broot, _) = modpaks::fighter_root(fm, &cb, with_mods, &skip, log);
                let own: Vec<std::ffi::OsString> = luas.iter().filter_map(|p| p.file_name().map(|f| f.to_owned())).collect();
                luas.extend(import::find_files(&broot.join("lua"), ".lua").filter(|p| p.file_name().is_some_and(|f| !own.iter().any(|o| o == f))));
                let n = script_roots.len() - 2;
                for (i, r) in import::script_roots(fm, &cb, &broot).into_iter().filter(|r| !r.starts_with(fm.dir("_common"))).enumerate() {
                    script_roots.insert(n + i, r);
                }
            }
            Err(e) => log(format!("{cb}: not read ({e:#})")),
        }
    }
    let mut attacks = Vec::new();
    // the project's adds (new files, rows, list entries) applied on a copy
    let fdb = if clone_base.is_some() { modpaks::fighter_db(fm, pl, with_mods, &base.map(|p| modpaks::export_prefix(&p.name)).unwrap_or_default(), log) } else { root.join("db") };
    let db = project::staged_db(base, pl, &fdb).unwrap_or_else(|e| {
        log(format!("{pl}: adds not applied ({e:#})"));
        fdb.clone()
    });
    for ap in import::find_files(&db, "AttackParam.json") {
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
        let mut a = data::build_attack(&name, &db_rel, &lua, data::read_db(&ap), data::read_db(&adir.join("DamageParam.json")));
        a.action_param = data::read_db(&adir.join("ActionAttackParam.json"));
        a.customize = data::read_db(&adir.join("CustomizeAttackParam.json"));
        // shared `EBattleAnimId` names the fighter's table lacks are other fighters' (the target's damage reactions)
        // or common ones: not this move's anims
        a.anims.retain(|m| table.contains_key(&m.key) || lua.contains(&format!("AnimationId::{}", m.key)) || !lua.contains(&format!("AnimId::{}", m.key)));
        a.shared = data::shared_steps(&lua, &a);
        let mut names = Vec::new();
        data::projectile_names(&data::read_db(&adir.join("ActionAttackParam.json")), &mut names);
        let prj_dir = adir.parent().and_then(|d| d.parent()).map(|d| d.join("Projectile")).unwrap_or_default();
        for n in names {
            let p = prj_dir.join(format!("{n}.json"));
            if p.is_file() {
                a.projectiles.push((n.clone(), format!("Character/Player/{pl}/Projectile/{n}.json"), data::read_db(&p)));
            }
        }
        attacks.push(a);
    }
    attacks.sort_by_key(|a| (roster::folder_label(&a.name).2, a.name.clone()));
    log(format!("{pl}: move names"));
    let moves = roster::move_names(fm, pl).unwrap_or_else(|e| {
        log(format!("move names: {e:#}"));
        BTreeMap::new()
    });
    log(format!("{pl}: cancels"));
    let mut cancels = roster::montage_cancels(fm, pl, force).unwrap_or_else(|e| {
        log(format!("cancels: {e:#}"));
        BTreeMap::new()
    });
    let mut hit_montages = roster::montage_hits(fm, pl, false).unwrap_or_default();
    // montages a mod adds or replaces: their own cancel windows
    let paths: Vec<&String> = table.values().collect();
    match modpaks::mod_montages(fm, &containers, &paths) {
        Ok(v) => {
            for (p, j) in v {
                if let Ok(x) = roster::read_first_json(&j) {
                    cancels.insert(import::slug(&p), roster::cancels_in(&x));
                    if roster::hits_in(&x) {
                        hit_montages.insert(import::slug(&p));
                    } else {
                        hit_montages.remove(&import::slug(&p));
                    }
                }
            }
        }
        Err(e) => log(format!("{pl}: modded cancels not read ({e:#})")),
    }
    let mpl = import::model_owner(fm, pl, force, log);
    let (model, st) = match import::find_files(&fm.dir(&mpl).join("mesh"), ".uemodel").next() {
        Some(mpath) => {
            let model = ueformat::read_model(&mpath)?;
            let st = import::section_textures(fm, &mpl, &mpath, &model.sections, log);
            (model, st)
        }
        None => (ueformat::Model::default(), Vec::new()),
    };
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
    Ok(Fighter { pl: pl.into(), attacks, table, model, textures, visible, skel, choices, moves, cancels, hit_montages, mods, containers: Arc::new(containers), script_roots, clone_base, new_montages, studio_clips })
}

fn load_move(fm: &Fmcli, f: &Fighter, attack: usize, anim: usize, log: &dyn Fn(String)) -> anyhow::Result<Move> {
    let key = &f.attacks.get(attack).and_then(|a| a.anims.get(anim)).ok_or_else(|| anyhow::anyhow!("no anim {anim} in that move"))?.key;
    let mut m = load_montage(fm, f, key, log)?;
    m.attack = attack;
    m.anim = anim;
    Ok(m)
}

/// attack anim keys the fighter's table has that no move's Lua names (TrackingProcess, PlayAnimation...), nor a move
/// of the fighter by name (Unique2, Awaking, Extreme, PlusUltra: the game plays those natively): room for new
/// combo steps. Ours: the game may still play one of these some other way
fn free_anim_keys(f: &Fighter) -> Vec<String> {
    let used: std::collections::HashSet<&str> = f.attacks.iter().flat_map(|a| a.anims.iter().map(|m| m.key.as_str())).collect();
    let plans: String = f.attacks.iter().map(|a| format!("{:?}", a.plan)).collect();
    let moves: Vec<String> = f.attacks.iter().map(|a| a.name.trim_start_matches("Ex").to_string()).chain(["Awaking", "Extreme", "PlusUltra"].map(String::from)).collect();
    f.table
        .keys()
        .filter(|k| !used.contains(k.as_str()) && !plans.contains(k.as_str()) && ["at", "sa"].iter().any(|p| k.starts_with(p)))
        .filter(|k| !moves.iter().any(|m| m.len() > 4 && k.contains(m.as_str())))
        .cloned()
        .collect()
}

/// a clip's length in seconds (its SequenceLength)
fn clip_length(fm: &Fmcli, pl: &str, clip: &str, cs: &[modpaks::Container]) -> anyhow::Result<f32> {
    fn find(v: &serde_json::Value) -> Option<f64> {
        match v {
            serde_json::Value::Object(o) => o.get("SequenceLength").and_then(|x| x.as_f64()).or_else(|| o.values().find_map(find)),
            serde_json::Value::Array(a) => a.iter().find_map(find),
            _ => None,
        }
    }
    let (json, _) = import::clip_files(fm, pl, clip, cs)?;
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&json)?)?;
    find(&v).map(|x| x as f32).ok_or_else(|| anyhow::anyhow!("{clip}: no SequenceLength"))
}

/// a montage by anim-table key, with its clips and their notifies (attack/anim left at 0)
/// attack `a`'s Lua as the sim reads it: the project's copy, else the first script root's (no copy is made)
pub(crate) fn attack_lua(f: &Fighter, a: &data::Attack, p: &Project) -> Option<String> {
    let rel = |who: &str| format!("{}/Script/Character/Player/{who}/Battle/Action/Attack/ActionAttack{}.lua", import::C, a.name);
    let whos: Vec<&str> = std::iter::once(f.pl.as_str()).chain(f.clone_base.as_deref()).collect();
    std::iter::once(p.lua_dir().join(rel(&f.pl)))
        .chain(f.script_roots.iter().flat_map(|r| whos.iter().map(move |w| r.join(rel(w)))))
        .find_map(|c| std::fs::read(c).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// the step's tracking values that would keep a ticked "Step in" from doing anything visible
fn step_in_blockers(proj: &Project, a: &data::Attack, anim: usize) -> Vec<String> {
    let groups = roster::groups(&a.name, &a.anims);
    let Some(air) = groups.iter().find(|g| g.parts.iter().any(|p| p.0 == anim)).map(|g| g.air) else { return Vec::new() };
    let Some(step) = a.anims[anim].step else { return Vec::new() };
    let root = &a.action_param;
    let rows: Vec<&String> = root.as_object().into_iter().flatten().filter(|(k, v)| !k.starts_with("[コメント]") && v.is_object()).map(|(k, _)| k).collect();
    let Some(row) = rows.iter().find(|r| r.as_str() == a.name).or(rows.first()) else { return Vec::new() };
    let file = format!("{}/ActionAttackParam.json", a.db_rel);
    let value = |name: &str| {
        let path = vec![Seg::Key(row.to_string()), Seg::Key(if air { "空中" } else { "地上" }.into()), Seg::Idx(step as usize), Seg::Key("追従".into()), Seg::Key(name.into())];
        proj.edit_for(&file, &path)
            .map(|e| e.new.clone())
            .or_else(|| project::get(root, &path).and_then(project::scalar_text))
            .and_then(|v| v.parse::<f32>().ok())
    };
    let mut out = Vec::new();
    if value("最大速度（水平）") == Some(0.0) {
        out.push("This step's max horizontal tracking speed is 0, so he can't move: raise it (Steps below, 追従).".to_string());
    }
    if let Some(t) = value("移動時間（水平）").filter(|t| *t > 1.0) {
        out.push(format!("This step spreads the move over {t} s, so he creeps: about 0.5 s is normal."));
    }
    out
}

/// montages.txt ops that split part `n` of attack `ai` at `at` (seconds of its untrimmed montage `mo`): the step's
/// lead-in part's anim key plays a copy of the part cut to [start, at], the part plays [at, end]. `lua`: the
/// project's copy of the attack's Lua, if any (a lead-in dropped there must be brought back first)
pub(crate) fn split_part_ops(f: &Fighter, ai: usize, n: usize, mo: &data::Montage, at: f32, tag: &str, lua: &str) -> anyhow::Result<(Vec<zen::MontageOp>, String)> {
    use anyhow::Context;
    let a = f.attacks.get(ai).context("no such attack")?;
    let b = a.anims.get(n).context("no such part")?;
    let Some(lead) = steps::lead_in(lua, &b.func, &b.key) else {
        if lua.contains(" dropped by Moveset Studio") {
            anyhow::bail!("{}: its lead-in part was dropped: revert that in Changes first", b.func);
        }
        anyhow::bail!("{}: {} is not the part a lead-in (TrackingProcess's TrackingAnimId) leads into; split the step's last part", b.func, b.key);
    };
    let (from, to) = mo.trim.unwrap_or((0.0, mo.untrimmed_length()));
    if at - from < 1.0 / data::FPS || to - at < 1.0 / data::FPS {
        anyhow::bail!("put the playhead inside the part, at least one frame from either end");
    }
    let table = format!("/Game/Character/Common/AnimTable/DA_AnimTable_{}", f.pl);
    let cur = mo.path.clone();
    // the game montage the part plays (or, when it already plays a new montage of ours, the one that copies) and its clip
    let (src, clip) = f.new_montages.get(&cur).map(|n| (n.0.clone(), n.1.clone())).unwrap_or((cur.clone(), String::new()));
    let len = f.new_montages.get(&cur).and_then(|n| n.2);
    let dir = src.rsplit_once('/').map(|d| d.0).unwrap_or("/Game");
    let short = lead.as_str();
    let path = format!("{dir}/AM_{short}_{}", if tag.is_empty() { "MyMoveset" } else { tag });
    let r = |x: f32| (x as f64 * 1e4).round() / 1e4;
    let ops = vec![
        zen::MontageOp::New { path: path.clone(), from: src, clip, len },
        zen::MontageOp::Row { table, key: lead.clone(), montage: path.clone() },
        zen::MontageOp::Trim { montage: path, from: r(from), to: r(at) },
        zen::MontageOp::Trim { montage: cur, from: r(at), to: r(to) },
    ];
    let others: Vec<&str> = f.attacks.iter().flat_map(|x| x.anims.iter().map(move |m| (x, m))).filter(|(x, m)| m.key == lead && !(x.name == a.name && m.func == b.func)).map(|(x, _)| x.name.as_str()).collect();
    let mut note = format!("{} split at {:.3}s: {} plays up to there, {} from there", a.name, at, short, b.key.rsplit("::").next().unwrap_or(&b.key));
    if !others.is_empty() {
        note.push_str(&format!("; {short} also plays in {}", others.join(", ")));
    }
    Ok((ops, note))
}

/// what a split at the playhead writes: `after` (the default) keeps the part on [start, cut] and adds a new part on
/// [cut, end] that plays right after it in the same step (a free anim-table row, steps::split_after in the Lua);
/// otherwise the step's lead-in part is replaced by [start, cut] (split_part_ops)
pub(crate) struct SplitPlan {
    pub ops: Vec<zen::MontageOp>,
    /// the project's Lua copy as it is to be written (None: the Lua stays)
    pub lua: Option<String>,
    pub note: String,
}

/// tools/moveset-studio/known_tables.txt: anim tables other projects (Deluxe) ship, `<pak> <PlNN>` per line, so an
/// export warns when one of them isn't installed here
pub(crate) fn known_tables_file() -> PathBuf {
    project::tools_dir().unwrap_or_default().join("moveset-studio/known_tables.txt")
}

/// is `k` a Studio dx key (`dx` + 3 digits + `_`): a new anim-table row with its own montage (DX_ENTRIES_PLAN.md)
pub(crate) fn dx_num(k: &str) -> Option<u32> {
    let k = k.rsplit("::").next().unwrap_or(k);
    let d = k.strip_prefix("dx")?;
    (d.len() > 4 && d.as_bytes()[3] == b'_' && d[..3].bytes().all(|b| b.is_ascii_digit())).then(|| d[..3].parse().ok()).flatten()
}

/// why a victim part gets no dx key (a laptop log: EnumRedirect "to invalid EBattleAnimId", nothing plays)
pub(crate) fn victim_split_why(key: &str) -> String {
    format!("{key} is a victim part: the opponent plays it through EBattleAnimId, which can't take a new (dx) key. No split; edit this montage or Replace its clip, which repoints the vanilla {key} row")
}

/// dx rows of the project whose montage is a victim's (a dm* montage, or a new one copying one): the dx key can't
/// reach the opponent (EBattleAnimId), so the anim plays nothing there. One line each
pub(crate) fn dx_victim_rows(ops: &[zen::MontageOp]) -> Vec<String> {
    let dm = |path: &str| path.rsplit('/').next().is_some_and(|n| steps::victim_key(n.strip_prefix("AM_").unwrap_or(n)));
    ops.iter()
        .filter_map(|o| match o {
            zen::MontageOp::Row { key, montage, .. } if dx_num(key).is_some() => {
                let from = ops.iter().find_map(|x| match x {
                    zen::MontageOp::New { path, from, .. } if path == montage => Some(from.as_str()),
                    _ => None,
                });
                (dm(montage) || from.is_some_and(dm)).then(|| format!("{key} plays a victim montage ({}): {}", from.unwrap_or(montage), steps::VICTIM_WHY))
            }
            _ => None,
        })
        .collect()
}

/// the new anim key for a part split off part `n` of attack `ai`: `dx` + the next number after every dx key of the
/// fighter's table and this project's rows + `_<Move><part>` (ASCII). Never a vanilla key's name. And the montage it
/// gets: `/Game/Character/Player/<Pl>/Animation/DXP_<Pl>_<key>`, one package per key
pub(crate) fn dx_key(f: &Fighter, ops: &[zen::MontageOp], ai: usize, n: usize) -> Option<(String, String)> {
    let a = f.attacks.get(ai)?;
    let used = f.table.keys().cloned().chain(ops.iter().filter_map(|o| match o {
        zen::MontageOp::Row { key, .. } => Some(key.clone()),
        _ => None,
    }));
    let next = used.filter_map(|k| dx_num(&k)).max().map(|x| x + 1).unwrap_or(0);
    if next > 999 {
        return None;
    }
    let mv: String = a.name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let key = format!("dx{next:03}_{}{}", if mv.is_empty() { "Move" } else { &mv }, n + 2);
    let path = format!("/Game/Character/Player/{}/Animation/DXP_{}_{key}", f.pl, f.pl);
    Some((key, path))
}

/// a one-line account of what splitting part `n` of attack `ai` would do, for the menu, before anything is written
pub(crate) fn split_preview(f: &Fighter, ai: usize, n: usize, after: bool, lua: &str, ops: &[zen::MontageOp]) -> String {
    let Some(a) = f.attacks.get(ai) else { return String::new() };
    let Some(b) = a.anims.get(n) else { return String::new() };
    let row = format!("DA_AnimTable_{}", f.pl);
    if after && steps::victim_key(&b.key) {
        return victim_split_why(&b.key);
    }
    if after {
        match dx_key(f, ops, ai, n) {
            Some((k, _)) => format!("keeps {} up to the playhead; adds a new part {k} (a new {row} row with its own montage) for the rest, played right after it in {} (the project's Lua copy)", b.key, b.func),
            None => format!("{row} has no dx number left (dx999 used)"),
        }
    } else {
        match steps::lead_in(lua, &b.func, &b.key) {
            Some(l) => format!("REPLACES the lead-in part {l} ({row} row {l} gets a new montage) with this clip up to the playhead; {} plays from it", b.key),
            None => format!("{} has no lead-in part before {}", b.func, b.key),
        }
    }
}

/// montages.txt ops + Lua for a "new part after" split of part `n` at `at` (seconds of its untrimmed montage `mo`)
pub(crate) fn split_after_plan(f: &Fighter, ai: usize, n: usize, mo: &data::Montage, at: f32, ops_now: &[zen::MontageOp], lua: &str) -> anyhow::Result<SplitPlan> {
    use anyhow::Context;
    let a = f.attacks.get(ai).context("no such attack")?;
    let b = a.anims.get(n).context("no such part")?;
    let (from, to) = mo.trim.unwrap_or((0.0, mo.untrimmed_length()));
    if at - from < 1.0 / data::FPS || to - at < 1.0 / data::FPS {
        anyhow::bail!("put the playhead inside the part, at least one frame from either end");
    }
    if steps::victim_key(&b.key) {
        anyhow::bail!("{}", victim_split_why(&b.key));
    }
    let (new, path) = dx_key(f, ops_now, ai, n).with_context(|| format!("DA_AnimTable_{} has no dx number left", f.pl))?;
    let prefix = steps::anim_prefix(lua).context("the Lua names no anim id prefix (E..AnimationId::)")?;
    let (out, lnote) = steps::split_after(lua, &b.func, &b.key, &new, &prefix)?;
    let table = format!("/Game/Character/Common/AnimTable/DA_AnimTable_{}", f.pl);
    let cur = mo.path.clone();
    let (src, clip) = f.new_montages.get(&cur).map(|n| (n.0.clone(), n.1.clone())).unwrap_or((cur.clone(), String::new()));
    let len = f.new_montages.get(&cur).and_then(|n| n.2);
    let r = |x: f32| (x as f64 * 1e4).round() / 1e4;
    let ops = vec![
        zen::MontageOp::New { path: path.clone(), from: src, clip, len },
        zen::MontageOp::Row { table, key: new.clone(), montage: path.clone() },
        zen::MontageOp::Trim { montage: path, from: r(at), to: r(to) },
        zen::MontageOp::Trim { montage: cur, from: r(from), to: r(at) },
    ];
    let note = format!("{} split at {at:.3}s: {} plays up to there, the new part {new} (a new anim-table row) from there ({lnote})", a.name, b.key);
    Ok(SplitPlan { ops, lua: Some(out), note })
}

/// undoing a split: the split-off part goes (its new montage, anim-table row, trim, and its play in the Lua chain)
/// and the part it came from plays both halves again
pub(crate) struct Unsplit {
    /// the part that stays, and the trim it gets (None: the whole montage)
    pub keep: String,
    pub trim: Option<(f64, f64)>,
    /// the montage that goes, and the anim key that played it
    pub drop: String,
    pub drop_trim: (f64, f64),
    pub key: Option<String>,
}

/// the split `cur` is half of: the other half is a montage copying the same source whose trim meets cur's. Of the
/// two, the one made later goes. `full`: the untrimmed length
pub(crate) fn unsplit_of(ops: &[zen::MontageOp], cur: &str, full: f64) -> Option<Unsplit> {
    use zen::MontageOp as O;
    let trim_in = |m: &str| {
        ops.iter().find_map(|o| match o {
            O::Trim { montage, from, to } if montage == m => Some((*from, *to)),
            _ => None,
        })
    };
    let made = |m: &str| ops.iter().position(|o| matches!(o, O::New { path, .. } if path == m)).map(|i| i as i64).unwrap_or(-1);
    let src = ops.iter().find_map(|o| match o {
        O::New { path, from, .. } if path == cur => Some(from.clone()),
        _ => None,
    });
    let src = src.unwrap_or_else(|| cur.to_string());
    // a half that lost its trim (it plays the whole montage) still pairs, with a half that reaches an end of it
    let lost = trim_in(cur).is_none();
    let ct = trim_in(cur).unwrap_or((0.0, full));
    // the other half is the copy whose trim is nearest cur's (they meet, unless a later trim left a gap)
    let dist = |t: (f64, f64)| (ct.1 - t.0).abs().min((t.1 - ct.0).abs());
    let halves = std::iter::once(src.clone()).chain(ops.iter().filter_map(|o| match o {
        O::New { path, from, .. } if *from == src => Some(path.clone()),
        _ => None,
    }));
    let (other, ot) = halves
        .filter(|m| m != cur)
        .filter_map(|m| trim_in(&m).map(|t| (m, t)))
        .filter(|(_, t)| !lost || t.0 < 1e-3 || t.1 > full - 1e-3)
        .min_by(|a, b| dist(a.1).partial_cmp(&dist(b.1)).unwrap_or(std::cmp::Ordering::Equal).then(made(&b.0).cmp(&made(&a.0))))?;
    let ((keep, _), (drop, dt)) = if made(&other) > made(cur) { ((cur.to_string(), ct), (other, ot)) } else { ((other, ot), (cur.to_string(), ct)) };
    if made(&drop) < 0 {
        return None;
    }
    let (a, b) = (ct.0.min(ot.0), ct.1.max(ot.1));
    let trim = (a > 1e-4 || b < full - 1e-4).then_some((a, b));
    let key = ops.iter().find_map(|o| match o {
        O::Row { key, montage, .. } if *montage == drop => Some(key.clone()),
        _ => None,
    });
    Some(Unsplit { keep, trim, drop, drop_trim: dt, key })
}

impl Unsplit {
    /// montages.txt without the dropped half, the kept half's trim joined
    pub fn ops(&self, ops: &[zen::MontageOp]) -> Vec<zen::MontageOp> {
        use zen::MontageOp as O;
        let mut out: Vec<O> = ops
            .iter()
            .filter(|o| match o {
                O::New { path, .. } => *path != self.drop,
                O::Trim { montage, .. } => *montage != self.drop && *montage != self.keep,
                O::Row { montage, .. } | O::LuaEnded { montage } => *montage != self.drop,
                O::Clip(_) => true,
            })
            .cloned()
            .collect();
        if let Some((from, to)) = self.trim {
            zen::put_montage_op(&mut out, O::Trim { montage: self.keep.clone(), from, to });
        }
        out
    }

    /// the Lua without the dropped part's play (None: the Lua doesn't chain it, e.g. a lead-in split)
    pub fn lua(&self, lua: &str) -> Option<anyhow::Result<(String, String)>> {
        let k = self.key.as_deref()?;
        (lua.contains(steps::SPLIT_MARK) && lua.contains(&format!("::{k}\""))).then(|| steps::unsplit(lua, k))
    }

    pub fn describe(&self) -> String {
        format!(
            "{} ({}{:.3}-{:.3}s) goes; {} plays {}",
            import::slug(&self.drop),
            self.key.as_deref().map(|k| format!("row {k}, ")).unwrap_or_default(),
            self.drop_trim.0,
            self.drop_trim.1,
            import::slug(&self.keep),
            self.trim.map(|(a, b)| format!("{a:.3}-{b:.3}s")).unwrap_or("the whole montage".into())
        )
    }
}

/// split parts whose trims went missing or don't line up. A split part is a project copy of a montage that has a
/// trim, or whose anim key the project's Lua plays in a split chain; it and every other part of that montage must
/// keep a trim, or a part plays the whole montage and its motion plays twice
/// timing.txt entries that remove an AN_AnimEnd from a montage Studio writes (a new or trimmed one): the part never
/// finishes in the game (fighters get no AN_AnimEnd added). Indices into p.timing
pub(crate) fn end_marker_removals(p: &Project) -> Vec<usize> {
    use zen::MontageOp as O;
    let ops = p.montage_ops();
    // a part ticked "ended by Lua" has no AN_AnimEnd on purpose
    let ticked = |m: &str| ops.iter().any(|o| matches!(o, O::LuaEnded { montage } if montage == m));
    let ours = |m: &str| !ticked(m) && ops.iter().any(|o| matches!(o, O::New { path, .. } | O::Trim { montage: path, .. } if path == m));
    p.timing.iter().enumerate().filter(|(_, t)| t.removed && t.clip.is_empty() && t.name == "AN_AnimEnd" && ours(&t.montage)).map(|(i, _)| i).collect()
}

/// "Repair end markers": put back every AN_AnimEnd end_marker_removals finds (a retime stays); returns how many
pub(crate) fn repair_end_markers(p: &mut Project) -> usize {
    let mut fix: Vec<project::Timing> = end_marker_removals(p).into_iter().map(|i| p.timing[i].clone()).collect();
    for e in &mut fix {
        e.removed = false;
    }
    let n = fix.len();
    for e in fix {
        p.set_timing(e);
    }
    n
}

pub(crate) fn split_trim_issues(p: &Project) -> Vec<String> {
    use zen::MontageOp as O;
    let ops = p.montage_ops();
    let lua: String = p.lua_files(None).iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect::<Vec<_>>().join("\n");
    let chained = |k: &str| lua.lines().any(|l| l.contains(steps::SPLIT_MARK) && l.contains(&format!("::{k}\"")));
    let trim_in = |m: &str| {
        ops.iter().find_map(|o| match o {
            O::Trim { montage, from, to } if montage == m => Some((*from, *to)),
            _ => None,
        })
    };
    let key_of = |m: &str| {
        ops.iter().find_map(|o| match o {
            O::Row { key, montage, .. } if montage == m => Some(key.clone()),
            _ => None,
        })
    };
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for o in &ops {
        if let O::New { path, from, .. } = o {
            if trim_in(path).is_some() || key_of(path).is_some_and(|k| chained(&k)) {
                groups.entry(from.clone()).or_default().push(path.clone());
            }
        }
    }
    let mut out = Vec::new();
    for (src, copies) in groups {
        let mut parts: Vec<(String, (f64, f64))> = Vec::new();
        for m in std::iter::once(&src).chain(&copies) {
            match trim_in(m) {
                Some(t) => parts.push((m.clone(), t)),
                None => out.push(format!(
                    "{}: {} has no trim, so it plays the whole montage and the other parts' motion plays twice: set its trim again, or Unsplit it",
                    import::slug(m),
                    if *m == src { "the first part of a split".to_string() } else { format!("a part split from {}", import::slug(&src)) }
                )),
            }
        }
        parts.sort_by(|a, b| a.1 .0.partial_cmp(&b.1 .0).unwrap_or(std::cmp::Ordering::Equal));
        for w in parts.windows(2) {
            let ((a, ta), (b, tb)) = (&w[0], &w[1]);
            if (ta.1 - tb.0).abs() > 1e-3 {
                let (what, x, y) = if ta.1 < tb.0 { ("a gap", ta.1, tb.0) } else { ("an overlap", tb.0, ta.1) };
                out.push(format!(
                    "{} ends at {:.4}s but {} starts at {:.4}s: {what}, {x:.4}-{y:.4}s of {} plays {}",
                    import::slug(a),
                    ta.1,
                    import::slug(b),
                    tb.0,
                    import::slug(&src),
                    if ta.1 < tb.0 { "in neither part" } else { "twice" }
                ));
            }
        }
    }
    for i in end_marker_removals(p) {
        out.push(format!(
            "{}: its AN_AnimEnd is removed, so the part never finishes in the game: Repair end markers (CLI --repair-ends) puts it back",
            import::slug(&p.timing[i].montage)
        ));
    }
    out
}

/// dx lead-ins (a dx key as TrackingProcess's TrackingAnimId in the project's Lua). Deluxe's Q1, read statically from
/// exe 25569308 and not yet live-tested: tracking ends on the montage's AN_AnimEnd (finish case 6, BaseSlot) and a
/// notify of the vanilla lead-in raises the tracking start wait flag, so the dx montage must carry the vanilla
/// lead-in's WHOLE notify track. Flags a dx lead-in that copies another montage, or drops or adds notifies.
/// (issues, static-only notes)
pub(crate) fn dx_lead_issues(f: &Fighter, p: &Project) -> (Vec<String>, Vec<String>) {
    let (mut out, mut notes) = (Vec::new(), Vec::new());
    let pd = p.lua_dir();
    for a in &f.attacks {
        let rel = |who: &str| format!("{}/Script/Character/Player/{who}/Battle/Action/Attack/ActionAttack{}.lua", import::C, a.name);
        let Ok(ours) = std::fs::read_to_string(pd.join(rel(&f.pl))) else { continue };
        let whos: Vec<&str> = std::iter::once(f.pl.as_str()).chain(f.clone_base.as_deref()).collect();
        let base = f.script_roots.iter().filter(|r| **r != pd).flat_map(|r| whos.iter().map(move |w| r.join(rel(w)))).find_map(|c| std::fs::read_to_string(c).ok()).unwrap_or_default();
        let (o, n) = dx_lead_check(&ours, &base, &f.table, &f.new_montages, p);
        out.extend(o);
        notes.extend(n);
    }
    (out, notes)
}

/// dx_lead_issues for one attack: `ours` the project's Lua, `base` the game's; `table` the anim table with the
/// project's rows, `new_montages` the project's new montages (path -> the montage it copies, ..)
pub(crate) fn dx_lead_check(ours: &str, base: &str, table: &BTreeMap<String, String>, new_montages: &BTreeMap<String, (String, String, Option<f64>)>, p: &Project) -> (Vec<String>, Vec<String>) {
    let (mut out, mut notes) = (Vec::new(), Vec::new());
    let src_of = |m: &str| new_montages.get(m).map(|n| n.0.clone()).unwrap_or_else(|| m.to_string());
    let theirs = steps::tracking_calls(base);
    let ours = steps::tracking_calls(ours);
    let ops = p.montage_ops();
    for (i, (func, hit, lead)) in ours.iter().enumerate() {
        let Some(lead) = lead.as_deref().filter(|l| dx_num(l).is_some()) else { continue };
        notes.push(format!("{func}: dx lead-in {lead} is from a static read of the game (TrackingProcess plays it like PlayAnimation), not yet tested in game"));
        let Some(m) = table.get(lead) else {
            out.push(format!("{func}: dx lead-in {lead} has no anim-table row"));
            continue;
        };
        // the vanilla lead-in it replaces: the same step's in the game's Lua (same hit part, else the same call)
        let same_fn: Vec<_> = theirs.iter().filter(|t| t.0 == *func).collect();
        let k = ours[..i].iter().filter(|t| t.0 == *func).count();
        let van = same_fn.iter().find(|t| t.1 == *hit).or(same_fn.get(k)).and_then(|t| t.2.clone());
        let Some(van) = van else {
            out.push(format!("{func}: dx lead-in {lead} replaces no lead-in of the game's Lua (it had nil there): no vanilla notify track to copy"));
            continue;
        };
        let Some(vm) = table.get(&van) else { continue };
        let (src, vsrc) = (src_of(m), src_of(vm));
        if src != vsrc {
            out.push(format!(
                "{func}: dx lead-in {lead} copies {}, not the vanilla lead-in {van} ({}): it needs that montage's whole notify track (AN_AnimEnd ends tracking, another notify starts it)",
                import::slug(&src),
                import::slug(&vsrc)
            ));
        }
        let trim = ops.iter().find_map(|o| match o {
            zen::MontageOp::Trim { montage, from, to } if montage == m => Some((*from, *to)),
            _ => None,
        });
        if let Some((a, b)) = trim {
            out.push(format!("{func}: dx lead-in {lead} is trimmed to {a:.4}-{b:.4}s: the notifies outside the trim are cut (--show lists them as CUT), so it lacks part of the vanilla lead-in's notify track"));
        }
        let gone: Vec<&str> = p.timing.iter().filter(|t| t.removed && t.montage == *m).map(|t| t.name.as_str()).collect();
        if !gone.is_empty() {
            out.push(format!("{func}: dx lead-in {lead} has notifies removed ({}): it needs the vanilla lead-in's whole notify track", gone.join(", ")));
        }
        let added: Vec<&str> = p.notifies.iter().filter(|n| n.montage == *m).map(|n| n.name.as_str()).collect();
        if !added.is_empty() {
            out.push(format!("{func}: dx lead-in {lead} has notifies added ({}): its notify track differs from the vanilla lead-in's", added.join(", ")));
        }
    }
    (out, notes)
}

fn load_montage(fm: &Fmcli, f: &Fighter, key: &str, log: &dyn Fn(String)) -> anyhow::Result<Move> {
    let path = f.table.get(key).ok_or_else(|| anyhow::anyhow!("{key}: {}", roster::missing_anim(key)))?;
    // a new montage of the project: the montage it copies, refit below to the clip it plays instead
    let new = f.new_montages.get(path);
    let src = new.map(|n| &n.0).unwrap_or(path);
    log(format!("montage {}", import::slug(path)));
    let mut montage = match modpaks::mod_json(fm, &f.containers, &f.pl, "am", src)? {
        Some(j) => {
            let c = modpaks::owner(&f.containers, src).map(|c| c.name.as_str()).unwrap_or("?");
            log(format!("montage read from {c}: {}", j.display()));
            // a mod's montage, read on its own mount: imports outside its container (the clips) read as null, so
            // take them from the game-wide mount (the same montage when the mod adds it, else the vanilla one)
            let mut m = data::read_montage(&j)?;
            let need_clips = m.segments.iter().any(|s| s.clip_path.is_empty());
            let need_refs = m.notifies.iter().any(|n| data::has_null_ref(&n.props));
            if need_clips || need_refs {
                match import::montage_json(fm, &f.pl, src).and_then(|j| data::read_montage(&j)) {
                    Ok(v) => {
                        for (s, vs) in m.segments.iter_mut().zip(&v.segments) {
                            if s.clip_path.is_empty() {
                                s.clip_path = vs.clip_path.clone();
                            }
                        }
                        // the same for notify settings: an effect notify's PSTemplate / NiagaraSystem lives in another
                        // pak (the mod's FX pak, or the game's), so it reads as null here
                        let filled = data::fill_null_refs(&mut m.notifies, &v.notifies);
                        if filled > 0 {
                            log(format!("{filled} notify settings read from the game-wide mount (assets outside the mod's pak)"));
                        }
                    }
                    Err(e) if !need_clips => log(format!("notify settings with null assets kept; the game-wide read failed: {e:#}")),
                    Err(e) => return Err(e),
                }
            }
            m
        }
        None => {
            let j = import::montage_json(fm, &f.pl, src)?;
            log(format!("montage read from the game-wide mount (no mod container holds it): {}", j.display()));
            data::read_montage(&j)?
        }
    };
    let mut warnings = Vec::new();
    if let Some((from, clip, len)) = new.filter(|n| !n.1.is_empty()) {
        // as zen::new_montage writes it: the one segment plays the whole new clip, the length and sections refit
        if montage.segments.len() != 1 {
            anyhow::bail!("{}: copies {from}, which plays {} clips (a template needs one)", import::slug(path), montage.segments.len());
        }
        let clen = match len {
            Some(l) => *l as f32,
            None => match f.studio_clips.get(clip) {
                Some(op) => animseq::load(std::path::Path::new(""), op, &animseq::skeleton(fm)?)?.0.seconds() as f32,
                None => clip_length(fm, &f.pl, clip, &f.containers)?,
            },
        };
        let s = &mut montage.segments[0];
        s.clip_path = clip.clone();
        s.anim_end = clen;
        let mlen = (clen - s.anim_start).max(0.0) / s.rate.abs().max(1e-6);
        let old = montage.length;
        montage.length = mlen;
        for sec in montage.sections.iter_mut() {
            sec.1 = sec.1.min(mlen);
        }
        let late = montage.notifies.iter().filter(|n| n.t > mlen + 1e-4).count();
        warnings.push(format!(
            "plays the clip {} with {}'s timeline ({mlen:.3}s, was {old:.3}s){}",
            clip.rsplit('/').next().unwrap_or(clip),
            from.rsplit('/').next().unwrap_or(from),
            if late > 0 { format!(": {late} notify(s) start past its end") } else { String::new() }
        ));
    }
    montage.path = path.clone();
    let mut notifies = montage.notifies.clone();
    let mut clips = Vec::new();
    for (si, seg) in montage.segments.iter().enumerate() {
        log(format!("clip {}", seg.clip_name()));
        if let Some(op) = f.studio_clips.get(&seg.clip_path) {
            // a clip of the project (no cooked copy yet): its file, as export will cook it
            let a = animseq::skeleton(fm).and_then(|s| animseq::load(std::path::Path::new(""), op, &s).map(|(c, _)| animseq::preview_anim(&c, &s)));
            match a {
                Ok(a) => {
                    let m = f.skel.track_map(&a);
                    clips.push(Clip { seg: seg.clone(), anim: Some((a, m)) });
                }
                Err(e) => {
                    warnings.push(format!("{}: {e:#}", seg.clip_name()));
                    clips.push(Clip { seg: seg.clone(), anim: None });
                }
            }
            continue;
        }
        match import::clip_files(fm, &f.pl, &seg.clip_path, &f.containers) {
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
        warnings.push(ANIM_SPEED_WARN.into());
    }
    Ok(Move { attack: 0, anim: 0, montage, notifies, clips, warnings })
}

/// the montage-load note for ANS_AnimSpeed windows that keep the class default; the Quick panel shows it as a hover
/// mark on the Animation line, not a line of its own (it's on most moves)
pub const ANIM_SPEED_WARN: &str = "some ANS_AnimSpeed values are the class default (unknown): counted as 1.0";

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        add_cjk_font(&cc.egui_ctx);
        let (tx, rx) = channel();
        let fm = Fmcli::from_env();
        let view = ViewPrefs::load(&fm.cache);
        // which GPU path draws the viewport (Vulkan on Linux, normally Vulkan on Windows too; DX12 compiles the
        // translated effect shaders with FXC), and whether effect shaders can be decompressed at all
        if let Some(rs) = cc.wgpu_render_state.as_ref() {
            let i = rs.adapter.get_info();
            eprintln!("gpu: {} ({:?}, {} {})", i.name, i.backend, i.driver, i.driver_info);
        }
        match crate::matshader::oodle_path(&fm) {
            Some(p) => eprintln!("oodle: {}", p.display()),
            None => eprintln!("oodle: not found (effect materials draw with stand-ins; set MS_OODLE)"),
        }
        App {
            fmcli_path: fm.exe.to_string_lossy().into_owned(),
            paks_path: fm.paks.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
            fm,
            pl: std::env::args().nth(1).unwrap_or_else(|| "Pl02".into()),
            fighters: Vec::new(),
            modded: Default::default(),
            db_view: None,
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
            victim_mesh_for: None,
            victim_skinned: Vec::new(),
            show_hitboxes: view.hitboxes,
            game_look: view.look,
            // MS_AUTOSHOT_SETTINGS=1: tests shoot the Settings window open (=setup / =updates: that page). On a first
            // run (no settings file yet) with something Studio needs missing, it opens on Setup
            settings_open: std::env::var_os("MS_AUTOSHOT_SETTINGS").is_some() || first_run_setup(),
            settings_page: match std::env::var("MS_AUTOSHOT_SETTINGS").as_deref() {
                Ok("setup") => 1,
                Ok("updates") => 2,
                Ok(_) => 0,
                Err(_) => if first_run_setup() { 1 } else { 0 },
            },
            setup: Default::default(),
            updates: Default::default(),
            update_start_done: false,
            install_check: None,
            install_check_started: false,
            settings_vals: settings::KEYS.iter().map(|k| (k.0.to_string(), settings::saved(k.0).unwrap_or_default())).collect(),
            cam_follow: view.follow,
            show_changes: view.changes,
            show_results: view.results,
            list_shown: None,
            cam_anchor: None,
            view_saved: view,
            show_effects: true,
            play_sounds: false,
            gif: None,
            gif_fps: 30.0,
            gif_width: 480,
            gif_status: String::new(),
            gif_last: None,
            fx_runs: HashMap::new(),
            casc_runs: HashMap::new(),
            fx_edited: HashMap::new(),
            show_fx_markers: false,
            fx_handle: None,
            picker: None,
            repick: None,
            notice: None,
            copy_ui: None,
            lua_edit: None,
            changes_all: false,
            export_chars: Default::default(),
            export_one_pak: false,
            chars_memo: (String::new(), BTreeMap::new()),
            stale_fx: (String::new(), None),
            face: HashMap::new(),
            animrow: AnimRowUi::default(),
            aura_tpl: (String::new(), None),
            quick_fd: None,
            quick_fd_want: String::new(),
            saves: 0,
            trim_edit: None,
            split_issues: (u64::MAX, Vec::new()),
            git: GitUi::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            undo_base: None,
            project_dir: default_project_dir().to_string_lossy().into_owned(),
            project: Project::open_or_new(&default_project_dir()).expect("project"),
            dirty: false,
            want_clone: None,
            want_add: None,
            autoshot_do: None,
            drop_warn: HashMap::new(),
            reload: false,
            terms: Terms::load(),
            export_status: String::new(),
            drag: None,
            tl_advanced: false,
            tl_folded: Default::default(),
            tint_reach: Default::default(),
            tl_zoom: 1.0,
            tl_off: 0.0,
            full: false,
            step_tab: Default::default(),
            autoshot: std::env::var("MS_AUTOSHOT").ok().and_then(|v| {
                let p: Vec<&str> = v.splitn(4, ':').collect();
                // anim "db": the move's values-only view
                // anim "gN": the move list's Nth step, opened as a click opens it
                let ni = match p.get(1)? {
                    &"db" => usize::MAX,
                    g if g.starts_with('g') => AUTOSHOT_GROUP + g[1..].parse::<usize>().ok()?,
                    x => x.parse().ok()?,
                };
                Some((p.first()?.to_string(), ni, p.get(2)?.parse().ok()?, p.get(3)?.to_string(), 0))
            }),
            // MS_AUTOSHOT_SIM=<frame>: the autoshot shows that training-stage frame instead
            sim_on: std::env::var_os("MS_AUTOSHOT_SIM").is_some(),
            sim: None,
            sim_gen: 0,
            sim_f: 0.0,
            // MS_AUTOSHOT_LOOP=<in>-<out> (1-based frames): autoshots with that loop set
            sim_loop: {
                let mut l = simview::SimLoop::default();
                let span = std::env::var("MS_AUTOSHOT_LOOP").ok().and_then(|v| {
                    let (a, b) = v.split_once('-')?;
                    Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?))
                });
                if let Some((x, y)) = span {
                    l.set_range(x.saturating_sub(1), y.saturating_sub(1));
                }
                l
            },
            // MS_AUTOSHOT_DUMMY="<cm>[,<wall cm>][,guard|air][,tech]": a dummy at that distance (a stage wall, its stance)
            sim_opts: {
                let mut o = sim::Opts::default();
                if let Ok(v) = std::env::var("MS_AUTOSHOT_DUMMY") {
                    let n: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                    let w: Vec<&str> = v.split(',').map(str::trim).collect();
                    if let Some(d) = n.first() {
                        o.target_dist = *d;
                    }
                    let stance = if w.contains(&"guard") { dummy::Stance::Guard } else if w.contains(&"air") { dummy::Stance::Air } else { dummy::Stance::Stand };
                    o.dummy = Some(dummy::DummyOpts { stance, tech: w.contains(&"tech"), wall: n.get(1).copied(), walls: Vec::new() });
                }
                o
            },
            sim_dirty: true,
            sim_busy: false,
            sim_alt: None,
            play_on: false,
            play: None,
            combo_on: false,
            combo: Default::default(),
            play_sync: 0.0,
        }
    }

    /// the installed-exports check in the background: installed.tsv rows whose files are gone (dropped), and Studio
    /// exports built on an older base than a newer mod pak they override (install::stale_check)
    fn run_install_check(&mut self, ctx: &egui::Context) {
        self.install_check_started = true;
        self.install_check = None;
        let (fm, tx, ctx) = (self.fm.clone(), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let mut v = install::prune_missing(&fm.cache);
            v.extend(install::stale_check(&fm, &|s| eprintln!("{s}")));
            let _ = tx.send(Msg::InstallCheck(v));
            ctx.request_repaint();
        });
    }

    /// the selectable roster (game command lists + Deluxe clones), loaded in the background
    fn load_roster(&mut self, ctx: &egui::Context, force: bool) {
        self.fighters = project::fighters(&self.fm);
        if self.fighters.is_empty() {
            self.fighters.push((self.pl.clone(), String::new()));
        }
        let (fm, tx, ctx) = (self.fm.clone(), self.tx.clone(), ctx.clone());
        let fallback: BTreeMap<String, String> = self.fighters.iter().cloned().collect();
        let skip = modpaks::export_prefix(&self.project.name);
        std::thread::spawn(move || {
            let paks = roster::paks_dir(&fm.exe);
            if let Some(p) = &paks {
                let _ = tx.send(Msg::Modded(modpaks::modded_fighters(&modpaks::scan(p, &skip))));
            }
            match roster::roster(&fm, paks.as_deref(), &fallback, force) {
                Ok(v) => {
                    let _ = tx.send(Msg::Roster(v));
                }
                Err(e) => {
                    let _ = tx.send(Msg::Log(format!("roster: {e:#}")));
                }
            }
            ctx.request_repaint();
        });
    }

    fn open(&mut self, ctx: &egui::Context, force: bool) {
        if force {
            self.load_roster(ctx, true);
        }
        self.fm.exe = self.fmcli_path.clone().into();
        let paks = Some(self.paks_path.trim()).filter(|p| !p.is_empty()).map(|p| self.fm.resolve_paks(std::path::Path::new(p)));
        if paks != self.fm.paks {
            // another layer: other fighters, other effects
            self.fm.paks = paks;
            self.fighters.clear();
            self.effects.clear();
            self.fx_runs.clear();
            self.casc_runs.clear();
        }
        let (fm, pl, tx, ctx) = (self.fm.clone(), self.pl.trim().to_string(), self.tx.clone(), ctx.clone());
        let base = Project { edits: Vec::new(), timing: Vec::new(), notifies: Vec::new(), ..self.project.clone() };
        self.busy = true;
        self.mv = None;
        self.db_view = None;
        std::thread::spawn(move || {
            let log = |s: String| {
                let _ = tx.send(Msg::Log(s));
                ctx.request_repaint();
            };
            let r = load_fighter(&fm, &pl, force, Some(&base), &log);
            let _ = tx.send(Msg::Fighter(r));
            ctx.request_repaint();
        });
    }

    fn pick(&mut self, ctx: &egui::Context, attack: usize, anim: usize) {
        let Some(f) = self.fighter.clone() else { return };
        self.db_view = None;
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

    /// ask git how the project stands (`fetch`: ask the remote too), off the UI thread
    fn git_check(&mut self, ctx: &egui::Context, fetch: bool) {
        self.git.checking = true;
        let (dir, tx, ctx) = (self.project.dir.clone(), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = gitsync::state(&dir, fetch).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::GitState(dir, r));
            ctx.request_repaint();
        });
    }

    fn git_run(&mut self, ctx: &egui::Context, what: &'static str) {
        self.save_project();
        self.git.running = Some(what);
        let (dir, name, tx, ctx) = (self.project.dir.clone(), self.project.name.clone(), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = if what == "Pull" { gitsync::pull(&dir, &name) } else { gitsync::push(&dir, &name) };
            let _ = tx.send(Msg::GitDone(dir, what, r.map_err(|e| format!("{e:#}"))));
            ctx.request_repaint();
        });
    }

    fn git_done(&mut self, dir: PathBuf, what: &str, r: Result<gitsync::Outcome, String>) {
        self.git.running = None;
        if dir != self.project.dir {
            return;
        }
        match r {
            Ok(o) => {
                self.status = o.message;
                if o.changed_files {
                    self.reload_pulled();
                }
            }
            Err(e) => {
                self.status = format!("{what} failed");
                self.notice = Some((format!("{what} didn't finish"), e));
            }
        }
        // ask again (locally) on the next frame
        self.git.key.1 = u64::MAX;
    }

    /// files under the project changed on disk: read them again, so nothing stale is saved over them
    fn reload_pulled(&mut self) {
        match Project::open_or_new(&self.project.dir) {
            Ok(p) => self.project = p,
            Err(e) => {
                self.status = format!("pulled, but the project didn't read back: {e:#}");
                return;
            }
        }
        self.dirty = false;
        self.undo.clear();
        self.redo.clear();
        self.undo_base = None;
        self.split_issues.0 = u64::MAX;
        self.chars_memo.0.clear();
        self.combo.loaded_for = None;
        self.saves += 1;
        self.sim_dirty = true;
        self.apply_timing();
        // the open fighter and move load again from the new files
        self.reload = self.fighter.is_some();
    }

    fn git_bar(&mut self, ui: &mut egui::Ui) {
        if !gitsync::is_synced(&self.project.dir) {
            return;
        }
        let ctx = ui.ctx().clone();
        let key = (self.project.dir.clone(), self.saves);
        if self.git.key != key && !self.git.checking && self.git.running.is_none() {
            let new_folder = self.git.key.0 != key.0;
            if new_folder {
                self.git.state = None;
            }
            self.git.key = key;
            self.git_check(&ctx, new_folder);
        }
        let free = !self.busy && !self.reload && !self.git.checking && self.git.running.is_none();
        if ui.add_enabled(free, egui::Button::new("Pull")).on_hover_text("commit your changes here, then bring in the other computer's (nothing is overwritten)").clicked() {
            self.git_run(&ctx, "Pull");
        }
        if ui.add_enabled(free, egui::Button::new("Push")).on_hover_text("save, commit, pull if behind, then send to the project's remote").clicked() {
            self.git_run(&ctx, "Push");
        }
        let (text, tip) = match &self.git.state {
            _ if self.git.checking => ("checking...".to_string(), String::new()),
            Some(Ok(s)) => (s.text(), s.offline.clone().unwrap_or_default()),
            Some(Err(e)) => ("git problem".to_string(), e.clone()),
            None => (String::new(), String::new()),
        };
        if ui.add_enabled(free, egui::Button::new(egui::RichText::new(text).small()).frame(false)).on_hover_text(format!("{tip}\nclick to check the remote again")).clicked() {
            self.git_check(&ctx, true);
        }
    }

    fn save_project(&mut self) {
        if self.dirty {
            self.sim_dirty = true;
            self.saves += 1;
            if let Err(e) = self.project.save() {
                self.status = format!("save failed: {e:#}");
            }
            self.dirty = false;
            // one undo step per save (a drag saves once, on release)
            let now = Snap::take(&self.project);
            if let Some(b) = self.undo_base.take() {
                if !b.same(&now) {
                    self.undo.push(b);
                    if self.undo.len() > 300 {
                        self.undo.remove(0);
                    }
                    self.redo.clear();
                }
            }
            self.undo_base = Some(now);
        }
    }

    /// Ctrl+Z (back = true) / Ctrl+Shift+Z: the project as it was before / after the last saved edit
    fn undo_redo(&mut self, back: bool) {
        self.save_project();
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        let Some(s) = from.pop() else {
            self.status = format!("nothing to {}", if back { "undo" } else { "redo" });
            return;
        };
        let now = Snap::take(&self.project);
        to.push(now.clone());
        let reload = s.restore(&mut self.project, &now);
        if let Err(e) = self.project.save() {
            self.status = format!("save failed: {e:#}");
        }
        self.undo_base = Some(s);
        self.saves += 1;
        self.sim_dirty = true;
        self.apply_timing();
        if reload {
            self.reload = true;
        }
        self.status = format!("{} ({} more)", if back { "undone" } else { "redone" }, if back { self.undo.len() } else { self.redo.len() });
    }

    /// `install`: Export + install (install.rs): numbered to load after every installed mod and copied into the game
    fn export(&mut self, ctx: &egui::Context, install: bool) {
        self.dirty = true;
        self.save_project();
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        let proj = Project::open_or_new(&self.project.dir);
        let fm = self.fm.clone();
        let chars: Option<Vec<String>> = (!self.export_one_pak).then(|| self.export_chars.iter().cloned().collect());
        self.busy = true;
        std::thread::spawn(move || {
            let log = |s: String| {
                let _ = tx.send(Msg::Log(s));
                ctx.request_repaint();
            };
            let r = proj.and_then(|p| export_install(&p, &fm, chars.as_deref(), install, &log));
            let _ = tx.send(Msg::Export(r));
            ctx.request_repaint();
        });
    }

    /// on project open and whenever the Paks the reads come from change: which effect edits no longer resolve
    fn check_stale_fx(&mut self, ctx: &egui::Context) {
        if self.project.fx.is_empty() && self.project.fx_copies.is_empty() {
            return;
        }
        let key = format!("{}|{}|{}", self.project.dir.display(), self.fm.layer().unwrap_or_default(), self.fm.mount_sig());
        if key == self.stale_fx.0 {
            return;
        }
        self.stale_fx = (key.clone(), None);
        let (tx, ctx, fm, p) = (self.tx.clone(), ctx.clone(), self.fm.clone(), self.project.clone());
        std::thread::spawn(move || {
            let r = fxexport::unresolved(&p, &fm, &|_| {}).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::StaleFx(key, r));
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Log(s) => {
                    // the status line, and stderr (the montage/clip reads, export steps)
                    eprintln!("{s}");
                    self.status = s
                }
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
                    self.effects.insert(p, r.unwrap_or_else(FxEntry::Failed));
                }
                Msg::Known(k, list) => {
                    if k == self.animrow.known_for {
                        self.animrow.known = Some(list);
                    }
                }
                Msg::Aura(k, r) => {
                    if k == self.aura_tpl.0 {
                        self.aura_tpl.1 = Some(r);
                    }
                }
                Msg::Face(p, r) => {
                    if let Err(e) = &r {
                        self.status = format!("face preview {}: {e}", import::slug(&p));
                    }
                    if std::env::var_os("MS_AUTOSHOT").is_some() {
                        eprintln!(
                            "face montage {}: {}",
                            import::slug(&p),
                            r.as_ref().map(|c| format!("{} clip(s), {} track(s)", c.len(), c.iter().filter_map(|x| x.anim.as_ref()).map(|(a, _)| a.tracks.len()).sum::<usize>())).unwrap_or_else(|e| e.clone())
                        );
                    }
                    self.face.insert(p, Some(r.map(Arc::new)));
                }
                Msg::StaleFx(k, r) => {
                    if k == self.stale_fx.0 {
                        match r {
                            Ok(u) => {
                                if !u.edits.is_empty() || !u.copies.is_empty() {
                                    self.status = format!(
                                        "{} effect edit(s), {} copy(ies) not found in the files Studio reads (a removed mod?): see Changes",
                                        u.edits.len(),
                                        u.copies.len()
                                    );
                                }
                                self.stale_fx.1 = Some(u);
                            }
                            Err(e) => self.status = format!("effect edit check failed: {e}"),
                        }
                    }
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
                Msg::Modded(m) => self.modded = m,
                Msg::InstallCheck(v) => {
                    for l in &v {
                        eprintln!("install check: {l}");
                    }
                    if !v.is_empty() {
                        self.status = format!("{} (Settings > Installed exports)", v[0]);
                    }
                    self.install_check = Some(v);
                }
                Msg::Source(pl, r) => {
                    if let Some(c) = self.copy_ui.as_mut().filter(|c| c.src_pl == pl) {
                        match r {
                            Ok(f) => c.src = Some(Arc::new(f)),
                            Err(e) => c.error = format!("{e:#}"),
                        }
                    }
                }
                Msg::StepMove(k, anim, r) => self.step_move_loaded(k, anim, *r),
                Msg::GitState(dir, r) => {
                    self.git.checking = false;
                    if dir == self.project.dir {
                        self.git.state = Some(r);
                    }
                }
                Msg::GitDone(dir, what, r) => self.git_done(dir, what, r),
                Msg::QuickFd(k, r) => {
                    if k == self.quick_fd_want {
                        self.quick_fd_want.clear();
                    }
                    self.quick_fd = Some((k, r));
                }
                Msg::Roster(v) => {
                    if !v.is_empty() {
                        self.fighters = v;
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
                Msg::Live(snap) => {
                    if !self.play_on {
                        continue;
                    }
                    let fighter = self.fighter.clone();
                    let opts = self.sim_opts.clone();
                    let snap = *snap;
                    if snap.new_move || self.sim.as_ref().is_none_or(|(a, _)| *a != snap.attack) {
                        let name = match &snap.action {
                            Some(a) => a.clone(),
                            None => fighter.as_ref().and_then(|f| f.attacks.get(snap.attack)).map(|a| a.name.clone()).unwrap_or_default(),
                        };
                        let hp = fighter.as_ref().and_then(|f| {
                            let pl = victim_loaded(f).map(|v| v.pl.clone()).unwrap_or_else(|| f.pl.clone());
                            body_cached(&pl).and_then(|b| b.hp).or_else(|| dummy::hp(&pl))
                        });
                        self.new_sim_gen();
                        self.sim = Some((snap.attack, sim::Run { attack: name, opts, frames: Vec::new(), montages: Vec::new(), calls: Vec::new(), log: Vec::new(), errors: Vec::new(), notes: Vec::new(), end: "live".into(), end_frame: None, shift: None, hits: Vec::new(), hp, free_after: None }));
                        self.sim_alt = None;
                    }
                    if let Some((_, r)) = self.sim.as_mut() {
                        r.montages = snap.montages;
                        r.hits = snap.hits;
                        r.notes = snap.notes;
                        r.frames.push(snap.frame);
                        self.sim_f = (r.frames.len() - 1) as f32;
                    }
                }
                Msg::Combo(gen, m) => self.combo_done(gen, *m),
                Msg::ComboWindow(gen, row, ranges, tried) => {
                    if gen == self.combo.gen {
                        self.combo.win_busy = false;
                        if std::env::var_os("MS_AUTOSHOT_COMBO").is_some() {
                            eprintln!("autoshot combo: window row {}: {}", row + 1, combo::ranges_text(&ranges, &tried));
                        }
                        self.combo.window = Some((row, ranges, tried));
                    }
                }
                Msg::Sim(r) => {
                    self.sim_busy = false;
                    if self.play_on || self.combo_on {
                        continue;
                    }
                    match r {
                        Ok((ai, run, alt)) => {
                            self.status = format!("training stage: {} frames, end: {}", run.frames.len(), run.end);
                            self.sim_f = self.sim_f.min(run.frames.len().saturating_sub(1) as f32);
                            self.sim = Some((ai, run));
                            self.new_sim_gen();
                            self.sim_alt = alt;
                        }
                        Err(e) => {
                            self.status = format!("training stage: {e:#}");
                            self.sim = None;
                        }
                    }
                }
                Msg::Move(r) => {
                    self.busy = false;
                    self.sim_dirty = true;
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

    /// add `nn` to the open move at the playhead (a window keeps its length, clipped to the montage) and select it
    fn add_notify_here(&mut self, mut nn: project::NewNotify) {
        let Some(mv) = self.mv.as_ref() else { return };
        let len = mv.montage.length;
        nn.montage = mv.montage.path.clone();
        nn.t = mv.montage.snap(self.t).clamp(0.0, len);
        if nn.dur > 0.0 {
            nn.dur = nn.dur.min(len - nn.t).max(1.0 / 60.0);
        }
        // stored in untrimmed montage seconds
        nn.t += mv.montage.trim_from();
        self.project.notifies.push(nn);
        let k = self.project.notifies.len() - 1;
        self.apply_timing();
        self.selected = self.mv.as_ref().and_then(|m| m.notifies.iter().position(|n| n.added == Some(k)));
        self.dirty = true;
    }

    /// a copy of notify `i` of the open move at the playhead (an added one keeps its values)
    fn duplicate_notify(&mut self, i: usize) {
        let (Some(mv), Some(f)) = (self.mv.as_ref(), self.fighter.as_ref()) else { return };
        let Some(n) = mv.notifies.get(i) else { return };
        let nn = match n.added.and_then(|k| self.project.notifies.get(k)) {
            Some(a) => Ok(a.clone()),
            None => {
                let id = if n.clip.is_empty() { format!("#{}", n.idx.unwrap_or(0)) } else { format!("{}:{}", n.clip, n.idx.unwrap_or(0)) };
                donor_for(mv, &self.fm.cache, &f.pl, &id)
            }
        };
        match nn {
            Ok(nn) => {
                self.status = format!("{} copied to the playhead", nn.name);
                self.add_notify_here(nn);
            }
            Err(e) => self.status = format!("duplicate: {e:#}"),
        }
    }

    /// the game's notify `i` swapped for an editable copy at the same time (the original removed from this move)
    fn edit_copy(&mut self, i: usize) {
        let (Some(mv), Some(f)) = (self.mv.as_ref(), self.fighter.as_ref()) else { return };
        let Some(n) = mv.notifies.get(i) else { return };
        if n.added.is_some() || n.removed {
            return;
        }
        let mut nn = match donor_for(mv, &self.fm.cache, &f.pl, &game_id(n)) {
            Ok(nn) => nn,
            Err(e) => {
                self.status = format!("edit values: {e:#}");
                return;
            }
        };
        nn.montage = mv.montage.path.clone();
        nn.t = n.t + mv.montage.trim_from();
        nn.dur = n.dur;
        let Some(mut e) = timing_for(mv, i, None) else { return };
        e.removed = true;
        self.project.set_timing(e);
        self.status = format!("{}: an editable copy took its place", nn.name);
        self.project.notifies.push(nn);
        let k = self.project.notifies.len() - 1;
        self.apply_timing();
        self.selected = self.mv.as_ref().and_then(|m| m.notifies.iter().position(|n| n.added == Some(k)));
        self.dirty = true;
    }

    /// a value changed on the game's notify `i` (its editor built on `donor_for`): swap in the editable copy, then
    /// put the change on it, keeping the copy's montage and timing; Pick... opens the picker on the copy
    fn game_value_set(&mut self, i: usize, np: Option<project::NewNotify>, pick: Option<(notifyui::PickKind, String)>) {
        self.edit_copy(i);
        let Some(k) = self.selected.and_then(|s| self.mv.as_ref().and_then(|m| m.notifies.get(s))).and_then(|n| n.added) else { return };
        if let (Some(np), Some(a)) = (np, self.project.notifies.get_mut(k)) {
            a.params = np.params;
            self.apply_timing();
            self.dirty = true;
        }
        if let Some((kind, key)) = pick {
            self.picker = Some(notifyui::Picker::new(kind, k, key));
        }
    }

    /// set placement values (`LocationOffset.X` = "12.5", ...) on effect notify `i` of the open move; the game's own
    /// notify is swapped for an editable copy first (as Edit values does), so the first drag makes the copy
    fn set_placement(&mut self, i: usize, sets: &[(String, String)]) {
        let Some(n) = self.mv.as_ref().and_then(|m| m.notifies.get(i)) else { return };
        let k = match n.added {
            Some(k) => Some(k),
            None => {
                self.edit_copy(i);
                self.selected.and_then(|s| self.mv.as_ref().and_then(|m| m.notifies.get(s))).and_then(|n| n.added)
            }
        };
        let Some(a) = k.and_then(|k| self.project.notifies.get_mut(k)) else { return };
        for (p, v) in sets {
            a.params.retain(|(k, _)| k != p);
            // back at the copied notify's own value: no edit
            let own = project::get(&a.props, &project::parse_path(p)).and_then(project::scalar_text);
            if own.as_deref() != Some(v.as_str()) {
                a.params.push((p.clone(), v.clone()));
            }
        }
        self.apply_timing();
        self.dirty = true;
    }

    /// drop the placement edits of added / copied effect notify `i` (back to the values it was copied with)
    fn revert_placement(&mut self, i: usize) {
        let Some(k) = self.mv.as_ref().and_then(|m| m.notifies.get(i)).and_then(|n| n.added) else { return };
        if let Some(a) = self.project.notifies.get_mut(k) {
            a.params.retain(|(k, _)| !placement_key(k));
        }
        self.apply_timing();
        self.dirty = true;
    }

    /// a new notify of `class` at the playhead (the cached fighters' plainest), selected; an effect or sound opens
    /// the picker for what it plays
    fn add_class_here(&mut self, class: &str) {
        // `ANS_AnimSpeed#slow`: a class with a preset (notifyui::LANES)
        let (class, preset) = class.split_once('#').unwrap_or((class, ""));
        note_project(&self.project);
        let Some(d) = plainest(catalog(&self.fm.cache), class, &self.pl).cloned() else {
            self.status = format!("no {class} in the cached fighters' moves to copy (open a fighter that has one)");
            return;
        };
        let mut nn = project::NewNotify { montage: String::new(), donor: d.asset, donor_idx: d.idx, name: d.name, t: 0.0, dur: d.dur.max(0.0), props: d.props, params: Vec::new() };
        match preset {
            // slow motion: the window keeps the donor's length; hit-stop: one game frame, the montage nearly standing
            "slow" => nn.params.push(("Speed".into(), notifyui::SLOW_SPEED.to_string())),
            "stop" => {
                nn.params.push(("Speed".into(), notifyui::STOP_SPEED.to_string()));
            }
            _ => {}
        }
        self.add_notify_here(nn);
        let k = self.project.notifies.len() - 1;
        if preset == "stop" {
            // one game frame at that speed is far under a montage frame, which add_notify_here would round up to
            if let Some(a) = self.project.notifies.get_mut(k) {
                a.dur = 1.0 / data::FPS * notifyui::STOP_SPEED;
            }
            self.apply_timing();
        }
        let Some(a) = self.project.notifies.get(k) else { return };
        let pick = param_leaves(&a.shown_props()).into_iter().find_map(|(key, _)| {
            let last = key.rsplit('.').next().unwrap_or(&key).to_string();
            if key.contains('[') {
                return None;
            }
            notifyui::effect_key(&a.name, &key).map(|kind| (kind, key.clone())).or((last == "SoundName").then(|| (notifyui::PickKind::Sound, key.clone())))
        });
        // an empty effect slot: pick into it
        let pick = pick.or_else(|| {
            a.name.contains("Effect").then(|| {
                let niagara = a.name.contains("Niagara");
                let key = a.props.as_object().and_then(|o| o.iter().find(|(k, v)| v.is_null() && notifyui::effect_key(&a.name, k).is_some()).map(|(k, _)| k.clone()));
                let key = key.unwrap_or_else(|| if niagara { "Template".into() } else { "PSTemplate".into() });
                (notifyui::effect_key(&a.name, &key).unwrap_or(notifyui::PickKind::Cascade), key)
            })
        });
        if let Some((kind, key)) = pick {
            self.picker = Some(notifyui::Picker::new(kind, k, key));
        }
    }

    /// a new combo step after the move's last `kind` (Ground / Air) step, playing anim table key `key` (None: the
    /// same anim as that step): the project's copy of the Lua gets the step, the DB its step entry and hitboxes
    /// the project's copy of the move's Lua (copied in from the one the game runs, mods or a Deluxe clone's base, as
    /// --lua does, the first time)
    fn project_lua(&self, f: &Fighter, a: &data::Attack) -> anyhow::Result<PathBuf> {
        let rel = |who: &str| format!("{}/Script/Character/Player/{who}/Battle/Action/Attack/ActionAttack{}.lua", import::C, a.name);
        let dst = self.project.lua_dir().join(rel(&f.pl));
        if !dst.is_file() {
            let whos: Vec<&str> = std::iter::once(f.pl.as_str()).chain(f.clone_base.as_deref()).collect();
            let src = f.script_roots.iter().flat_map(|r| whos.iter().map(move |w| r.join(rel(w)))).find(|c| c.is_file()).ok_or_else(|| anyhow::anyhow!("no ActionAttack{}.lua found", a.name))?;
            std::fs::create_dir_all(dst.parent().unwrap())?;
            std::fs::copy(&src, &dst)?;
        }
        Ok(dst)
    }

    /// the "copy in" window: pick a fighter and one of its moves; Copy replaces the slot with it
    fn copy_window(&mut self, ctx: &egui::Context) {
        let (Some(c), Some(f)) = (self.copy_ui.as_mut(), self.fighter.clone()) else { return };
        let Some(dst) = f.attacks.get(c.dst) else { return };
        let (dst_title, _) = roster::attack_title(&dst.name, &f.moves);
        let mut open = true;
        let mut go: Option<(Arc<Fighter>, usize)> = None;
        let mut go_step: Option<(Arc<Fighter>, usize, String, &'static str)> = None;
        let mut load: Option<String> = None;
        let title = match c.step {
            Some(k) => format!("Copy a step into {dst_title} ({})", k.to_lowercase()),
            None => format!("Copy a move into {dst_title}"),
        };
        egui::Window::new(title).open(&mut open).default_width(460.0).collapsible(false).show(ctx, |ui| {
            ui.label(egui::RichText::new(if c.step.is_some() {
                "the step comes in as this move's new last step, started by pressing again during the step before: its Lua, step entry, hitboxes, damage rows and animations. Every fighter shares one skeleton, so another fighter's animations play here, at their proportions."
            } else {
                "the move's Lua, DB values, hitboxes, projectiles and animations replace this slot's (its input stays). Every fighter shares one skeleton, so another fighter's animations play here, at their proportions."
            }).small().weak());
            ui.horizontal(|ui| {
                ui.label("from");
                let name = self.fighters.iter().find(|x| x.0 == c.src_pl).map(|x| format!("{} ({})", x.1, x.0)).unwrap_or(c.src_pl.clone());
                egui::ComboBox::from_id_salt("copy_src").selected_text(name).height(400.0).show_ui(ui, |ui| {
                    for (pl, n) in &self.fighters {
                        if ui.selectable_label(*pl == c.src_pl, format!("{n} ({pl})")).clicked() && *pl != c.src_pl {
                            load = Some(pl.clone());
                        }
                    }
                });
            });
            if !c.error.is_empty() {
                ui.colored_label(Color32::from_rgb(230, 120, 90), &c.error);
            }
            let Some(src) = c.src.clone() else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("reading {}...", c.src_pl));
                });
                return;
            };
            egui::ScrollArea::vertical().max_height(320.0).id_salt("copy_moves").show(ui, |ui| {
                for (i, a) in src.attacks.iter().enumerate() {
                    if a.anims.is_empty() || (c.step.is_none() && src.pl == f.pl && i == c.dst) {
                        continue;
                    }
                    if let Some(k) = c.step {
                        if !a.anims.iter().any(|m| m.func.contains(&format!("_{k}_"))) {
                            continue;
                        }
                    }
                    let (t, input) = roster::attack_title(&a.name, &src.moves);
                    ui.radio_value(&mut c.src_attack, Some(i), format!("{t}  ({} anims)", a.anims.len())).on_hover_text(format!("{}\ninput there: {input}", a.name));
                }
            });
            if let (Some(k), Some(sa)) = (c.step, c.src_attack) {
                // the picked move's steps of that kind, from its Lua (read once per pick)
                if c.steps.as_ref().is_none_or(|x| x.0 != sa) {
                    let a = &src.attacks[sa];
                    let lua = attack_lua(&src, a, &self.project).unwrap_or_default();
                    let v = stepcopy::step_funcs(&lua, &a.name).into_iter().filter(|x| x.1 == k).map(|(func, _, _)| { let part = a.anims.iter().position(|m| m.func == func); (func, part) }).collect();
                    c.steps = Some((sa, v));
                    c.src_step = None;
                }
                let a = &src.attacks[sa];
                ui.separator();
                ui.label("step");
                egui::ScrollArea::vertical().max_height(200.0).id_salt("copy_steps").show(ui, |ui| {
                    for (func, part) in &c.steps.as_ref().unwrap().1 {
                        let name = match part {
                            Some(n) => roster::anim_title(&a.name, &src.moves, &a.anims, *n),
                            None => func.clone(),
                        };
                        ui.radio_value(&mut c.src_step, Some(func.clone()), name).on_hover_text(func.as_str());
                    }
                });
            }
            ui.separator();
            if let Some(k) = c.step {
                ui.add_enabled_ui(c.src_step.is_some(), |ui| {
                    if ui.button(format!("Add as {dst_title}'s last {} step", k.to_lowercase())).clicked() {
                        go_step = c.src_attack.zip(c.src_step.clone()).map(|(a, s)| (src.clone(), a, s, k));
                    }
                });
                return;
            }
            ui.add_enabled_ui(c.src_attack.is_some(), |ui| {
                if ui.button(format!("Copy into {dst_title}")).clicked() {
                    go = c.src_attack.map(|a| (src.clone(), a));
                }
            });
        });
        if let Some(pl) = load {
            c.src_pl = pl.clone();
            c.src = None;
            c.error.clear();
            c.src_attack = None;
            c.steps = None;
            c.src_step = None;
            let (fm, tx, ctx) = (self.fm.clone(), self.tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                let r = load_fighter(&fm, &pl, false, None, &|_| {});
                let _ = tx.send(Msg::Source(pl, r));
                ctx.request_repaint();
            });
        }
        if !open {
            self.copy_ui = None;
        }
        if let Some((src, sa)) = go {
            let da = self.copy_ui.take().map(|c| c.dst).unwrap_or(0);
            self.copy_move(&src, sa, da);
        }
        if let Some((src, sa, func, kind)) = go_step {
            let da = self.copy_ui.take().map(|c| c.dst).unwrap_or(0);
            self.copy_step(&src, sa, &func, da, kind);
        }
    }

    /// slot `da` of the open fighter replaced by move `sa` of `src` (movecopy)
    fn copy_move(&mut self, src: &Fighter, sa: usize, da: usize) {
        let Some(f) = self.fighter.clone() else { return };
        let r = (|| -> anyhow::Result<Vec<String>> {
            let plan = movecopy::plan(src, sa, &f, da)?;
            let adds = movecopy::apply(&mut self.project, &f, &f.attacks[da].name, &plan)?;
            let db = modpaks::fighter_db(&self.fm, &f.pl, !self.project.vanilla, &modpaks::export_prefix(&self.project.name), &|_| {});
            for a in adds {
                // a second copy into the same slot replaces the first's
                self.project.adds.retain(|x| !matches!((x, &a), (project::Add::Put { new: n, .. }, project::Add::Put { new: m, .. }) if n == m));
                self.project.try_add(a, &db)?;
            }
            Ok(plan.report)
        })();
        match r {
            Ok(rep) => {
                self.status = rep.first().cloned().unwrap_or_default();
                self.notice = Some(("Move copied".into(), rep.join("\n")));
                self.dirty = true;
                self.reload = true;
            }
            Err(e) => self.status = format!("copy move: {e:#}"),
        }
    }

    /// the move's last reached `kind` step cut off (the step before no longer calls it)
    fn cut_step(&mut self, ai: usize, kind: &str) {
        let Some(f) = self.fighter.clone() else { return };
        let Some(a) = f.attacks.get(ai) else { return };
        let r = (|| -> anyhow::Result<u32> {
            let dst = self.project_lua(&f, a)?;
            let (out, n) = steps::cut_last_step(&String::from_utf8(std::fs::read(&dst)?)?, &a.name, kind)?;
            std::fs::write(&dst, out)?;
            Ok(n)
        })();
        match r {
            Ok(n) => {
                self.status = format!("{}: {kind} step {n} cut (the step before no longer goes on to it; its function and DB entries stay, unused)", a.name);
                self.reload = true;
            }
            Err(e) => self.status = format!("cut step: {e:#}"),
        }
    }

    /// combo step `func` no longer played (steps::remove_step on the project's Lua copy)
    fn remove_step(&mut self, ai: usize, func: &str) {
        let Some(f) = self.fighter.clone() else { return };
        let Some(a) = f.attacks.get(ai) else { return };
        let r = (|| -> anyhow::Result<String> {
            let dst = self.project_lua(&f, a)?;
            let (out, rep) = steps::remove_step(&String::from_utf8(std::fs::read(&dst)?)?, func)?;
            std::fs::write(&dst, out)?;
            Ok(rep)
        })();
        match r {
            Ok(rep) => {
                self.status = format!("{}: {rep} (revert it in Changes)", a.name);
                self.dirty = true;
                self.reload = true;
            }
            Err(e) => self.status = format!("remove step: {e:#}"),
        }
    }

    /// a part of a multi-part step no longer played (steps::drop_part on the project's Lua copy)
    fn drop_part(&mut self, ai: usize, n: usize) {
        let Some(f) = self.fighter.clone() else { return };
        let Some(a) = f.attacks.get(ai) else { return };
        let Some(m) = a.anims.get(n) else { return };
        let r = (|| -> anyhow::Result<Vec<String>> {
            let dst = self.project_lua(&f, a)?;
            let (out, notes) = steps::drop_part(&String::from_utf8(std::fs::read(&dst)?)?, &m.func, &m.key)?;
            std::fs::write(&dst, out)?;
            Ok(notes)
        })();
        match r {
            Ok(notes) => {
                self.status = format!("{}: part {} dropped (revert it in Changes)", a.name, m.key);
                if notes.len() > 1 {
                    self.notice = Some(("Part dropped".into(), notes.join("\n")));
                }
                self.dirty = true;
                self.reload = true;
            }
            Err(e) => self.status = format!("drop part: {e:#}"),
        }
    }

    /// the next press is only taken inside an ANS_ShiftChangeAnimation window of the montage playing then: give the
    /// last `kind` step's montage (as `text`, the Lua before the new step, has it) one if it has none. Returns report lines
    fn ensure_shift_window(&mut self, f: &Fighter, a: &data::Attack, text: &str, kind: &str) -> String {
        let mut out = String::new();
            if let Some((n, _)) = steps::last_step(&text, &a.name, kind) {
                let mk = (0..=n).rev().find_map(|s| a.anims.iter().rev().find(|m| m.func == format!("ActionAttack{}_{kind}_{s}", a.name)).map(|m| m.key.clone()));
                if let Some(mk) = mk {
                    match load_montage(&self.fm, &f, &mk, &|_| {}) {
                        Ok(mv) if !mv.notifies.iter().any(|x| x.name == "ANS_ShiftChangeAnimation" && !x.removed) => {
                            match plainest(catalog(&self.fm.cache), "ANS_ShiftChangeAnimation", &f.pl).cloned() {
                                Some(d) => {
                                    // ours: from 45% of the montage (or its last section) to 85%, as the game's own
                                    // windows sit in the second half of a step
                                    let len = mv.montage.length;
                                    let from = mv.montage.sections.iter().map(|s| s.1).filter(|t| *t < len * 0.8).fold(len * 0.45, f32::max);
                                    let to = (len * 0.85).max(from + 0.1).min(len);
                                    self.project.notifies.push(project::NewNotify { montage: mv.montage.path.clone(), donor: d.asset, donor_idx: d.idx, name: d.name, t: from, dur: to - from, props: d.props, params: Vec::new() });
                                    out.push_str(&format!(
                                        "\n{}: added an ANS_ShiftChangeAnimation window {from:.3}s-{to:.3}s (when the next press is taken; ours, drag it on the timeline)",
                                        import::slug(&mv.montage.path)
                                    ));
                                }
                                None => out.push_str("\nno ANS_ShiftChangeAnimation in the cached fighters to copy: add the window by hand"),
                            }
                        }
                        Ok(_) => {}
                        Err(e) => out.push_str(&format!("\n{mk}: not read ({e:#}); check it has an ANS_ShiftChangeAnimation window")),
                    }
                }
            }
        out
    }

    /// step `func` of move `sa` of `src` copied in as move `da`'s new last `kind` step (stepcopy)
    fn copy_step(&mut self, src: &Fighter, sa: usize, func: &str, da: usize, kind: &str) {
        let Some(f) = self.fighter.clone() else { return };
        let Some(a) = f.attacks.get(da) else { return };
        let r = (|| -> anyhow::Result<String> {
            let dst = self.project_lua(&f, a)?;
            let text = String::from_utf8(std::fs::read(&dst)?)?;
            let src_lua = attack_lua(src, &src.attacks[sa], &self.project).ok_or_else(|| anyhow::anyhow!("{}: no ActionAttack{}.lua", src.pl, src.attacks[sa].name))?;
            let ss = stepcopy::Side { pl: &src.pl, attack: &src.attacks[sa], lua: &src_lua, table: &src.table, free_keys: Vec::new(), projectiles: Vec::new(), others: if src.pl == f.pl { Vec::new() } else { movecopy::other_scripts(src, &format!("ActionAttack{}.lua", src.attacks[sa].name)) } };
            let prj: Vec<String> = f.attacks.iter().flat_map(|x| x.projectiles.iter().map(|p| p.0.clone())).collect();
            let ds = stepcopy::Side { pl: &f.pl, attack: a, lua: &text, table: &f.table, free_keys: free_anim_keys(&f), projectiles: prj, others: movecopy::other_scripts(&f, &format!("ActionAttack{}.lua", a.name)) };
            let plan = stepcopy::plan(&ss, func, &ds)?;
            let db = modpaks::fighter_db(&self.fm, &f.pl, !self.project.vanilla, &modpaks::export_prefix(&self.project.name), &|_| {});
            let n0 = self.project.adds.len();
            // the projectile files it brings, put in place first (a second copy of the same one replaces the first's)
            let mut adds = Vec::new();
            for (rel, v) in &plan.files {
                let src = format!("imports/{rel}");
                let p = self.project.dir.join(&src);
                std::fs::create_dir_all(p.parent().unwrap())?;
                std::fs::write(&p, serde_json::to_string_pretty(v)?)?;
                self.project.adds.retain(|x| !matches!(x, project::Add::Put { new, .. } if new == rel));
                adds.push(project::Add::Put { src, new: rel.clone() });
            }
            let n0 = n0.min(self.project.adds.len());
            adds.extend(plan.adds);
            for add in adds {
                if let Err(e) = self.project.try_add(add, &db) {
                    // none of it, then
                    while self.project.adds.len() > n0 {
                        self.project.remove_add(self.project.adds.len() - 1);
                    }
                    return Err(e);
                }
            }
            for (file, path, old, new) in &plan.edits {
                self.project.set(file, path, old, new);
            }
            for r in &plan.rows {
                self.project.put_montage_op(r.clone())?;
            }
            std::fs::write(&dst, &plan.lua)?;
            let mut report = plan.report.join("\n");
            report.push_str(&self.ensure_shift_window(&f, a, &text, kind));
            Ok(report)
        })();
        match r {
            Ok(report) => {
                self.status = report.lines().next().unwrap_or("").to_string();
                self.notice = Some((format!("Step copied into {}", a.name), report));
                self.dirty = true;
                self.reload = true;
            }
            Err(e) => self.status = format!("copy step: {e:#}"),
        }
    }

    fn add_step(&mut self, ai: usize, kind: &str, key: Option<String>) {
        let Some(f) = self.fighter.clone() else { return };
        let Some(a) = f.attacks.get(ai) else { return };
        let r = (|| -> anyhow::Result<(String, PathBuf)> {
            let dst = self.project_lua(&f, a)?;
            let text = String::from_utf8(std::fs::read(&dst)?)?;
            let (out, adds, mut report) = steps::new_step(&text, &a.name, &a.db_rel, &a.action_param, &a.attack_param, kind, key.as_deref())?;
            let db = modpaks::fighter_db(&self.fm, &f.pl, !self.project.vanilla, &modpaks::export_prefix(&self.project.name), &|_| {});
            for add in adds {
                self.project.try_add(add, &db)?;
            }
            std::fs::write(&dst, out)?;
            report.push_str(&self.ensure_shift_window(&f, a, &text, kind));
            Ok((report, dst))
        })();
        match r {
            Ok((report, dst)) => {
                self.status = report.lines().next().unwrap_or("").to_string();
                self.notice = Some((format!("New {kind} step for {}", a.name), format!("{report}\n\nLua: {}", dst.display())));
                self.dirty = true;
                self.reload = true;
            }
            Err(e) => self.status = format!("add step: {e:#}"),
        }
    }

    fn quick_fd_key(&self) -> Option<String> {
        let (f, m) = (self.fighter.as_ref()?, self.mv.as_ref()?);
        Some(format!("{}:{}:{}:{}", f.pl, f.attacks.get(m.attack)?.name, m.anim, self.saves))
    }

    /// the Quick panel's frame data for the open move, run in the background when the move or the project changes:
    /// the training stage's run against a standing dummy and a guarding one at the stage's spacing
    fn quick_fd_run(&mut self, ctx: &egui::Context) {
        let Some(key) = self.quick_fd_key() else { return };
        if self.quick_fd.as_ref().is_some_and(|(k, _)| *k == key) || !self.quick_fd_want.is_empty() {
            return;
        }
        let (Some(f), Some(m)) = (self.fighter.clone(), self.mv.as_ref()) else { return };
        let attack = m.attack;
        let (fm, tx, ctx, p) = (self.fm.clone(), self.tx.clone(), ctx.clone(), self.project.clone());
        let mut opts = self.sim_opts.clone();
        opts.press = sim::Press::None;
        let d = opts.dummy.clone().unwrap_or_default();
        opts.dummy = Some(dummy::DummyOpts { stance: dummy::Stance::Stand, ..d.clone() });
        let mut guard = opts.clone();
        guard.dummy = Some(dummy::DummyOpts { stance: dummy::Stance::Guard, ..d });
        self.quick_fd_want = key.clone();
        let akey = f.attacks[attack].anims.get(m.anim).map(|x| x.key.clone()).unwrap_or_default();
        let title = roster::anim_title(&f.attacks[attack].name, &f.moves, &f.attacks[attack].anims, m.anim);
        let label = title.rsplit(" — ").next().unwrap_or(&title).to_string();
        std::thread::spawn(move || {
            let r = quick_fd_for_step(&fm, &f, &p, attack, &akey, &label, opts, guard);
            let _ = tx.send(Msg::QuickFd(key, r.map_err(|e| format!("{e:#}"))));
            ctx.request_repaint();
        });
    }

    /// the open move's anim key plays `to` instead: a clip (a new montage copying the current one, its timeline
    /// kept, montages.txt `new` + `row`) or another montage (`row` only). The fighter reloads, the move reopens
    fn replace_anim(&mut self, clip: bool, key: &str, to: &str) {
        let (Some(f), Some(m)) = (self.fighter.clone(), self.mv.as_ref()) else { return };
        let table = format!("/Game/Character/Common/AnimTable/DA_AnimTable_{}", f.pl);
        let cur = m.montage.path.clone();
        let r = if clip {
            // the montage the game has for the key (when it already plays a new montage of ours, the one that copies)
            let from = f.new_montages.get(&cur).map(|n| n.0.clone()).unwrap_or(cur.clone());
            let dir = from.rsplit_once('/').map(|d| d.0).unwrap_or("/Game");
            let tag: String = self.project.name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            let path = if f.new_montages.contains_key(&cur) { cur.clone() } else { format!("{dir}/AM_{key}_{}", if tag.is_empty() { "MyMoveset" } else { &tag }) };
            self.project
                .put_montage_op(zen::MontageOp::New { path: path.clone(), from, clip: to.into(), len: None })
                .and_then(|_| self.project.put_montage_op(zen::MontageOp::Row { table, key: key.into(), montage: path }))
        } else {
            self.project.put_montage_op(zen::MontageOp::Row { table, key: key.into(), montage: to.into() })
        };
        match r {
            Ok(()) => {
                self.status = format!("{key} now plays {}", to.rsplit('/').next().unwrap_or(to));
                self.reload = true;
                self.dirty = true;
            }
            Err(e) => self.status = format!("replace animation: {e:#}"),
        }
    }

    /// split the open part at the playhead. `after` (the default): this part plays up to the cut and a new part
    /// (a free anim-table row playing a copy of the clip from the cut on) plays right after it in the same step
    /// (split_after_plan: montages.txt `new` + `row` + `trim`, and the project's Lua copy). Otherwise the step's lead-in
    /// part (TrackingProcess's TrackingAnimId) is replaced by the clip up to the cut. Hit windows and notifies keep
    /// their place on the clip
    fn split_here(&mut self, after: bool) {
        let (Some(f), Some(m)) = (self.fighter.clone(), self.mv.as_ref()) else { return };
        let at = m.montage.snap(self.t) + m.montage.trim.map(|t| t.0).unwrap_or(0.0);
        let tag: String = self.project.name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let Some(a) = f.attacks.get(m.attack) else { return };
        let lua = attack_lua(&f, a, &self.project).unwrap_or_default();
        let plan = if after {
            split_after_plan(&f, m.attack, m.anim, &m.montage, at, &self.project.montage_ops(), &lua)
        } else {
            split_part_ops(&f, m.attack, m.anim, &m.montage, at, &tag, &lua).map(|(ops, note)| SplitPlan { ops, lua: None, note })
        };
        let r = plan.and_then(|p| {
            // the Lua first: a split whose Lua can't be written leaves the montages alone
            if let Some(text) = &p.lua {
                let dst = self.project_lua(&f, a)?;
                std::fs::write(&dst, text)?;
            }
            p.ops.into_iter().try_for_each(|o| self.project.put_montage_op(o))?;
            Ok(p.note)
        });
        match r {
            Ok(note) => {
                self.status = format!("{note} (revert it in Changes)");
                self.dirty = true;
                self.reload = true;
            }
            Err(e) => self.status = format!("split: {e:#}"),
        }
    }

    /// join the open part with the part split off it (or that it was split off): Unsplit
    fn unsplit_here(&mut self) {
        let (Some(f), Some(m)) = (self.fighter.clone(), self.mv.as_ref()) else { return };
        let ops = self.project.montage_ops();
        let Some(u) = unsplit_of(&ops, &m.montage.path, m.montage.untrimmed_length() as f64) else {
            self.status = "unsplit: this part isn't half of a split".into();
            return;
        };
        let Some(a) = f.attacks.get(m.attack) else { return };
        let r = (|| -> anyhow::Result<String> {
            let mut note = u.describe();
            // the Lua first: an unsplit whose Lua can't be written leaves the montages alone
            if let Some(r) = attack_lua(&f, a, &self.project).and_then(|l| u.lua(&l)) {
                let (text, n) = r?;
                std::fs::write(self.project_lua(&f, a)?, text)?;
                note = format!("{note}; {n}");
            }
            self.project.write_montage_ops(&u.ops(&ops))?;
            Ok(note)
        })();
        match r {
            Ok(note) => {
                self.status = format!("unsplit: {note} (Ctrl+Z undoes it)");
                self.dirty = true;
                self.reload = true;
            }
            Err(e) => self.status = format!("unsplit: {e:#}"),
        }
    }

    /// a part dragged next to another: the step plays it there (the project's Lua copy)
    fn move_part(&mut self, attack: usize, anim: usize, onto: usize, after: bool) {
        let Some(f) = self.fighter.clone() else { return };
        let Some(a) = f.attacks.get(attack) else { return };
        let r = (|| -> anyhow::Result<String> {
            let lua = attack_lua(&f, a, &self.project).ok_or_else(|| anyhow::anyhow!("no ActionAttack{}.lua found", a.name))?;
            let (text, note) = steps::move_part(&lua, &a.anims[anim].key, &a.anims[onto].key, after)?;
            std::fs::write(self.project_lua(&f, a)?, text)?;
            Ok(note)
        })();
        match r {
            Ok(note) => {
                self.status = format!("reorder: {note}");
                self.dirty = true;
                self.reload = true;
            }
            Err(e) => self.status = format!("reorder: {e:#}"),
        }
    }

    /// a part's step values and hitboxes copied to a new step only it plays (the project's Lua copy, adds and edits)
    fn make_unique(&mut self, attack: usize, anim: usize, air: bool) {
        let Some(f) = self.fighter.clone() else { return };
        let Some(a) = f.attacks.get(attack) else { return };
        let r = (|| -> anyhow::Result<String> {
            let part = &a.anims[anim];
            let from = part.step.ok_or_else(|| anyhow::anyhow!("this part has no DB step"))?.max(0) as u32;
            let lua = attack_lua(&f, a, &self.project).ok_or_else(|| anyhow::anyhow!("no ActionAttack{}.lua found", a.name))?;
            let (text, adds, new, notes) = steps::make_unique(&lua, &a.name, &a.db_rel, &a.action_param, &a.attack_param, &part.func, &part.key, air, from)?;
            let dst = self.project_lua(&f, a)?;
            let db = modpaks::fighter_db(&self.fm, &f.pl, !self.project.vanilla, &modpaks::export_prefix(&self.project.name), &|_| {});
            let n0 = self.project.adds.len();
            for add in adds {
                if let Err(e) = self.project.try_add(add, &db) {
                    while self.project.adds.len() > n0 {
                        self.project.remove_add(self.project.adds.len() - 1);
                    }
                    return Err(e);
                }
            }
            // edits made on the shared step and its hitboxes go with the copy, so it starts as they are now
            let kind = if air { "Air" } else { "Ground" };
            let aap = format!("{}/ActionAttackParam.json", a.db_rel);
            if let Some((list, _)) = steps::step_list(&a.action_param, kind) {
                let mut old = list.clone();
                old.push(Seg::Idx(from as usize));
                self.project.copy_edits(&aap, &old, &[&list[..], &[Seg::Idx(new as usize)]].concat());
            }
            let ap = format!("{}/AttackParam.json", a.db_rel);
            let row = |n: u32| vec![Seg::Key(format!("{}_{kind}_{}", a.name, n + 1))];
            self.project.copy_edits(&ap, &row(from), &row(new));
            std::fs::write(&dst, text)?;
            Ok(notes.join("\n"))
        })();
        match r {
            Ok(notes) => {
                self.status = notes.lines().next().unwrap_or("").to_string();
                self.notice = Some(("Step values made unique".into(), notes));
                self.dirty = true;
                self.reload = true;
            }
            Err(e) => self.status = format!("make unique: {e:#}"),
        }
    }

    /// tick or untick "Step in" on a split part (the project's Lua copy)
    fn set_step_in(&mut self, attack: usize, anim: usize, on: bool) {
        let Some(f) = self.fighter.clone() else { return };
        let Some(a) = f.attacks.get(attack) else { return };
        let r = (|| -> anyhow::Result<()> {
            let lua = attack_lua(&f, a, &self.project).ok_or_else(|| anyhow::anyhow!("no ActionAttack{}.lua found", a.name))?;
            let text = steps::set_step_in(&lua, &a.anims[anim].key, on)?;
            std::fs::write(self.project_lua(&f, a)?, text)?;
            Ok(())
        })();
        match r {
            Ok(()) => {
                self.status = format!("step in {} for this part", if on { "on" } else { "off" });
                self.dirty = true;
                self.reload = true;
            }
            Err(e) => self.status = format!("step in: {e:#}"),
        }
    }

    /// the open move's anim key back to the game's montage (drops the project's row, and its new montage if
    /// nothing else plays it)
    fn revert_anim(&mut self, key: &str) {
        let Some(f) = self.fighter.clone() else { return };
        let table = format!("/Game/Character/Common/AnimTable/DA_AnimTable_{}", f.pl);
        let ops = self.project.montage_ops();
        let ours = ops.iter().find_map(|o| match o {
            zen::MontageOp::Row { table: t, key: k, montage } if *t == table && k == key => Some(montage.clone()),
            _ => None,
        });
        let Some(ours) = ours else { return };
        let used_elsewhere = ops.iter().any(|o| matches!(o, zen::MontageOp::Row { key: k, montage, .. } if *montage == ours && k != key));
        let r = self.project.retain_montage_ops(|o| match o {
            zen::MontageOp::Row { table: t, key: k, .. } => !(*t == table && k == key),
            zen::MontageOp::New { path, .. } | zen::MontageOp::Trim { montage: path, .. } | zen::MontageOp::LuaEnded { montage: path } => used_elsewhere || *path != ours,
            zen::MontageOp::Clip(_) => true,
        });
        match r {
            Ok(()) => {
                self.dirty = true;
                self.status = format!("{key}: the game's animation again");
                self.reload = true;
            }
            Err(e) => self.status = format!("revert animation: {e:#}"),
        }
    }

    /// retime notify `i` of the open move to montage time t + dur and record it in the project
    fn retime(&mut self, i: usize, t: f32, dur: f32) {
        let Some(mv) = self.mv.as_ref() else { return };
        if retime_in(&mut self.project, mv, i, t, dur) {
            self.apply_timing();
            self.dirty = true;
        }
    }

    /// trim the open move: its start (Some(true)) or end (Some(false)) at the playhead, or play it whole again (None)
    fn trim_here(&mut self, start: Option<bool>) {
        let Some(mv) = self.mv.as_ref() else { return };
        let path = mv.montage.path.clone();
        let (from, to) = mv.montage.trim.unwrap_or((0.0, mv.montage.length));
        let at = mv.montage.snap(self.t) + from;
        let new = match start {
            Some(true) => Some((at, to)),
            Some(false) => Some((from, at)),
            None => None,
        };
        let t = match start {
            Some(true) => 0.0,
            Some(false) => self.t,
            None => self.t + from,
        };
        let _ = path;
        self.trim_window(new, Some(t));
    }

    /// trim the open move to untrimmed seconds a..b (None: the whole montage). `t`: the playhead after it (None:
    /// on the same pose). A split part's trim can't be dropped: that plays the other part's motion twice (Unsplit)
    fn trim_window(&mut self, new: Option<(f32, f32)>, t: Option<f32>) {
        let Some(mv) = self.mv.as_ref() else { return };
        let path = mv.montage.path.clone();
        let full = mv.montage.untrimmed_length();
        let from = mv.montage.trim_from();
        let new = new.map(|(a, b)| (a.clamp(0.0, full), b.clamp(0.0, full)));
        if let Some((a, b)) = new {
            if b - a < 1.0 / data::FPS {
                self.status = "trim: leave at least one frame (end after start)".into();
                return;
            }
        }
        // whole again: a trim back at the full montage is no trim
        let new = new.filter(|(a, b)| *a > 1e-4 || *b < full - 1e-4);
        if new.is_none() && unsplit_of(&self.project.montage_ops(), &path, full as f64).is_some() {
            self.status = "trim: this part is half of a split, so the whole montage would play its other half's motion twice. Use Unsplit (Trim menu) to join them, or set a wider window".into();
            return;
        }
        if let Err(e) = self.project.set_trim(&path, new) {
            self.status = format!("trim: {e:#}");
            return;
        }
        // montages.txt is in the undo snapshot: one undo step per trim
        self.dirty = true;
        // keep the playhead on the same pose
        self.t = t.unwrap_or(self.t + from - new.map(|n| n.0).unwrap_or(0.0)).max(0.0);
        self.apply_timing();
        self.sim_dirty = true;
        if let Some(mv) = self.mv.as_ref() {
            let mo = &mv.montage;
            let cut = mv.notifies.iter().filter(|n| n.cut).count();
            self.status = match mo.trim {
                Some((a, b)) => format!(
                    "trimmed to {a:.3}s-{b:.3}s of {:.3}s: {:.0} frames{}",
                    mo.untrimmed_length(),
                    mo.frame(mo.length) - 1.0,
                    if cut > 0 { format!(", {cut} notify(s) outside it don't play") } else { String::new() }
                ),
                None => format!("whole move: {:.0} frames", mo.frame(mo.length) - 1.0),
            };
            self.t = self.t.clamp(0.0, mo.length);
        }
    }

    /// remove notify `i` from the open move (or bring it back)
    fn set_removed(&mut self, i: usize, removed: bool) {
        let Some(mv) = self.mv.as_ref() else { return };
        if let Some(k) = mv.notifies.get(i).and_then(|n| n.added) {
            if removed && k < self.project.notifies.len() {
                self.project.notifies.remove(k);
                self.selected = None;
                self.apply_timing();
                self.dirty = true;
            }
            return;
        }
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

    /// a "Cancels into" checklist edit on the open move part (CANCELS_PLAN.md step 1): a tick goes into the part's
    /// first cancel window (the game's own one swapped for an editable copy), or a new ANS_AttackCancelFlag over the
    /// default window when the part has none; an untick / condition change edits every window naming the move, and
    /// a window left with no entry is removed
    fn cancel_act(&mut self, act: CancelAct) {
        let Some(mv) = self.mv.as_ref() else { return };
        let (into, when) = match &act {
            CancelAct::Tick(i, w) | CancelAct::When(i, w) => (i.clone(), Some(*w)),
            CancelAct::Untick(i) => (i.clone(), None),
        };
        let names = |n: &data::Notify| roster::cancel_entries(&n.props).iter().any(|e| roster::entry_into(e) == into);
        if let CancelAct::Tick(_, w) = act {
            let pattern = roster::when_pattern(w).to_string();
            let entry: roster::Entry = ("None".into(), into.clone(), pattern);
            let wins: Vec<usize> = (0..mv.notifies.len()).filter(|&i| is_cancel_window(&mv.notifies[i])).collect();
            let k = match wins.iter().find_map(|&i| mv.notifies[i].added) {
                Some(k) => k,
                None if !wins.is_empty() => {
                    let before = self.project.notifies.len();
                    self.edit_copy(wins[0]);
                    if self.project.notifies.len() == before {
                        return;
                    }
                    before
                }
                None => {
                    // no window yet: the plainest cancel flag the cached fighters use, over the part's recovery
                    let Some(d) = plainest(catalog(&self.fm.cache), "ANS_AttackCancelFlag", &self.pl).cloned() else {
                        self.status = "no ANS_AttackCancelFlag in the cached fighters' moves to copy (open a fighter that has one)".into();
                        return;
                    };
                    let hits: Vec<(f32, f32)> = mv.notifies.iter().filter(|n| !n.removed && n.clip.is_empty() && matches!(notify_lane(n), Some((0, _)))).map(|n| (n.t, n.dur)).collect();
                    let end = mv.notifies.iter().find(|n| !n.removed && n.name == "AN_AnimEnd").map(|n| n.t);
                    let (t, dur) = roster::default_cancel_window(&hits, end, mv.montage.length);
                    let mut nn = project::NewNotify { montage: mv.montage.path.clone(), donor: d.asset, donor_idx: d.idx, name: d.name, t: t + mv.montage.trim_from(), dur, props: d.props, params: Vec::new() };
                    nn.params = roster::cancel_params(&nn.props, std::slice::from_ref(&entry));
                    if !roster::awaking_of(&nn.props).is_empty() {
                        nn.params.push(("AwakingPattern".into(), "Always".into()));
                    }
                    self.status = format!("cancel window added f{}-f{}: cancels into {into}", mv.montage.frame(t).round(), mv.montage.frame(t + dur).round());
                    self.project.notifies.push(nn);
                    self.apply_timing();
                    self.dirty = true;
                    return;
                }
            };
            if let Some(a) = self.project.notifies.get_mut(k) {
                let mut want = roster::cancel_entries(&a.shown_props());
                want.retain(|e| roster::entry_into(e) != into);
                want.push(entry);
                a.params.retain(|(p, _)| !p.starts_with("CancelParam"));
                let p = roster::cancel_params(&a.props, &want);
                a.params.extend(p);
            }
            self.apply_timing();
            self.dirty = true;
            return;
        }
        // untick / condition: the game's windows naming it become editable copies first
        loop {
            let Some(mv) = self.mv.as_ref() else { return };
            let Some(i) = (0..mv.notifies.len()).find(|&i| is_cancel_window(&mv.notifies[i]) && mv.notifies[i].added.is_none() && names(&mv.notifies[i])) else { break };
            let before = self.project.notifies.len();
            self.edit_copy(i);
            if self.project.notifies.len() == before {
                return;
            }
        }
        let Some(mv) = self.mv.as_ref() else { return };
        let mut ks: Vec<usize> = mv.notifies.iter().filter(|n| is_cancel_window(n) && names(n)).filter_map(|n| n.added).collect();
        ks.sort_unstable();
        for k in ks.into_iter().rev() {
            let Some(a) = self.project.notifies.get_mut(k) else { continue };
            let mut want = roster::cancel_entries(&a.shown_props());
            match when {
                Some(w) => {
                    for e in want.iter_mut().filter(|e| roster::entry_into(e) == into) {
                        e.2 = roster::when_pattern(w).to_string();
                    }
                }
                None => want.retain(|e| roster::entry_into(e) != into),
            }
            if want.is_empty() {
                self.project.notifies.remove(k);
                self.selected = None;
                continue;
            }
            a.params.retain(|(p, _)| !p.starts_with("CancelParam"));
            let p = roster::cancel_params(&a.props, &want);
            a.params.extend(p);
        }
        self.apply_timing();
        self.dirty = true;
    }

    /// open (or start) the project in the folder field; it becomes the one opened at start (Settings: project)
    fn open_project(&mut self) {
        self.save_project();
        match Project::open_or_new(std::path::Path::new(&self.project_dir)) {
            Ok(p) => {
                self.status = format!("project {}: {} changes", p.name, p.change_count());
                self.project = p;
                self.split_issues.0 = u64::MAX;
                self.undo.clear();
                self.redo.clear();
                self.undo_base = None;
                self.apply_timing();
                if settings::from_env("MS_PROJECT").is_none() {
                    let mut v: Vec<(String, String)> = settings::KEYS.iter().map(|k| (k.0.to_string(), settings::saved(k.0).unwrap_or_default())).collect();
                    if let Some(x) = v.iter_mut().find(|x| x.0 == "MS_PROJECT") {
                        x.1 = self.project_dir.clone();
                    }
                    if let Err(e) = settings::save(&v) {
                        self.status += &format!(" (settings not saved: {e})");
                    }
                }
            }
            Err(e) => self.status = format!("error: {e:#}"),
        }
    }

    /// the Settings window's page row
    fn settings_tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (i, name) in ["General", "Setup", "Updates"].into_iter().enumerate() {
                if ui.selectable_label(self.settings_page == i as u8, name).clicked() {
                    self.settings_page = i as u8;
                    if i == 1 {
                        self.setup.recheck();
                    }
                }
            }
        });
    }

    /// the Settings window: machine setup (settings.rs, env wins), the project and its base, re-import, view defaults
    fn settings_window(&mut self, ctx: &egui::Context) {
        // the update check: the default-off one at start, and finished checks / installs (update.rs)
        if !self.update_start_done {
            self.update_start_done = true;
            if update::UpdateUi::start_check_on() && std::env::var_os("MS_AUTOSHOT").is_none() {
                self.updates.check(ctx, true);
            }
            // a test shot of the Updates page shows a real check (one API read)
            if std::env::var("MS_AUTOSHOT_SETTINGS").as_deref() == Ok("updates") {
                self.updates.check(ctx, false);
            }
        }
        self.updates.poll();
        if let Some(n) = self.updates.notice.take() {
            self.status = n;
        }
        if !self.settings_open {
            return;
        }
        if self.settings_page != 0 {
            let mut open = true;
            let mut changed = None;
            egui::Window::new("Settings").open(&mut open).default_width(620.0).show(ctx, |ui| {
                self.settings_tabs(ui);
                ui.separator();
                let h = (ctx.content_rect().height() - 160.0).clamp(200.0, 720.0);
                egui::ScrollArea::vertical().max_height(h).min_scrolled_height(h).auto_shrink([false, true]).show(ui, |ui| {
                    if self.settings_page == 1 {
                        changed = self.setup.ui(ui);
                    } else {
                        self.updates.ui(ui);
                    }
                });
            });
            if !open {
                self.settings_open = false;
            }
            // Setup saved a path: the General fields follow it (else its Save would write the old value back)
            if let Some((k, v)) = changed {
                if let Some(x) = self.settings_vals.iter_mut().find(|x| x.0 == k) {
                    x.1 = v.clone();
                }
                if k == "FMCLI" && settings::from_env("FMCLI").is_none() {
                    self.fmcli_path = v;
                }
            }
            return;
        }
        let mut open = true;
        let mut save = false;
        let mut reimport = false;
        let mut check = false;
        let mut base_changed = false;
        let mut open_req = false;
        egui::Window::new("Settings").open(&mut open).default_width(620.0).show(ctx, |ui| {
            self.settings_tabs(ui);
            ui.separator();
            ui.strong("This machine");
            ui.label(egui::RichText::new(format!("saved in {}; an environment variable of the same name wins over it", settings::path().display())).small().weak());
            egui::Grid::new("machine").num_columns(3).spacing([8.0, 4.0]).show(ui, |ui| {
                for (key, label, what) in settings::KEYS.iter().filter(|k| settings::general_field(k.0)) {
                    ui.label(*label).on_hover_text(*what);
                    let env = settings::from_env(key);
                    // fmcli and Paks are the live fields (Open re-reads them); the rest are the file's values
                    let live = match *key {
                        "FMCLI" => Some(&mut self.fmcli_path),
                        "MS_LAYER" => Some(&mut self.paks_path),
                        _ => None,
                    };
                    match (env, live) {
                        (Some(e), _) => {
                            ui.label(egui::RichText::new(e.to_string_lossy()).monospace());
                            ui.label(egui::RichText::new(format!("from env {key}")).small().color(Color32::from_rgb(230, 190, 90)))
                                .on_hover_text(format!("the environment sets {key}; unset it to use a saved value"));
                        }
                        (None, Some(v)) => {
                            ui.add(egui::TextEdit::singleline(v).desired_width(380.0)).on_hover_text(*what);
                            ui.label("");
                        }
                        (None, None) => {
                            if let Some(x) = self.settings_vals.iter_mut().find(|x| x.0 == *key) {
                                ui.add(egui::TextEdit::singleline(&mut x.1).hint_text("default").desired_width(380.0)).on_hover_text(*what);
                            }
                            ui.label("");
                        }
                    }
                    ui.end_row();
                }
            });
            ui.label(egui::RichText::new(format!("cache in use: {}", self.fm.cache.display())).small().weak());
            if ui.button("Save").on_hover_text("write these values (fmcli and Paks also apply now: the fighter re-opens)").clicked() {
                save = true;
            }
            ui.separator();
            ui.strong("Project");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.project_dir).desired_width(440.0));
                if ui.button("Open").on_hover_text("open (or start) the project in this folder").clicked() {
                    open_req = true;
                }
            });
            let mut mods = !self.project.vanilla;
            if ui
                .add_enabled(!self.busy, egui::Checkbox::new(&mut mods, "with mods"))
                .on_hover_text(
                    "On: edit what the game runs, with your installed mods (~mods, ~deluxe_mods) laid over the game's files; \
                     export then loads after those mods. Off: edit the vanilla game. Saved in the project.",
                )
                .changed()
            {
                self.project.vanilla = !mods;
                base_changed = true;
            }
            ui.separator();
            ui.strong("Cache");
            if ui.add_enabled(!self.busy, egui::Button::new("Re-import this fighter")).on_hover_text("export the open fighter again from the game (and re-read the roster)").clicked() {
                reimport = true;
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.strong("Installed exports");
                let running = self.install_check_started && self.install_check.is_none();
                if ui
                    .add_enabled(!running, egui::Button::new(if running { "Checking…" } else { "Check" }))
                    .on_hover_text("installed.tsv rows whose files are gone, and exports built on an older base than a newer mod pak they override")
                    .clicked()
                {
                    check = true;
                }
            });
            match &self.install_check {
                None => {
                    ui.label(egui::RichText::new("not checked yet").small().weak());
                }
                Some(v) if v.is_empty() => {
                    ui.label(egui::RichText::new("no problems found").small().weak());
                }
                Some(v) => {
                    for l in v {
                        ui.label(egui::RichText::new(l).color(egui::Color32::from_rgb(230, 150, 40)));
                    }
                }
            }
            ui.separator();
            ui.strong("View defaults (remembered)");
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.show_hitboxes, "hitboxes");
                ui.checkbox(&mut self.cam_follow, "follow camera");
                ui.checkbox(&mut self.game_look, "game look");
                ui.checkbox(&mut self.show_changes, "Changes list open");
            });
            if let Some(f) = self.fighter.as_ref().filter(|f| !f.mods.is_empty()) {
                ui.separator();
                ui.collapsing(format!("Info: {} mod(s) change {}", f.mods.len(), f.pl), |ui| {
                    ui.label(egui::RichText::new("lowest priority first").small().weak());
                    for m in &f.mods {
                        ui.label(egui::RichText::new(m).monospace());
                    }
                });
            }
        });
        if !open {
            self.settings_open = false;
        }
        if save {
            let mut v = self.settings_vals.clone();
            for (k, live) in [("FMCLI", &self.fmcli_path), ("MS_LAYER", &self.paks_path)] {
                if settings::from_env(k).is_none() {
                    if let Some(x) = v.iter_mut().find(|x| x.0 == k) {
                        x.1 = live.clone();
                    }
                }
            }
            match settings::save(&v) {
                Ok(()) => {
                    self.status = "settings saved".into();
                    if self.fighter.is_some() {
                        self.open(ctx, false);
                    }
                }
                Err(e) => self.status = format!("settings not saved: {e}"),
            }
        }
        if open_req {
            self.open_project();
        }
        if check {
            self.run_install_check(ctx);
        }
        if base_changed {
            self.dirty = true;
            self.save_project();
            if self.fighter.is_some() {
                self.open(ctx, false);
            }
        }
        if reimport {
            self.open(ctx, true);
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Fighter");
            let ctx = ui.ctx().clone();
            if self.fighters.is_empty() {
                self.load_roster(&ctx, false);
            }
            if !self.install_check_started {
                self.run_install_check(&ctx);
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
                            let mut t = if n.is_empty() { k.clone() } else { format!("{n}  ({k})") };
                            if self.modded.contains(k) {
                                t.push_str("  · modded");
                            }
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
            if ui.add_enabled(!self.busy, egui::Button::new("⚙ Settings")).on_hover_text("tool paths, the Paks and game folders, the project folder and base, re-import, view defaults").clicked() {
                self.settings_open = !self.settings_open;
                if self.settings_open {
                    self.settings_vals = settings::KEYS.iter().map(|k| (k.0.to_string(), settings::saved(k.0).unwrap_or_default())).collect();
                }
            }
            ui.separator();
            // the project: its name, and a switcher (a folder to open)
            let r = ui.add_enabled(!self.busy, egui::Button::new(format!("Project: {}  ⏷", self.project.name))).on_hover_text(self.project.dir.display().to_string());
            let mut open_req = false;
            egui::Popup::from_toggle_button_response(&r).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                ui.set_min_width(360.0);
                ui.label(egui::RichText::new("project folder (a new folder starts a new project)").small());
                let t = ui.add(egui::TextEdit::singleline(&mut self.project_dir).desired_width(340.0));
                if ui.button("Open").on_hover_text("open (or start) the project in this folder").clicked() || (t.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                    open_req = true;
                    ui.close();
                }
                ui.label(egui::RichText::new(if self.project.vanilla { "base: the vanilla game (Settings)" } else { "base: the installed mods (Settings)" }).small().weak());
            });
            if open_req {
                self.open_project();
            }
            self.git_bar(ui);
            let n = self.project.change_count();
            // per character: one pak pair each for the characters ticked (the open fighter by default)
            let key = format!("{}|{n}", self.project.dir.display());
            if self.chars_memo.0 != key {
                self.chars_memo = (key, self.project.characters());
            }
            let chars = self.chars_memo.1.clone();
            self.export_chars.retain(|c| chars.contains_key(c));
            if self.export_chars.is_empty() {
                let open = self.fighter.as_ref().map(|f| f.pl.clone()).filter(|pl| chars.contains_key(pl));
                if let Some(pl) = open.or_else(|| (chars.len() == 1).then(|| chars.keys().next().cloned()).flatten()) {
                    self.export_chars.insert(pl);
                }
            }
            if chars.len() > 1 || self.export_one_pak {
                ui.checkbox(&mut self.export_one_pak, "One pak").on_hover_text(
                    "export every character's changes in one pak pair (zzz_<Name>_P), as before; else each ticked character gets its own \
                     (zzz_<Name>_PlNNN_P), so it installs and uninstalls on its own",
                );
            }
            if !self.export_one_pak {
                for (pl, k) in &chars {
                    let mut on = self.export_chars.contains(pl);
                    if ui.checkbox(&mut on, format!("{pl} ({k})")).on_hover_text("export this character's changes as its own pak pair").changed() {
                        if on {
                            self.export_chars.insert(pl.clone());
                        } else {
                            self.export_chars.remove(pl);
                        }
                    }
                }
            }
            let picked = self.export_one_pak || !self.export_chars.is_empty();
            let n = if self.export_one_pak { n } else { self.export_chars.iter().filter_map(|c| chars.get(c)).sum::<usize>() };
            if ui.add_enabled(!self.busy && n > 0 && picked, egui::Button::new(format!("Export pak ({n})"))).clicked() {
                self.export(&ctx, false);
            }
            if ui
                .add_enabled(!self.busy && n > 0 && picked, egui::Button::new("Export + install"))
                .on_hover_text(
                    "export, then copy the paks into the game (DeluxeEdition/Paks and Paks/~deluxe_mods) numbered to load \
                     after every installed mod. Only files Studio installed are replaced. Close the game first.",
                )
                .clicked()
            {
                self.export(&ctx, true);
            }
            // the ticked characters' installs, or (One pak) everything the project installed
            let targets: Vec<String> = if self.export_one_pak {
                vec![self.project.name.clone()]
            } else {
                self.export_chars.iter().map(|c| format!("{}_{c}", self.project.name)).collect()
            };
            let manifest = install::read_manifest(&self.fm.cache);
            let installed = targets.iter().any(|t| manifest.iter().any(|e| &e.project == t || (self.export_one_pak && modpaks::base_project(&e.project) == t)));
            if ui
                .add_enabled(!self.busy && installed, egui::Button::new("Uninstall my export"))
                .on_hover_text("remove the paks Export + install put in the game: the ticked characters', or with One pak all of this project's")
                .clicked()
            {
                let r: anyhow::Result<String> = targets.iter().map(|t| install::uninstall(&self.fm.cache, t)).collect();
                match r {
                    Ok(r) => {
                        self.status = "uninstalled (see Export panel)".into();
                        self.export_status = r;
                    }
                    Err(e) => {
                        self.status = "uninstall failed (see Export panel)".into();
                        self.export_status = format!("{e:#}");
                    }
                }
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
        // reveal once per newly opened move (a click in the list itself is already in view)
        let reveal = cur.is_some() && cur != self.list_shown;
        self.list_shown = cur;
        let mut clicked = None;
        let mut step_req: Option<(usize, &str, Option<String>)> = None;
        let mut drop_req: Option<(usize, usize)> = None;
        // (attack, dragged part, the part it was dropped next to, after it)
        let mut move_req: Option<(usize, usize, usize, bool)> = None;
        let mut cut_req: Option<(usize, &str)> = None;
        let mut remove_req: Option<(usize, String)> = None;
        let mut copy_req: Option<usize> = None;
        let mut copy_step_req: Option<(usize, &'static str)> = None;
        let weak = ui.visuals().weak_text_color();
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (ai, a) in f.attacks.iter().enumerate() {
                if a.anims.is_empty() {
                    if a.damage_param.as_object().is_some_and(|o| !o.is_empty()) {
                        let (title, _) = roster::attack_title(&a.name, &f.moves);
                        egui::CollapsingHeader::new(egui::RichText::new(&title).strong()).id_salt(("atk", &a.name)).show(ui, |ui| {
                            if ui.selectable_label(self.mv.is_none() && self.db_view == Some(ai), egui::RichText::new("Values (no animation)").italics())
                                .on_hover_text("this move's Lua isn't one the app can read; its damage rows can still be edited").clicked() {
                                self.mv = None;
                                self.db_view = Some(ai);
                            }
                        });
                    }
                    continue;
                }
                let (title, input) = roster::attack_title(&a.name, &f.moves);
                let mut hover = format!("DB Attack/{}", a.name);
                if !input.is_empty() {
                    hover = format!("input: {input}\n{hover}");
                }
                let open = cur.map(|c| c.0 == ai).unwrap_or(false);
                let mut h = egui::CollapsingHeader::new(egui::RichText::new(&title).strong()).id_salt(("atk", &a.name)).default_open(open);
                // a newly opened move: its header opens (even one collapsed by hand) and the list scrolls to it
                if open && reveal {
                    h = h.open(Some(true));
                }
                let r = h.show(ui, |ui| {
                    for g in roster::groups(&a.name, &a.anims) {
                        let sel = g.parts.iter().any(|(n, _)| cur == Some((ai, *n)));
                        ui.horizontal(|ui| {
                            let missing = g.parts.iter().all(|(n, _)| !f.table.contains_key(&a.anims[*n].key));
                            let mut t = egui::RichText::new(&g.label);
                            if missing {
                                t = t.color(weak);
                            }
                            let r = ui.selectable_label(sel, t);
                            if sel && reveal {
                                r.scroll_to_me(Some(egui::Align::Center));
                            }
                            let keys: Vec<&str> = g.parts.iter().map(|(n, _)| a.anims[*n].key.as_str()).collect();
                            let note = if missing { format!("\n({})", roster::missing_anim(keys[0])) } else { String::new() };
                            // steps with no row of their own (they go on in, or play again, this row's montage)
                            let more: String = a.shared.iter().filter(|s| g.parts.iter().any(|(n, _)| *n == s.0)).map(|(_, func, step)| format!("\n+ Lua {func}{}: this montage too", step.map(|s| format!(" (step {s})")).unwrap_or_default())).collect();
                            let r = r.on_hover_text(format!("{}\nLua {}{more}{note}", keys.join("\n"), a.anims[g.parts[0].0].func));
                            if r.clicked() {
                                clicked = Some((ai, hit_part(&f, a, &g)));
                            }
                            let func = a.anims[g.parts[0].0].func.clone();
                            if func.starts_with("ActionAttack") && func.ends_with(|c: char| c.is_ascii_digit()) {
                                r.context_menu(|ui| {
                                    if ui.button("Remove this step").on_hover_text("whatever went on to this step (the step before, or the move's start) goes on to the step after it instead; revert it in Changes").clicked() {
                                        remove_req = Some((ai, func.clone()));
                                        ui.close();
                                    }
                                });
                            }
                            let mut into: Vec<String> = Vec::new();
                                for (n, _) in &g.parts {
                                    let am = f.table.get(&a.anims[*n].key).map(|p| import::slug(p)).unwrap_or_default();
                                    for c in f.cancels.get(&am).into_iter().flatten() {
                                        let s = roster::into_short(&c.into);
                                        if !into.contains(&s) {
                                            into.push(s);
                                        }
                                    }
                                }
                            if g.parts.len() > 1 {
                                for (n, p) in &g.parts {
                                    let r = ui
                                        .selectable_label(cur == Some((ai, *n)), egui::RichText::new(p).small())
                                        .interact(egui::Sense::click_and_drag())
                                        .on_hover_text(format!("{}\ndrag beside another part to reorder (parts added with Split)\nright-click: drop this part", a.anims[*n].key));
                                    // drag to reorder: the part dropped here takes this one's place in the step
                                    r.dnd_set_drag_payload((ai, *n));
                                    // a | in the gap it would land in: before this part on its left half, after on its right
                                    let after = ui.ctx().pointer_latest_pos().is_some_and(|p| p.x > r.rect.center().x);
                                    if r.dnd_hover_payload::<(usize, usize)>().is_some_and(|h| h.0 == ai && h.1 != *n) {
                                        let gap = ui.spacing().item_spacing.x * 0.5;
                                        let x = if after { r.rect.right() + gap } else { r.rect.left() - gap };
                                        ui.painter().vline(x, r.rect.y_range().expand(3.0), egui::Stroke::new(2.0, Color32::from_rgb(110, 160, 230)));
                                    }
                                    if let Some(h) = r.dnd_release_payload::<(usize, usize)>().filter(|h| h.0 == ai && h.1 != *n) {
                                        move_req = Some((ai, h.1, *n, after));
                                    }
                                    if r.clicked() {
                                        clicked = Some((ai, *n));
                                    }
                                    r.context_menu(|ui| {
                                        if ui.button("Drop this part").on_hover_text("the step starts on its next part: a lead-in (TrackingProcess's rush-in anim) stops playing; revert it in Changes").clicked() {
                                            drop_req = Some((ai, *n));
                                            ui.close();
                                        }
                                    });
                                }
                            }
                            if !into.is_empty() {
                                ui.label(egui::RichText::new(format!("→ {}", into.join(", "))).small().color(Color32::from_rgb(110, 160, 230)))
                                    .on_hover_text("cancels into (from this hit's cancel windows)");
                            }
                        });
                        if self.full {
                            for (n, _) in &g.parts {
                                let m = &a.anims[*n];
                                let step = m.step.map(|s| format!(" step {s}")).unwrap_or_default();
                                ui.label(egui::RichText::new(format!("    {}{step}  {}", m.key, m.func)).small().color(weak));
                            }
                        }
                    }
                    // a new combo step after the last one
                    let kinds: Vec<&str> = ["Ground", "Air"].into_iter().filter(|k| a.anims.iter().any(|m| m.func.contains(&format!("_{k}_")))).collect();
                    if !kinds.is_empty() {
                        if ui.small_button("copy in...").on_hover_text("replace this move with a copy of another move: another fighter's, or this fighter's").clicked() {
                            copy_req = Some(ai);
                        }
                        ui.menu_button(egui::RichText::new("steps +/-").small(), |ui| {
                            ui.label(egui::RichText::new("a copy of the last step, started by pressing again during it; then Replace... its animation").small().weak());
                            for kind in kinds.clone() {
                                if ui.button(format!("Cut the last {} step", kind.to_lowercase())).on_hover_text("the step before stops going on to it (the Lua's call comes out; the step's function and DB entries stay, unused)").clicked() {
                                    cut_req = Some((ai, kind));
                                    ui.close();
                                }
                            }
                            ui.separator();
                            for kind in kinds {
                                ui.menu_button(format!("{kind} step"), |ui| {
                                    if ui.button("same animation as the last step").clicked() {
                                        step_req = Some((ai, kind, None));
                                        ui.close();
                                    }
                                    if ui.button("a copy of any move's step...").on_hover_text("a step of another move (this fighter's or another's, or this move's own) as the new last step: its Lua, step entry, hitboxes, damage rows and animations").clicked() {
                                        copy_step_req = Some((ai, kind));
                                        ui.close();
                                    }
                                    ui.separator();
                                    ui.label(egui::RichText::new("or an anim key no move names (its own animation, replaceable; the game may still play one natively, not checked):").small());
                                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                                        for k in &free_anim_keys(&f) {
                                            if ui.button(egui::RichText::new(k).monospace()).on_hover_text(f.table.get(k).cloned().unwrap_or_default()).clicked() {
                                                step_req = Some((ai, kind, Some(k.clone())));
                                                ui.close();
                                            }
                                        }
                                    });
                                });
                            }
                        });
                    }
                });
                r.header_response.on_hover_text(hover);
            }
        });
        if let Some((a, n)) = clicked {
            if !self.busy {
                let ctx = ui.ctx().clone();
                self.pick(&ctx, a, n);
            }
        }
        if let Some((ai, kind, key)) = step_req {
            self.add_step(ai, kind, key);
        }
        if let Some((ai, kind)) = cut_req {
            self.cut_step(ai, kind);
        }
        if let Some((ai, n)) = drop_req {
            self.drop_part(ai, n);
        }
        if let Some((ai, n, onto, after)) = move_req {
            self.move_part(ai, n, onto, after);
        }
        if let Some((ai, func)) = remove_req {
            self.remove_step(ai, &func);
        }
        if let Some((ai, kind)) = copy_step_req {
            self.copy_ui = Some(CopyUi { dst: ai, src_pl: f.pl.clone(), src: Some(f.clone()), error: String::new(), src_attack: None, step: Some(kind), steps: None, src_step: None });
        }
        if let Some(ai) = copy_req {
            self.copy_ui = Some(CopyUi { dst: ai, src_pl: f.pl.clone(), src: Some(f.clone()), error: String::new(), src_attack: None, step: None, steps: None, src_step: None });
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
        // the panel takes its content's width each frame: hold it at its own width, or a short "Pick a move." (shown
        // before the move loads) pulls it down to its minimum and MS_PROPS_W / the default never shows
        ui.set_min_width(ui.available_width());
        if let (Some(f), None, Some(ai)) = (self.fighter.clone(), self.mv.as_ref(), self.db_view) {
            if let Some(a) = f.attacks.get(ai) {
                let mut changed = false;
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading(roster::attack_title(&a.name, &f.moves).0);
                    ui.label(egui::RichText::new("No animation found for this move (its Lua isn't one the app can read), so there's no timeline or hitbox preview. Its damage rows are all editable here.").weak());
                    ui.separator();
                    changed = damage_rows(ui, &mut self.project, &self.terms, &f, a, &[], &self.fm.cache, &mut self.want_add);
                    if !a.projectiles.is_empty() {
                        ui.separator();
                        ui.strong("Projectiles");
                        changed |= projectile_rows(ui, &mut self.project, &self.terms, &f, a, &mut self.want_clone, &mut self.want_add);
                    }
                    ui.separator();
                    self.changes_list(ui);
                });
                if changed {
                    self.dirty = true;
                }
                return;
            }
        }
        if !self.full {
            self.quick_fd_run(ui.ctx());
            self.step_table_load(ui.ctx());
        }
        let (Some(f), Some(m)) = (self.fighter.clone(), self.mv.as_ref()) else {
            ui.label("Pick a move.");
            self.changes_list(ui);
            return;
        };
        let (attack, anim, t) = (m.attack, m.anim, self.t);
        let a = &f.attacks[attack];
        let mut changed = false;
        let mut open_part: Option<usize> = None;
        let mut unique_req: Option<(usize, bool)> = None;
        let mut timing_set: Option<(usize, f32, f32)> = None;
        let mut step_act: Option<steptable::StepAct> = None;
        let mut open_lua = false;
        let mut remove_set: Option<(usize, bool)> = None;
        let mut dup_set: Option<usize> = None;
        let mut edit_copy: Option<usize> = None;
        // a value changed (or Pick...) on the game's own notify: the copy is made first, then this goes on it
        let mut game_set: Option<(usize, Option<project::NewNotify>, Option<(notifyui::PickKind, String)>)> = None;
        let mut revert_key: Option<String> = None;
        let mut open_clip_import: Option<String> = None;
        let mut step_in_set: Option<bool> = None;
        let mut param_set = false;
        let mut place_set: Option<(usize, Vec<(String, String)>)> = None;
        let mut place_revert: Option<usize> = None;
        let mut cancel_act: Option<CancelAct> = None;
        // the cancels the move's Lua opens while this montage plays (the last sim run of this move), read-only
        let lua_cancels: Vec<(String, &'static str)> = match (&self.sim, self.mv.as_ref()) {
            (Some((sa, run)), Some(mv)) if *sa == attack => {
                let mut v: Vec<(String, &'static str)> = Vec::new();
                for fr in &run.frames {
                    if fr.anim.and_then(|i| run.montages.get(i)).is_some_and(|l| l.montage.path == mv.montage.path) {
                        for c in &fr.cancels {
                            if !v.contains(c) {
                                v.push(c.clone());
                            }
                        }
                    }
                }
                v
            }
            _ => Vec::new(),
        };
        // MS_AUTOSHOT_SCROLL=<px>: autoshots of the panel further down. Both ways: text wraps to the panel, and a
        // grid wider than it scrolls sideways instead of setting the panel's minimum width
        // (not shrunk to its content sideways: that would pull the panel down to its minimum width)
        let mut sa = egui::ScrollArea::both().auto_shrink([false, true]);
        if let Some(px) = std::env::var("MS_AUTOSHOT_SCROLL").ok().and_then(|v| v.parse::<f32>().ok()) {
            sa = sa.vertical_scroll_offset(px);
        }
        sa.show(ui, |ui| {
            let m = self.mv.as_ref().unwrap();
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.full, false, "Quick").on_hover_text("the values most changes need, in plain words");
                ui.selectable_value(&mut self.full, true, "Full").on_hover_text("every DB value, raw notifies and anim ids");
            });
            ui.heading(roster::anim_title(&a.name, &f.moves, &a.anims, anim));
            let (_, input) = roster::attack_title(&a.name, &f.moves);
            if !input.is_empty() {
                ui.label(format!("Input: {input}"));
            }
            // the animation this step plays: replace it, or back to the game's
            let key = a.anims[anim].key.clone();
            let table = format!("/Game/Character/Common/AnimTable/DA_AnimTable_{}", f.pl);
            let replaced = self.project.montage_ops().iter().any(|o| matches!(o, zen::MontageOp::Row { table: t, key: k, .. } if *t == table && *k == key));
            ui.horizontal_wrapped(|ui| {
                let clip = m.montage.segments.first().map(|s| s.clip_name().to_string()).unwrap_or_default();
                ui.label("Animation");
                ui.label(egui::RichText::new(&clip).monospace()).on_hover_text(format!("montage {}", m.montage.path));
                if m.montage.segments.first().is_some_and(|s| f.studio_clips.contains_key(&s.clip_path)) {
                    ui.label(egui::RichText::new("your clip").small().color(Color32::from_rgb(120, 200, 140))).on_hover_text("a clip of this project (from Blender): previewed from its file, cooked by Studio on export. Re-import it in Changes after a new Blender export");
                }
                if m.warnings.iter().any(|w| w == ANIM_SPEED_WARN) {
                    ui.label(egui::RichText::new("ⓘ").weak()).on_hover_text(format!("{ANIM_SPEED_WARN}: an ANS_AnimSpeed window here doesn't save its rate (UE leaves it at the class default, which isn't known), so the timeline and frame data play it at 1.0"));
                }
                ui.menu_button("Replace...", |ui| {
                    if ui.button("Another animation clip (keeps this move's timeline)").on_hover_text("the move's hit windows, cancels, effects and sounds stay; only the motion changes").clicked() {
                        self.picker = Some(notifyui::Picker::new(notifyui::PickKind::Clip, anim, key.clone()));
                        ui.close();
                    }
                    if ui.button("Another montage (with its own timeline)").on_hover_text("the step plays that montage as it is, notifies and all").clicked() {
                        self.picker = Some(notifyui::Picker::new(notifyui::PickKind::Montage, anim, key.clone()));
                        ui.close();
                    }
                    if ui.button("A clip from Blender (.psa / .ueanim)...").on_hover_text("your own animation, keeping this move's timeline; Studio cooks it on export (no Unreal)").clicked() {
                        open_clip_import = Some(key.clone());
                        ui.close();
                    }
                });
                if replaced && ui.small_button("Back to the game's").clicked() {
                    revert_key = Some(key.clone());
                }
            });
            // Step in: only a part Split added lacks one (a step's own parts already have the game's)
            let lua = attack_lua(&f, a, &self.project).unwrap_or_default();
            match steps::step_in_of(&lua, &key) {
                Some(mut on) => {
                    if ui.checkbox(&mut on, "Step in").on_hover_text("close in on the opponent again as this part starts, like the move's first part does. Uses this step's tracking values (Steps below); a whiffed hit before it doesn't step in").changed() {
                        step_in_set = Some(on);
                    }
                    if on {
                        for why in step_in_blockers(&self.project, a, anim) {
                            ui.label(egui::RichText::new(why).small().color(egui::Color32::from_rgb(230, 170, 60)));
                        }
                    }
                }
                None => {
                    ui.add_enabled(false, egui::Checkbox::new(&mut false, "Step in")).on_disabled_hover_text("only for a part added with Split: this one plays through the move's own script");
                }
            }
            // frame data at a glance (the training stage's run, redone on each edit)
            if !self.full {
                let fresh = self.quick_fd_key();
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.strong("Frame data");
                        match &self.quick_fd {
                            Some((k, Ok((h, b)))) => {
                                let o = |v: Option<u32>| v.map(|x| x.to_string()).unwrap_or("-".into());
                                let adv = |d: Option<&sim::FrameData>| match d.and_then(|d| d.adv) {
                                    Some(a) => format!("{}{a}", if a > 0 { "+" } else { "" }),
                                    None => "?".into(),
                                };
                                ui.label(format!("startup {}", o(h.startup)));
                                ui.label(format!("active {}", h.active));
                                ui.label(format!("recovery {}", o(h.recovery)));
                                ui.label(format!("on hit {}", adv(Some(h))));
                                ui.label(format!("on block {}", adv(b.as_ref())));
                                ui.label(format!("damage {:.1}", h.damage));
                                if !h.for_step.is_empty() {
                                    ui.label(egui::RichText::new(format!("for {}", h.for_step)).weak().small());
                                }
                                if Some(k) != fresh.as_ref() {
                                    ui.spinner();
                                }
                            }
                            Some((_, Err(e))) => {
                                ui.label(egui::RichText::new(format!("not run: {e}")).weak());
                            }
                            None => {
                                ui.spinner();
                            }
                        }
                    })
                    .response
                    .on_hover_text("the open step run in the training stage: one press for the first step, or the button pressed up to just before this step starts so the run ends on it (startup from the step's first frame, on hit / on block from its last hit), against a standing and a guarding dummy at the stage's spacing; ? = the dummy's recovery isn't measured. The Training stage tab shows it frame by frame, mashed or pressed as you set");
                });
            }
            if self.full {
                ui.label(egui::RichText::new(&a.anims[anim].key).small().weak());
                ui.label(format!("montage {}", import::slug(&m.montage.path)));
                ui.label(format!("t {:.3}s  frame {:.1}", t, m.montage.frame(t)));
                if ui.button("Edit Lua...").on_hover_text(format!("ActionAttack{}.lua in a code window; Save writes the project's copy, which the training stage runs and export ships", a.name)).clicked() {
                    open_lua = true;
                }
            }
            for w in m.warnings.iter().filter(|w| *w != ANIM_SPEED_WARN) {
                ui.colored_label(Color32::YELLOW, w);
            }
            ui.separator();
            if let Some(i) = self.selected {
                if let Some(n) = m.notifies.get(i) {
                    ui.strong(&n.name);
                    let src = if n.clip.is_empty() { "montage".to_string() } else { format!("clip {}", n.clip) };
                    if n.cut {
                        ui.colored_label(Color32::from_rgb(230, 120, 90), "outside the trim: doesn't play (Trim > Play whole move to reach it)");
                    } else if n.removed {
                        ui.colored_label(Color32::from_rgb(230, 120, 90), "removed by this project");
                    }
                    ui.label(format!(
                        "{src}\n{:.3}s{}  f{:.1}{}",
                        n.t,
                        if n.dur > 0.0 { format!(" +{:.3}s", n.dur) } else { String::new() },
                        m.montage.frame(n.t),
                        if n.dur > 0.0 { format!("-{:.1}", m.montage.frame(n.t + n.dur)) } else { String::new() }
                    ));
                    if (n.idx.is_some() || n.added.is_some()) && !n.removed {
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
                    if let Some(k) = n.added {
                        if let Some(a) = self.project.notifies.get(k) {
                            ui.colored_label(Color32::from_rgb(120, 200, 120), format!("added by this project (copy of {} #{})", import::slug(&a.donor), a.donor_idx));
                        }
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Duplicate").on_hover_text("a copy of this notify at the playhead (Ctrl+D); then drag it and edit its values").clicked() {
                            dup_set = Some(i);
                        }
                        if n.added.is_some() && ui.button("Remove").on_hover_text("drop this added notify (Delete key)").clicked() {
                            remove_set = Some((i, true));
                        }
                    });
                    if let Some(k) = n.added {
                        if let Some(a) = self.project.notifies.get(k) {
                            let mut bones: Vec<String> = f.skel.names.clone();
                            bones.extend(f.skel.sockets.keys().cloned());
                            let (np, pick) = notify_params(ui, &self.fm, a, catalog(&self.fm.cache), &bones);
                            if let Some(np) = np {
                                self.project.notifies[k] = np;
                                param_set = true;
                            }
                            if let Some((kind, key)) = pick {
                                self.picker = Some(notifyui::Picker::new(kind, k, key));
                            }
                        }
                    } else if !n.removed && !n.cut && n.idx.is_some() {
                        // the game's own notify: its values shown editable; the first change swaps in this move's
                        // copy (edit_copy) and lands on it, so there is no separate copy step
                        ui.label(egui::RichText::new("the game's own notify: changing a value gives this move an editable copy in its place (the original is removed from this move only)").weak().size(11.0));
                        match donor_for(m, &self.fm.cache, &f.pl, &game_id(n)) {
                            Ok(g) => {
                                let mut bones: Vec<String> = f.skel.names.clone();
                                bones.extend(f.skel.sockets.keys().cloned());
                                let (np, pick) = notify_params(ui, &self.fm, &g, catalog(&self.fm.cache), &bones);
                                if np.is_some() || pick.is_some() {
                                    game_set = Some((i, np, pick));
                                }
                            }
                            Err(_) => {
                                if ui.button("Edit values").on_hover_text("this move gets an editable copy of the notify in its place (the original is removed from this move)").clicked() {
                                    edit_copy = Some(i);
                                }
                            }
                        }
                    }
                    if is_effect(n) && !n.removed && !n.cut && (n.added.is_some() || n.idx.is_some()) {
                        let mut bones: Vec<String> = f.skel.names.clone();
                        bones.extend(f.skel.sockets.keys().cloned());
                        let edited = n.added.and_then(|k| self.project.notifies.get(k)).map(|a| a.params.iter().any(|(k, _)| placement_key(k))).unwrap_or(false);
                        let (sets, revert) = placement_ui(ui, &n.props, &bones, i, edited, n.added.is_none());
                        if !sets.is_empty() {
                            place_set = Some((i, sets));
                        }
                        if revert {
                            place_revert = Some(i);
                        }
                    }
                    if n.idx.is_some() {
                        ui.horizontal(|ui| {
                            if n.cut {
                            } else if n.removed {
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
                        // tint: the whole effect's colours, in this move's own copy of it
                        if !n.removed && !n.cut && (n.idx.is_some() || n.added.is_some()) {
                            let cur = self.project.fx.iter().find(|e| e.system == id && e.target == fxedit::Target::Tint).map(|e| e.value.clone());
                            let mut rgb = cur.as_ref().filter(|v| v.len() == 6).map(|v| [v[3], v[4], v[5]]).unwrap_or([1.0; 3]);
                            let mut val = cur.as_ref().and_then(|v| v.get(2).copied()).unwrap_or(1.0);
                            let mut set: Option<Option<Vec<f32>>> = None;
                            let reach = match self.tint_reach.get(&path) {
                                Some(r) => Some(*r),
                                None => {
                                    let r = match self.effects.get(&path) {
                                        Some(FxEntry::Cascade(sys, _)) => Some(sys.color_samples().chunks(4).any(|c| c[..3].iter().any(|x| *x != 0.0))),
                                        Some(FxEntry::Ready(sys, _)) => Some(
                                            !fxedit::color_curves(sys).is_empty()
                                                || !fxedit::tint_literals(sys, &fxedit::COLOR_IDENTITY, &|_, _| None).is_empty(),
                                        ),
                                        _ => None,
                                    };
                                    if let Some(r) = r {
                                        self.tint_reach.insert(path.clone(), r);
                                    }
                                    r
                                }
                            };
                            if reach == Some(false) && cur.is_none() {
                                ui.label(
                                    egui::RichText::new("Tint: this effect's colours come from its textures and materials only; a tint has nothing to change")
                                        .weak()
                                        .size(11.0),
                                );
                            } else {
                                ui.horizontal(|ui| {
                                    ui.label("Tint").on_hover_text(
                                        "multiplies the effect's particle colours by this colour (white: as the game has it); the \
                                         textures' own colours are multiplied too, so a light colour reads best",
                                    );
                                    let mut ch = ui.color_edit_button_rgb(&mut rgb).changed();
                                    ch |= ui.add(egui::DragValue::new(&mut val).range(0.0..=8.0).speed(0.01).max_decimals(2).prefix("brightness ")).changed();
                                    if ch {
                                        set = Some(Some(vec![0.0, 1.0, val, rgb[0], rgb[1], rgb[2]]));
                                    }
                                    if cur.is_some() && ui.small_button("↺").on_hover_text("no tint (the move plays the game's effect again if nothing else was changed on its copy)").clicked() {
                                        set = Some(None);
                                    }
                                });
                                ui.label(egui::RichText::new("tints only this move: it plays its own copy of the effect").weak().size(11.0));
                            }
                            match set {
                                Some(Some(v)) => {
                                    // every notify of this move that plays the effect gets the copy (montage and clip)
                                    let mut homes: Vec<(String, String)> = m
                                        .notifies
                                        .iter()
                                        .filter(|o| (o.idx.is_some() || o.added.is_some()) && data::effect_of(&o.props).is_some_and(|e| e.1 == path))
                                        .map(|o| notify_home(m, o))
                                        .collect();
                                    homes.sort();
                                    homes.dedup();
                                    for (hm, hc) in homes {
                                        if fxedit::shown(&self.project.fx_copies, &hm, &hc, &path) == path {
                                            if let Some(c) = fxedit::new_copy(&self.project.fx_copies, &self.project.name, &path, &hm, &hc) {
                                                self.project.fx_copies.push(c);
                                            }
                                        }
                                    }
                                    let copy = fxedit::shown(&self.project.fx_copies, &mon, &clip, &path).to_string();
                                    if copy != path {
                                        let e = fxedit::FxEdit { system: copy, target: fxedit::Target::Tint, value: v };
                                        fxedit::set(&mut self.project.fx, e, &fxedit::COLOR_IDENTITY);
                                        self.dirty = true;
                                    } else {
                                        self.status = format!("{path}: no free copy path for this move");
                                    }
                                }
                                Some(None) => {
                                    self.project.fx.retain(|e| !(e.system == id && e.target == fxedit::Target::Tint));
                                    if id != path && !self.project.fx.iter().any(|e| e.system == id) {
                                        self.project.fx_copies.retain(|c| c.path != id);
                                    }
                                    self.dirty = true;
                                }
                                None => {}
                            }
                        }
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
                    let into = roster::cancel_targets(&n.props);
                    if !into.is_empty() {
                        ui.label("Cancels into:");
                        for c in &into {
                            ui.label(format!("  {}  ({})", roster::into_label(&c.into, &f.moves), c.when));
                        }
                    }
                    if self.full && !n.props.is_null() {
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
            if !self.full {
                if a.anims.len() > 1 {
                    changed |= steptable::show(ui, &mut self.project, &f, a, m, &mut self.step_tab, &mut step_act);
                }
                changed |= quick_values(ui, &mut self.project, &self.terms, &f, a, m, &key, &hb, &mut timing_set, &lua_cancels, &mut cancel_act);
                if !a.projectiles.is_empty() {
                    ui.separator();
                    egui::CollapsingHeader::new(format!("Projectiles this move fires ({})", a.projectiles.len())).id_salt("q_prj").show(ui, |ui| {
                        ui.label(egui::RichText::new("size (スケール), hitbox radius (コリジョン 半径), lifetime (寿命), speed...").small().weak());
                        changed |= projectile_rows(ui, &mut self.project, &self.terms, &f, a, &mut self.want_clone, &mut self.want_add);
                    });
                }
            } else {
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
                    let hv = project::get(&a.attack_param, &base).cloned().unwrap_or_default();
                    struct_bar(ui, &self.project, &self.terms, &self.fm.cache, &ap_file, &base, &hv, &mut self.want_add);
                    egui::Grid::new(("hbg", i)).num_columns(3).show(ui, |ui| {
                        let obj = hv.as_object().cloned().unwrap_or_default();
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
            for row in rows.clone() {
                ui.separator();
                let Some(rv) = a.damage_param.get(&row) else {
                    ui.colored_label(Color32::YELLOW, format!("DamageParam row {row} not found"));
                    continue;
                };
                ui.strong(format!("Damage: {}", self.terms.label(&row)));
                struct_bar(ui, &self.project, &self.terms, &self.fm.cache, &dp_file, &[Seg::Key(row.clone())], rv, &mut self.want_add);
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
            let others = a.damage_param.as_object().map(|o| o.len()).unwrap_or(0).saturating_sub(rows.len());
            if others > 0 {
                ui.separator();
                egui::CollapsingHeader::new(format!("Other damage rows of this move ({others})")).id_salt("otherrows").show(ui, |ui| {
                    ui.label(egui::RichText::new("rows no hitbox here points at: other steps, or ones the Lua applies by name").small().weak());
                    changed |= damage_rows(ui, &mut self.project, &self.terms, &f, a, &rows, &self.fm.cache, &mut self.want_add);
                });
            }
            if !a.projectiles.is_empty() {
                ui.separator();
                egui::CollapsingHeader::new(format!("Projectiles ({})", a.projectiles.len())).id_salt("f_prj").show(ui, |ui| {
                    changed |= projectile_rows(ui, &mut self.project, &self.terms, &f, a, &mut self.want_clone, &mut self.want_add);
                });
            }
            ui.separator();
            egui::CollapsingHeader::new("Steps (ActionAttackParam / CustomizeAttackParam)").id_salt("aap_panel").default_open(std::env::var_os("MS_OPEN_STEPS").is_some()).show(ui, |ui| {
                ui.label(egui::RichText::new("tracking (追従), turning (旋回), inertia (慣性), 弾 lists... per step; the training stage reruns on each edit").small().weak());
                let by_part_id = egui::Id::new("steps_by_part");
                let mut by_part = ui.data_mut(|d| d.get_temp::<bool>(by_part_id)).unwrap_or(true);
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut by_part, true, "By part").on_hover_text("one header per part (as the move list names it): its step values, hitboxes and damage rows; click a part's name to open it");
                    ui.selectable_value(&mut by_part, false, "By step").on_hover_text("ActionAttackParam's steps in file order");
                });
                ui.data_mut(|d| d.insert_temp(by_part_id, by_part));
                if by_part {
                    let cur = Some(anim);
                    changed |= part_params(ui, &mut self.project, &self.terms, &f, a, &self.fm.cache, cur, &mut open_part, &mut unique_req, &mut self.want_add);
                } else {
                    changed |= step_params(ui, &mut self.project, &self.terms, &f, a, &self.fm.cache, &mut self.want_add);
                }
            });
            ui.separator();
            ui.collapsing("Lua plan", |ui| {
                for (func, evs) in &a.plan {
                    ui.label(egui::RichText::new(format!("{func}: {evs:?}")).monospace().size(11.0));
                }
            });
            }
            ui.separator();
            self.changes_list(ui);
        });
        if let Some((n, air)) = unique_req {
            self.make_unique(attack, n, air);
        }
        if let Some(n) = open_part.filter(|&n| n != anim) {
            if !self.busy {
                let ctx = ui.ctx().clone();
                self.pick(&ctx, attack, n);
            }
        }
        if changed {
            self.dirty = true;
        }
        if let Some((i, r)) = remove_set {
            self.set_removed(i, r);
        }
        if let Some((i, t0, d0)) = timing_set {
            self.retime(i, t0, d0);
        }
        if let Some(i) = dup_set {
            self.duplicate_notify(i);
        }
        if let Some(i) = edit_copy {
            self.edit_copy(i);
        }
        if let Some((i, np, pick)) = game_set {
            self.game_value_set(i, np, pick);
        }
        if let Some((i, sets)) = place_set {
            self.set_placement(i, &sets);
        }
        if let Some(i) = place_revert {
            self.revert_placement(i);
        }
        if let Some(on) = step_in_set {
            self.set_step_in(attack, anim, on);
        }
        if let Some(k) = revert_key {
            self.revert_anim(&k);
        }
        if let Some(k) = open_clip_import {
            self.clip_import_open(&k);
        }
        if param_set {
            self.apply_timing();
            self.dirty = true;
        }
        if let Some(act) = cancel_act {
            self.cancel_act(act);
        }
        if let Some(act) = step_act {
            self.step_act(&ui.ctx().clone(), act);
        }
        // MS_AUTOSHOT_LUA=<line>: autoshots open the Lua window once, at that line
        if self.lua_edit.is_none() && std::env::var_os("MS_AUTOSHOT_LUA").is_some() {
            open_lua = true;
        }
        if let (true, Some(f), Some(ai)) = (open_lua, self.fighter.clone(), self.mv.as_ref().map(|m| m.attack)) {
            if let Some(a) = f.attacks.get(ai) {
                self.lua_open(&f, a);
            }
        }
    }

    /// "Point an anim key at a montage": the table, the key, and a montage of the game or an installed mod's pak
    fn animrow_panel(&mut self, ui: &mut egui::Ui) {
        if self.fighter.is_none() {
            return;
        }
        let pl = self.pl.trim().to_string();
        egui::CollapsingHeader::new("Point an anim key at a montage").id_salt("animrow_panel").default_open(std::env::var_os("MS_ANIMROW_OPEN").is_some()).show(ui, |ui| {
            ui.label(egui::RichText::new("For a montage Studio didn't make, such as one an installed mod's pak carries: the key plays it. Written on export (montages.txt row).").weak().size(11.0));
            // the montages the game and the installed mods have, read once per mount, in the background
            let key = format!("{}|{}", self.fm.layer().unwrap_or_default(), self.fm.mount_sig());
            if key != self.animrow.known_for {
                self.animrow.known_for = key.clone();
                self.animrow.known = None;
                let (tx, ctx, fm, name) = (self.tx.clone(), ui.ctx().clone(), self.fm.clone(), self.project.name.clone());
                std::thread::spawn(move || {
                    let lines = fm.ls("HeroGame/Content/Character/**/AM_*").unwrap_or_default();
                    let mods = modpaks::containers(&fm, Some(&name), &|_| {});
                    let _ = tx.send(Msg::Known(key, animrow::Known::build(&lines, &mods)));
                    ctx.request_repaint();
                });
            }
            let a = &mut self.animrow;
            if a.table.is_empty() {
                a.table = pl.clone();
            }
            egui::Grid::new("animrow_grid").num_columns(2).show(ui, |ui| {
                ui.label("table");
                ui.add(egui::TextEdit::singleline(&mut a.table).desired_width(220.0).hint_text("Pl02, or /Game/.../DA_AnimTable_x")).on_hover_text("a fighter (its anim table), or the table's /Game path");
                ui.end_row();
                ui.label("key");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut a.key).desired_width(120.0).hint_text("dx900"));
                    // the open fighter's own keys
                    if let (Some(f), true) = (&self.fighter, a.table.trim() == pl) {
                        egui::ComboBox::from_id_salt("animrow_keys").selected_text("pick").height(300.0).show_ui(ui, |ui| {
                            for k in f.table.keys() {
                                ui.selectable_value(&mut a.key, k.clone(), k);
                            }
                        });
                    }
                });
                ui.end_row();
                ui.label("montage");
                ui.add(egui::TextEdit::singleline(&mut a.montage).desired_width(300.0).hint_text("/Game/Character/Player/.../AM_x")).on_hover_text("type a /Game path, or search below");
                ui.end_row();
            });
            let known = a.known.clone();
            let mine: Vec<String> = self.project.montage_ops().into_iter().filter_map(|o| match o { zen::MontageOp::New { path, .. } => Some(path), _ => None }).collect();
            // the search list: words of the montage field, or of the filter
            let mut chosen = None;
            match &known {
                None => {
                    ui.label("reading the montages of the game and the installed mods...");
                }
                Some(k) => {
                    ui.add(egui::TextEdit::singleline(&mut a.filter).desired_width(300.0).hint_text("search: pl97 idle"));
                    if !a.filter.trim().is_empty() {
                        egui::ScrollArea::vertical().id_salt("animrow_list").max_height(140.0).show(ui, |ui| {
                            for (p, src) in k.matches(&a.filter, 60) {
                                if ui.selectable_label(false, format!("{}{}", p.trim_start_matches("/Game/"), if src == "game" { String::new() } else { format!("   [{src}]") })).clicked() {
                                    chosen = Some(p.clone());
                                }
                            }
                        });
                    }
                }
            }
            if let Some(p) = chosen {
                a.montage = p;
            }
            // the warning
            let m = a.montage.trim().to_string();
            let found = if m.is_empty() {
                None
            } else if let Some(s) = known.as_ref().and_then(|k| k.source(&m)) {
                Some(format!("found: {s}"))
            } else if mine.iter().any(|p| p.eq_ignore_ascii_case(&m)) {
                Some("found: a new montage of this project".to_string())
            } else {
                None
            };
            if let Some(f) = &found {
                ui.label(egui::RichText::new(f).weak().size(11.0));
            } else if !m.is_empty() && known.is_some() {
                ui.label(egui::RichText::new("⚠ not in the game or any installed pak: the export would point the key at a montage that doesn't exist").color(egui::Color32::from_rgb(230, 170, 60)));
            }
            let ready = !a.key.trim().is_empty() && m.starts_with("/Game/");
            if ui.add_enabled(ready, egui::Button::new("Point the key at it")).clicked() {
                match animrow::set_row(&self.project, &a.table, &a.key, &m) {
                    Ok(s) => self.status = format!("montages.txt: {s}"),
                    Err(e) => self.status = format!("anim row: {e:#}"),
                }
            }
        });
    }

    /// the character's Rising aura colour: a template table turned in hue and intensity, fields set by hand (aura.rs)
    fn aura_panel(&mut self, ui: &mut egui::Ui) {
        let pl = self.pl.trim().to_string();
        if pl.is_empty() || self.fighter.is_none() {
            return;
        }
        let had = self.project.aura.iter().find(|e| e.pl == pl).cloned();
        let head = format!("Rising aura colour{}", if had.is_some() { " (edited)" } else { "" });
        egui::CollapsingHeader::new(head).id_salt("aura_panel").default_open(std::env::var_os("MS_AURA_OPEN").is_some()).show(ui, |ui| {
            let mut e = had.clone().unwrap_or_else(|| aura::AuraEdit::new(&pl, &pl));
            ui.label(egui::RichText::new("The colour of the Rising aura, one table per character (DT_AwakingAuraParam). It starts from a table of the game, turned in hue; grey and white stay, glow strength is kept.").weak().size(11.0));
            ui.horizontal(|ui| {
                ui.label("start from");
                ui.add(egui::TextEdit::singleline(&mut e.from).desired_width(60.0).hint_text("Pl20")).on_hover_text("a character whose table the game has (its own, or a base fighter's)");
            });
            // read the template in the background
            let key = format!("{}|{}", e.from, self.fm.layer().unwrap_or_default());
            if key != self.aura_tpl.0 && !e.from.trim().is_empty() {
                self.aura_tpl = (key.clone(), None);
                let (tx, ctx, fm, p, from) = (self.tx.clone(), ui.ctx().clone(), self.fm.clone(), self.project.clone(), e.from.trim().to_string());
                std::thread::spawn(move || {
                    let r = (|| -> anyhow::Result<Vec<(String, Vec<f32>)>> {
                        let (z, cs, _) = project::zen_inputs(&p, &fm, &|_| {})?;
                        let work = std::env::temp_dir().join(format!("ms-aura-{from}"));
                        std::fs::create_dir_all(&work)?;
                        let r = aura::build(&z, &fm.cache, &cs, &work, &aura::AuraEdit::new(&from, &from));
                        let _ = std::fs::remove_dir_all(&work);
                        Ok(aura::fields(&mut r?.0))
                    })()
                    .map_err(|e| format!("{e:#}"));
                    let _ = tx.send(Msg::Aura(key, r));
                    ctx.request_repaint();
                });
            }
            let fields = match &self.aura_tpl.1 {
                None => {
                    ui.label("reading the table...");
                    return;
                }
                Some(Err(m)) => {
                    ui.label(egui::RichText::new(format!("no table to start from: {}", m.lines().next().unwrap_or(""))).color(egui::Color32::from_rgb(230, 170, 60)));
                    return;
                }
                Some(Ok(f)) => f.clone(),
            };
            let mut changed = false;
            let base = fields.iter().find(|f| f.0 == "Type_1.AuraColor").map(|f| [f.1[0], f.1[1], f.1[2]]).unwrap_or([1.0, 0.0, 0.0]);
            ui.horizontal(|ui| {
                ui.label("hue");
                changed |= ui.add(egui::Slider::new(&mut e.hue, -180.0..=180.0).suffix("°")).on_hover_text("turn every coloured value about the grey axis").changed();
                // pick the colour you want: the turn that gets the aura closest to its hue
                let mut rgb = { let c = aura::rotate(base, e.hue); let m = c[0].max(c[1]).max(c[2]).max(1.0); [c[0] / m, c[1] / m, c[2] / m] };
                if ui.color_edit_button_rgb(&mut rgb).on_hover_text("pick the aura's colour: sets the hue turn").changed() {
                    e.hue = aura::shift_for(base, rgb);
                    changed = true;
                }
            });
            ui.horizontal(|ui| {
                ui.label("intensity");
                changed |= ui.add(egui::Slider::new(&mut e.gain, 0.1..=3.0).logarithmic(true).suffix("x")).on_hover_text("multiplies every coloured value (the glow strength stays)").changed();
            });
            let now = aura::preview(&fields, &e);
            let swatch = |v: &[f32]| {
                // linear HDR -> a displayable colour: scaled into range, then gamma
                let m = v[0].max(v[1]).max(v[2]).max(1.0);
                let c = |x: f32| ((x / m).clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0) as u8;
                egui::Color32::from_rgb(c(v[0]), c(v[1]), c(v[2]))
            };
            ui.horizontal(|ui| {
                for row in ["NewRow", "Type_1", "Type_2"] {
                    if let Some(f) = now.iter().find(|f| f.0 == format!("{row}.AuraColor")) {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(34.0, 16.0), egui::Sense::hover());
                        ui.painter().rect_filled(r, 3.0, swatch(&f.1));
                        ui.label(egui::RichText::new(row).size(11.0));
                    }
                }
            });
            egui::CollapsingHeader::new("every field").id_salt("aura_fields").show(ui, |ui| {
                for (path, v) in &now {
                    ui.horizontal(|ui| {
                        let mut nv = v.clone();
                        let mut touched = false;
                        if nv.len() == 4 {
                            let (r, _) = ui.allocate_exact_size(egui::vec2(18.0, 14.0), egui::Sense::hover());
                            ui.painter().rect_filled(r, 2.0, swatch(&nv));
                        }
                        for x in nv.iter_mut() {
                            touched |= ui.add(egui::DragValue::new(x).speed(0.01).max_decimals(3)).changed();
                        }
                        ui.label(egui::RichText::new(path).size(11.0));
                        let set = e.sets.iter().any(|s| s.0 == *path);
                        if touched {
                            e.sets.retain(|s| s.0 != *path);
                            e.sets.push((path.clone(), nv));
                            changed = true;
                        } else if set && ui.small_button("↺").on_hover_text("back to the turned template's value").clicked() {
                            e.sets.retain(|s| s.0 != *path);
                            changed = true;
                        }
                    });
                }
            });
            if had.is_some() && ui.button("remove (back to the base fighter's aura)").clicked() {
                self.project.aura.retain(|a| a.pl != pl);
                self.dirty = true;
                return;
            }
            if changed {
                let neutral = e.hue == 0.0 && e.gain == 1.0 && e.sets.is_empty() && e.from == pl && had.is_none();
                if !neutral {
                    self.project.aura.retain(|a| a.pl != pl);
                    self.project.aura.push(e);
                    self.dirty = true;
                }
            }
        });
    }

    fn changes_list(&mut self, ui: &mut egui::Ui) {
        self.animrow_panel(ui);
        self.aura_panel(ui);
        let n = self.project.change_count();
        // the open move's files and montages, for "this move only"
        let scope: Option<(String, Vec<String>)> = match (&self.fighter, &self.mv, self.db_view) {
            (Some(f), Some(m), _) => f.attacks.get(m.attack).map(|a| (a.db_rel.clone(), a.anims.iter().filter_map(|x| f.table.get(&x.key).cloned()).collect())),
            (Some(f), None, Some(ai)) => f.attacks.get(ai).map(|a| (a.db_rel.clone(), Vec::new())),
            _ => None,
        };
        let only = !self.changes_all && scope.is_some();
        let mine_file = |file: &str| scope.as_ref().is_none_or(|(d, _)| file.starts_with(d.as_str()));
        let mine_montage = |m: &str| scope.as_ref().is_none_or(|(_, ms)| ms.iter().any(|x| x == m));
        let mut revert_all = false;
        let mut ur = None;
        ui.horizontal(|ui| {
            if ui.add_enabled(!self.undo.is_empty(), egui::Button::new("↶ Undo").small()).on_hover_text("Ctrl+Z: back before the last edit").clicked() {
                ur = Some(true);
            }
            if ui.add_enabled(!self.redo.is_empty(), egui::Button::new("↷ Redo").small()).on_hover_text("Ctrl+Shift+Z / Ctrl+Y").clicked() {
                ur = Some(false);
            }
        });
        if let Some(b) = ur {
            self.undo_redo(b);
        }
        // closed by default (the user's pick); a split warning shows on the header while it's closed
        if self.split_issues.0 != self.saves {
            let mut v = split_trim_issues(&self.project);
            if let Some(f) = self.fighter.as_ref() {
                let (i, n) = dx_lead_issues(f, &self.project);
                v.extend(i);
                v.extend(n.into_iter().map(|n| format!("(static only) {n}")));
            }
            self.split_issues = (self.saves, v);
        }
        let nw = self.split_issues.1.iter().filter(|i| !i.starts_with("(static only)")).count();
        let warn = if nw == 0 { String::new() } else { format!("  ⚠ {nw}") };
        let head = egui::CollapsingHeader::new(format!("Changes ({n}){warn}")).id_salt("changes").open(Some(self.show_changes)).show(ui, |ui| {
            if scope.is_some() {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.changes_all, false, "this move");
                    ui.selectable_value(&mut self.changes_all, true, "all");
                    if ui.small_button("revert this move").on_hover_text("drop every change to this move: its values, adds, timing, added notifies, animation rows, and the project's copy of its Lua (a copied-in move goes back to the game's)").clicked() {
                        revert_all = true;
                    }
                });
            }
            // split parts whose trims went missing or don't line up (recounted above, after each save or reload)
            for i in &self.split_issues.1 {
                ui.label(egui::RichText::new(format!("⚠ {i}")).small().color(egui::Color32::from_rgb(230, 170, 60)));
            }
            if self.split_issues.1.iter().any(|i| i.contains("its AN_AnimEnd is removed"))
                && ui.button("Repair end markers").on_hover_text("put back the AN_AnimEnd of every new or trimmed part that lost it (one Ctrl+Z step)").clicked()
            {
                repair_end_markers(&mut self.project);
                self.apply_timing();
                self.dirty = true;
            }
            let mut revert_m = None;
            let mut reimport_c = None;
            let ops_now = self.project.montage_ops();
            for (i, o) in ops_now.iter().enumerate() {
                let (text, mine) = match o {
                    zen::MontageOp::Row { key, montage, .. } => (format!("anim {key} plays {}", import::slug(montage)), self.fighter.as_ref().is_some_and(|f| f.attacks.get(self.mv.as_ref().map(|m| m.attack).unwrap_or(usize::MAX)).is_some_and(|a| a.anims.iter().any(|x| x.key == *key)))),
                    zen::MontageOp::New { path, from, clip, .. } => (format!("new montage {} (copy of {}{})", import::slug(path), import::slug(from), if clip.is_empty() { String::new() } else { format!(", playing {}", import::slug(clip)) }), mine_montage(path)),
                    zen::MontageOp::Trim { montage, from, to } => (format!("{} trimmed to {from:.3}-{to:.3}s", import::slug(montage)), mine_montage(montage)),
                    zen::MontageOp::LuaEnded { montage } => (format!("{} ended by Lua (no AN_AnimEnd needed)", import::slug(montage)), mine_montage(montage)),
                    zen::MontageOp::Clip(c) => (
                        format!("new clip {} from {} (cooked by Studio)", import::slug(&c.path), c.file),
                        ops_now.iter().any(|x| matches!(x, zen::MontageOp::New { path, clip, .. } if *clip == c.path && mine_montage(path))),
                    ),
                };
                if only && !mine {
                    continue;
                }
                // a split part's trim goes only with Unsplit: alone, the whole montage plays the other part's motion twice
                let half = matches!(o, zen::MontageOp::Trim { montage, .. } if unsplit_of(&ops_now, montage, f64::INFINITY).is_some());
                ui.horizontal_wrapped(|ui| {
                    if let zen::MontageOp::Clip(c) = o {
                        if ui.small_button("re-import").on_hover_text("read the clip again from the file it came from (after a new Blender export)").clicked() {
                            reimport_c = Some(c.clone());
                        }
                    }
                    let b = ui.add_enabled(!half, egui::Button::new("revert").small());
                    if half {
                        b.on_disabled_hover_text("half of a split: Unsplit (Trim menu) joins the parts; dropping only this trim plays the other part's motion twice");
                    } else if b.clicked() {
                        revert_m = Some(i);
                    }
                    ui.label(egui::RichText::new(text).monospace().size(11.0)).on_hover_text(o.line().replace('\t', "  "));
                });
            }
            if let Some(c) = reimport_c {
                self.clip_reimport(&c);
            }
            if let Some(i) = revert_m {
                let mut k = 0;
                let _ = self.project.retain_montage_ops(|_| {
                    k += 1;
                    k - 1 != i
                });
                self.reload = true;
                self.dirty = true;
            }
            let mut revert = None;
            for (i, e) in self.project.edits.iter().enumerate() {
                if only && !mine_file(&e.file) {
                    continue;
                }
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
            let mut revert_a = None;
            if let Some(f) = self.fighter.clone() {
                let missing: Vec<project::Add> = self.project.adds.iter().filter(|a| matches!(a, project::Add::Drop { .. }) && !self.drop_warn.contains_key(&a.text())).cloned().collect();
                if !missing.is_empty() {
                    let (root, _) = modpaks::fighter_root(&self.fm, &f.pl, !self.project.vanilla, &modpaks::export_prefix(&self.project.name), &|_| {});
                    let fdb = modpaks::fighter_db(&self.fm, &f.pl, !self.project.vanilla, &modpaks::export_prefix(&self.project.name), &|_| {});
                    let st = project::staged_db(Some(&self.project), &f.pl, &fdb).unwrap_or(fdb);
                    for a in missing {
                        let w = if project::fighter_of(a.target()) == Some(f.pl.as_str()) { project::drop_refs(&self.project, &st, &root.join("lua"), &a) } else { Vec::new() };
                        self.drop_warn.insert(a.text(), w);
                    }
                }
            }
            for (i, a) in self.project.adds.iter().enumerate() {
                if only && !mine_file(a.target()) {
                    continue;
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button("revert").on_hover_text("drop it, and the edits made on what it added").clicked() {
                        revert_a = Some(i);
                    }
                    ui.label(egui::RichText::new(a.describe()).monospace().size(11.0)).on_hover_text(a.text().replace('\t', "  "));
                });
                for w in self.drop_warn.get(&a.text()).into_iter().flatten() {
                    ui.colored_label(Color32::from_rgb(230, 190, 90), format!("   still named: {w}"));
                }
            }
            if let Some(i) = revert_a {
                self.project.remove_add(i);
                self.dirty = true;
                self.reload = true;
            }
            let mut revert_t = None;
            for (i, e) in self.project.timing.iter().enumerate() {
                if only && !mine_montage(&e.montage) {
                    continue;
                }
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
            let mut revert_n = None;
            for (i, n) in self.project.notifies.iter().enumerate() {
                if only && !mine_montage(&n.montage) {
                    continue;
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button("revert").on_hover_text("remove this added notify").clicked() {
                        revert_n = Some(i);
                    }
                    ui.label(egui::RichText::new(notify_line(n)).monospace().size(11.0));
                });
            }
            if let Some(i) = revert_n {
                self.project.notifies.remove(i);
                self.selected = None;
                self.dirty = true;
                self.apply_timing();
            }
            let stale = self.stale_fx.1.clone().unwrap_or_default();
            const STALE: Color32 = Color32::from_rgb(235, 110, 90);
            const STALE_TIP: &str = "unresolved: the files Studio reads don't hold this effect (a mod that was removed or renamed, \
                                     or another Paks folder). Export leaves it out. Remove it, or set the Paks folder that has it and press Open.";
            if !stale.edits.is_empty() || !stale.copies.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "{} effect edit(s) and {} copy(ies) are unresolved",
                            stale.edits.len(),
                            stale.copies.len()
                        ))
                        .color(STALE),
                    )
                    .on_hover_text(format!("{STALE_TIP}\n\n{}", stale.why.join("\n")));
                    if ui.small_button("Remove all unresolved").on_hover_text("drop every unresolved effect edit and copy from the project (undo brings them back)").clicked() {
                        self.project.fx.retain(|e| !stale.edits.contains(&e.line()) && !stale.copies.contains(&e.system));
                        self.project.fx_copies.retain(|c| !stale.copies.contains(&c.path));
                        self.dirty = true;
                    }
                });
            }
            let mut revert_fx = None;
            for (i, e) in self.project.fx.iter().enumerate() {
                let bad = stale.edits.contains(&e.line());
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button(if bad { "remove" } else { "revert" }).clicked() {
                        revert_fx = Some(i);
                    }
                    let t = egui::RichText::new(format!("{}{}  {}", if bad { "unresolved  " } else { "" }, import::slug(&e.system), e.describe())).monospace().size(11.0);
                    if bad {
                        ui.label(t.color(STALE)).on_hover_text(format!("{STALE_TIP}\n{}", e.line()));
                    } else {
                        ui.label(t).on_hover_text(e.line());
                    }
                });
            }
            if let Some(i) = revert_fx {
                self.project.fx.remove(i);
                self.dirty = true;
            }
            let mut revert_c = None;
            for (i, c) in self.project.fx_copies.iter().enumerate() {
                if only && !mine_montage(&c.montage) {
                    continue;
                }
                let bad = stale.copies.contains(&c.path);
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button(if bad { "remove" } else { "revert" }).on_hover_text("play the original again; drops the copy's edits").clicked() {
                        revert_c = Some(i);
                    }
                    let clip = if c.clip.is_empty() { String::new() } else { format!(" [{}]", import::slug(&c.clip)) };
                    let t = egui::RichText::new(format!("{}{}{clip}  plays a copy of {}", if bad { "unresolved  " } else { "" }, import::slug(&c.montage), import::slug(&c.from))).monospace().size(11.0);
                    if bad {
                        ui.label(t.color(STALE)).on_hover_text(format!("{STALE_TIP}\n{}", c.line()));
                    } else {
                        ui.label(t).on_hover_text(c.line());
                    }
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
        if head.header_response.clicked() {
            self.show_changes = !self.show_changes;
        }
        if let (true, Some((dir, montages)), Some(f)) = (revert_all, scope, self.fighter.clone()) {
            let ai = self.mv.as_ref().map(|m| m.attack).or(self.db_view);
            let Some(a) = ai.and_then(|i| f.attacks.get(i)) else { return };
            let p = &mut self.project;
            p.edits.retain(|e| !e.file.starts_with(&dir));
            p.adds.retain(|x| !x.target().starts_with(&dir));
            p.timing.retain(|e| !montages.contains(&e.montage));
            p.notifies.retain(|x| !montages.contains(&x.montage));
            let keys: Vec<&str> = a.anims.iter().map(|m| m.key.as_str()).collect();
            let table = format!("/Game/Character/Common/AnimTable/DA_AnimTable_{}", f.pl);
            let _ = p.retain_montage_ops(|o| match o {
                zen::MontageOp::Row { table: t, key, .. } => !(*t == table && keys.contains(&key.as_str())),
                zen::MontageOp::New { path, .. } | zen::MontageOp::Trim { montage: path, .. } | zen::MontageOp::LuaEnded { montage: path } => !montages.contains(path),
                zen::MontageOp::Clip(_) => true,
            });
            let lua = p.lua_dir().join(format!("{}/Script/Character/Player/{}/Battle/Action/Attack/ActionAttack{}.lua", import::C, f.pl, a.name));
            let _ = std::fs::remove_file(lua);
            self.status = format!("{}: back to the game's", a.name);
            self.selected = None;
            self.dirty = true;
            self.reload = true;
        }
    }

    fn timeline(&mut self, ui: &mut egui::Ui) {
        if self.mv.is_none() {
            ui.label("Timeline");
            return;
        }
        ui.horizontal(|ui| {
            let was = (self.sim_on, self.play_on, self.combo_on);
            if ui.selectable_label(!self.sim_on, "Montage").on_hover_text("the open anim's notifies, in anim time").clicked() {
                (self.sim_on, self.play_on, self.combo_on) = (false, false, false);
            }
            if ui.selectable_label(self.sim_on && !self.play_on && !self.combo_on, "Training stage")
                .on_hover_text("run the move's Lua the way the game does and play it frame by frame (60 fps)").clicked()
            {
                (self.sim_on, self.play_on, self.combo_on) = (true, false, false);
            }
            if ui.selectable_label(self.play_on, "Play")
                .on_hover_text("play the fighter live against the dummy (pad or keyboard): the same Lua sim, in real time").clicked()
            {
                (self.sim_on, self.play_on, self.combo_on) = (true, true, false);
            }
            if ui.selectable_label(self.combo_on, "Combo")
                .on_hover_text("script inputs at set frames, run them through the Play sim, and see which hits connect").clicked()
            {
                (self.sim_on, self.play_on, self.combo_on) = (true, false, true);
            }
            if was != (self.sim_on, self.play_on, self.combo_on) {
                if !self.play_on {
                    self.play = None;
                }
                self.sim = None;
                self.sim_dirty = true;
                self.combo.dirty = true;
                self.combo.busy = false;
                self.combo.gen += 1;
            }
        });
        if self.combo_on {
            self.combo_timeline(ui);
            return;
        }
        if self.play_on {
            self.play_timeline(ui);
            return;
        }
        if self.sim_on {
            if self.sim_dirty && !self.sim_busy {
                self.start_sim(ui.ctx());
            }
            self.sim_timeline(ui);
            return;
        }
        let Some(m) = self.mv.as_ref() else { return };
        let len = m.montage.length.max(1e-3);
        // the row's buttons change self (GIF recording too): it reads its own copy of the montage
        let mo = m.montage.clone();
        let (m_attack, m_anim) = (m.attack, m.anim);
        ui.horizontal_wrapped(|ui| {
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
            ui.checkbox(&mut self.show_hitboxes, "hitboxes").on_hover_text("hitbox spheres, here, on Training stage and Play, and in GIFs");
            if ui.checkbox(&mut self.cam_follow, "follow").on_hover_text("the camera follows the fighter (its root bone) as on Training stage; off: fixed on the move's start spot (combo steps often start forward of the origin)").changed() && !self.cam_follow {
                self.cam_anchor = None;
            }
            ui.checkbox(&mut self.show_effects, "effects")
                .on_hover_text("draw effect notifies' particles (Niagara CPU emitters and Cascade systems, mesh and sprite renderers; materials approximate)");
            let st = sound::status();
            let tip = format!(
                "play sound notifies' cues as the playhead passes them (Play); the cue's sheet is read from the game once, then cached{}",
                if st.is_empty() { String::new() } else { format!("\nlast: {st}") }
            );
            if ui.checkbox(&mut self.play_sounds, "sounds").on_hover_text(tip).changed() && !self.play_sounds {
                sound::stop();
            }
            self.gif_controls(ui);
            self.psk_psa_controls(ui);
            ui.checkbox(&mut self.show_fx_markers, "markers").on_hover_text("a cyan marker at each playing effect's socket + offset, with the effect's name");
            ui.checkbox(&mut self.game_look, "game look").on_hover_text(
                "finish the frame as the game does: HDR, exposure, UE's bloom and the stages' colour grade \
                 (training stage values). Off: colours clamped as before",
            );
            ui.checkbox(&mut self.tl_advanced, "Advanced")
                .on_hover_text("show every notify as its own row, including engine bookkeeping (sections, anim end, camera)");
            let mut pick: Option<data::Donor> = None;
            ui.menu_button("+ Notify", |ui| {
                ui.label(egui::RichText::new("adds at the playhead; drag it, then set its values on the right").small().weak());
                let cat = catalog(&self.fm.cache);
                note_project(&self.project);
                if cat.is_empty() {
                    ui.label(egui::RichText::new("no notifies to copy yet: they come from the fighters' cached montages (open a fighter first)").small());
                }
                for (name, what) in ADD_FIRST {
                    if let Some(d) = plainest(cat, name, &self.pl) {
                        if ui.button(format!("{what}  ({name})")).clicked() {
                            pick = Some(d.clone());
                            ui.close();
                        }
                    }
                }
                ui.separator();
                ui.menu_button("Other classes", |ui| {
                    egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                        let mut names: Vec<&str> = cat.iter().map(|d| d.name.as_str()).filter(|n| n.starts_with("AN")).collect();
                        names.sort();
                        names.dedup();
                        for name in names {
                            if ui.button(name).clicked() {
                                pick = plainest(cat, name, &self.pl).cloned();
                                ui.close();
                            }
                        }
                    });
                });
            });
            let trimmed = mo.trim;
            let mut trim: Option<Option<bool>> = None;
            let mut split: Option<bool> = None;
            let (mo_attack, mo_anim) = (m_attack, m_anim);
            let mut unsplit = false;
            let mo_path = self.mv.as_ref().map(|m| m.montage.path.clone()).unwrap_or_default();
            let trim_label = if trimmed.is_some() { "Trim (on)" } else { "Trim" };
            let mut trim_edit = self.trim_edit;
            let mut trim_set: Option<(f32, f32)> = None;
            let menu = ui.menu_button(trim_label, |ui| {
                ui.label(egui::RichText::new("cut the move's animation; notifies outside the cut don't play").small().weak());
                if ui.button("Start at playhead").clicked() {
                    trim = Some(Some(true));
                    ui.close();
                }
                if ui.button("End at playhead").clicked() {
                    trim = Some(Some(false));
                    ui.close();
                }
                // the playhead only reaches the trimmed part: a wider window (or any exact one) is typed here
                let full = self.mv.as_ref().map(|m| m.montage.untrimmed_length()).unwrap_or(0.0);
                let e = trim_edit.get_or_insert(trimmed.unwrap_or((0.0, full)));
                ui.label(egui::RichText::new(format!("window, seconds of the whole montage (0 to {full:.3}); wider works too")).small().weak());
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut e.0).range(0.0..=full).speed(1.0 / 60.0).max_decimals(4).suffix(" s"));
                    ui.label("to");
                    ui.add(egui::DragValue::new(&mut e.1).range(0.0..=full).speed(1.0 / 60.0).max_decimals(4).suffix(" s"));
                    if ui.button("Set").clicked() {
                        trim_set = Some(*e);
                        ui.close();
                    }
                });
                ui.separator();
                ui.label(egui::RichText::new("Split part here").small().strong());
                let pre = |after| self.fighter.as_ref().and_then(|f| f.attacks.get(mo_attack).map(|a| split_preview(f, mo_attack, mo_anim, after, &attack_lua(f, a, &self.project).unwrap_or_default(), &self.project.montage_ops()))).unwrap_or_default();
                let (pa, pb) = (pre(true), pre(false));
                if ui.button("New part after").on_hover_text(&pa).clicked() {
                    split = Some(true);
                    ui.close();
                }
                ui.label(egui::RichText::new(&pa).small().weak());
                if ui.button("Replace the lead-in part before").on_hover_text(&pb).clicked() {
                    split = Some(false);
                    ui.close();
                }
                ui.label(egui::RichText::new(&pb).small().weak());
                ui.separator();
                match trimmed {
                    Some((a, b)) => ui.label(egui::RichText::new(format!("plays {a:.3}s to {b:.3}s of the montage")).small()),
                    None => ui.label(egui::RichText::new("not trimmed").small().weak()),
                };
                let mut le = self.project.lua_ended(&mo_path);
                if ui
                    .checkbox(&mut le, "ended by Lua (time limit)")
                    .on_hover_text("this part has no AN_AnimEnd on purpose: its Lua ends it (a Sleep / time limit). Without the tick, export refuses a montage Studio made or cut that can't end itself")
                    .changed()
                {
                    match self.project.set_lua_ended(&mo_path, le) {
                        Ok(()) => self.dirty = true,
                        Err(e) => self.status = format!("ended by Lua: {e:#}"),
                    }
                }
                let us = self.mv.as_ref().and_then(|m| unsplit_of(&self.project.montage_ops(), &m.montage.path, m.montage.untrimmed_length() as f64));
                let reset = ui.add_enabled(trimmed.is_some() && us.is_none(), egui::Button::new("Reset trim (whole montage)"));
                let reset = match &us {
                    Some(u) => reset.on_disabled_hover_text(format!("this part is half of a split: {} also plays {:.3}-{:.3}s of the montage, so the whole montage would play that motion twice. Unsplit joins the halves instead", import::slug(if u.drop == mo_path { &u.keep } else { &u.drop }), u.drop_trim.0, u.drop_trim.1)),
                    None => reset.on_hover_text("play the whole montage again (Ctrl+Z undoes it)"),
                };
                if reset.clicked() {
                    trim = Some(None);
                    ui.close();
                }
                if let Some(u) = &us {
                    ui.label(egui::RichText::new("half of a split: no reset (the other half's motion would play twice)").small().color(egui::Color32::from_rgb(230, 170, 60)));
                    if ui.button("Unsplit (join the parts)").on_hover_text(u.describe()).clicked() {
                        unsplit = true;
                        ui.close();
                    }
                    ui.label(egui::RichText::new(u.describe()).small().weak());
                }
            });
            // the typed window lives while the menu is open
            self.trim_edit = if menu.inner.is_some() { trim_edit } else { None };
            if let Some(t) = trim {
                self.trim_here(t);
            }
            if let Some(w) = trim_set {
                self.trim_window(Some(w), None);
            }
            if let Some(after) = split {
                self.split_here(after);
            }
            if unsplit {
                self.unsplit_here();
            }
            if let (Some(d), Some(m)) = (pick, self.mv.as_ref()) {
                let nn = project::NewNotify {
                    montage: m.montage.path.clone(),
                    donor: d.asset.clone(),
                    donor_idx: d.idx,
                    name: d.name.clone(),
                    t: 0.0,
                    dur: if d.dur > 0.0 { d.dur } else { 0.0 },
                    props: d.props.clone(),
                    params: Vec::new(),
                };
                self.add_notify_here(nn);
            }
            ui.label(format!(
                "frame {:.1} / {:.0}   {:.3}s{}",
                mo.frame(self.t),
                mo.frame(len) - 1.0,
                self.t,
                if mo.hit_open(self.t) { "   HIT WINDOW" } else { "" }
            ))
            .on_hover_text("timeline: Ctrl + wheel zooms, Shift + wheel pans, right-click a bar for its menu, + on a lane adds one at the playhead");
            if self.tl_zoom > 1.001 && ui.small_button(format!("zoom {:.1}x: fit", self.tl_zoom)).clicked() {
                (self.tl_zoom, self.tl_off) = (1.0, 0.0);
            }
        });
        let Some(m) = self.mv.as_ref() else { return };
        // rows: simple mode groups notifies into a few named lanes and hides engine
        // bookkeeping; Advanced shows one row per raw notify name, montage first
        let adv = self.tl_advanced;
        let lane = |n: &data::Notify| -> Option<String> {
            if adv {
                return Some(format!("{}{}", if n.clip.is_empty() { "0" } else { "1" }, n.name));
            }
            notify_lane(n).map(|(o, l)| format!("{o:02}{l}"))
        };
        let mut rows: Vec<String> = Vec::new();
        // simple: the lanes a move is built from are always there, empty or not, each with its "+"
        if !adv {
            // (their index is simple_lane's sort order)
            for (o, l) in notifyui::LANES.iter().enumerate().filter(|(_, l)| l.always) {
                rows.push(format!("{o:02}{}", l.label));
            }
        }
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
            // the lanes this move doesn't use yet: their adds under one "More" row
            rows.push("99More...".into());
        }
        // each lane's notifies packed onto rows so none overlap (an instant one takes 3 frames of room); a folded
        // lane keeps them all on its first row
        let room = 3.0 / data::FPS;
        let mut sub_of: HashMap<usize, usize> = HashMap::new();
        let mut subs: Vec<usize> = vec![1; rows.len()];
        for (ri, key) in rows.iter().enumerate() {
            let mut order: Vec<usize> = (0..m.notifies.len()).filter(|&i| lane(&m.notifies[i]).as_ref() == Some(key)).collect();
            order.sort_by(|&a, &b| m.notifies[a].t.total_cmp(&m.notifies[b].t).then(a.cmp(&b)));
            let mut ends: Vec<f32> = Vec::new();
            for i in order {
                let n = &m.notifies[i];
                let end = n.t + n.dur.max(room);
                let k = match ends.iter().position(|e| *e <= n.t + 1e-4) {
                    Some(k) => k,
                    None => {
                        ends.push(0.0);
                        ends.len() - 1
                    }
                };
                ends[k] = end;
                sub_of.insert(i, k);
            }
            subs[ri] = ends.len().max(1);
        }
        let folded: Vec<bool> = rows.iter().map(|k| self.tl_folded.contains(k)).collect();
        // the first display row of each lane
        let mut base: Vec<usize> = Vec::with_capacity(rows.len());
        let mut nrows = 0;
        for ri in 0..rows.len() {
            base.push(nrows);
            nrows += if folded[ri] { 1 } else { subs[ri] };
        }
        let disp = |i: usize, ri: usize| base[ri] + if folded[ri] { 0 } else { sub_of.get(&i).copied().unwrap_or(0) };
        let mut fold_toggle: Option<String> = None;
        let row_h = 20.0;
        let label_w = 190.0;
        // a lane's "+" (simple mode): the class to add at the playhead
        let mut lane_add: Option<&'static str> = None;
        // the right-click menu's choice: (notify, what)
        let mut menu_do: Option<(usize, &'static str)> = None;
        let h = (nrows as f32 + 1.5) * row_h;
        let mut pending: Option<(usize, f32, f32)> = None;
        let mut drag = self.drag;
        egui::ScrollArea::vertical().show(ui, |ui| {
            let (resp, pl) = ui.allocate_painter(egui::vec2(ui.available_width(), h), Sense::click_and_drag());
            let r = resp.rect;
            let x0 = r.left() + label_w;
            let w = (r.width() - label_w - 8.0).max(10.0);
            // zoom (Ctrl + wheel, about the pointer) and pan (Shift + wheel, or the wheel sideways): the seconds shown
            if let Some(pp) = resp.hover_pos() {
                let (zoom, scroll, ctrl) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta, i.modifiers.command));
                let vis = len / self.tl_zoom;
                if zoom != 1.0 && ctrl && pp.x > x0 {
                    let at = self.tl_off + (pp.x - x0) / w * vis;
                    self.tl_zoom = (self.tl_zoom * zoom).clamp(1.0, 40.0);
                    let vis2 = len / self.tl_zoom;
                    self.tl_off = at - (pp.x - x0) / w * vis2;
                } else if scroll.x != 0.0 {
                    self.tl_off -= scroll.x / w * vis;
                }
            }
            let vis = len / self.tl_zoom;
            // playing zoomed in: follow the playhead
            if self.playing && (self.t < self.tl_off || self.t > self.tl_off + vis) {
                self.tl_off = self.t - vis * 0.1;
            }
            self.tl_off = self.tl_off.clamp(0.0, (len - vis).max(0.0));
            let t_off = self.tl_off;
            let tx = |t: f32| x0 + (t - t_off) / vis * w;
            // bars, ruler and playhead stay right of the lane names
            let p = pl.with_clip_rect(egui::Rect::from_min_max(egui::pos2(x0 - 3.0, r.top()), r.max));
            pl.rect_filled(r, 0.0, Color32::from_gray(24));
            // frame ruler every 10 game frames
            let total = m.montage.frame(len);
            // finer ticks when zoomed in
            let px_frame = w / (vis * data::FPS);
            let step = if px_frame > 18.0 { 1.0 } else if px_frame > 7.0 { 5.0 } else { 10.0 };
            let mut fr = 1.0;
            let mut tt = 0.0f32;
            while tt <= len {
                let f = m.montage.frame(tt);
                if f >= fr {
                    let x = tx(tt);
                    p.line_segment([egui::pos2(x, r.top()), egui::pos2(x, r.bottom())], Stroke::new(1.0_f32, Color32::from_gray(38)));
                    p.text(egui::pos2(x + 2.0, r.top() + 1.0), egui::Align2::LEFT_TOP, format!("{fr:.0}"), egui::FontId::monospace(10.0), Color32::GRAY);
                    fr += step;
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
                let y0 = r.top() + (base[ri] as f32 + 1.0) * row_h;
                let lane_rows = if folded[ri] { 1 } else { subs[ri] };
                let (name, clip) = (if adv { &key[1..] } else { &key[2..] }, adv && key.starts_with('1'));
                let col = if clip { Color32::from_rgb(120, 200, 140) } else { Color32::from_gray(200) };
                if ri % 2 == 1 {
                    pl.rect_filled(egui::Rect::from_min_size(egui::pos2(r.left(), y0), egui::vec2(r.width(), row_h * lane_rows as f32)), 0.0, Color32::from_gray(28));
                }
                // a lane with notifies on more than one row folds: ▾ open (one row each), ▸ folded (all on one)
                let mut label_x = r.left() + 4.0;
                if subs[ri] > 1 {
                    let arrow = egui::Rect::from_min_size(egui::pos2(r.left(), y0), egui::vec2(14.0, row_h));
                    let c = arrow.center();
                    let pts = if folded[ri] {
                        vec![c + egui::vec2(-2.5, -4.0), c + egui::vec2(3.5, 0.0), c + egui::vec2(-2.5, 4.0)]
                    } else {
                        vec![c + egui::vec2(-4.0, -2.5), c + egui::vec2(4.0, -2.5), c + egui::vec2(0.0, 3.5)]
                    };
                    pl.add(egui::Shape::convex_polygon(pts, Color32::from_gray(170), Stroke::NONE));
                    let label = egui::Rect::from_min_max(egui::pos2(r.left(), y0), egui::pos2(x0 - 26.0, y0 + row_h));
                    if resp.clicked() && resp.interact_pointer_pos().is_some_and(|pp| label.contains(pp)) {
                        fold_toggle = Some(key.clone());
                    }
                    label_x += 12.0;
                }
                let shown = if folded[ri] && subs[ri] > 1 { format!("{name} ({} rows)", subs[ri]) } else { name.to_string() };
                pl.text(egui::pos2(label_x, y0 + row_h / 2.0), egui::Align2::LEFT_CENTER, shown, egui::FontId::proportional(11.0), col);
                for (i, n) in m.notifies.iter().enumerate() {
                    if lane(n).as_ref() != Some(key) {
                        continue;
                    }
                    let y = r.top() + (disp(i, ri) as f32 + 1.0) * row_h;
                    let c = notifyui::bar_colour(n);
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
                    // what it plays / where it goes, on the bar (or just after an instant one)
                    let mut txt = notifyui::bar_label(n);
                    // instant ones at the same time: the first one's label, with the count; up to the next one's start
                    let same: Vec<usize> = (0..m.notifies.len())
                        .filter(|&o| lane(&m.notifies[o]).as_ref() == Some(key) && disp(o, ri) == disp(i, ri) && (m.notifies[o].t - n.t).abs() < 1e-4 && m.notifies[o].dur <= 0.0)
                        .collect();
                    if n.dur <= 0.0 && same.len() > 1 {
                        if same[0] != i {
                            txt.clear();
                        } else {
                            txt = format!("{txt} +{}", same.len() - 1);
                        }
                    }
                    let next = m
                        .notifies
                        .iter()
                        .enumerate()
                        .filter(|(o, x)| lane(x).as_ref() == Some(key) && disp(*o, ri) == disp(i, ri) && x.t > n.t + 1e-4)
                        .map(|(_, x)| tx(x.t))
                        .fold(rect.right() + 140.0, f32::min);
                    if !txt.is_empty() && !adv {
                        let room = if n.dur > 0.0 { rect } else { egui::Rect::from_min_max(egui::pos2(rect.right() + 2.0, rect.top()), egui::pos2(next - 2.0, rect.bottom())) };
                        let room = room.intersect(egui::Rect::from_min_max(egui::pos2(x0, r.top()), r.max));
                        let tc = if n.dur > 0.0 { Color32::BLACK } else { Color32::from_gray(190) };
                        p.with_clip_rect(room).text(egui::pos2(room.left() + 3.0, room.center().y), egui::Align2::LEFT_CENTER, &txt, egui::FontId::proportional(10.5), tc);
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
            // each simple lane's "+": add that kind of notify at the playhead
            if !adv {
                for (ri, key) in rows.iter().enumerate() {
                    let y = r.top() + (base[ri] as f32 + 1.0) * row_h;
                    let br = egui::Rect::from_min_size(egui::pos2(x0 - 24.0, y + 1.0), egui::vec2(20.0, row_h - 2.0));
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(br));
                    if &key[2..] == "More..." {
                        child.menu_button("+", |ui| {
                            ui.label(egui::RichText::new("add at the playhead").small().weak());
                            for l in notifyui::LANES.iter().filter(|l| !l.adds.is_empty() && !rows.iter().any(|k| &k[2..] == l.label)) {
                                ui.menu_button(l.label, |ui| {
                                    for (class, what) in l.adds {
                                        if ui.button(*what).clicked() {
                                            lane_add = Some(class);
                                            ui.close();
                                        }
                                    }
                                });
                            }
                        });
                        continue;
                    }
                    let Some(l) = notifyui::LANES.iter().find(|l| l.label == &key[2..]) else { continue };
                    let tip = format!("add {} at the playhead", l.label.to_lowercase());
                    if l.adds.len() == 1 {
                        if child.small_button("+").on_hover_text(tip).clicked() {
                            lane_add = Some(l.adds[0].0);
                        }
                    } else if !l.adds.is_empty() {
                        child.menu_button("+", |ui| {
                            ui.label(egui::RichText::new(tip).small().weak());
                            for (class, what) in l.adds {
                                if ui.button(*what).clicked() {
                                    lane_add = Some(class);
                                    ui.close();
                                }
                            }
                        });
                    }
                }
            }
            // right click on a bar: what can be done to it
            if resp.secondary_clicked() {
                if let Some((i, _)) = hover {
                    self.selected = Some(i);
                }
            }
            let sel = self.selected;
            resp.context_menu(|ui| {
                let Some(i) = sel else {
                    ui.label("right-click a bar");
                    return;
                };
                let Some(n) = m.notifies.get(i) else { return };
                ui.label(egui::RichText::new(&n.name).strong());
                if n.added.is_none() && n.idx.is_some() && !n.removed && !n.cut && ui.button("Edit values").on_hover_text("swap in an editable copy").clicked() {
                    menu_do = Some((i, "edit"));
                    ui.close();
                }
                if !n.removed && ui.button("Duplicate at playhead (Ctrl+D)").clicked() {
                    menu_do = Some((i, "dup"));
                    ui.close();
                }
                if !n.removed && (n.idx.is_some() || n.added.is_some()) && ui.button("Remove (Delete)").clicked() {
                    menu_do = Some((i, "remove"));
                    ui.close();
                }
                if n.removed && ui.button("Restore").clicked() {
                    menu_do = Some((i, "restore"));
                    ui.close();
                }
                if ui.button("Playhead to its start").clicked() {
                    menu_do = Some((i, "seek"));
                    ui.close();
                }
            });
            // which part of a montage notify the pointer is on: edges resize, the body moves
            let grab = hover.and_then(|(i, rect)| {
                let n = &m.notifies[i];
                if n.idx.is_none() && n.added.is_none() {
                    return None;
                }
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
                let tip = if n.cut {
                    "\noutside the trim: doesn't play"
                } else if n.removed {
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
            let ptime = |pp: egui::Pos2| (t_off + (pp.x - x0) / w * vis).clamp(0.0, len);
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
                        self.t = ptime(pp);
                        self.playing = false;
                    }
                }
            }
        });
        self.drag = drag;
        if let Some(k) = fold_toggle {
            if !self.tl_folded.remove(&k) {
                self.tl_folded.insert(k);
            }
        }
        if let Some(class) = lane_add {
            self.add_class_here(class);
        }
        match menu_do {
            Some((i, "edit")) => self.edit_copy(i),
            Some((i, "dup")) => self.duplicate_notify(i),
            Some((i, "remove")) => self.set_removed(i, true),
            Some((i, "restore")) => self.set_removed(i, false),
            Some((i, "seek")) => {
                if let Some(n) = self.mv.as_ref().and_then(|m| m.notifies.get(i)) {
                    self.t = n.t;
                    self.playing = false;
                }
            }
            _ => {}
        }
        if let Some((i, t0, d0)) = pending {
            let same = self.mv.as_ref().and_then(|m| m.notifies.get(i)).map(|n| (n.t - t0).abs() < 1e-7 && (n.dur - d0).abs() < 1e-7);
            if same == Some(false) {
                self.retime(i, t0, d0);
            }
        }
        let dup = ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::D)) && !ui.ctx().egui_wants_keyboard_input();
        if let (true, Some(i)) = (dup, self.selected) {
            self.duplicate_notify(i);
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
        // a recording made on the other tab stops (its frames would mix two views)
        if self.gif.as_ref().is_some_and(|g| g.sim != (self.sim_on && !self.play_on)) {
            self.gif_cancel("GIF stopped: the tab changed");
        }
        if let Some(g) = self.gif.as_ref().filter(|g| g.sim) {
            self.sim_f = g.t;
            self.playing = false;
        }
        let sim_pose = match (&self.fighter, self.sim_on) {
            (Some(f), true) => self.sim_pose(f),
            _ => None,
        };
        let vp = self.viewport.get_or_insert_with(|| {
            let mut vp = render::Viewport::new(&rs.device);
            // MS_STAGE=St809: that stage's finish (bloom, colour-grading LUT) instead of the training map's, for
            // side-by-sides with in-game stills taken there
            if let Some(sf) = std::env::var("MS_STAGE").ok().and_then(|s| render::STAGE_FINISHES.iter().find(|f| f.name.eq_ignore_ascii_case(&s))) {
                vp.finish.bloom = Some(crate::bloom::Settings { intensity: sf.bloom.0, size_scale: sf.bloom.1, ..crate::bloom::Settings::aj_training() });
                if let Some((path, k)) = sf.lut {
                    match crate::fxmat::load_png(&self.fm, path).map(|img| crate::tonemap::StageLut::from_image(&img, k)) {
                        Ok(Some(l)) => vp.set_stage_lut(Some(l)),
                        Ok(None) => eprintln!("stage {}: {path} is not a 16x256 LUT strip", sf.name),
                        Err(e) => eprintln!("stage {}: {path}: {e:#}", sf.name),
                    }
                }
                eprintln!("stage finish: {}", sf.name);
            }
            vp
        });
        vp.finish.on = self.game_look;
        let Some(f) = self.fighter.clone() else {
            ui.centered_and_justified(|ui| ui.label("Open a fighter"));
            return;
        };
        if f.model.positions.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(format!("{} has no model of its own in the game files (a mod may borrow another fighter's).\nMoves, values and timing still work.", f.pl))
            });
            return;
        }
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
        if let Some(g) = self.gif.as_ref().filter(|g| !g.sim) {
            self.t = g.t;
            self.playing = false;
        }
        // pose
        let mut pose = f.skel.bind_global.clone();
        let mut spheres = Vec::new();
        let mut fx_draws = Vec::new();
        if let Some((p, hb, open, pos, playing, world)) = sim_pose {
            pose = p;
            // the effects of the montage this frame plays, at its time, placed where the run has the fighter
            if let (true, Some((i, mt)), Some((_, r))) = (self.show_effects, playing, self.sim.as_ref()) {
                if let Some(l) = r.montages.get(i) {
                    let src = FxSrc { key: format!("sim{}|{}", self.sim_gen, l.key), montage: &l.montage, notifies: &l.notifies, clips: &l.clips };
                    fx_draws = Self::effect_draws(&mut self.effects, &mut self.fx_runs, &mut self.casc_runs, &mut self.fx_edited, &self.project.fx, &self.project.fx_copies, &self.fm, &self.tx, ui.ctx(), &f, &src, mt, world, vp, rs);
                }
            }
            if self.show_hitboxes {
                for h in hb {
                    if let Some(x) = f.skel.locate(&pose, &h.socket) {
                        let c = if open { Vec4::new(1.0, 0.15, 0.1, 0.55) } else { Vec4::new(1.0, 0.6, 0.2, 0.12) };
                        spheres.push(render::sphere_instance(x.transform_point3(h.offset), h.radius, c));
                    }
                }
            }
            // the (static) opponent spot the script measures distances to
            let sim_fr = self.sim.as_ref().filter(|_| self.sim_opts.dummy.is_some() || self.combo_on).and_then(|(_, r)| {
                let i = (self.sim_f.max(0.0) as usize).min(r.frames.len().checked_sub(1)?);
                Some((r, &r.frames[i]))
            });
            if let Some((r, fr)) = sim_fr {
                // the dummy: its bones as small spheres (the reaction anim), red in hit stop
                if let Some(w) = self.sim_opts.dummy.as_ref().and_then(|d| d.wall) {
                    // the wall: a row of spheres across the line
                    for i in -4..=4 {
                        for k in 0..5 {
                            let p = sim::FWD * (w + 40.0) + sim::FWD.cross(Vec3::Z) * (i as f32 * 40.0) + Vec3::Z * (k as f32 * 45.0);
                            spheres.push(render::sphere_instance(p, 18.0, Vec4::new(0.6, 0.6, 0.65, 0.25)));
                        }
                    }
                }
                if let Some(d) = &fr.dummy {
                    let c = if d.hitstop { Vec4::new(1.0, 0.2, 0.2, 0.8) } else if d.act == "Guard" { Vec4::new(0.3, 0.6, 1.0, 0.8) } else { Vec4::new(0.3, 1.0, 0.4, 0.8) };
                    // the dummy's own skeleton when it is its own fighter (its anims are bound to it)
                    let vf = victim_loaded(&f).filter(|_| victim_uses_own(d.anim.and_then(|i| r.montages.get(i)).map(|l| l.key.as_str())));
                    let src = vf.as_ref().unwrap_or(&f);
                    let dpose = simview::dummy_pose(&src.skel, r, d);
                    if victim_draws_mesh(src) {
                        // its model, posed by the reaction anim; the dots stay for a hit stop's red tint only as a faint core
                        if self.victim_mesh_for.as_deref() != Some(src.pl.as_str()) || !vp.has_victim() {
                            skel::skin(&src.model, &src.skel, &src.skel.bind_global, &mut self.victim_skinned);
                            let parts: Vec<_> = src.model.sections.iter().enumerate()
                                .filter(|(i, _)| src.visible.get(*i).copied().unwrap_or(true))
                                .map(|(i, s)| (s.first_index, s.tris * 3, src.textures.get(i).and_then(|t| t.as_ref())))
                                .collect();
                            vp.set_victim(&rs.device, &rs.queue, Some((&self.victim_skinned, &src.model.indices, &src.model.uvs, &parts)));
                            self.victim_mesh_for = Some(src.pl.clone());
                        }
                        skel::skin(&src.model, &src.skel, &dpose, &mut self.victim_skinned);
                        vp.update_victim(&rs.queue, &self.victim_skinned);
                        if d.hitstop {
                            if let Some(p) = dpose.first() {
                                spheres.push(render::sphere_instance(p.w_axis.truncate() + Vec3::Z * 90.0, 10.0, c));
                            }
                        }
                    } else {
                        vp.set_victim(&rs.device, &rs.queue, None);
                        self.victim_mesh_for = None;
                        for m in dpose {
                            spheres.push(render::sphere_instance(m.w_axis.truncate(), 4.0, c));
                        }
                    }
                }
            } else {
                let tgt = sim::FWD * self.sim_opts.target_dist + Vec3::new(0.0, 0.0, 90.0);
                spheres.push(render::sphere_instance(tgt, 12.0, Vec4::new(0.3, 1.0, 0.4, 0.5)));
            }
            // projectiles: their hit sphere (orange while it can hit, faint while it lingers, red on a hit)
            if let Some((_, r)) = self.sim.as_ref().filter(|_| self.show_hitboxes) {
                if let Some(fr) = r.frames.get((self.sim_f.max(0.0) as usize).min(r.frames.len().saturating_sub(1))) {
                    for x in &fr.prj {
                        let c = if x.hit { Vec4::new(1.0, 0.2, 0.15, 0.55) } else if x.active { Vec4::new(1.0, 0.6, 0.15, 0.4) } else { Vec4::new(0.8, 0.55, 0.3, 0.12) };
                        spheres.push(render::sphere_instance(x.pos, x.r.max(6.0), c));
                        spheres.push(render::sphere_instance(x.pos, 5.0, Vec4::new(1.0, 0.85, 0.4, 0.9)));
                    }
                }
            }
            spheres.push(render::sphere_instance(Vec3::new(pos.x, pos.y, 0.0), 6.0, Vec4::new(1.0, 1.0, 1.0, 0.35)));
            // the view mirrors Y (render::Camera): follow the mirrored spot
            self.cam.target = Vec3::new(pos.x, -pos.y, self.cam.target.z);
            self.cam_anchor = None;
        } else if let Some(m) = &self.mv {
            pose = pose_at(&f, m, self.t);
            // a face notify's montage on the head: read once in the background, then drawn over the body's pose
            if let Some((name, t0)) = face_at(&m.notifies, self.t) {
                let path = format!("/Game/Character/Player/{}/Animation/{name}", f.pl);
                match self.face.get(&path) {
                    Some(Some(Ok(clips))) => face_overlay(&f, &mut pose, clips, self.t - t0),
                    Some(_) => {}
                    None => {
                        self.face.insert(path.clone(), None);
                        let (fm, tx, ctx, f2) = (self.fm.clone(), self.tx.clone(), ui.ctx().clone(), f.clone());
                        std::thread::spawn(move || {
                            let _ = tx.send(Msg::Face(path.clone(), load_face(&fm, &f2, &path).map_err(|e| format!("{e:#}"))));
                            ctx.request_repaint();
                        });
                    }
                }
            }
            // follow: the skeleton's first bone (the track Training reads root motion from), as Training follows
            // the run. Off: fixed on where the move starts, set once per move (combo steps' root tracks carry the
            // earlier steps' travel, so the origin can be far off). The view mirrors Y.
            let spot = if self.cam_follow {
                pose.first().map(|x| x.w_axis)
            } else if self.cam_anchor != Some((m.attack, m.anim)) {
                self.cam_anchor = Some((m.attack, m.anim));
                pose_at(&f, m, m.clips.first().map_or(0.0, |c| c.seg.start_pos)).first().map(|x| x.w_axis)
            } else {
                None
            };
            if let Some(p) = spot {
                self.cam.target = Vec3::new(p.x, -p.y, self.cam.target.z);
            }
            if self.show_effects {
                fx_draws = Self::effect_draws(&mut self.effects, &mut self.fx_runs, &mut self.casc_runs, &mut self.fx_edited, &self.project.fx, &self.project.fx_copies, &self.fm, &self.tx, ui.ctx(), &f, &FxSrc::of_move(m), self.t, Mat4::IDENTITY, vp, rs);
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
        // effects: a marker + name at each playing effect's socket and offset
        let mut fx: Vec<(Vec3, String, f32)> = Vec::new();
        if let (true, Some(m)) = (self.show_effects && self.show_fx_markers, &self.mv) {
            for n in m.notifies.iter().filter(|n| !n.removed && is_effect(n)) {
                let life = if n.dur > 0.0 { n.dur } else { 0.5 };
                let age = self.t - n.t;
                if !(0.0..=life).contains(&age) {
                    continue;
                }
                let sock = n.props.get("SocketName").and_then(|v| v.as_str()).unwrap_or("root");
                let Some(x) = f.skel.locate(&pose, sock).or_else(|| f.skel.locate(&pose, "root")) else { continue };
                let off = n.props.get("LocationOffset").map(|o| {
                    let g = |k: &str| o.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                    Vec3::new(g("X"), g("Y"), g("Z"))
                }).unwrap_or(Vec3::ZERO);
                let p = x.transform_point3(off);
                let a = 1.0 - 0.7 * age / life;
                spheres.push(render::sphere_instance(p, 6.0, Vec4::new(0.2, 0.9, 1.0, 0.9 * a)));
                spheres.push(render::sphere_instance(p, 18.0, Vec4::new(0.2, 0.9, 1.0, 0.15 * a)));
                fx.push((p, effect_name(n), a));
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
                let speed = |t: f32| self.mv.as_ref().map(|m| m.montage.speed_at(t)).unwrap_or(1.0);
                if let Some((w, h, px)) = vp.read_pixels(rs) {
                    let g = self.gif.as_mut().unwrap();
                    let (w, h, px) = gifout::scale(w, h, &px, self.gif_width);
                    // a resized viewport mid-recording: keep the first size's frames only
                    if g.frames.first().is_none_or(|f0| f0.w == w && f0.h == h) {
                        g.frames.push(gifout::Frame { w, h, rgba: px, delay: 0 });
                    }
                    // game time: the montage's speed in force (slow motion), as Play shows it; a run steps its
                    // 60 fps frames (its slow motion is already in them)
                    g.t += if g.sim { 60.0 / self.gif_fps } else { speed(g.t) / self.gif_fps };
                    if g.t > g.end + 1e-4 || g.frames.len() >= 3000 {
                        let mut g = self.gif.take().unwrap();
                        self.gif_restore(&g);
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
        let r = resp.rect;
        for (p, name, a) in &fx {
            let c = vpm * p.extend(1.0);
            if c.w <= 0.0 {
                continue;
            }
            let pos = egui::pos2(r.left() + (c.x / c.w + 1.0) * 0.5 * r.width(), r.top() + (1.0 - c.y / c.w) * 0.5 * r.height());
            if r.contains(pos) {
                let col = egui::Color32::from_rgba_unmultiplied(120, 230, 255, (255.0 * a) as u8);
                ui.painter().text(pos + egui::vec2(10.0, -10.0), egui::Align2::LEFT_BOTTOM, name, egui::FontId::proportional(12.0), col);
            }
        }
        // the selected effect's handles: its socket's axes at its offset; drag a tip to move along that axis,
        // Shift + drag to rotate about it
        let mut handle_drag: Option<(usize, Vec<(String, String)>)> = None;
        if let (Some(m), Some(si)) = (self.mv.as_ref(), self.selected) {
            if let Some(n) = m.notifies.get(si).filter(|n| is_effect(n) && !n.removed && !n.cut && (n.added.is_some() || n.idx.is_some())) {
                let attach = fx::Attach::of(&n.props);
                let at = if n.props.get("Attached").and_then(|v| v.as_bool()) == Some(false) { pose_at(&f, m, n.t) } else { pose.clone() };
                let socket = f.skel.locate(&at, &attach.socket).or_else(|| f.skel.locate(&at, "root")).unwrap_or(Mat4::IDENTITY);
                let origin = socket.transform_point3(attach.offset);
                let scr = |p: Vec3| {
                    let c = vpm * p.extend(1.0);
                    (c.w > 0.0).then(|| egui::pos2(r.left() + (c.x / c.w + 1.0) * 0.5 * r.width(), r.top() + (1.0 - c.y / c.w) * 0.5 * r.height()))
                };
                let len = self.cam.dist * 0.08;
                let cols = [Color32::from_rgb(235, 70, 70), Color32::from_rgb(80, 210, 90), Color32::from_rgb(80, 140, 255)];
                if let Some(o) = scr(origin) {
                    let mut tips = Vec::new();
                    for (ax, col) in cols.iter().enumerate() {
                        let dir = socket.transform_vector3(Vec3::AXES[ax]).normalize_or_zero();
                        if let Some(tip) = scr(origin + dir * len) {
                            let active = self.fx_handle.map(|h| h.0) == Some(ax);
                            ui.painter().line_segment([o, tip], egui::Stroke::new(if active { 4.0 } else { 2.5 }, *col));
                            ui.painter().circle_filled(tip, if active { 7.0 } else { 5.0 }, *col);
                            tips.push((ax, tip));
                        }
                    }
                    ui.painter().circle_stroke(o, 4.0, egui::Stroke::new(1.5, Color32::WHITE));
                    if resp.drag_started_by(egui::PointerButton::Primary) {
                        let p0 = resp.interact_pointer_pos().unwrap_or_default();
                        let shift = ui.input(|i| i.modifiers.shift);
                        self.fx_handle = tips.iter().filter(|(_, t)| t.distance(p0) < 12.0).min_by(|a, b| a.1.distance(p0).total_cmp(&b.1.distance(p0))).map(|(ax, _)| (*ax, shift));
                    }
                    if let (Some((ax, rot)), true) = (self.fx_handle, resp.dragged_by(egui::PointerButton::Primary)) {
                        let d = resp.drag_delta();
                        if let Some((_, tip)) = tips.iter().find(|(a, _)| *a == ax) {
                            let sd = *tip - o;
                            let props = &n.props;
                            let num = |g: &str, k: &str| props.get(g).and_then(|v| v.get(k)).and_then(|v| v.as_f64()).unwrap_or(0.0);
                            if rot {
                                // degrees from the drag across the axis
                                let perp = egui::vec2(-sd.y, sd.x).normalized();
                                let deg = (d.x * perp.x + d.y * perp.y) as f64 * 0.6;
                                let k = ["Roll", "Pitch", "Yaw"][ax];
                                let v = ((num("RotationOffset", k) + deg + 180.0).rem_euclid(360.0)) - 180.0;
                                handle_drag = Some((si, vec![(format!("RotationOffset.{k}"), format!("{:.2}", v))]));
                            } else if sd.length() > 1.0 {
                                // cm: the drag along the axis's screen direction, scaled by its on-screen length
                                let along = (d.x * sd.x + d.y * sd.y) / sd.length();
                                let scale = attach_scale_of(&socket, ax);
                                let cm = along as f64 * len as f64 / sd.length() as f64 / scale as f64;
                                let k = ["X", "Y", "Z"][ax];
                                handle_drag = Some((si, vec![(format!("LocationOffset.{k}"), format!("{:.2}", num("LocationOffset", k) + cm))]));
                            }
                        }
                    }
                }
            }
        }
        if !resp.dragged() {
            self.fx_handle = None;
        }
        if let Some((i, sets)) = handle_drag {
            self.set_placement(i, &sets);
        } else if resp.dragged_by(egui::PointerButton::Primary) && self.fx_handle.is_none() {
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
    /// a new training-stage run: the last run's effect simulations go
    fn new_sim_gen(&mut self) {
        self.sim_gen += 1;
        let old = |k: &String| k.split('|').nth(1).is_some_and(|x| x.starts_with("sim"));
        self.fx_runs.retain(|k, _| !old(k));
        self.casc_runs.retain(|k, _| !old(k));
    }
}

impl App {
    /// start recording the open move as a GIF from montage time `from` to its end, from the viewport camera
    fn record_gif(&mut self, from: f32) {
        let (Some(f), Some(m)) = (self.fighter.as_ref(), self.mv.as_ref()) else { return };
        let atk = f.attacks.get(m.attack).map(|a| a.name.clone()).unwrap_or_default();
        // on the Training stage tab: the run, from sim frame `from`
        let sim = self.sim_on && !self.play_on;
        let run_len = self.sim.as_ref().map(|(_, r)| r.frames.len());
        if sim && run_len.is_none() {
            self.gif_status = "no run to record yet".into();
            return;
        }
        let path = match self.autoshot.as_ref().filter(|a| a.3.ends_with(".gif")) {
            Some(a) => PathBuf::from(&a.3),
            None => {
                let base = format!("{}_{atk}_{}{}", f.pl, m.anim, if sim { "_training" } else { "" });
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
        self.gif = Some(match (sim, run_len) {
            (true, Some(n)) => GifRec { sim, t: from.max(0.0), end: n.saturating_sub(1) as f32, frames: Vec::new(), path, t0: self.sim_f, playing: self.playing },
            _ => GifRec { sim: false, t: from, end: m.montage.length, frames: Vec::new(), path, t0: self.t, playing: self.playing },
        });
        self.gif_status = "recording".into();
    }

    /// the playhead / run frame and play state from before a recording
    fn gif_restore(&mut self, g: &GifRec) {
        if g.sim {
            self.sim_f = g.t0;
        } else {
            self.t = g.t0;
        }
        self.playing = g.playing;
    }

    fn gif_cancel(&mut self, why: &str) {
        if let Some(g) = self.gif.take() {
            self.gif_restore(&g);
            self.gif_status = why.into();
        }
    }

    pub(crate) fn gif_controls(&mut self, ui: &mut egui::Ui) {
        if let Some(g) = &self.gif {
            let len = g.end.max(1e-3);
            ui.label(egui::RichText::new(format!("recording GIF {:.0}%", (g.t / len * 100.0).min(100.0))).color(Color32::from_rgb(240, 120, 90)));
            if ui.button("Cancel").clicked() {
                self.gif_cancel("GIF cancelled");
            }
            return;
        }
        let sim = self.sim_on && !self.play_on;
        ui.menu_button("GIF", |ui| {
            ui.label(if sim {
                "Record the training stage run from the viewport camera (it follows the fighter), at game speed: 60 run frames a second, hit stop included."
            } else {
                "Record the move from the viewport camera, at game speed (slow motion included)."
            });
            ui.horizontal(|ui| {
                ui.label("width");
                ui.add(egui::DragValue::new(&mut self.gif_width).range(0..=1920).speed(8.0).suffix(" px"))
                    .on_hover_text("0 = the viewport's size; smaller is a smaller file");
                ui.label("fps");
                for f in [20.0, 30.0, 50.0] {
                    ui.selectable_value(&mut self.gif_fps, f, format!("{f}"));
                }
            });
            ui.label(egui::RichText::new(if sim { "hitboxes follow their checkbox" } else { "hitboxes, effects and the follow camera follow their checkboxes" }).weak().size(11.0));
            if ui.button(if sim { "Record the whole run" } else { "Record whole move" }).clicked() {
                self.record_gif(0.0);
                ui.close();
            }
            if ui.button(if sim { "Record from this frame" } else { "Record from the playhead" }).clicked() {
                self.record_gif(if sim { self.sim_f.floor() } else { self.t });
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
                // MS_AUTOSHOT_CAM="yaw,pitch,dist,target z" for close-ups
                if let Ok(c) = std::env::var("MS_AUTOSHOT_CAM") {
                    let v: Vec<f32> = c.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                    if v.len() == 4 {
                        self.cam = render::Camera { yaw: v[0], pitch: v[1], dist: v[2], target: glam::Vec3::new(0.0, 0.0, v[3]), fov_x: None };
                    }
                }
                self.open(&ctx, false);
                self.autoshot.as_mut().unwrap().4 = 1;
            }
            return;
        }
        if ni == usize::MAX && self.db_view.is_none() {
            let f = self.fighter.clone().unwrap();
            self.db_view = f.attacks.iter().position(|a| a.name == atk);
        }
        // MS_AUTOSHOT_COPY="<source PlNN>:<source Attack>:<slot Attack>": copy a move in as "copy in..." does, once
        if let Ok(v) = std::env::var("MS_AUTOSHOT_COPY") {
            static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !self.reload && !DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
                let p: Vec<&str> = v.split(':').collect();
                let f = self.fighter.clone().unwrap();
                match load_fighter(&self.fm, p[0], false, None, &|_| {}) {
                    Ok(src) => {
                        if let (Some(sa), Some(da)) = (src.attacks.iter().position(|a| a.name == p[1]), f.attacks.iter().position(|a| a.name == p[2])) {
                            self.copy_move(&src, sa, da);
                        }
                        eprintln!("autoshot copy: {}\n{:?}", self.status, self.notice);
                    }
                    Err(e) => eprintln!("autoshot copy: {e:#}"),
                }
                self.autoshot.as_mut().unwrap().4 = 1;
                return;
            }
            if self.reload || self.busy {
                return;
            }
        }
        // MS_AUTOSHOT_UNIQUE="<anim key>": press that part's "Make Unique" once
        if let Ok(key) = std::env::var("MS_AUTOSHOT_UNIQUE") {
            static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !self.reload && !self.busy && !DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
                let f = self.fighter.clone().unwrap();
                if let Some((ai, n)) = f.attacks.iter().enumerate().find_map(|(ai, a)| a.anims.iter().position(|x| x.key == key).map(|n| (ai, n))) {
                    let a = &f.attacks[ai];
                    let air = roster::groups(&a.name, &a.anims).iter().any(|g| g.air && g.parts.iter().any(|p| p.0 == n));
                    self.make_unique(ai, n, air);
                }
                eprintln!("autoshot make unique: {}\n{:?}", self.status, self.notice);
                return;
            }
            if self.reload || self.busy {
                return;
            }
        }
        // MS_AUTOSHOT_COPYSTEP="<source PlNN>:<source Attack>:<step function>:<Attack>": copy one step in as "a copy of any
        // move's step..." does, once
        if let Ok(v) = std::env::var("MS_AUTOSHOT_COPYSTEP") {
            static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !self.reload && !DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
                let p: Vec<&str> = v.split(':').collect();
                let f = self.fighter.clone().unwrap();
                let src = if p.first() == Some(&f.pl.as_str()) { Ok(f.clone()) } else { load_fighter(&self.fm, p[0], !self.project.vanilla, None, &|_| {}).map(Arc::new) };
                match src {
                    Ok(src) => {
                        if let (Some(sa), Some(func), Some(da)) = (src.attacks.iter().position(|a| Some(&a.name.as_str()) == p.get(1)), p.get(2), f.attacks.iter().position(|a| Some(&a.name.as_str()) == p.get(3))) {
                            let kind = if func.contains("_Air_") { "Air" } else { "Ground" };
                            self.copy_step(&src, sa, func, da, kind);
                        }
                        eprintln!("autoshot copy step: {}\n{:?}", self.status, self.notice);
                    }
                    Err(e) => eprintln!("autoshot copy step: {e:#}"),
                }
                self.autoshot.as_mut().unwrap().4 = 1;
                return;
            }
            if self.reload || self.busy {
                return;
            }
        }
        // MS_AUTOSHOT_STEP="<Attack>:Ground|Air[:<anim key>]": add a combo step as "+ step" does, once
        if let Ok(v) = std::env::var("MS_AUTOSHOT_STEP") {
            static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !self.reload && !DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
                let p: Vec<&str> = v.split(':').collect();
                let f = self.fighter.clone().unwrap();
                if let (Some(ai), Some(kind)) = (f.attacks.iter().position(|a| Some(&a.name.as_str()) == p.first()), p.get(1)) {
                    // ...:- cuts the last step instead; <Attack>:drop:<anim key> drops that part
                    if *kind == "drop" {
                        if let Some(n) = p.get(2).and_then(|k| f.attacks[ai].anims.iter().position(|m| m.key == *k)) {
                            self.drop_part(ai, n);
                        }
                    } else if p.get(2) == Some(&"-") {
                        self.cut_step(ai, kind);
                    } else {
                        self.add_step(ai, kind, p.get(2).map(|s| s.to_string()));
                    }
                    eprintln!("autoshot step: {}\n{:?}", self.status, self.notice);
                }
                self.autoshot.as_mut().unwrap().4 = 1;
                return;
            }
            if self.reload || self.busy {
                return;
            }
        }
        if self.mv.is_none() && ni != usize::MAX {
            if n == 1 {
                let f = self.fighter.clone().unwrap();
                if let Some(ai) = f.attacks.iter().position(|a| a.name == atk) {
                    let a = &f.attacks[ai];
                    let ni = match ni.checked_sub(AUTOSHOT_GROUP) {
                        Some(gi) => roster::groups(&a.name, &a.anims).get(gi).map(|g| hit_part(&f, a, g)).unwrap_or(0),
                        None => ni,
                    };
                    self.pick(&ctx, ai, ni);
                }
                self.autoshot.as_mut().unwrap().4 = 2;
            }
            return;
        }
        self.t = t;
        // MS_AUTOSHOT_DO="<adds.txt line>|<line>...": feed those adds through the panel buttons' path (want_add), once
        if let Ok(v) = std::env::var("MS_AUTOSHOT_DO") {
            if self.autoshot_do.is_none() {
                self.autoshot_do = Some(project::parse_adds(&v.replace('|', "\n").replace("\\t", "\t")));
            }
            if let Some(list) = self.autoshot_do.as_mut() {
                if self.want_add.is_none() && !self.reload && !list.is_empty() {
                    self.want_add = Some(list.remove(0));
                    // the add reloads the fighter: pick the move again after
                    self.autoshot.as_mut().unwrap().4 = 1;
                    return;
                }
                if !list.is_empty() || self.reload {
                    return;
                }
            }
        }
        // MS_AUTOSHOT_CLIP="<file>[|use]": Replace... > "A clip from Blender" with that file open (|use: Use pressed), once
        if let Ok(v) = std::env::var("MS_AUTOSHOT_CLIP") {
            static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            let key = self.mv.as_ref().and_then(|m| self.fighter.as_ref()?.attacks.get(m.attack)?.anims.get(m.anim).map(|x| x.key.clone()));
            if let Some(key) = key.filter(|_| !self.reload) {
                if !DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    let (file, go) = v.split_once('|').map(|(f, u)| (f.to_string(), u == "use")).unwrap_or((v.clone(), false));
                    self.clip_import_open(&key);
                    clipui::autoshot(&file, go);
                    if go {
                        self.autoshot.as_mut().unwrap().4 = 1;
                        return;
                    }
                }
            }
        }
        // MS_AUTOSHOT_ADD="<class>|..": add those notifies at the playhead through the "+ Notify" menu's path, once
        if let Ok(v) = std::env::var("MS_AUTOSHOT_ADD") {
            static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if self.mv.is_some() && !DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
                // as a lane's "+" does (an effect or sound opens the picker; MS_AUTOSHOT_PICK types in its search)
                for c in v.split('|') {
                    self.add_class_here(c);
                }
                if let (Some(p), Ok(q)) = (self.picker.as_mut(), std::env::var("MS_AUTOSHOT_PICK")) {
                    p.query = q;
                    p.scope = 2;
                }
            }
        }
        // MS_AUTOSHOT_CANCEL="<into>:always|contact|clean|off|..": "Cancels into" checklist edits on the open part
        // through the checkbox / when path (CancelAct), once: a new one ticks with that when, a ticked one changes
        // its when, off unticks
        if let Ok(v) = std::env::var("MS_AUTOSHOT_CANCEL") {
            static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if self.mv.is_some() && !DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
                for c in v.split('|') {
                    let (into, w) = c.split_once(':').unwrap_or((c, "contact"));
                    let on = self.mv.as_ref().is_some_and(|m| m.notifies.iter().any(|n| is_cancel_window(n) && roster::cancel_entries(&n.props).iter().any(|e| roster::entry_into(e) == into)));
                    let when = match w {
                        "always" => roster::ALWAYS,
                        "clean" => roster::ON_CLEAN_HIT,
                        _ => roster::ON_CONTACT,
                    };
                    let act = match (w, on) {
                        ("off", _) => CancelAct::Untick(into.into()),
                        (_, true) => CancelAct::When(into.into(), when),
                        (_, false) => CancelAct::Tick(into.into(), when),
                    };
                    self.cancel_act(act);
                    eprintln!("autoshot cancel: {c}: {}", self.status);
                }
            }
        }
        // MS_AUTOSHOT_FULL=1: the Full (every DB value) right panel instead of Quick
        if std::env::var_os("MS_AUTOSHOT_FULL").is_some() {
            self.full = true;
        }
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
        // MS_AUTOSHOT_GAMECAM="yaw,pitch,dist,height,fov": the match API's camera relative to P1 (ajmatch --play-cam
        // YAW,PITCH,DIST,HEIGHT --fov F), following the fighter, for side-by-sides with in-game stills
        if let Some(v) = std::env::var("MS_AUTOSHOT_GAMECAM").ok().map(|c| c.split(',').filter_map(|x| x.trim().parse::<f32>().ok()).collect::<Vec<_>>()) {
            if v.len() == 5 {
                self.cam = render::Camera::game(v[0], v[1], v[2], v[3], v[4], glam::Vec3::ZERO);
                self.cam_follow = true;
            }
        }
        // MS_AUTOSHOT_HITBOXES=0: no hitbox spheres (clean side-by-sides with game stills)
        if std::env::var("MS_AUTOSHOT_HITBOXES").as_deref() == Ok("0") {
            self.show_hitboxes = false;
        }
        // MS_AUTOSHOT_FOLD=<lane>: that timeline lane folded onto one row (simple mode)
        if let Ok(v) = std::env::var("MS_AUTOSHOT_FOLD") {
            if let Some((o, l)) = notifyui::LANES.iter().enumerate().find(|(_, l)| l.label == v) {
                self.tl_folded.insert(format!("{o:02}{}", l.label));
            }
        }
        // MS_AUTOSHOT_NOTIFY=<n>: also select the move's notify n (as the timeline lists them), e.g. to show its effect
        if let Some(v) = std::env::var("MS_AUTOSHOT_NOTIFY").ok() {
            // a number, or text in the notify's name or properties (e.g. the effect's name)
            // +N: the project's added notify N (one-based)
            let added = v.strip_prefix('+').and_then(|k| k.parse::<usize>().ok()).and_then(|k| k.checked_sub(1));
            self.selected = added.and_then(|k| self.mv.as_ref()?.notifies.iter().position(|n| n.added == Some(k))).or_else(|| v.parse().ok()).or_else(|| {
                self.mv.as_ref()?.notifies.iter().position(|n| n.name.contains(&v) || n.props.to_string().contains(&v))
            });
        }
        // MS_AUTOSHOT_GAMESET=<path>=<value>: once, set that value on the selected game notify through the editor's path
        // (game_value_set: the copy swapped in, the value on it)
        if let Ok(v) = std::env::var("MS_AUTOSHOT_GAMESET") {
            static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            let game = self.selected.and_then(|i| self.mv.as_ref()?.notifies.get(i).filter(|n| n.added.is_none() && n.idx.is_some()).map(|n| (i, game_id(n))));
            if let (Some((i, id)), Some((p, val)), Some(f)) = (game, v.split_once('='), self.fighter.as_ref()) {
                if !DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    if let Ok(mut g) = donor_for(self.mv.as_ref().unwrap(), &self.fm.cache, &f.pl, &id) {
                        g.params.push((p.to_string(), val.to_string()));
                        self.game_value_set(i, Some(g), None);
                    }
                    eprintln!("autoshot gameset: {v}: {}", self.status);
                }
            }
        }
        if self.effects.values().any(|e| matches!(e, FxEntry::Loading)) || self.face.values().any(|v| v.is_none()) {
            return;
        }
        if self.picker.as_ref().is_some_and(|p| !notifyui::picker_ready(&self.fm, &ctx, p)) {
            return;
        }
        if !self.full && (!self.quick_fd_want.is_empty() || self.quick_fd.is_none()) && !self.sim_on {
            return;
        }
        // MS_AUTOSHOT_COMBO=<script> (combo.rs short form, `J@1 J@20-22`): the Combo tab, shot at MS_AUTOSHOT_SIM;
        // MS_AUTOSHOT_COMBO_WINDOW=<input, one-based>: its window sweep first (results go to stderr)
        if let Ok(sc) = std::env::var("MS_AUTOSHOT_COMBO") {
            if !self.combo_on {
                (self.sim_on, self.play_on, self.combo_on) = (true, false, true);
                self.combo.transient = true;
                match combo::Script::parse_short("autoshot", &sc) {
                    Ok(s) => self.combo.scripts = vec![s],
                    Err(e) => eprintln!("MS_AUTOSHOT_COMBO: {e:#}"),
                }
                self.combo.cur = 0;
                self.combo.dirty = true;
                return;
            }
            if self.sim.is_none() || self.combo.busy || self.combo.dirty {
                return;
            }
            if let Some(row) = std::env::var("MS_AUTOSHOT_COMBO_WINDOW").ok().and_then(|v| v.parse::<usize>().ok()) {
                if self.combo.window.is_none() {
                    if !self.combo.win_busy {
                        self.start_window(row.saturating_sub(1), &ctx);
                    }
                    return;
                }
            }
            self.sim_f = std::env::var("MS_AUTOSHOT_SIM").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(1.0) - 1.0;
        } else if std::env::var_os("MS_AUTOSHOT_PLAY").is_some() {
            if !self.play_on {
                (self.sim_on, self.play_on) = (true, true);
                return;
            }
            let end = std::env::var("MS_AUTOSHOT_PLAY_END").ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or(120);
            if self.play.as_ref().is_none_or(|p| p.shared.t.load(std::sync::atomic::Ordering::SeqCst) < end) {
                return;
            }
            if let Some(p) = &self.play {
                p.shared.stop.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            if let Some((_, r)) = &self.sim {
                eprintln!("autoshot play: {} {} frames, hits {}, gap {:.0}, status {}", r.attack, r.frames.len(), r.hits.len(), self.play.as_ref().map(|p| *p.shared.gap.lock().unwrap()).unwrap_or(0.0), self.play.as_ref().map(|p| p.shared.status.lock().unwrap().clone()).unwrap_or_default());
            }
        } else if self.sim_on {
            // wait for the run, then show the asked frame (one-based)
            if self.sim.is_none() {
                return;
            }
            self.sim_f = std::env::var("MS_AUTOSHOT_SIM").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(1.0) - 1.0;
        }
        let a = self.autoshot.as_mut().unwrap();
        a.4 += 1;
        if a.4 == 8 {
            if out.ends_with(".gif") {
                self.record_gif(if self.sim_on && !self.play_on { self.sim_f } else { t });
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
        }
    }
}

/// stderr lines for an effect the viewport loaded: failed, or each material with its own shader or the stand-in
fn fx_load_report(path: &str, r: &Result<FxEntry, String>) -> String {
    let (kind, a) = match r {
        Err(e) => return format!("effect {path}: failed: {e}\n"),
        Ok(FxEntry::Cascade(_, a)) => ("Cascade", &a.fx),
        Ok(FxEntry::Ready(_, a)) => ("Niagara", &**a),
        Ok(_) => return String::new(),
    };
    let mut out = format!("effect {path}: {kind}, {} material(s)\n", a.materials.len() + a.skipped.len());
    let mut keys: Vec<_> = a.materials.keys().collect();
    keys.sort();
    for k in keys {
        match &a.materials[k] {
            Ok(m) => out += &format!("  material {k}: own shader ({})\n", m.vf.type_name()),
            Err(e) => out += &format!("  material {k}: stand-in ({e})\n"),
        }
    }
    for k in &a.skipped {
        out += &format!("  material {k}: skipped (distortion)\n");
    }
    for n in &a.notes {
        out += &format!("  note: {n}\n");
    }
    out
}

impl App {
    /// the effect notifies playing at montage time t, simulated from their start and drawn as mesh instances
    #[allow(clippy::too_many_arguments)]
    fn effect_draws(
        effects: &mut BTreeMap<String, FxEntry>,
        runs: &mut HashMap<String, fx::FxRun>,
        casc_runs: &mut HashMap<String, cascade::Run>,
        edited: &mut HashMap<String, (u64, Arc<niagara::System>, Arc<fx::FxAssets>)>,
        fx_edits: &[fxedit::FxEdit],
        fx_copies: &[fxedit::FxCopy],
        fm: &Fmcli,
        tx: &Sender<Msg>,
        ctx: &egui::Context,
        f: &Fighter,
        m: &FxSrc,
        t: f32,
        world: Mat4,
        vp: &mut render::Viewport,
        rs: &egui_wgpu::RenderState,
    ) -> Vec<render::FxDraw> {
        let mut out = Vec::new();
        let mut insts = Vec::new();
        for (i, n) in m.notifies.iter().enumerate() {
            if n.removed || t < n.t {
                continue;
            }
            let Some((_, path)) = data::effect_of(&n.props) else { continue };
            let (sys, assets) = match effects.get(&path) {
                None => {
                    Self::load_effect(effects, fm, tx, ctx, &path);
                    continue;
                }
                Some(FxEntry::Ready(s, a)) => (s.clone(), a.clone()),
                Some(FxEntry::Cascade(s, a)) => {
                    // a state notify stops spawning at its end (ours: AJ's ANS_PlayEffectBase may destroy instead)
                    let stop = (n.dur > 0.0).then_some(n.dur);
                    // the move's copy of it tinted: the colour modules recoloured (rebuilt with the tint's values)
                    let (mon, clip) = notify_home_in(m.montage, n);
                    let id = fxedit::shown(fx_copies, &mon, &clip, &path).to_string();
                    let tint = fx_edits.iter().find(|e| e.system == id && e.target == fxedit::Target::Tint).map(|e| e.value.clone());
                    let th = tint.as_ref().map(|v| v.iter().map(|x| format!("{x}")).collect::<Vec<_>>().join(",")).unwrap_or_default();
                    let key = format!("{}|{}|{i}|{}|{}|{}|{th}|{:.3}", f.pl, m.key, n.t, n.dur, n.props, m.montage.frame(m.montage.length));
                    let run = casc_runs.entry(key).or_insert_with(|| {
                        let sys = match &tint {
                            Some(v) => Arc::new(s.tinted(v)),
                            None => s.clone(),
                        };
                        cascade::Run::new(sys, fx::Attach::of(&n.props), stop)
                    });
                    // effects live in game time: under ANS_AnimSpeed the montage runs faster or slower than they do
                    let k = fx_frames(m.montage, n.t, t);
                    let attach = run.attach.clone();
                    run.advance(k, &|s| {
                        let pose = pose_clips(f, m.clips, fx_montage_time(m.montage, n.t, s));
                        let socket = world * f.skel.locate(&pose, &attach.socket).unwrap_or(Mat4::IDENTITY);
                        attach.component(socket)
                    });
                    let from = out.len();
                    run.draw(k, a, vp, rs, &mut out);
                    for d in &mut out[from..] {
                        d.sort.group += (i as u32 + 1) << 16;
                    }
                    continue;
                }
                _ => continue,
            };
            // the project's edits to what this move plays (the system, or the project's copy of it for this move):
            // an edited copy, rebuilt when they change
            let (mon, clip) = notify_home_in(m.montage, n);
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
                                    fxedit::Target::Mi { mi, param } if mi == crate::cascade::material_of(mp) => Some((param.clone(), e.value.clone())),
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
            let key = format!("{}|{}|{i}|{}|{}|{h:x}|{:.3}", f.pl, m.key, n.t, n.props, m.montage.frame(m.montage.length));
            let run = runs.entry(key).or_insert_with(|| fx::FxRun::new(sys, fx::Attach::of(&n.props)));
            // effects live in game time: under ANS_AnimSpeed the montage runs faster or slower than they do
                    let k = fx_frames(m.montage, n.t, t);
            let attach = run.attach.clone();
            run.advance(k, &|s| {
                let pose = pose_clips(f, m.clips, fx_montage_time(m.montage, n.t, s));
                let socket = world * f.skel.locate(&pose, &attach.socket).unwrap_or(Mat4::IDENTITY);
                attach.component(socket)
            });
            let from = insts.len();
            run.draw(k, &assets, &mut insts);
            // upload what this frame needs
            for d in &insts[from..] {
                if !vp.has_fx_mesh(&d.mesh) {
                    if let Some(Some(me)) = assets.meshes.get(&d.mesh) {
                        vp.add_fx_mesh(&rs.device, &d.mesh, &me.verts, &me.uvs, &me.colors, &me.indices);
                    }
                }
            }
            for d in insts.drain(from..) {
                let (first, count) = match assets.meshes.get(&d.mesh) {
                    Some(Some(me)) => me.sections.get(d.section).map(|s| (s.0, s.1)).unwrap_or((0, me.indices.len() as u32)),
                    _ if d.sprite.is_some() => (0, 6),
                    _ => continue,
                };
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
                    inst: render::FxInstance { sub: d.sub[0], sub2: d.sub[1], ..render::FxInstance::mesh(d.model.to_cols_array_2d(), d.color, d.dyn0) },
                    sprite: d.sprite,
                    additive: false,
                    sort: crate::render::FxSort { group: d.sort.group + ((i as u32 + 1) << 16), ..d.sort },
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
                .and_then(|j| {
                    if cascade::is_cascade(&j) {
                        let s = cascade::load(&j, &path)?;
                        let assets = cascade::load_assets(&fm, &s);
                        return Ok(FxEntry::Cascade(Arc::new(s), Arc::new(assets)));
                    }
                    let s = niagara::load_system(&j, &path)?;
                    // decode every script now, so a bad one shows up in the panel
                    niagara_sim::Sim::new(Arc::new(s.clone()), 1)?;
                    let assets = fx::load_assets(&fm, &s);
                    Ok(FxEntry::Ready(Arc::new(s), Arc::new(assets)))
                })
                .map_err(|e| format!("{e:#}"));
            eprint!("{}", fx_load_report(&path, &r));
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
        match effects.get(path) {
            Some(FxEntry::Cascade(sys, assets)) => {
                ui.label(egui::RichText::new("Cascade systems aren't editable here yet").weak().size(11.0));
                cascade::panel(ui, sys, assets);
            }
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
                let n = fx_edits.iter().filter(|x| x.system == id).count();
                if n > 0 && e.contains("no packages match") {
                    ui.colored_label(
                        Color32::from_rgb(230, 190, 90),
                        format!(
                            "{n} edit(s) on this effect, but the game files Studio reads now don't hold it (it was picked with \
                             another Paks folder or mod set). Export leaves these edits out and lists them; set the Paks \
                             folder that has it, or revert them in Changes."
                        ),
                    );
                }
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
                crate::fx::oodle_warning(ui, assets.materials.values());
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
        if let Some(what) = self.git.running {
            // a Pull / Push is rewriting project files: no edits or shortcuts until it's done
            ui.ctx().input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Paste(_))));
            egui::Modal::new(egui::Id::new("git_running")).show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("{what}: talking to the project's remote..."));
                });
            });
        }
        self.check_stale_fx(&ui.ctx().clone());
        let view = ViewPrefs { hitboxes: self.show_hitboxes, follow: self.cam_follow, changes: self.show_changes, results: self.show_results, look: self.game_look };
        if view != self.view_saved {
            view.save(&self.fm.cache);
            self.view_saved = view;
        }
        if self.dirty && !ui.input(|i| i.pointer.any_down()) {
            self.save_project();
        }
        if self.undo_base.is_none() && !self.dirty && !self.project.dir.as_os_str().is_empty() {
            self.undo_base = Some(Snap::take(&self.project));
        }
        if ui.ctx().memory(|m| m.focused().is_none()) {
            let redo = ui.ctx().input_mut(|i| {
                i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::Z))
                    || i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Y))
            });
            let undo = ui.ctx().input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Z)));
            if redo {
                self.undo_redo(false);
            } else if undo {
                self.undo_redo(true);
            }
        }
        if let (Some((attack, src, new)), Some(f)) = (self.want_clone.take(), self.fighter.clone()) {
            let (root, _) = modpaks::fighter_root(&self.fm, &f.pl, !self.project.vanilla, &modpaks::export_prefix(&self.project.name), &|_| {});
            let db = modpaks::fighter_db(&self.fm, &f.pl, !self.project.vanilla, &modpaks::export_prefix(&self.project.name), &|_| {});
            let _ = &root;
            match self.project.clone_projectile(&db, &f.pl, &attack, &src, &new) {
                Ok(_) => {
                    self.status = format!("{new}: new projectile (copy of {src}), fired by {attack}");
                    self.dirty = true;
                    self.reload = true;
                }
                Err(e) => self.status = format!("clone: {e:#}"),
            }
        }
        if let (Some(add), Some(f)) = (self.want_add.take(), self.fighter.clone()) {
            let (root, _) = modpaks::fighter_root(&self.fm, &f.pl, !self.project.vanilla, &modpaks::export_prefix(&self.project.name), &|_| {});
            let what = add.describe();
            let _ = &root;
            match self.project.try_add(add.clone(), &modpaks::fighter_db(&self.fm, &f.pl, !self.project.vanilla, &modpaks::export_prefix(&self.project.name), &|_| {})) {
                Ok(()) => {
                    let mut warn = Vec::new();
                    if matches!(add, project::Add::Drop { .. }) {
                        if let Ok(st) = project::staged_db(Some(&self.project), &f.pl, &root.join("db")) {
                            warn = project::drop_refs(&self.project, &st, &root.join("lua"), &add);
                        }
                    }
                    self.status = if warn.is_empty() { what } else { format!("{what}: but {} (see Changes)", warn[0]) };
                    if !warn.is_empty() {
                        self.drop_warn.insert(add.text(), warn);
                    }
                    self.dirty = true;
                    self.reload = true;
                }
                Err(e) => self.status = format!("{what}: {e:#}"),
            }
        }
        if self.reload && !self.busy {
            self.reload = false;
            self.save_project();
            // the open move opens again once the fighter is back
            if let (Some(m), Some(f)) = (&self.mv, &self.fighter) {
                self.repick = f.attacks.get(m.attack).map(|a| (a.name.clone(), m.anim));
            }
            let ctx = ui.ctx().clone();
            self.open(&ctx, false);
        }
        if !self.busy && self.mv.is_none() && self.autoshot.is_none() {
            if let (Some((name, anim)), Some(f)) = (self.repick.take(), self.fighter.clone()) {
                if let Some(ai) = f.attacks.iter().position(|a| a.name == name) {
                    let ctx = ui.ctx().clone();
                    self.pick(&ctx, ai, anim.min(f.attacks[ai].anims.len().saturating_sub(1)));
                }
            }
        }
        self.autoshot_step(ui);
        if self.playing && self.sim_on && !self.play_on {
            if let Some((_, r)) = &self.sim {
                let dt = ui.input(|i| i.stable_dt).min(0.1);
                self.sim_f = self.sim_loop.advance(self.sim_f, dt * 60.0 * self.rate, r.frames.len());
            }
            ui.ctx().request_repaint();
        } else if self.playing {
            if let Some(m) = &self.mv {
                let dt = ui.input(|i| i.stable_dt).min(0.1);
                let t0 = self.t;
                self.t += dt * self.rate * m.montage.speed_at(self.t);
                if self.t >= m.montage.length {
                    self.t = 0.0;
                }
                if self.play_sounds {
                    for cue in sound::crossed(&m.notifies, t0, self.t) {
                        sound::play(&self.fm, ui.ctx(), &cue);
                    }
                }
            }
            ui.ctx().request_repaint();
        }
        egui::Panel::top("top").show_inside(ui, |ui| self.top_bar(ui));
        self.settings_window(&ui.ctx().clone());
        self.clip_import_window(&ui.ctx().clone());
        egui::Panel::left("moves").resizable(true).default_size(230.0).min_size(200.0).show_inside(ui, |ui| self.move_list(ui));
        egui::Panel::right("props").resizable(true).default_size(std::env::var("MS_PROPS_W").ok().and_then(|v| v.parse().ok()).unwrap_or(400.0)).min_size(240.0).show_inside(ui, |ui| self.properties(ui));
        egui::Panel::bottom("timeline").resizable(true).default_size(320.0).min_size(220.0).show_inside(ui, |ui| self.timeline(ui));
        egui::CentralPanel::default().show_inside(ui, |ui| self.viewport(ui, frame));
        if let Some(p) = &self.picker {
            let current = match p.kind {
                notifyui::PickKind::Clip => self.mv.as_ref().and_then(|m| m.montage.segments.first()).map(|s| s.clip_path.clone()).unwrap_or_default(),
                notifyui::PickKind::Montage => self.mv.as_ref().map(|m| m.montage.path.clone()).unwrap_or_default(),
                _ => self.project.notifies.get(p.target).map(|a| param_leaves(&a.shown_props()).into_iter().find(|(k, _)| *k == p.key).map(|x| x.1).unwrap_or_default()).unwrap_or_default(),
            };
            let pick = notifyui::picker_window(ui.ctx(), &mut self.picker, &self.fm, &self.pl, catalog(&self.fm.cache), &current);
            if let Some((kind @ (notifyui::PickKind::Clip | notifyui::PickKind::Montage), _, key, v)) = &pick {
                self.replace_anim(*kind == notifyui::PickKind::Clip, key, v);
            } else if let Some((_, k, key, v)) = pick {
                if let Some(a) = self.project.notifies.get_mut(k) {
                    a.params.retain(|(pk, _)| *pk != key);
                    a.params.push((key, v.clone()));
                    sound_rename(a);
                    self.status = format!("{}: now plays {}", a.name, v.rsplit('/').next().unwrap_or(&v));
                    self.apply_timing();
                    self.dirty = true;
                }
            }
        }
        self.copy_window(&ui.ctx().clone());
        self.lua_window(&ui.ctx().clone());
        if let Some((title, text)) = self.notice.clone() {
            let mut open = true;
            egui::Window::new(title).open(&mut open).default_width(560.0).show(ui.ctx(), |ui| {
                ui.label(egui::RichText::new(text).size(12.0));
            });
            if !open {
                self.notice = None;
            }
        }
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
    let f = load_fighter(&fm, pl, false, None, &log)?;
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
            // MS_WINDOW_SIZE=WxH (autoshots of long panels)
            let size = std::env::var("MS_WINDOW_SIZE")
                .ok()
                .and_then(|v| v.split_once('x').and_then(|(w, h)| Some([w.parse::<f32>().ok()?, h.parse::<f32>().ok()?])))
                .unwrap_or([1500.0, 950.0]);
            let v = egui::ViewportBuilder::default().with_inner_size(size).with_title("Moveset Studio").with_app_id("moveset-studio");
            // MS_AUTOSHOT_OFFSCREEN=1: test runs open their window off the desktop
            if std::env::var_os("MS_AUTOSHOT_OFFSCREEN").is_some() { v.with_position([-6000.0, -6000.0]).with_taskbar(false) } else { v }
        },
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native("Moveset Studio", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

/// whole game frames (60 fps) an effect started at montage time `start` has run by montage time `t`: effects tick in
/// game time, so an ANS_AnimSpeed window (the montage at x1.5, say) doesn't speed them up
fn fx_frames(m: &Montage, start: f32, t: f32) -> usize {
    (m.frame(t) - m.frame(start) + 1e-3).floor().max(0.0) as usize
}

/// the montage time reached `secs` of game time after montage time `start` (where an effect's socket is then)
fn fx_montage_time(m: &Montage, start: f32, secs: f32) -> f32 {
    m.time_of_frame(m.frame(start) + secs * fx::FPS)
}

/// the particle/Niagara system an effect notify plays (notify names are often custom, e.g. `P_ef_Pl13_kick_002`)
fn effect_asset(props: &serde_json::Value) -> Option<String> {
    props.as_object().into_iter().flat_map(|o| o.values()).find_map(|v| {
        let s = v.get("ObjectName")?.as_str()?;
        s.contains("System'").then(|| s.split('\'').nth(1).unwrap_or(s).to_string())
    })
}

/// how long the socket's axis `ax` is in world space (cm per offset unit: a scaled bone scales the offset)
fn attach_scale_of(socket: &Mat4, ax: usize) -> f32 {
    socket.transform_vector3(Vec3::AXES[ax]).length().max(1e-4)
}

/// the property an effect notify's scale is in: AJ's notifies save RelativeScale3D, UE's Niagara notify Scale
fn scale_key(props: &serde_json::Value) -> &'static str {
    if props.get("Scale").is_some() && props.get("RelativeScale3D").is_none() {
        "Scale"
    } else {
        "RelativeScale3D"
    }
}

/// a parameter path the Placement section edits
fn placement_key(k: &str) -> bool {
    let top = k.split(['.', '[']).next().unwrap_or(k);
    matches!(top, "LocationOffset" | "RotationOffset" | "RelativeScale3D" | "Scale" | "SocketName" | "Attached")
}

/// an effect notify's placement: socket, offset, rotation, scale, attached. Returns the values changed this frame
/// (property path, value) and whether "back to the copied values" was clicked
fn placement_ui(ui: &mut egui::Ui, props: &serde_json::Value, bones: &[String], id: usize, edited: bool, original: bool) -> (Vec<(String, String)>, bool) {
    let mut sets = Vec::new();
    let mut revert = false;
    let num = |o: &str, k: &str, d: f64| props.get(o).and_then(|v| v.get(k)).and_then(|v| v.as_f64()).unwrap_or(d);
    let fmt = |x: f64| {
        let r = (x * 1000.0).round() / 1000.0;
        if r == r.trunc() { format!("{r:.1}") } else { format!("{r}") }
    };
    ui.separator();
    ui.horizontal(|ui| {
        ui.strong("Placement");
        if original {
            ui.label(egui::RichText::new("the first change swaps in an editable copy (the game's notify is removed from this move)").weak().size(11.0));
        } else if edited && ui.small_button("↺").on_hover_text("back to the values it was copied with").clicked() {
            revert = true;
        }
    });
    egui::Grid::new(("placement", id)).num_columns(4).spacing([6.0, 4.0]).show(ui, |ui| {
        // socket
        let sock = props.get("SocketName").and_then(|v| v.as_str()).unwrap_or("None").to_string();
        ui.label("Socket").on_hover_text("the bone or socket the effect is placed on (None: the character's root)");
        let mut pick = sock.clone();
        egui::ComboBox::from_id_salt(("sock", id)).selected_text(&pick).height(320.0).show_ui(ui, |ui| {
            ui.selectable_value(&mut pick, "None".to_string(), "None");
            for b in bones {
                ui.selectable_value(&mut pick, b.clone(), b);
            }
        });
        let mut att = props.get("Attached").and_then(|v| v.as_bool()).unwrap_or(true);
        if ui.checkbox(&mut att, "follows it").on_hover_text("Attached: the effect moves with the socket. Off: it spawns there and stays").changed() {
            sets.push(("Attached".to_string(), att.to_string()));
        }
        ui.end_row();
        if pick != sock {
            sets.push(("SocketName".to_string(), pick));
        }
        let mut row = |ui: &mut egui::Ui, label: &str, hover: &str, group: &str, keys: [&str; 3], d: f64, speed: f64, suffix: &str| {
            ui.label(label).on_hover_text(hover);
            for k in keys {
                let mut v = num(group, k, d);
                let r = ui.add(egui::DragValue::new(&mut v).speed(speed).max_decimals(3).prefix(format!("{} ", &k[..1])).suffix(suffix)).on_hover_text(format!("{group}.{k}"));
                if r.changed() {
                    sets.push((format!("{group}.{k}"), fmt(v)));
                }
            }
            ui.end_row();
        };
        row(ui, "Position", "LocationOffset: cm along the socket's own axes", "LocationOffset", ["X", "Y", "Z"], 0.0, 0.5, " cm");
        row(ui, "Rotation", "RotationOffset: degrees, relative to the socket (Pitch about Y, Yaw about Z, Roll about X)", "RotationOffset", ["Pitch", "Yaw", "Roll"], 0.0, 0.5, "°");
        let sk = scale_key(props);
        row(ui, "Scale", sk, sk, ["X", "Y", "Z"], 1.0, 0.01, "");
        // one drag for all three
        ui.label("");
        let mut u = num(sk, "X", 1.0);
        if ui.add(egui::DragValue::new(&mut u).speed(0.01).max_decimals(3).prefix("all ")).on_hover_text("set X, Y and Z together").changed() {
            for k in ["X", "Y", "Z"] {
                sets.push((format!("{sk}.{k}"), fmt(u)));
            }
        }
        ui.end_row();
    });
    ui.label(egui::RichText::new("in the viewport: drag an axis tip to move along it, Shift + drag to rotate about it").weak().size(11.0));
    if let Some(w) = detached_rotation_warning(props) {
        ui.label(egui::RichText::new(w).size(11.0).color(egui::Color32::from_rgb(230, 170, 60)));
    }
    (sets, revert)
}

fn is_effect(n: &data::Notify) -> bool {
    n.name.contains("PlayEffect") || n.name.contains("Niagara") || effect_asset(&n.props).is_some()
}

fn effect_name(n: &data::Notify) -> String {
    effect_asset(&n.props).unwrap_or_else(|| n.name.trim_start_matches("AN_").trim_start_matches("ANS_").to_string())
}

/// simple_lane, plus effects recognised by the asset they play
pub fn notify_lane(n: &data::Notify) -> Option<(u8, &'static str)> {
    if is_effect(n) {
        return Some((4, "Effects"));
    }
    simple_lane(&n.name)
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
    } else if n.contains("SuperArmor") {
        (7, "Super armor")
    } else if ["AttackMoveSpeed", "TrackingMove", "DisabledHoming", "StartFall", "AirialState", "GroundState", "TurnAnimEnd", "PitchRotation", "Grab"].iter().any(|k| n.contains(k)) {
        (8, "Movement")
    } else if n.contains("Projectile") || n.contains("HomingShot") {
        (9, "Projectiles")
    } else if ["ReturnToNormal", "CheckLandFinish", "HoldAction", "ShiftChangeAnimation"].iter().any(|k| n.contains(k)) {
        (10, "Recovery")
    } else if n.contains("Camera") || n.contains("GameSpeed") || n.contains("SlowSpan") {
        (11, "Camera / slow-mo")
    } else if ["Material", "Emissive", "Visible", "ColorTexture", "BakeModel", "ClothBlend", "BoundsScaling", "MuscleArm", "Exporneth", "Moji"].iter().any(|k| n.contains(k)) {
        (12, "Look")
    } else if n == "AN_AnimEnd" || n == "AN_ChangeSection" {
        return None;
    } else {
        (13, "Other")
    })
}

/// the project's timing edits on a loaded move: retimes and removals, montage and clip notifies, then its trim
pub(crate) fn apply_timing(p: &project::Project, m: &mut Move) {
    apply_timing_trim(p, m, true)
}

/// apply_timing; `trim` false leaves the montage untrimmed (times as the game's asset has them)
pub(crate) fn apply_timing_trim(p: &project::Project, m: &mut Move, trim: bool) {
    m.montage.untrim();
    for (c, s) in m.clips.iter_mut().zip(&m.montage.segments) {
        c.seg = s.clone();
    }
    let segs = m.montage.segments.clone();
    let path = m.montage.path.clone();
    for list in [&mut m.notifies, &mut m.montage.notifies] {
        for n in list.iter_mut() {
            n.v_t = n.o_t;
            n.v_dur = n.o_dur;
            n.t = n.v_t;
            n.dur = n.v_dur;
            n.removed = false;
            n.cut = false;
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
    // notifies the project adds to this montage (at the end, so the indices above stay put)
    for list in [&mut m.notifies, &mut m.montage.notifies] {
        list.retain(|n| n.added.is_none());
        for (k, a) in p.notifies.iter().enumerate().filter(|(_, a)| a.montage == path) {
            list.push(data::Notify {
                t: a.t,
                dur: a.dur,
                name: a.name.clone(),
                track: 0,
                props: a.shown_props(),
                clip: String::new(),
                idx: None,
                seg: None,
                v_t: a.t,
                v_dur: a.dur,
                v_raw: (a.t, a.dur),
                removed: false,
                added: Some(k),
                o_t: a.t,
                o_dur: a.dur,
                pre: (a.t, a.dur),
                cut: false,
            });
        }
    }
    for list in [&mut m.notifies, &mut m.montage.notifies] {
        for n in list.iter_mut() {
            n.pre = (n.t, n.dur);
        }
    }
    if let Some((from, to)) = p.trim_of(&path).filter(|_| trim) {
        let to = to.min(m.montage.length);
        if to > from {
            m.montage.trim_to(from, to);
            let len = m.montage.length;
            for list in [&mut m.notifies, &mut m.montage.notifies] {
                for n in list.iter_mut() {
                    n.trim(from, len);
                }
            }
            for (c, s) in m.clips.iter_mut().zip(&m.montage.segments) {
                c.seg = s.clone();
            }
        }
    }
    m.montage.refresh_speeds();
}

/// the training-stage sim for `attack` with the project's edits (DB values and notify timing)
/// the Quick panel's frame data for the open step (anim key `akey`): one press when that plays it, else the button
/// pressed every frame up to just before the step starts, so the run ends on it (startup counted from the step's
/// first frame, on hit / on block from its last hit). Ours: that the game takes a press the same way on each frame
#[allow(clippy::too_many_arguments)]
fn quick_fd_for_step(fm: &Fmcli, f: &Fighter, p: &project::Project, attack: usize, akey: &str, label: &str, hit: sim::Opts, guard: sim::Opts) -> anyhow::Result<(sim::FrameData, Option<sim::FrameData>)> {
    let go = |o: &sim::Opts| run_sim(fm, f, p, attack, o.clone(), &|_| {});
    let with = |o: &sim::Opts, press: sim::Press| sim::Opts { press, ..o.clone() };
    let first = go(&hit)?;
    if akey.is_empty() || first.first_frame_of(akey).is_some() {
        let mut h = first.frame_data();
        h.for_step = format!("{label} (one press)");
        return Ok((h, go(&guard).ok().map(|r| r.frame_data())));
    }
    let mash = go(&with(&hit, sim::Press::Mash))?;
    let Some(start) = mash.first_frame_of(akey) else {
        let mut h = first.frame_data();
        h.for_step = format!("the first press ({label} isn't reached by pressing again)");
        return Ok((h, go(&guard).ok().map(|r| r.frame_data())));
    };
    // the last press: just before the step starts, earlier while a press still carries the run past it
    let ends_on = |r: &sim::Run| -> Option<u32> {
        let st = r.first_frame_of(akey)?;
        let s0 = r.frames.iter().find(|x| x.n == st).and_then(|x| x.step);
        let later = r.frames.iter().any(|x| x.n > st && x.step.is_some() && x.step > s0 && x.anim.is_some_and(|i| r.montages[i].key != akey));
        (!later).then_some(st)
    };
    // searched per stance: blocked hits have shorter hit stops, so the guard run reaches each step sooner
    let search = |base: &sim::Opts, start: u32| -> anyhow::Result<Option<(sim::Run, u32, u32)>> {
        let mut cut = start.saturating_sub(1).max(1);
        for _ in 0..60 {
            let r = go(&with(base, sim::Press::At((1..=cut).collect())))?;
            match ends_on(&r) {
                Some(st) => return Ok(Some((r, st, cut))),
                None if r.first_frame_of(akey).is_none() => break,
                None => cut -= 1,
            }
            if cut == 0 {
                break;
            }
        }
        Ok(None)
    };
    if let Some((r, st, cut)) = search(&hit, start)? {
        let mut h = r.frame_data_from(st);
        h.for_step = format!("{label} (button pressed through frame {cut}, then let go)");
        let gstart = go(&with(&guard, sim::Press::Mash)).ok().and_then(|g| g.first_frame_of(akey));
        let b = match gstart {
            Some(gs) => search(&guard, gs).ok().flatten().map(|(g, st, _)| g.frame_data_from(st)),
            None => None,
        };
        return Ok((h, b));
    }
    let mut h = mash.frame_data_from(start);
    h.for_step = format!("{label} (mashed: later steps follow it, so on hit / on block are for the whole string)");
    Ok((h, None))
}

pub(crate) fn run_sim(fm: &Fmcli, f: &Fighter, p: &project::Project, attack: usize, opts: sim::Opts, log: &dyn Fn(String)) -> anyhow::Result<sim::Run> {
    run_sim_live(fm, f, p, attack, opts, log, None)
}

/// run_sim, played live when `live` is given (the Play tab)
pub(crate) fn run_sim_live(fm: &Fmcli, f: &Fighter, p: &project::Project, attack: usize, opts: sim::Opts, log: &dyn Fn(String), live: Option<&sim::LiveHooks>) -> anyhow::Result<sim::Run> {
    let a = f.attacks.get(attack).ok_or_else(|| anyhow::anyhow!("no move {attack}"))?;
    let mut ap = a.clone();
    ap.attack_param = p.apply(&format!("{}/AttackParam.json", a.db_rel), &a.attack_param);
    // the move's hitbox spheres at a montage time, posed like the viewport does
    let hitfn = |l: &sim::Loaded, mt: f32, step: i32, air: bool| -> Vec<dummy::Sphere> {
        let (pose, root) = simview::pose_loaded(&f.skel, l, mt);
        ap.hitboxes(step, air).1.iter().filter_map(|h| {
            let x = f.skel.locate(&pose, &h.socket)?;
            Some(dummy::Sphere { c: x.transform_point3(h.offset) - root, r: h.radius, row: h.damage_row.clone() })
        }).collect()
    };
    // a projectile's damage spheres (not the 背景当たり wall/floor one) at its socket where it spawns
    let prjfn = |l: &sim::Loaded, mt: f32, name: &str| -> Option<sim::PrjSpec> {
        let (_, rel, v) = ap.projectiles.iter().find(|(n, _, _)| n == name)?;
        let v = p.apply(rel, v);
        let (pose, root) = simview::pose_loaded(&f.skel, l, mt);
        let num = |x: &serde_json::Value| x.as_str().and_then(|s| s.parse::<f32>().ok()).or(x.as_f64().map(|x| x as f32)).unwrap_or(0.0);
        let cols: Vec<&serde_json::Value> = v["コリジョン"].as_array().map(|a| a.iter().filter(|c| c["ダメージ設定"].as_str().is_some_and(|r| r != "背景当たり" && !r.is_empty())).collect()).unwrap_or_default();
        // measured (q2, q1): the projectile launches from its collision socket on the attacker; the spheres sit
        // on the projectile's location (相対座標 taken in the facing frame: all zero on Pl02, unmeasured)
        let socket = cols.first().and_then(|c| c["ソケット"].as_str()).unwrap_or("None");
        let at = if socket == "None" { root } else { f.skel.locate(&pose, socket).map(|m| m.transform_point3(glam::Vec3::ZERO)).unwrap_or(root) };
        let spheres = cols.iter().map(|c| {
            let o = &c["相対座標"];
            dummy::Sphere { c: sim::FWD * num(&o["X"]) + glam::Vec3::new(-num(&o["Y"]), 0.0, num(&o["Z"])), r: num(&c["半径"]), row: c["ダメージ設定"].as_str().unwrap_or("").into() }
        }).collect();
        let pa = &v["パラメータ"];
        let sc = &pa["スケール"];
        let hp = &v["ホーミングパラメータ"];
        let scale = if sc.is_object() {
            (num(&sc["開始性能"]), num(&sc["最終性能"]), num(&sc["開始～最終への到達時間"]), sc["開始～最終への推移タイプ"].as_str().unwrap_or("Linear").trim_start_matches("EEasingFunc::").to_string(), num(&sc["推移タイプ倍率"]))
        } else {
            (1.0, 1.0, 0.0, "Linear".into(), 1.0)
        };
        Some(sim::PrjSpec {
            at: at - root,
            spheres,
            delay: num(&v["弾生成から何秒後にコリジョンを有効にするか"]),
            active: num(&v["コリジョンが有効になってからの有効時間"]),
            life: num(&pa["寿命"]),
            end: num(&v["終了動作"]["時間"]),
            scale,
            accel: num(&hp["加速性能"]["開始性能"]).max(num(&hp["加速性能"]["最終性能"])),
            homing: (num(&hp["水平ホーミング性能"]["開始性能"]).max(num(&hp["水平ホーミング性能"]["最終性能"])), num(&hp["垂直ホーミング性能"]["開始性能"]).max(num(&hp["垂直ホーミング性能"]["最終性能"]))),
            melee: pa["仕様用途"].as_str().is_some_and(|x| x.ends_with("Melee")),
            spawn_hit: v["生成時補完ヒット"].as_bool().unwrap_or(false) || v["生成時補完ヒット"].as_str() == Some("True"),
            die_on_wall: pa["死亡条件"]["背景（壁）にヒットしたら死亡"].as_bool().unwrap_or(false) || pa["死亡条件"]["背景（壁）にヒットしたら死亡"].as_str() == Some("True"),
            die_on_hit: pa["死亡条件"]["キャラクタにヒットしたら死亡"].as_bool().unwrap_or(false) || pa["死亡条件"]["キャラクタにヒットしたら死亡"].as_str() == Some("True"),
        })
    };
    let vf = victim(fm, f, log);
    let vic: &Fighter = vf.as_deref().unwrap_or(f);
    let (victim, attacker_r) = victim_setup(fm, f, vic, log);
    let setup = sim::Setup {
        pl: f.pl.clone(),
        attack: a.name.clone(),
        roots: f.script_roots.clone(),
        clone_of: f.clone_base.clone().map(|b| (f.pl.clone(), b)),
        action_param: p.apply(&format!("{}/ActionAttackParam.json", a.db_rel), &a.action_param),
        attack_param: p.apply(&format!("{}/AttackParam.json", a.db_rel), &a.attack_param),
        char_param: char_param(fm, &f.pl),
        table: f.table.clone(),
        opts,
        damage_param: p.apply(&format!("{}/DamageParam.json", a.db_rel), &a.damage_param),
        hitboxes: Some(&hitfn),
        projectiles: Some(&prjfn),
        live,
        react: Some(&|q: &dummy::DamageReq| lua_reaction(fm, vic, q, log)),
        victim,
        attacker_r,
    };
    let mut loader = |key: &str| -> anyhow::Result<Arc<sim::Loaded>> {
        if let Some(d) = dummy_montage(fm, vic, key, log) {
            return d;
        }
        let mut m = load_montage(fm, f, key, log)?;
        apply_timing(p, &mut m);
        for w in &m.warnings {
            log(format!("{key}: {w}"));
        }
        Ok(Arc::new(sim::Loaded { key: key.to_string(), montage: m.montage, notifies: m.notifies, clips: m.clips }))
    };
    sim::run(&setup, &mut loader)
}

/// a fighter's body (capsule, health) from its DB, read once per fighter per run of the app
static BODIES: std::sync::OnceLock<std::sync::Mutex<HashMap<String, Option<dummy::Body>>>> = std::sync::OnceLock::new();

pub(crate) fn body(fm: &Fmcli, pl: &str) -> Option<dummy::Body> {
    if let Some(b) = BODIES.get_or_init(Default::default).lock().unwrap().get(pl) {
        return b.clone();
    }
    let b = dummy::Body::from_db(pl, &import::fighter_db_file(fm, pl, "CharacterParam.json"), &import::fighter_db_file(fm, pl, "GaugeParam.json"))
        .map(|b| dummy::Body { damage: Some(import::damage_rule(fm, pl, &char_param(fm, pl))), ..b });
    BODIES.get_or_init(Default::default).lock().unwrap().insert(pl.to_string(), b.clone());
    b
}

/// body() if already read (the UI thread never exports)
pub(crate) fn body_cached(pl: &str) -> Option<dummy::Body> {
    BODIES.get()?.lock().ok()?.get(pl).cloned().flatten()
}

static VICTIMS: std::sync::OnceLock<std::sync::Mutex<HashMap<String, Option<Arc<Fighter>>>>> = std::sync::OnceLock::new();

/// the training stage's dummy as its own fighter (dummy::victim_pl, base Pl01): loaded once (the game's files and
/// mods, no project). None when it is the attacker itself (then the attacker, with the project's edits, is the
/// dummy) or it could not be read (the attacker stands in, logged)
pub(crate) fn victim(fm: &Fmcli, f: &Fighter, log: &dyn Fn(String)) -> Option<Arc<Fighter>> {
    let pl = dummy::victim_pl();
    if pl == f.pl {
        return None;
    }
    let mut m = VICTIMS.get_or_init(Default::default).lock().unwrap();
    if let Some(v) = m.get(&pl) {
        return v.clone();
    }
    log(format!("dummy: loading {pl}"));
    let v = match load_fighter(fm, &pl, false, None, &|_| {}) {
        Ok(v) => Some(Arc::new(v)),
        Err(e) => {
            log(format!("dummy: {pl} not read ({e:#}); the attacker stands in as the dummy"));
            None
        }
    };
    m.insert(pl, v.clone());
    v
}

/// whether the dummy's pose is the victim fighter's own: its anim is one of the dummy's (a `DUMMY_KEY` montage) or
/// there is none (it stands in its bind pose); an attacker's montage is posed on the attacker's skeleton
pub(crate) fn victim_uses_own(anim_key: Option<&str>) -> bool {
    anim_key.is_none_or(|k| k.starts_with(sim::DUMMY_KEY))
}

/// the dummy is drawn as this fighter's model when it has one; otherwise as dots (the fallback)
pub(crate) fn victim_draws_mesh(f: &Fighter) -> bool {
    model_drawable(&f.model)
}

fn model_drawable(m: &ueformat::Model) -> bool {
    !m.positions.is_empty() && !m.indices.is_empty()
}

#[cfg(test)]
mod victim_model_tests {
    use super::*;

    #[test]
    fn the_dummy_is_dots_when_its_model_cannot_load() {
        // a fighter with no model (or one that read without triangles) falls back to the dots
        let mut m = ueformat::Model::default();
        assert!(!model_drawable(&m));
        m.positions.push(Vec3::ZERO);
        assert!(!model_drawable(&m), "vertices without triangles draw nothing");
        m.indices.extend([0, 0, 0]);
        assert!(model_drawable(&m));
    }

    #[test]
    fn the_victim_anim_pick_follows_the_montage_key() {
        // the dummy's own reactions (dummy:dm*) and its bind pose are posed on its skeleton; the attacker's montages are not
        assert!(victim_uses_own(Some(&format!("{}dm200_DmgPlusUltra2Confirm", sim::DUMMY_KEY))));
        assert!(victim_uses_own(None));
        assert!(!victim_uses_own(Some("a000_Attack11")));
    }
}

/// the dummy's fighter if it is already loaded (the viewport draws it; never loads)
pub(crate) fn victim_loaded(f: &Fighter) -> Option<Arc<Fighter>> {
    let pl = dummy::victim_pl();
    if pl == f.pl {
        return None;
    }
    VICTIMS.get()?.try_lock().ok()?.get(&pl).cloned().flatten()
}

/// Setup::victim for a run by `f` against the fighter `vic`, and the attacker's capsule radius
fn victim_setup(fm: &Fmcli, f: &Fighter, vic: &Fighter, log: &dyn Fn(String)) -> (Option<(dummy::Body, BTreeMap<String, String>)>, f32) {
    let atk_r = body(fm, &f.pl).map(|b| b.radius).unwrap_or_else(dummy::cap_r);
    let b = body(fm, &vic.pl).unwrap_or_else(|| {
        log(format!("dummy: {} has no CapsuleSize/Health in its DB; the recorded dummy's capsule, health unknown", vic.pl));
        dummy::Body { pl: vic.pl.clone(), hp: None, ..dummy::Body::recorded() }
    });
    (Some((b, vic.table.clone())), atk_r)
}

/// a run's montage loader: the attacker's montages, the dummy's (`sim::DUMMY_KEY`) from its own fighter
fn dummy_montage(fm: &Fmcli, vic: &Fighter, key: &str, log: &dyn Fn(String)) -> Option<anyhow::Result<Arc<sim::Loaded>>> {
    let k = key.strip_prefix(sim::DUMMY_KEY)?;
    Some(load_montage(fm, vic, k, log).map(|m| Arc::new(sim::Loaded { key: key.to_string(), montage: m.montage, notifies: m.notifies, clips: m.clips })))
}

/// the fighter's ActionParam over Common's, read once per fighter per run of the app
pub(crate) fn char_param(fm: &Fmcli, pl: &str) -> serde_json::Value {
    static C: std::sync::OnceLock<std::sync::Mutex<HashMap<String, serde_json::Value>>> = std::sync::OnceLock::new();
    let m = C.get_or_init(Default::default);
    if let Some(v) = m.lock().unwrap().get(pl) {
        return v.clone();
    }
    let v = import::char_param(fm, pl);
    m.lock().unwrap().insert(pl.to_string(), v.clone());
    v
}

/// a Common action (movement: `DashBegin`, `Dash`, `DashEnd`, `Run`, `Jump`, ...) run live like a move: the game's Lua
/// for it, the fighter's ActionParam speeds, the session's dummy carried through
pub(crate) fn run_action_live(fm: &Fmcli, f: &Fighter, action: &str, opts: sim::Opts, log: &dyn Fn(String), live: Option<&sim::LiveHooks>) -> anyhow::Result<sim::Run> {
    let vf = victim(fm, f, log);
    let vic: &Fighter = vf.as_deref().unwrap_or(f);
    let (victim, attacker_r) = victim_setup(fm, f, vic, log);
    let setup = sim::Setup {
        pl: f.pl.clone(),
        attack: format!("action:{action}"),
        roots: f.script_roots.clone(),
        clone_of: f.clone_base.clone().map(|b| (f.pl.clone(), b)),
        action_param: serde_json::Value::Null,
        attack_param: serde_json::Value::Null,
        char_param: char_param(fm, &f.pl),
        table: f.table.clone(),
        opts,
        damage_param: serde_json::Value::Null,
        hitboxes: None,
        projectiles: None,
        live,
        react: Some(&|q: &dummy::DamageReq| lua_reaction(fm, vic, q, log)),
        victim,
        attacker_r,
    };
    let mut loader = |key: &str| -> anyhow::Result<Arc<sim::Loaded>> {
        if let Some(d) = dummy_montage(fm, vic, key, log) {
            return d;
        }
        let m = load_montage(fm, f, key, log)?;
        Ok(Arc::new(sim::Loaded { key: key.to_string(), montage: m.montage, notifies: m.notifies, clips: m.clips }))
    };
    sim::run(&setup, &mut loader)
}

/// a hit reaction on its own: the game's Common damage Lua (`BeginDamage_<process>`) for the hit `q`, played by
/// fighter `f` (the dummy)
pub(crate) fn run_damage(fm: &Fmcli, f: &Fighter, q: &dummy::DamageReq, log: &dyn Fn(String)) -> anyhow::Result<sim::Run> {
    let opts = sim::Opts { press: sim::Press::None, max_frames: 600, damage: Some(q.clone()), ..Default::default() };
    let setup = sim::Setup {
        pl: f.pl.clone(),
        attack: format!("damage:{}", q.process),
        roots: f.script_roots.clone(),
        clone_of: f.clone_base.clone().map(|b| (f.pl.clone(), b)),
        action_param: serde_json::Value::Null,
        attack_param: serde_json::Value::Null,
        char_param: char_param(fm, &f.pl),
        table: f.table.clone(),
        opts,
        damage_param: serde_json::Value::Null,
        hitboxes: None,
        projectiles: None,
        live: None,
        react: None,
        victim: None,
        attacker_r: dummy::cap_r(),
    };
    let mut loader = |key: &str| -> anyhow::Result<Arc<sim::Loaded>> {
        let m = load_montage(fm, f, key, log)?;
        Ok(Arc::new(sim::Loaded { key: key.to_string(), montage: m.montage, notifies: m.notifies, clips: m.clips }))
    };
    sim::run(&setup, &mut loader)
}

/// the dummy's reaction to hit `q` through the game's damage Lua (run_damage), as a path from the hit: the run's
/// position mirrored onto the line (the dummy faces the attacker), its anims, its free frame. Cached per fighter
/// and hit
pub(crate) fn lua_reaction(fm: &Fmcli, f: &Fighter, q: &dummy::DamageReq, log: &dyn Fn(String)) -> Option<dummy::Reaction> {
    static C: std::sync::OnceLock<std::sync::Mutex<HashMap<String, Option<dummy::Reaction>>>> = std::sync::OnceLock::new();
    let key = format!("{}|{q:?}", f.pl);
    if let Some(r) = C.get_or_init(Default::default).lock().unwrap().get(&key) {
        return r.clone();
    }
    let out = match run_damage(fm, f, q, log) {
        Ok(r) => {
            for e in &r.errors {
                log(format!("reaction {}: {e}", q.process));
            }
            let mut last = String::new();
            let anims = r.frames.iter().map(|fr| {
                if let Some(i) = fr.anim {
                    last = r.montages[i].key.clone();
                }
                (last.clone(), fr.mt)
            }).collect();
            Some(dummy::Reaction {
                act: if q.process.ends_with("Guard") { q.process.clone() } else { format!("Damage{}", q.process) },
                frames: r.frames.len() as u32,
                cut: false,
                // [back, sideways (the run's +X: the attacker's right as seen from it), up]
                curve: r.frames.iter().map(|fr| [-fr.pos.dot(sim::FWD), fr.pos.x, fr.pos.z]).collect(),
                source: format!("game Lua BeginDamage_{} ({})", q.process, r.end),
                anims,
                free: r.free_after.or(r.end_frame),
                inv: r.frames.iter().map(|fr| fr.inv).collect(),
                turn: r.frames.iter().any(|fr| fr.events.iter().any(|e| e == sim::TURN_EVENT)),
            })
        }
        Err(e) => {
            log(format!("reaction {}: {e:#}", q.process));
            None
        }
    };
    C.get_or_init(Default::default).lock().unwrap().insert(key, out.clone());
    out
}

/// a notify's current timing as its asset stores it (clip seconds for clip notifies; untrimmed montage seconds)
fn cur_raw(m: &Move, n: &data::Notify) -> (f32, f32) {
    let (t, dur) = n.pre;
    match n.seg.and_then(|s| m.montage.untrimmed_segments().get(s)) {
        Some(s) => (s.clip_time(t), dur * s.rate.abs()),
        None => (t, dur),
    }
}

/// the project entry for notify `i` of a move: at montage time `to` (t, dur), or its current timing
/// move notify `i` of `mv` (any loaded step, not only the open one) to `t` with length `dur`, seconds: an added
/// notify in place, a game one as a timing edit. false: nothing to move
fn retime_in(p: &mut Project, mv: &Move, i: usize, t: f32, dur: f32) -> bool {
    if let Some(k) = mv.notifies.get(i).and_then(|n| n.added) {
        let (len, off) = (mv.montage.length, mv.montage.trim_from());
        if let Some(a) = p.notifies.get_mut(k) {
            let t = t.clamp(0.0, len);
            if a.dur > 0.0 {
                a.dur = dur.clamp(1.0 / 240.0, (len - t).max(1.0 / 240.0));
            }
            a.t = t + off;
        }
        return true;
    }
    let Some(e) = timing_for(mv, i, Some((t, dur))) else { return false };
    p.set_timing(e);
    true
}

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
            moved.pre = (t + m.montage.trim_from(), dur);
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
        removed: n.removed && !n.cut,
    })
}

/// where a notify lives: (montage path, clip path or "" for a montage notify)
fn notify_home(m: &Move, n: &data::Notify) -> (String, String) {
    notify_home_in(&m.montage, n)
}

fn notify_home_in(mo: &Montage, n: &data::Notify) -> (String, String) {
    let clip = if n.clip.is_empty() { String::new() } else { n.seg.and_then(|s| mo.segments.get(s)).map(|s| s.clip_path.clone()).unwrap_or_default() };
    (mo.path.clone(), clip)
}

/// what effect_draws plays: a montage's notifies and clips (the open move's, or a training-stage run's), `key`
/// naming it for the effect runs' caches
pub(crate) struct FxSrc<'a> {
    pub key: String,
    pub montage: &'a Montage,
    pub notifies: &'a [Notify],
    pub clips: &'a [Clip],
}

impl<'a> FxSrc<'a> {
    fn of_move(m: &'a Move) -> Self {
        FxSrc { key: format!("{}|{}", m.attack, m.anim), montage: &m.montage, notifies: &m.notifies, clips: &m.clips }
    }
}

/// the fighter's global bone transforms at montage time t of a move
fn pose_at(f: &Fighter, m: &Move, t: f32) -> Vec<Mat4> {
    pose_clips(f, &m.clips, t)
}

fn pose_clips(f: &Fighter, clips: &[Clip], t: f32) -> Vec<Mat4> {
    let m = Clipped { clips };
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

/// the notify catalog (data::notify_catalog), read once per run; read again (at most every 2 s) while it's empty, as it
/// is before any fighter's montages are cached
pub fn catalog(cache: &std::path::Path) -> &'static [data::Donor] {
    static C: std::sync::OnceLock<Vec<data::Donor>> = std::sync::OnceLock::new();
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    if let Some(c) = C.get() {
        return c;
    }
    let mut last = LAST.lock().unwrap();
    if last.is_some_and(|t| t.elapsed().as_secs_f32() < 2.0) {
        return &[];
    }
    *last = Some(std::time::Instant::now());
    let v = data::notify_catalog(cache);
    if v.is_empty() {
        return &[];
    }
    C.get_or_init(|| v)
}

/// a new notify for move `m`, copied from `from`: an id of this move (#N, <clip>:N, +N), a class name (a cached
/// fighter's, this fighter's first) or <asset>:N. Times are the source's; the caller sets them.
/// the id `donor_for` knows the game's notify `n` by (`#N` on the montage, `<clip>:N` on a clip)
fn game_id(n: &data::Notify) -> String {
    if n.clip.is_empty() { format!("#{}", n.idx.unwrap_or(0)) } else { format!("{}:{}", n.clip, n.idx.unwrap_or(0)) }
}

pub fn donor_for(m: &Move, cache: &std::path::Path, pl: &str, from: &str) -> anyhow::Result<project::NewNotify> {
    use anyhow::Context;
    let mk = |donor: String, idx: usize, name: &str, t: f32, dur: f32, props: &serde_json::Value| project::NewNotify {
        montage: m.montage.path.clone(),
        donor,
        donor_idx: idx,
        name: name.to_string(),
        t,
        dur,
        props: props.clone(),
        params: Vec::new(),
    };
    let own = |n: &data::Notify| -> String {
        if let Some(k) = n.added {
            format!("+{}", k + 1)
        } else if n.clip.is_empty() {
            format!("#{}", n.idx.unwrap_or(0))
        } else {
            format!("{}:{}", n.clip, n.idx.unwrap_or(0))
        }
    };
    if let Some(n) = m.notifies.iter().find(|n| own(n) == from || (n.added.is_none() && n.clip.is_empty() && format!("{}", n.idx.unwrap_or(usize::MAX)) == from)) {
        if n.added.is_some() {
            anyhow::bail!("{from} is itself an added notify: copy the notify it came from");
        }
        let donor = match n.seg.and_then(|s| m.montage.segments.get(s)) {
            Some(s) => s.clip_path.clone(),
            None => m.montage.path.clone(),
        };
        return Ok(mk(donor, n.idx.context("no index")?, &n.name, n.t, n.dur, &n.props));
    }
    let cat = catalog(cache);
    if let Some((asset, idx)) = from.rsplit_once(':').filter(|(a, _)| a.starts_with("/Game/")) {
        let idx: usize = idx.parse().context("<asset>:N")?;
        let d = cat.iter().find(|d| d.asset == asset && d.idx == idx).with_context(|| format!("{from} not in the cache (or the same as another cached notify: use that one)"))?;
        return Ok(mk(d.asset.clone(), d.idx, &d.name, 0.0, d.dur, &d.props));
    }
    let want = from.to_lowercase();
    // this fighter's first, then the plainest (fewest properties: one CancelParam entry, say)
    let mut hits: Vec<&data::Donor> = cat.iter().filter(|d| d.name.to_lowercase() == want && !own_montage(&d.asset)).collect();
    // an effect notify: one that plays an effect (one with an empty slot offers nothing to pick)
    hits.sort_by_key(|d| (data::effect_of(&d.props).is_none(), !d.asset.contains(&format!("/{pl}/")), d.props.to_string().len()));
    if let Some(d) = hits.first() {
        return Ok(mk(d.asset.clone(), d.idx, &d.name, 0.0, d.dur, &d.props));
    }
    // not in the cache's catalog: a montage notify of that class in this move
    let n = m
        .notifies
        .iter()
        .filter(|n| n.added.is_none() && n.clip.is_empty() && n.name.to_lowercase() == want)
        .min_by_key(|n| n.props.to_string().len())
        .with_context(|| format!("no notify {from} in this move or the cache (--notify-classes lists them)"))?;
    Ok(mk(m.montage.path.clone(), n.idx.context("no index")?, &n.name, 0.0, n.dur, &n.props))
}

/// a notify's parameters as (path, value) leaves: `CancelParam[0].Command`, `LocationOffset.X`, `NiagaraTemplate`
pub fn param_leaves(v: &serde_json::Value) -> Vec<(String, String)> {
    fn walk(v: &serde_json::Value, at: &mut Vec<project::Seg>, out: &mut Vec<(String, String)>) {
        match v {
            serde_json::Value::Object(o) if o.contains_key("ObjectPath") => {
                let p = o["ObjectPath"].as_str().unwrap_or("");
                out.push((project::path_text(at), p.rsplit_once('.').map(|x| x.0).unwrap_or(p).to_string()));
            }
            serde_json::Value::Object(o) => {
                for (k, x) in o {
                    at.push(project::Seg::Key(k.clone()));
                    walk(x, at, out);
                    at.pop();
                }
            }
            serde_json::Value::Array(a) => {
                for (i, x) in a.iter().enumerate() {
                    at.push(project::Seg::Idx(i));
                    walk(x, at, out);
                    at.pop();
                }
            }
            serde_json::Value::Null => {}
            x => out.push((project::path_text(at), project::scalar_text(x).unwrap_or_default())),
        }
    }
    let mut out = Vec::new();
    walk(v, &mut Vec::new(), &mut out);
    out
}

/// a cached notify of the same name and kind as `n` that sets property `key`, for when `n`'s donor leaves it at the
/// class default (UE only saves properties that differ from it): the plainest one, this donor's fighter first
pub fn borrow_donor<'a>(cat: &'a [data::Donor], n: &project::NewNotify, key: &str) -> Option<&'a data::Donor> {
    let pl = n.donor.split('/').find(|s| s.starts_with("Pl")).unwrap_or("");
    let mut hits: Vec<&data::Donor> = cat.iter().filter(|d| d.name == n.name && (d.dur > 0.0) == (n.dur > 0.0) && d.props.get(key).is_some()).collect();
    hits.sort_by_key(|d| (pl.is_empty() || !d.asset.contains(&format!("/{pl}/")), d.props.to_string().len()));
    hits.first().copied()
}

/// a field of UE's AnimNotify_PlayParticleEffect / AnimNotify_PlayNiagaraEffect (the effect notifies derive from
/// them) that no cached notify of the class saves, with its class default (fmcli json form)
pub fn effect_field(n: &project::NewNotify, key: &str) -> Option<serde_json::Value> {
    use serde_json::json;
    let cascade = n.props.get("PSTemplate").is_some();
    // UE's AnimNotify_PlayNiagaraEffect saves `Template`; the game's own AN_PlayEffect_Niagara saves `NiagaraTemplate`
    // and only the placement fields below (no Attached / Scale: nothing proves the class has them)
    let stock = n.props.get("Template").is_some();
    let custom = n.props.get("NiagaraTemplate").is_some();
    if !cascade && !stock && !custom {
        return None;
    }
    Some(match key {
        "LocationOffset" => json!({"X": 0.0, "Y": 0.0, "Z": 0.0}),
        "RotationOffset" => json!({"Pitch": 0.0, "Yaw": 0.0, "Roll": 0.0}),
        "Attached" if !custom => json!(true),
        "SocketName" => json!("None"),
        "Scale" if stock => json!({"X": 1.0, "Y": 1.0, "Z": 1.0}),
        "bAbsoluteScale" if stock => json!(false),
        _ => return None,
    })
}

/// `n`'s donor properties plus, for each parameter whose property the donor doesn't save, that property from
/// another cached notify of its class (borrow_donor)
fn props_with_borrowed(n: &project::NewNotify, cache: &std::path::Path) -> serde_json::Value {
    let mut base = n.props.clone();
    for (k, _) in &n.params {
        if let Some(project::Seg::Key(top)) = project::parse_path(k).first() {
            if base.get(top).is_none() {
                let v = borrow_donor(catalog(cache), n, top).map(|d| d.props[top].clone()).or_else(|| effect_field(n, top));
                if let (Some(v), Some(o)) = (v, base.as_object_mut()) {
                    o.insert(top.clone(), v);
                }
            }
        }
    }
    base
}

/// `k` names a parameter the copied notify has (an index one past a list's end adds an entry), or one another
/// cached notify of its class sets (borrowed at export: the note says from where)
pub fn check_param(n: &project::NewNotify, k: &str, cache: &std::path::Path) -> anyhow::Result<Option<String>> {
    let mut note = None;
    let mut m = n.clone();
    m.props = props_with_borrowed(n, cache);
    if let Some(project::Seg::Key(top)) = project::parse_path(k).first() {
        if m.props.get(top).is_none() {
            if let Some(d) = borrow_donor(catalog(cache), n, top) {
                m.props.as_object_mut().map(|o| o.insert(top.clone(), d.props[top].clone()));
                note = Some(format!(
                    "{top}: the copied notify doesn't save it (it's at the class default), so export takes it from {}:{} reset to the default before {k} is set",
                    d.asset, d.idx
                ));
            } else if let Some(v) = effect_field(n, top) {
                m.props.as_object_mut().map(|o| o.insert(top.clone(), v));
                note = Some(format!(
                    "{top}: no cached {} saves it, so export writes it from UE's effect notify fields (class default, then {k})",
                    n.name
                ));
            }
        }
    }
    let shown = m.shown_props();
    let mut v = &shown;
    for s in project::parse_path(k) {
        let next = match (&s, v) {
            (project::Seg::Key(key), serde_json::Value::Object(o)) => o.get(key),
            (project::Seg::Idx(i), serde_json::Value::Array(a)) => a.get(*i).or(if *i == a.len() { a.last() } else { None }),
            _ => None,
        };
        v = match next {
            Some(x) => x,
            None => {
                let have: Vec<String> = param_leaves(&shown).into_iter().map(|x| x.0).collect();
                anyhow::bail!(
                    "{} has no parameter {k} (it has: {}; no cached {} sets it either)",
                    n.name,
                    if have.is_empty() { "none".into() } else { have.join(", ") },
                    n.name
                );
            }
        };
    }
    if v.is_object() && !v.get("ObjectPath").is_some() || v.is_array() {
        anyhow::bail!("{k} is a group: set its fields ({k}.X, {k}[0]...)");
    }
    Ok(note)
}

/// one line for an added notify: "AM_x + ANS_AttackCancelFlag 0.4000+0.2000 (copy of AM_y #3) k=v"
pub fn notify_line(n: &project::NewNotify) -> String {
    let pr: Vec<String> = n.params.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!(
        "{} + {} {:.4}+{:.4} (copy of {} #{}){}",
        import::slug(&n.montage),
        n.name,
        n.t,
        n.dur,
        import::slug(&n.donor),
        n.donor_idx,
        if pr.is_empty() { String::new() } else { format!(" {}", pr.join(" ")) }
    ) + &cancel_line(n)
}

/// the readable cancels of an added cancel window, for the Changes list: " — cancels into Dash (on hit or block)"
fn cancel_line(n: &project::NewNotify) -> String {
    let p = n.shown_props();
    if p.get("CancelParam").is_none_or(|c| !c.is_array()) {
        return String::new();
    }
    let t = roster::cancels_text(&p);
    if t.is_empty() { " — cancels into nothing".into() } else { format!(" — cancels into {t}") }
}

/// a sound notify is named after its sound: follow a new SoundName
pub fn sound_rename(n: &mut project::NewNotify) {
    let old = n.props.get("SoundName").and_then(|v| v.as_str()).unwrap_or("");
    if let Some((_, new)) = n.params.iter().rev().find(|(k, _)| k == "SoundName") {
        if !old.is_empty() && (n.name == old || n.params.iter().any(|(k, v)| k == "SoundName" && *v == n.name)) {
            n.name = new.clone();
        }
    }
}

/// the "+ Notify" menu's first entries: (class, what it does)
const ADD_FIRST: [(&str, &str); 8] = [
    ("ANS_AttackCancelFlag", "Cancel window"),
    ("ANS_AttackMelee", "Hit window"),
    ("AN_PlayEffect_Niagara", "Niagara effect (once)"),
    ("ANS_PlayEffect_Niagara", "Niagara effect (held)"),
    ("AN_PlayEffect", "Cascade effect (once)"),
    ("ANS_PlayEffect", "Cascade effect (held)"),
    ("AN_PlaySound", "Sound"),
    ("AN_PlaySoundBattle", "Sound (battle)"),
];

/// montages the open project makes (its "new" montage ops): no container export reads carries them (the project's
/// own installed pak is left out), so they are never a notify's template
static OWN_MONTAGES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// note the project's own montages (before picking a template notify)
pub fn note_project(p: &project::Project) {
    let v: Vec<String> = p.montage_ops().into_iter().filter_map(|o| if let zen::MontageOp::New { path, .. } = o { Some(path) } else { None }).collect();
    *OWN_MONTAGES.lock().unwrap() = v;
}

fn own_montage(asset: &str) -> bool {
    OWN_MONTAGES.lock().unwrap().iter().any(|p| p == asset)
}

/// the catalog's plainest notify of class `name`, this fighter's first
fn plainest<'a>(cat: &'a [data::Donor], name: &str, pl: &str) -> Option<&'a data::Donor> {
    // an effect notify: one that plays an effect (one with an empty slot is shortest, but offers nothing to pick)
    cat.iter()
        .filter(|d| d.name == name && !own_montage(&d.asset))
        .min_by_key(|d| (data::effect_of(&d.props).is_none(), !d.asset.contains(&format!("/{}/", pl.trim())), d.props.to_string().len()))
}

/// the values every cached notify of this class gives `key` (the last path key): choices for an enum or name field
fn param_choices(cat: &[data::Donor], class: &str, key: &str) -> Vec<String> {
    let mut v: Vec<String> = cat
        .iter()
        .filter(|d| d.name == class)
        .flat_map(|d| param_leaves(&d.props))
        .filter(|(k, _)| k.rsplit('.').next().map(|x| x.split('[').next().unwrap_or(x)) == Some(key))
        .map(|(_, v)| v)
        .collect();
    v.sort();
    v.dedup();
    v
}

/// an added notify's values, editable: Some(changed copy) on an edit, and the picker asked for (an effect or sound
/// parameter's "Pick..." button). Bones and sockets are a list of the skeleton's, numbers drag, flags tick
fn notify_params(ui: &mut egui::Ui, fm: &Fmcli, a: &project::NewNotify, cat: &[data::Donor], bones: &[String]) -> (Option<project::NewNotify>, Option<(notifyui::PickKind, String)>) {
    let mut out = None;
    let mut pick = None;
    let props = a.shown_props();
    let mut leaves = param_leaves(&props);
    // an effect notify with no effect yet (its slot empty or unsaved): a row to pick one
    if a.name.contains("Effect") && !leaves.iter().any(|(k, _)| notifyui::effect_key(&a.name, k).is_some()) {
        let empty = props.as_object().and_then(|o| o.iter().find(|(k, v)| v.is_null() && notifyui::effect_key(&a.name, k).is_some()).map(|(k, _)| k.clone()));
        let key = empty.unwrap_or_else(|| if a.name.contains("Niagara") { "Template".into() } else { "PSTemplate".into() });
        leaves.insert(0, (key, String::new()));
    }
    if leaves.is_empty() {
        ui.label(egui::RichText::new("no values to set").weak());
        return (None, None);
    }
    egui::Grid::new(("nparams", a.donor_idx, &a.donor)).num_columns(2).show(ui, |ui| {
        for (k, v) in &leaves {
            let changed = a.params.iter().any(|(pk, _)| pk == k);
            let c = if changed { Color32::YELLOW } else { ui.visuals().text_color() };
            ui.colored_label(c, k);
            let key = k.rsplit('.').next().unwrap_or(k);
            let key = key.split('[').next().unwrap_or(key);
            let choices = if v.contains("::") { param_choices(cat, &a.name, key) } else { Vec::new() };
            let mut nv: Option<String> = None;
            if let Some(kind) = notifyui::effect_key(&a.name, k) {
                ui.horizontal(|ui| {
                    if v.is_empty() {
                        ui.colored_label(Color32::from_rgb(240, 160, 80), "no effect yet");
                    } else {
                        ui.label(egui::RichText::new(v.rsplit('/').next().unwrap_or(v)).monospace()).on_hover_text(v);
                    }
                    if ui.small_button("Pick...").on_hover_text("choose an effect from the game's: this fighter's, Common, all, or the ones moves use").clicked() {
                        pick = Some((kind, k.clone()));
                    }
                });
            } else if key == "SoundName" {
                let mut t = v.clone();
                ui.horizontal(|ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut t).desired_width(200.0));
                    if r.lost_focus() && t != *v {
                        nv = Some(t.clone());
                    }
                    if ui.small_button("Pick...").on_hover_text("choose a sound from the game's").clicked() {
                        pick = Some((notifyui::PickKind::Sound, k.clone()));
                    }
                    if ui.small_button("▶").on_hover_text("play this cue (voices: MS_SOUND_LANG, default en)").clicked() {
                        sound::play(fm, ui.ctx(), &t);
                    }
                });
            } else if notifyui::bone_key(key) && !bones.is_empty() {
                egui::ComboBox::from_id_salt(("npb", k)).selected_text(v.as_str()).height(400.0).show_ui(ui, |ui| {
                    for b in bones {
                        if ui.selectable_label(b.eq_ignore_ascii_case(v), b.as_str()).clicked() {
                            nv = Some(b.clone());
                        }
                    }
                });
            } else if let (true, Ok(mut x)) = (choices.len() <= 1, v.parse::<f64>()) {
                if ui.add(egui::DragValue::new(&mut x).speed(if v.contains('.') { 0.5 } else { 1.0 })).changed() {
                    nv = Some(if v.contains('.') && x.fract() == 0.0 { format!("{x:.1}") } else { x.to_string() });
                }
            } else if v == "true" || v == "false" {
                let mut b = v == "true";
                if ui.checkbox(&mut b, "").changed() {
                    nv = Some(b.to_string());
                }
            } else if choices.len() > 1 {
                egui::ComboBox::from_id_salt(("np", k)).selected_text(v.rsplit("::").next().unwrap_or(v)).show_ui(ui, |ui| {
                    for ch in &choices {
                        if ui.selectable_label(ch == v, ch.rsplit("::").next().unwrap_or(ch)).clicked() {
                            nv = Some(ch.clone());
                        }
                    }
                    // a face montage the cached moves don't use (a clone's own AM_fa### clip): typed as the enum names it
                    if k.rsplit('.').next() == Some("FaceAnimType") {
                        let id = ui.id().with(("face_type", k));
                        let mut t: String = ui.memory_mut(|m| m.data.get_temp::<String>(id)).unwrap_or_default();
                        let r = ui.add(egui::TextEdit::singleline(&mut t).hint_text("or type: AM_fa600_FaceName").desired_width(200.0));
                        let done = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        ui.memory_mut(|m| m.data.insert_temp(id, t.clone()));
                        if done && !t.trim().is_empty() {
                            nv = Some(face_enum_value(&t));
                        }
                    }
                });
            } else {
                let mut t = v.clone();
                let r = ui.add(egui::TextEdit::singleline(&mut t).desired_width(260.0));
                if r.lost_focus() && t != *v {
                    nv = Some(t);
                }
            }
            if let Some(nv) = nv {
                let mut n = a.clone();
                n.params.retain(|(pk, _)| pk != k);
                n.params.push((k.clone(), nv));
                sound_rename(&mut n);
                out = Some(n);
            }
            ui.end_row();
        }
    });
    // a list of entries (CancelParam): one more, copied from the last
    if let Some((list, len)) = props.as_object().and_then(|o| o.iter().find_map(|(k, v)| v.as_array().map(|a| (k.clone(), a.len())))) {
        if len > 0 && ui.small_button(format!("+ {list} entry")).on_hover_text("copies the last entry; then change its values").clicked() {
            let mut n = a.clone();
            let last = format!("{list}[{}]", len - 1);
            if let Some((k, v)) = leaves.iter().find(|(k, _)| k.starts_with(&last)) {
                n.params.push((k.replacen(&last, &format!("{list}[{len}]"), 1), v.clone()));
                out = Some(n);
            }
        }
    }
    if !a.params.is_empty() && ui.small_button("values back to the copied notify's").clicked() {
        let mut n = a.clone();
        n.params.clear();
        if a.params.iter().any(|(k, _)| k == "SoundName") {
            if let Some(o) = a.props.get("SoundName").and_then(|v| v.as_str()) {
                n.name = o.to_string();
            }
        }
        out = Some(n);
    }
    (out, pick)
}

#[cfg(test)]
mod tests {
    use crate::zen::MontageOp as O;

    #[test]
    fn dx_rows_on_victim_montages_are_flagged() {
        let t = "/Game/Character/Common/AnimTable/DA_AnimTable_Pl02".to_string();
        let a = "/Game/Character/Player/Pl02/Animation/";
        let ops = vec![
            // a dx part split off a victim montage
            O::New { path: format!("{a}DXP_Pl02_dx004_PlusUltra22"), from: format!("{a}AM_dm200_DmgPlusUltra2Confirm"), clip: String::new(), len: None },
            O::Row { table: t.clone(), key: "dx004_PlusUltra22".into(), montage: format!("{a}DXP_Pl02_dx004_PlusUltra22") },
            // a dx row pointed straight at one
            O::Row { table: t.clone(), key: "dx005_X2".into(), montage: format!("{a}AM_dm061_DmgCapturedAir") },
            // fine: the vanilla victim key repointed, and a dx part of an attack
            O::Row { table: t.clone(), key: "dm200_DmgPlusUltra2Confirm".into(), montage: format!("{a}AM_dm200_DmgPlusUltra2Confirm_MyMoveset") },
            O::New { path: format!("{a}DXP_Pl02_dx006_Melee2"), from: format!("{a}AM_at000_Attack1_0"), clip: String::new(), len: None },
            O::Row { table: t, key: "dx006_Melee2".into(), montage: format!("{a}DXP_Pl02_dx006_Melee2") },
        ];
        let w = super::dx_victim_rows(&ops);
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(w[0].starts_with("dx004_PlusUltra22 plays a victim montage") && w[0].contains("AM_dm200"));
        assert!(w[1].starts_with("dx005_X2"));
        assert!(super::victim_split_why("dm200_DmgPlusUltra2Confirm").contains("repoints the vanilla dm200_DmgPlusUltra2Confirm row"));
    }

    #[test]
    fn unsplit_joins_the_halves() {
        let (t, src) = ("/Game/T/DA_AnimTable_PlX", "/Game/A/AM_at001");
        let new = |p: &str| O::New { path: p.into(), from: src.into(), clip: String::new(), len: None };
        let row = |k: &str, m: &str| O::Row { table: t.into(), key: k.into(), montage: m.into() };
        let trim = |m: &str, a: f64, b: f64| O::Trim { montage: m.into(), from: a, to: b };
        // a split after 0.4 of a 1 s montage, then the new part split again at 0.7
        let ops = vec![new("/Game/A/AM_at900_P"), row("at900", "/Game/A/AM_at900_P"), trim("/Game/A/AM_at900_P", 0.4, 0.7), trim(src, 0.0, 0.4), new("/Game/A/AM_at901_P"), row("at901", "/Game/A/AM_at901_P"), trim("/Game/A/AM_at901_P", 0.7, 1.0)];
        // from the original: its partner is at900 (meets at 0.4); the original part stays and gets 0..0.7
        let u = super::unsplit_of(&ops, src, 1.0).unwrap();
        assert_eq!((u.keep.as_str(), u.drop.as_str(), u.key.as_deref(), u.trim), (src, "/Game/A/AM_at900_P", Some("at900"), Some((0.0, 0.7))));
        // from the last part: it goes, at900 gets 0.4..1.0
        let u = super::unsplit_of(&ops, "/Game/A/AM_at901_P", 1.0).unwrap();
        assert_eq!((u.keep.as_str(), u.drop.as_str(), u.trim), ("/Game/A/AM_at900_P", "/Game/A/AM_at901_P", Some((0.4, 1.0))));
        let left = u.ops(&ops);
        assert!(!left.iter().any(|o| o.line().contains("AM_at901_P")));
        assert!(left.contains(&trim("/Game/A/AM_at900_P", 0.4, 1.0)) && left.contains(&new("/Game/A/AM_at900_P")));
        // both splits undone: no trim left, the original plays whole
        let u2 = super::unsplit_of(&left, src, 1.0).unwrap();
        assert_eq!(u2.trim, None);
        assert!(u2.ops(&left).is_empty());
        // a trim alone is no split
        assert!(super::unsplit_of(&[trim(src, 0.1, 0.9)], src, 1.0).is_none());
        // a re-trim left a gap (the original now ends at 0.3, its partner starts at 0.4): still pairs
        let gap = vec![new("/Game/A/AM_at900_P"), row("at900", "/Game/A/AM_at900_P"), trim("/Game/A/AM_at900_P", 0.4, 1.0), trim(src, 0.0, 0.3)];
        let u = super::unsplit_of(&gap, src, 1.0).unwrap();
        assert_eq!((u.drop.as_str(), u.trim), ("/Game/A/AM_at900_P", None));
        // the original lost its trim (it plays whole): Unsplit still finds its other half
        let lost = vec![new("/Game/A/AM_at900_P"), row("at900", "/Game/A/AM_at900_P"), trim("/Game/A/AM_at900_P", 0.4, 1.0)];
        let u = super::unsplit_of(&lost, src, 1.0).unwrap();
        assert_eq!((u.keep.as_str(), u.drop.as_str(), u.trim), (src, "/Game/A/AM_at900_P", None));
    }

    #[test]
    fn dx_lead_in_needs_the_vanilla_track() {
        let dir = std::env::temp_dir().join(format!("ms-dx-lead-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut p = crate::project::Project::open_or_new(&dir).unwrap();
        let base = "function A()\n  TrackingProcess(\"E::at001\", \"E::at000\", nil)\nend\nfunction B()\n  TrackingProcess(\"E::at011\", \"E::at010\")\nend\nfunction C()\n  TrackingProcess(\"E::at021\", nil)\nend\n";
        let ours = base.replace("E::at000", "E::dx000_A2").replace("E::at010", "E::dx001_B2").replace("E::at021\", nil", "E::at021\", \"E::dx002_C2\"");
        let g = |k: &str| format!("/Game/P/{k}");
        let table: std::collections::BTreeMap<String, String> = ["at000", "at010", "dx000_A2", "dx001_B2", "dx002_C2"].iter().map(|k| (k.to_string(), g(k))).collect();
        let nm: std::collections::BTreeMap<String, (String, String, Option<f64>)> = [("dx000_A2", "at000"), ("dx001_B2", "at000"), ("dx002_C2", "at000")].iter().map(|(d, s)| (g(d), (g(s), String::new(), None))).collect();
        let (out, notes) = super::dx_lead_check(&ours, base, &table, &nm, &p);
        // every dx lead-in is noted static-only; A copies its vanilla lead-in whole (clean); B copies another
        // montage; C had no lead-in in the game
        assert_eq!(notes.len(), 3);
        assert!(notes.iter().all(|n| n.contains("static read")));
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out[0].starts_with("B: dx lead-in dx001_B2 copies at000, not the vanilla lead-in at010"), "{}", out[0]);
        assert!(out[1].contains("replaces no lead-in"));
        // a trim cuts notifies; a removed AN_AnimEnd and an added notify change the track
        p.set_trim(&g("dx000_A2"), Some((0.0, 0.3))).unwrap();
        p.set_timing(crate::project::Timing { montage: g("dx000_A2"), clip: String::new(), idx: 2, name: "AN_AnimEnd".into(), old: (0.5, 0.0), new: (0.5, 0.0), removed: true });
        let (out, _) = super::dx_lead_check(&ours, base, &table, &nm, &p);
        let a: Vec<&String> = out.iter().filter(|o| o.starts_with("A:")).collect();
        assert_eq!(a.len(), 2, "{a:?}");
        assert!(a[0].contains("is trimmed") && a[1].contains("notifies removed (AN_AnimEnd)"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn split_trim_check_flags_lost_and_gapped_trims() {
        let dir = std::env::temp_dir().join(format!("ms-split-check-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = crate::project::Project::open_or_new(&dir).unwrap();
        let (t, src, cp) = ("/Game/T/DA_AnimTable_PlX", "/Game/A/AM_at001", "/Game/A/AM_at900_P");
        p.put_montage_op(O::New { path: cp.into(), from: src.into(), clip: String::new(), len: None }).unwrap();
        p.put_montage_op(O::Row { table: t.into(), key: "at900".into(), montage: cp.into() }).unwrap();
        p.set_trim(cp, Some((0.4, 1.0))).unwrap();
        p.set_trim(src, Some((0.0, 0.4))).unwrap();
        assert!(super::split_trim_issues(&p).is_empty());
        // re-trimmed with a gap
        p.set_trim(src, Some((0.0, 0.3))).unwrap();
        let i = super::split_trim_issues(&p);
        assert!(i.len() == 1 && i[0].contains("a gap"), "{i:?}");
        // the original's trim lost (the data loss): it plays whole, flagged
        let ops: Vec<_> = p.montage_ops().into_iter().filter(|o| !matches!(o, O::Trim { montage, .. } if montage == src)).collect();
        p.write_montage_ops(&ops).unwrap();
        let i = super::split_trim_issues(&p);
        assert!(i.len() == 1 && i[0].contains("has no trim") && i[0].contains("AM_at001"), "{i:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn end_marker_repair() {
        use crate::zen::MontageOp as O;
        let dir = std::env::temp_dir().join(format!("ms-end-marker-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut p = crate::project::Project::open_or_new(&dir).unwrap();
        let (src, cp) = ("/Game/A/AM_at001", "/Game/A/AM_at900_P");
        p.put_montage_op(O::New { path: cp.into(), from: src.into(), clip: String::new(), len: None }).unwrap();
        let t = |m: &str, name: &str, removed: bool| crate::project::Timing { montage: m.into(), clip: String::new(), idx: name.len(), name: name.into(), old: (0.9, 0.0), new: (0.9, 0.0), removed };
        p.set_timing(t(cp, "AN_AnimEnd", true));
        p.set_timing(t("/Game/A/AM_untouched", "AN_AnimEnd", true));
        p.set_timing(t(cp, "AN_ChangeSection", true));
        assert_eq!(super::end_marker_removals(&p).len(), 1, "only an AN_AnimEnd on a montage Studio writes");
        assert!(super::split_trim_issues(&p).iter().any(|i| i.contains("its AN_AnimEnd is removed")));
        assert_eq!(super::repair_end_markers(&mut p), 1);
        assert!(super::end_marker_removals(&p).is_empty() && p.timing.len() == 2, "the untimed removal goes, the others stay");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod view_tests {
    #[test]
    fn view_prefs_round_trip() {
        let v = super::ViewPrefs::parse("hitboxes 0\nfollow 1\n");
        let look = std::env::var_os("MS_NO_FINISH").is_none();
        assert_eq!(v, super::ViewPrefs { hitboxes: false, follow: true, changes: false, results: true, look });
        assert_eq!(super::ViewPrefs::parse(""), super::ViewPrefs { hitboxes: true, follow: false, changes: false, results: true, look });
        assert!(!super::ViewPrefs::parse("look 0\n").look);
        let all = super::ViewPrefs { hitboxes: false, follow: true, changes: true, results: false, look: false };
        let d = std::env::temp_dir().join(format!("ms-view-{}", std::process::id()));
        all.save(&d);
        assert_eq!(super::ViewPrefs::load(&d), all);
        let _ = std::fs::remove_dir_all(&d);
        assert!(super::ViewPrefs::parse("changes 1\n").changes);
        assert!(super::ViewPrefs::parse("").results);
        assert!(!super::ViewPrefs::parse("results 0\n").results);
    }
}

#[cfg(test)]
mod compare_tests {
    use super::{compare_rows, file_pl};
    use serde_json::json;

    #[test]
    fn rows_line_up_by_key() {
        let a = json!({"Group_Basic": {"DamageValue": 5, "DamageType": "AlwaysWeak"}, "[コメント]": "x", "L": [1, 2]});
        let b = json!({"Group_Basic": {"DamageValue": 8, "DamageType": "AlwaysWeak", "StunValue": 20}, "L": [1]});
        let r = compare_rows(&a, &b);
        let t = |p: &str| r.iter().find(|x| crate::project::path_text(&x.0) == p).map(|x| (x.1.clone(), x.2.clone()));
        assert_eq!(t("Group_Basic.DamageValue"), Some((Some("5".into()), Some("8".into()))));
        assert_eq!(t("Group_Basic.DamageType"), Some((Some("AlwaysWeak".into()), Some("AlwaysWeak".into()))));
        assert_eq!(t("Group_Basic.StunValue"), Some((None, Some("20".into()))));
        assert_eq!(r.iter().filter(|x| crate::project::path_text(&x.0).starts_with('L')).count(), 2);
        assert!(r.iter().all(|x| !crate::project::path_text(&x.0).contains("コメント")));
        assert_eq!(file_pl("Character/Player/Pl02/Attack/Melee/DamageParam.json"), Some("Pl02"));
        assert_eq!(file_pl("Character/Common/DamageParam.json"), None);
    }
}

/// the Changes panel's "Point an anim key at a montage" fields
#[derive(Default)]
struct AnimRowUi {
    table: String,
    key: String,
    montage: String,
    filter: String,
    known_for: String,
    known: Option<animrow::Known>,
}

/// a detached effect (Attached off) with a rotation set: a Deluxe clone's effect drifted in the game because the
/// rotation did not take effect on it (reported from play, not read from the exe), so the fix there was the effect root
/// socket with Attached on. The viewport draws the rotation either way.
pub fn detached_rotation_warning(props: &serde_json::Value) -> Option<&'static str> {
    if props.get("Attached").and_then(|v| v.as_bool()) != Some(false) {
        return None;
    }
    let r = props.get("RotationOffset")?;
    let any = ["Pitch", "Yaw", "Roll"].iter().any(|k| r.get(*k).and_then(|v| v.as_f64()).is_some_and(|x| x.abs() > 1e-6));
    any.then_some("⚠ not following the socket, with a rotation: reported not to take effect in the game (an effect drifted); the fix there was the effect root socket with \"follows it\" on")
}

#[cfg(test)]
mod attach_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn warns_only_for_a_rotated_detached_effect() {
        let rot = json!({"Pitch": 0.0, "Yaw": 30.0, "Roll": 0.0});
        assert!(detached_rotation_warning(&json!({"Attached": false, "RotationOffset": rot})).is_some());
        assert!(detached_rotation_warning(&json!({"Attached": true, "RotationOffset": rot})).is_none());
        assert!(detached_rotation_warning(&json!({"RotationOffset": rot})).is_none());
        assert!(detached_rotation_warning(&json!({"Attached": false, "RotationOffset": {"Pitch": 0.0, "Yaw": "+0", "Roll": 0.0}})).is_none());
        assert!(detached_rotation_warning(&json!({"Attached": false})).is_none());
    }
}

/// a face montage name as the notify's enum value: `AM_fa600_Name` or `EFaceAnimType::AM_fa600_Name` -> the latter
pub fn face_enum_value(t: &str) -> String {
    let t = t.trim();
    if t.contains("::") { t.to_string() } else { format!("EFaceAnimType::{t}") }
}

#[cfg(test)]
mod face_tests {
    use super::face_enum_value;

    #[test]
    fn typed_face_names_become_enum_values() {
        assert_eq!(face_enum_value(" AM_fa600_Test "), "EFaceAnimType::AM_fa600_Test");
        assert_eq!(face_enum_value("EFaceAnimType::AM_fa004_FaceDmgStrong"), "EFaceAnimType::AM_fa004_FaceDmgStrong");
    }
}

/// the face montage a face-change notify plays at montage time `t`: (montage name, the notify's start), the latest one
/// that has started and not ended (an instant one holds until the next)
pub fn face_at(notifies: &[Notify], t: f32) -> Option<(String, f32)> {
    let mut best: Option<(String, f32)> = None;
    for n in notifies.iter().filter(|n| !n.removed && n.name.contains("ChangeFace") && n.t <= t && (n.dur <= 0.0 || t < n.t + n.dur)) {
        let name = n.props.get("FaceAnimType").and_then(|v| v.as_str()).map(|s| s.rsplit("::").next().unwrap_or(s)).filter(|s| s.starts_with("AM_") && !s.ends_with("_MAX"));
        if let Some(name) = name {
            if best.as_ref().is_none_or(|b| n.t >= b.1) {
                best = Some((name.to_string(), n.t));
            }
        }
    }
    best
}

/// which bones a face clip drives: below `head`, with a track of their own or under one that has
pub fn face_flags(parents: &[i32], head: usize, tracked: &[bool]) -> Vec<bool> {
    let n = parents.len();
    let mut under = vec![false; n];
    let mut flag = vec![false; n];
    for i in 0..n {
        if let Some(p) = usize::try_from(parents[i]).ok().filter(|&p| p < i) {
            under[i] = p == head || under[p];
            flag[i] = under[i] && (tracked[i] || flag[p]);
        }
    }
    flag
}

/// the face montage's pose at `tt` laid over the head's bones: each driven bone keeps its place relative to the head
fn face_overlay(f: &Fighter, pose: &mut [Mat4], clips: &[Clip], tt: f32) {
    let Some(&head) = f.skel.index.get("head") else { return };
    let mut tracked = vec![false; f.skel.names.len()];
    for c in clips {
        if let Some((_, map)) = &c.anim {
            for (i, m) in map.iter().enumerate() {
                tracked[i] |= m.is_some();
            }
        }
    }
    let fp = pose_clips(f, clips, tt);
    let inv = fp[head].inverse();
    let base = pose[head];
    for (i, on) in face_flags(&f.skel.parents, head, &tracked).into_iter().enumerate() {
        if on {
            pose[i] = base * (inv * fp[i]);
        }
    }
}

/// a face montage and its clips (the game's own; no mod read)
fn load_face(fm: &Fmcli, f: &Fighter, path: &str) -> anyhow::Result<Vec<Clip>> {
    let j = import::montage_json(fm, &f.pl, path)?;
    let montage = data::read_montage(&j)?;
    let mut clips = Vec::new();
    for seg in &montage.segments {
        let (_, anim) = import::clip_files(fm, &f.pl, &seg.clip_path, &f.containers)?;
        let a = ueformat::read_anim(&anim).ok().map(|a| {
            let m = f.skel.track_map(&a);
            (a, m)
        });
        clips.push(Clip { seg: seg.clone(), anim: a });
    }
    Ok(clips)
}

#[cfg(test)]
mod face_preview_tests {
    use super::*;
    use serde_json::json;

    fn nt(name: &str, t: f32, dur: f32, face: &str) -> Notify {
        Notify { t, dur, name: name.into(), props: json!({"FaceAnimType": face}), ..Default::default() }
    }

    #[test]
    fn the_face_in_force_at_a_time() {
        let n = vec![nt("ANS_ChangeFace", 0.5, 1.0, "EFaceAnimType::AM_fa004_FaceDmgStrong"), nt("ANS_ChangeFace", 1.0, 1.0, "EFaceAnimType::AM_fa600_Test"), nt("ANS_ChangeFace", 3.0, 1.0, "EFaceAnimType::EFaceAnimType_MAX")];
        assert_eq!(face_at(&n, 0.2), None);
        assert_eq!(face_at(&n, 0.7), Some(("AM_fa004_FaceDmgStrong".into(), 0.5)));
        // two windows overlap: the later start wins
        assert_eq!(face_at(&n, 1.2), Some(("AM_fa600_Test".into(), 1.0)));
        assert_eq!(face_at(&n, 3.5), None);
        assert_eq!(face_at(&n, 2.5), None);
    }

    #[test]
    fn face_bones_are_those_under_the_head_with_a_track() {
        // 0 root, 1 head, 2 jaw (tracked), 3 tooth (under jaw), 4 hair (under head, untracked), 5 hand (not under head, tracked)
        let parents = [-1, 0, 1, 2, 1, 0];
        let tracked = [false, true, true, false, false, true];
        assert_eq!(face_flags(&parents, 1, &tracked), vec![false, false, true, true, false, false]);
    }
}

#[cfg(test)]
mod fx_time_tests {
    use super::*;

    #[test]
    fn effects_age_in_game_time_under_anim_speed() {
        // at041 (Pl02 Unblockable) style: x1.5 from 0.6258 s; an effect started at 0.5663 s
        let m = Montage { length: 1.75, speeds: vec![(0.6258, 1.3654, Some(1.5))], ..Default::default() };
        let start = 0.5663;
        // 0.3 s of montage later: 0.0595 s at x1 + 0.2405 s at x1.5 = 0.0595 + 0.1603 s of game time = 13.2 frames
        assert_eq!(fx_frames(&m, start, start + 0.3), 13);
        // and back: 13.2 game frames after the start, the montage stands at start + 0.3
        let secs = (m.frame(start + 0.3) - m.frame(start)) / fx::FPS;
        assert!((fx_montage_time(&m, start, secs) - (start + 0.3)).abs() < 1e-4);
        // no speed windows: montage time is game time
        let plain = Montage { length: 1.0, ..Default::default() };
        assert_eq!(fx_frames(&plain, 0.1, 0.3), 12);
        assert!((fx_montage_time(&plain, 0.1, 0.2) - 0.3).abs() < 1e-4);
    }
}
