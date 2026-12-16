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
    /// mod paks whose DB/Lua for this fighter are shown (lowest priority first); empty: vanilla
    mods: Vec<String>,
    /// with mods: every mod IoStore container (highest priority first), for montages and clips a mod replaces or adds
    containers: Arc<Vec<modpaks::Container>>,
    /// Lua script roots for the training-stage sim, highest priority first
    script_roots: Vec<PathBuf>,
    /// a Deluxe clone's base fighter (its scripts fill in the clone's missing ones)
    clone_base: Option<String>,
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
    Roster(Vec<(String, String)>),
    /// fighters some installed mod changes
    Modded(std::collections::BTreeSet<String>),
    /// a training-stage run finished: (attack index, run)
    /// plus the frame data of the same run against the other dummy stance (stand <-> guard)
    Sim(anyhow::Result<(usize, sim::Run, Option<sim::FrameData>)>),
    /// a GIF export finished: its file, or why not
    Gif(Result<PathBuf, String>),
    /// a frame of the Play tab's live run
    Live(Box<play::Snap>),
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
    show_hitboxes: bool,
    show_effects: bool,
    /// effect notifies' simulation runs, keyed by fighter, move, notify and its timing/props
    fx_runs: HashMap<String, fx::FxRun>,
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
    /// Full: raw anim ids, every DB value, engine notifies. Off: the plain-language view
    full: bool,
    /// MS_AUTOSHOT="Attack:anim index:seconds:out.png": open, pick, screenshot, quit (for tests); out.gif records the
    /// move as a GIF instead (from `seconds`)
    autoshot: Option<(String, usize, f32, String, u32)>,
    /// training stage (DESIGN.md 9d): the timeline plays the move's Lua run frame by frame
    sim_on: bool,
    sim: Option<(usize, sim::Run)>,
    /// position in sim.frames (fraction = between frames while playing)
    sim_f: f32,
    sim_opts: sim::Opts,
    sim_dirty: bool,
    sim_busy: bool,
    /// frame data of the open run with the dummy's other stance (on block when it stands, on hit when it guards)
    sim_alt: Option<sim::FrameData>,
    /// Play tab: the training stage played live from the pad / keyboard
    play_on: bool,
    play: Option<play::Session>,
    play_sync: f64,
    /// also draw a marker (socket + name) at each playing effect, beside its particles
    show_fx_markers: bool,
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
    (&["Group_Basic", "KnockBackDistance"], "Knockback distance", "how far the target is pushed (cm)"),
    (&["Group_Basic", "KnockBackTime"], "Knockback time", "how long the push lasts (s)"),
    (&["Group_Direction", "DamageDirectionAdjustPitch"], "Launch angle", "pitch added to the hit direction (degrees)"),
    (&["Group_Basic", "StunValue"], "Stun build-up", "fills the target's stun gauge"),
    (&["Group_Basic", "GuardBreakValue"], "Guard damage", "how much it wears down a guard"),
    (&["Group_Basic", "GuardMitigationRate"], "Chip on block", "share of the damage that still goes through a guard"),
    (&["Group_Basic", "PlusUltraValue"], "Plus Ultra gain", "Plus Ultra gauge the attacker gains"),
    (&["Group_HitSlow", "HitSlowSecAttack"], "Hitstop (attacker)", "freeze on hit, attacker side (s)"),
    (&["Group_HitSlow", "HitSlowSecDamage"], "Hitstop (target)", "freeze on hit, target side (s)"),
    (&["連続ヒット", "ヒット回数"], "Hits", "number of hits"),
    (&["連続ヒット", "ヒット間隔時間"], "Time between hits", "seconds between multi-hits"),
    (&["属性", "受け身不可能"], "Untechable", "the target can't tech the landing"),
];

/// the Quick view: hit/cancel windows in frames, hitbox size/bone/offset, the main damage values
#[allow(clippy::too_many_arguments)]
/// every DamageParam row of an attack except `skip`, collapsed, editable (rows Lua applies by name have no hitbox)
/// Add/remove buttons for the DB object at `file`/`path` (`v`: its current value): a list entry gets
/// Duplicate/Remove, a top-level row Clone as/Remove, any object "+ key" (keys the same place has elsewhere)
fn struct_bar(ui: &mut egui::Ui, cache: &std::path::Path, file: &str, path: &[Seg], v: &serde_json::Value, want: &mut Option<project::Add>) {
    ui.horizontal_wrapped(|ui| {
        match path.last() {
            Some(Seg::Idx(_)) => {
                if ui.small_button("Duplicate").on_hover_text("a copy of this entry at the end of its list").clicked() {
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
                        if ui.button(format!("{}  = {ex}", project::path_text(&rel))).on_hover_text("as other rows have it; edit the value after").clicked() {
                            *want = Some(project::Add::Key { file: file.into(), path: [path, &rel[..]].concat(), value: ex });
                            ui.close();
                        }
                    }
                });
            });
        }
    });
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
                struct_bar(ui, cache, file, &p, x, want);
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
                    struct_bar(ui, cache, &file, &path, st, want);
                    changed |= db_tree(ui, proj, terms, f, cache, &file, root, st, path.clone(), want);
                });
            }
        }
    }
    if a.customize.as_object().is_some_and(|o| !o.is_empty()) {
        ui.separator();
        ui.strong("CustomizeAttackParam");
        let cf = format!("{}/CustomizeAttackParam.json", a.db_rel);
        for (row, rv) in a.customize.as_object().into_iter().flatten() {
            let path = vec![Seg::Key(row.clone())];
            ui.label(terms.label(row));
            struct_bar(ui, cache, &cf, &path, rv, want);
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
            struct_bar(ui, cache, &dp_file, &[Seg::Key(row.clone())], rv, want);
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
) -> bool {
    let mut changed = false;
    let mo = &m.montage;
    let total = (mo.frame(mo.length) - 1.0).round();
    ui.separator();
    ui.strong("Timing");
    egui::Grid::new("q_timing").num_columns(4).show(ui, |ui| {
        for (i, n) in m.notifies.iter().enumerate() {
            if !n.clip.is_empty() || (n.idx.is_none() && n.added.is_none()) || n.v_dur <= 0.0 {
                continue;
            }
            let (lane, tip) = match notify_lane(n) {
                Some((0, _)) => ("Hit window", "frames the hitboxes are active"),
                Some((1, _)) => ("Cancel window", "frames you can cancel into the moves below"),
                _ => continue,
            };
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
                changed |= edit_field_l(ui, Some((l, tip)), proj, terms, &f.choices, &dp_file, &a.damage_param, path, 0.0);
            }
        });
    }
    ui.add_space(4.0);
    ui.label(egui::RichText::new("Everything else (every DB value, raw notifies): Full, at the top.").weak().size(11.0));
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

/// `base`: the project, whose `vanilla` setting decides whether installed mods are laid over the game's files
static DB_CACHE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// the fmcli cache, once a fighter has loaded (for the DB-wide enum choices)
fn db_cache() -> Option<PathBuf> {
    DB_CACHE.get().cloned()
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
    let table = match modded_table.or_else(|| import::find_files(&dir.join("table"), ".json").next()) {
        Some(p) => data::read_anim_table(&p)?,
        None => BTreeMap::new(),
    };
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
    // montages a mod adds or replaces: their own cancel windows
    let paths: Vec<&String> = table.values().collect();
    match modpaks::mod_montages(fm, &containers, &paths) {
        Ok(v) => {
            for (p, j) in v {
                if let Ok(x) = roster::read_first_json(&j) {
                    cancels.insert(import::slug(&p), roster::cancels_in(&x));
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
    Ok(Fighter { pl: pl.into(), attacks, table, model, textures, visible, skel, choices, moves, cancels, mods, containers: Arc::new(containers), script_roots, clone_base })
}

fn load_move(fm: &Fmcli, f: &Fighter, attack: usize, anim: usize, log: &dyn Fn(String)) -> anyhow::Result<Move> {
    let key = &f.attacks.get(attack).and_then(|a| a.anims.get(anim)).ok_or_else(|| anyhow::anyhow!("no anim {anim} in that move"))?.key;
    let mut m = load_montage(fm, f, key, log)?;
    m.attack = attack;
    m.anim = anim;
    Ok(m)
}

/// a montage by anim-table key, with its clips and their notifies (attack/anim left at 0)
fn load_montage(fm: &Fmcli, f: &Fighter, key: &str, log: &dyn Fn(String)) -> anyhow::Result<Move> {
    let path = f.table.get(key).ok_or_else(|| anyhow::anyhow!("{key}: {}", roster::missing_anim(key)))?;
    log(format!("montage {}", import::slug(path)));
    let mut montage = match modpaks::mod_json(fm, &f.containers, &f.pl, "am", path)? {
        Some(j) => {
            // a mod's montage, read on its own mount: imports outside its container (the clips) read as null, so
            // take them from the game-wide mount (the same montage when the mod adds it, else the vanilla one)
            let mut m = data::read_montage(&j)?;
            if m.segments.iter().any(|s| s.clip_path.is_empty()) {
                let v = data::read_montage(&import::montage_json(fm, &f.pl, path)?)?;
                for (s, vs) in m.segments.iter_mut().zip(&v.segments) {
                    if s.clip_path.is_empty() {
                        s.clip_path = vs.clip_path.clone();
                    }
                }
            }
            m
        }
        None => data::read_montage(&import::montage_json(fm, &f.pl, path)?)?,
    };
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
    Ok(Move { attack: 0, anim: 0, montage, notifies, clips, warnings })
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
            show_hitboxes: true,
            show_effects: true,
            gif: None,
            gif_fps: 30.0,
            gif_width: 480,
            gif_status: String::new(),
            gif_last: None,
            fx_runs: HashMap::new(),
            fx_edited: HashMap::new(),
            show_fx_markers: false,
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
            full: false,
            autoshot: std::env::var("MS_AUTOSHOT").ok().and_then(|v| {
                let p: Vec<&str> = v.splitn(4, ':').collect();
                // anim "db": the move's values-only view
                let ni = if p.get(1) == Some(&"db") { usize::MAX } else { p.get(1)?.parse().ok()? };
                Some((p.first()?.to_string(), ni, p.get(2)?.parse().ok()?, p.get(3)?.to_string(), 0))
            }),
            // MS_AUTOSHOT_SIM=<frame>: the autoshot shows that training-stage frame instead
            sim_on: std::env::var_os("MS_AUTOSHOT_SIM").is_some(),
            sim: None,
            sim_f: 0.0,
            // MS_AUTOSHOT_DUMMY="<cm>[,<wall cm>]": a standing dummy at that distance (and a stage wall)
            sim_opts: {
                let mut o = sim::Opts::default();
                if let Ok(v) = std::env::var("MS_AUTOSHOT_DUMMY") {
                    let n: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                    if let Some(d) = n.first() {
                        o.target_dist = *d;
                    }
                    o.dummy = Some(dummy::DummyOpts { stance: dummy::Stance::Stand, tech: false, wall: n.get(1).copied() });
                }
                o
            },
            sim_dirty: true,
            sim_busy: false,
            sim_alt: None,
            play_on: false,
            play: None,
            play_sync: 0.0,
        }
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

    fn save_project(&mut self) {
        if self.dirty {
            self.sim_dirty = true;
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
                Msg::Modded(m) => self.modded = m,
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
                        let name = fighter.as_ref().and_then(|f| f.attacks.get(snap.attack)).map(|a| a.name.clone()).unwrap_or_default();
                        let hp = fighter.as_ref().and_then(|f| dummy::hp(&f.pl));
                        self.sim = Some((snap.attack, sim::Run { attack: name, opts, frames: Vec::new(), montages: Vec::new(), calls: Vec::new(), log: Vec::new(), errors: Vec::new(), notes: Vec::new(), end: "live".into(), end_frame: None, hits: Vec::new(), hp }));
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
                Msg::Sim(r) => {
                    self.sim_busy = false;
                    if self.play_on {
                        continue;
                    }
                    match r {
                        Ok((ai, run, alt)) => {
                            self.status = format!("training stage: {} frames, end: {}", run.frames.len(), run.end);
                            self.sim_f = self.sim_f.min(run.frames.len().saturating_sub(1) as f32);
                            self.sim = Some((ai, run));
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

    /// retime notify `i` of the open move to montage time t + dur and record it in the project
    fn retime(&mut self, i: usize, t: f32, dur: f32) {
        let Some(mv) = self.mv.as_ref() else { return };
        if let Some(k) = mv.notifies.get(i).and_then(|n| n.added) {
            let (len, off) = (mv.montage.length, mv.montage.trim_from());
            if let Some(a) = self.project.notifies.get_mut(k) {
                let t = t.clamp(0.0, len);
                if a.dur > 0.0 {
                    a.dur = dur.clamp(1.0 / 240.0, (len - t).max(1.0 / 240.0));
                }
                a.t = t + off;
            }
            self.apply_timing();
            self.dirty = true;
            return;
        }
        let Some(e) = timing_for(mv, i, Some((t, dur))) else { return };
        self.project.set_timing(e);
        self.apply_timing();
        self.dirty = true;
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
        if let Some((a, b)) = new {
            if b - a < 1.0 / data::FPS {
                self.status = "trim: leave at least one frame (move the playhead)".into();
                return;
            }
        }
        // whole again: a trim back at the full montage is no trim
        let full = mv.montage.untrimmed_length();
        let new = new.filter(|(a, b)| *a > 1e-4 || *b < full - 1e-4);
        if let Err(e) = self.project.set_trim(&path, new) {
            self.status = format!("trim: {e:#}");
            return;
        }
        // keep the playhead on the same pose
        self.t = match start {
            Some(true) => 0.0,
            Some(false) => self.t,
            None => self.t + from,
        };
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

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Fighter");
            let ctx = ui.ctx().clone();
            if self.fighters.is_empty() {
                self.load_roster(&ctx, false);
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
            if ui.add_enabled(!self.busy, egui::Button::new("Re-import")).on_hover_text("export again from the game").clicked() {
                self.open(&ctx, true);
            }
            let mut mods = !self.project.vanilla;
            let r = ui.add_enabled(!self.busy, egui::Checkbox::new(&mut mods, "with mods")).on_hover_text(
                "On: edit what the game runs, with your installed mods (~mods, ~deluxe_mods) laid over the game's files; \
                 export then loads after those mods. Off: edit the vanilla game. Saved in the project.",
            );
            if r.changed() {
                self.project.vanilla = !mods;
                self.dirty = true;
                self.save_project();
                if self.fighter.is_some() {
                    self.open(&ctx, false);
                }
            }
            if let Some(f) = self.fighter.as_ref().filter(|f| !f.mods.is_empty()) {
                let short: Vec<String> = f.mods.iter().map(|m| m.trim_start_matches("zzz_").trim_end_matches(".pak").trim_end_matches("_P").to_string()).collect();
                ui.label(egui::RichText::new(format!("modded: {}", short.join(", "))).color(Color32::from_rgb(230, 190, 90)))
                    .on_hover_text(format!("This fighter's moves come from these mods (lowest priority first):\n{}", f.mods.join("\n")));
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
                let h = egui::CollapsingHeader::new(egui::RichText::new(&title).strong()).id_salt(("atk", &a.name)).default_open(open);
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
                            let keys: Vec<&str> = g.parts.iter().map(|(n, _)| a.anims[*n].key.as_str()).collect();
                            let note = if missing { format!("\n({})", roster::missing_anim(keys[0])) } else { String::new() };
                            let r = r.on_hover_text(format!("{}\nLua {}{note}", keys.join("\n"), a.anims[g.parts[0].0].func));
                            if r.clicked() {
                                clicked = Some((ai, g.parts[0].0));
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
                                        .on_hover_text(&a.anims[*n].key);
                                    if r.clicked() {
                                        clicked = Some((ai, *n));
                                    }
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
        let mut dup_set: Option<usize> = None;
        let mut param_set = false;
        egui::ScrollArea::vertical().show(ui, |ui| {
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
            if self.full {
                ui.label(egui::RichText::new(&a.anims[anim].key).small().weak());
                ui.label(format!("montage {}", import::slug(&m.montage.path)));
                ui.label(format!("t {:.3}s  frame {:.1}", t, m.montage.frame(t)));
            }
            for w in &m.warnings {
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
                            if let Some(np) = notify_params(ui, a, catalog(&self.fm.cache)) {
                                self.project.notifies[k] = np;
                                param_set = true;
                            }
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
                changed |= quick_values(ui, &mut self.project, &self.terms, &f, a, m, &key, &hb, &mut timing_set);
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
                    struct_bar(ui, &self.fm.cache, &ap_file, &base, &hv, &mut self.want_add);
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
                struct_bar(ui, &self.fm.cache, &dp_file, &[Seg::Key(row.clone())], rv, &mut self.want_add);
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
                changed |= step_params(ui, &mut self.project, &self.terms, &f, a, &self.fm.cache, &mut self.want_add);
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
        if param_set {
            self.apply_timing();
            self.dirty = true;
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
        if self.mv.is_none() {
            ui.label("Timeline");
            return;
        }
        ui.horizontal(|ui| {
            let (was_sim, was_play) = (self.sim_on, self.play_on);
            if ui.selectable_label(!self.sim_on, "Montage").on_hover_text("the open anim's notifies, in anim time").clicked() {
                (self.sim_on, self.play_on) = (false, false);
            }
            if ui.selectable_label(self.sim_on && !self.play_on, "Training stage")
                .on_hover_text("run the move's Lua the way the game does and play it frame by frame (60 fps)").clicked()
            {
                (self.sim_on, self.play_on) = (true, false);
            }
            if ui.selectable_label(self.play_on, "Play")
                .on_hover_text("play the fighter live against the dummy (pad or keyboard): the same Lua sim, in real time").clicked()
            {
                (self.sim_on, self.play_on) = (true, true);
            }
            if (was_sim, was_play) != (self.sim_on, self.play_on) {
                if !self.play_on {
                    self.play = None;
                }
                self.sim = None;
                self.sim_dirty = true;
            }
        });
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
            ui.checkbox(&mut self.show_fx_markers, "markers").on_hover_text("a cyan marker at each playing effect's socket + offset, with the effect's name");
            ui.checkbox(&mut self.tl_advanced, "Advanced")
                .on_hover_text("show every notify as its own row, including engine bookkeeping (sections, anim end, camera)");
            let mut pick: Option<data::Donor> = None;
            ui.menu_button("+ Notify", |ui| {
                ui.label(egui::RichText::new("adds at the playhead; drag it, then set its values on the right").small().weak());
                let cat = catalog(&self.fm.cache);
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
            let trim_label = if trimmed.is_some() { "Trim (on)" } else { "Trim" };
            ui.menu_button(trim_label, |ui| {
                ui.label(egui::RichText::new("cut the move's animation; notifies outside the cut don't play").small().weak());
                if ui.button("Start at playhead").clicked() {
                    trim = Some(Some(true));
                    ui.close();
                }
                if ui.button("End at playhead").clicked() {
                    trim = Some(Some(false));
                    ui.close();
                }
                if let Some((a, b)) = trimmed {
                    ui.separator();
                    ui.label(egui::RichText::new(format!("plays {a:.3}s to {b:.3}s of the montage")).small());
                    if ui.button("Play whole move").clicked() {
                        trim = Some(None);
                        ui.close();
                    }
                }
            });
            if let Some(t) = trim {
                self.trim_here(t);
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
            notify_lane(n).map(|(o, l)| format!("{o}{l}"))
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
        let sim_pose = match (&self.fighter, self.sim_on) {
            (Some(f), true) => self.sim_pose(f),
            _ => None,
        };
        let vp = self.viewport.get_or_insert_with(|| render::Viewport::new(&rs.device));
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
        if let Some(g) = &self.gif {
            self.t = g.t;
            self.playing = false;
        }
        // pose
        let mut pose = f.skel.bind_global.clone();
        let mut spheres = Vec::new();
        let mut fx_draws = Vec::new();
        if let Some((p, hb, open, pos)) = sim_pose {
            pose = p;
            if self.show_hitboxes {
                for h in hb {
                    if let Some(x) = f.skel.locate(&pose, &h.socket) {
                        let c = if open { Vec4::new(1.0, 0.15, 0.1, 0.55) } else { Vec4::new(1.0, 0.6, 0.2, 0.12) };
                        spheres.push(render::sphere_instance(x.transform_point3(h.offset), h.radius, c));
                    }
                }
            }
            // the (static) opponent spot the script measures distances to
            let sim_fr = self.sim.as_ref().filter(|_| self.sim_opts.dummy.is_some()).and_then(|(_, r)| {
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
                    for m in simview::dummy_pose(&f.skel, r, d) {
                        spheres.push(render::sphere_instance(m.w_axis.truncate(), 4.0, c));
                    }
                }
            } else {
                let tgt = sim::FWD * self.sim_opts.target_dist + Vec3::new(0.0, 0.0, 90.0);
                spheres.push(render::sphere_instance(tgt, 12.0, Vec4::new(0.3, 1.0, 0.4, 0.5)));
            }
            // projectiles: their hit sphere (orange while it can hit, faint while it lingers, red on a hit)
            if let Some((_, r)) = self.sim.as_ref() {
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
        } else if let Some(m) = &self.mv {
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
                // MS_AUTOSHOT_CAM="yaw,pitch,dist,target z" for close-ups
                if let Ok(c) = std::env::var("MS_AUTOSHOT_CAM") {
                    let v: Vec<f32> = c.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                    if v.len() == 4 {
                        self.cam = render::Camera { yaw: v[0], pitch: v[1], dist: v[2], target: glam::Vec3::new(0.0, 0.0, v[3]) };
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
        if self.mv.is_none() && ni != usize::MAX {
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
        // MS_AUTOSHOT_ADD="<class>|..": add those notifies at the playhead through the "+ Notify" menu's path, once
        if let Ok(v) = std::env::var("MS_AUTOSHOT_ADD") {
            static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if self.mv.is_some() && !DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
                for c in v.split('|') {
                    if let Some(d) = plainest(catalog(&self.fm.cache), c, &self.pl).cloned() {
                        let nn = project::NewNotify { montage: String::new(), donor: d.asset, donor_idx: d.idx, name: d.name, t: 0.0, dur: d.dur, props: d.props, params: Vec::new() };
                        self.add_notify_here(nn);
                    }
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
        // MS_AUTOSHOT_NOTIFY=<n>: also select the move's notify n (as the timeline lists them), e.g. to show its effect
        if let Some(v) = std::env::var("MS_AUTOSHOT_NOTIFY").ok() {
            // a number, or text in the notify's name or properties (e.g. the effect's name)
            // +N: the project's added notify N (one-based)
            let added = v.strip_prefix('+').and_then(|k| k.parse::<usize>().ok()).and_then(|k| k.checked_sub(1));
            self.selected = added.and_then(|k| self.mv.as_ref()?.notifies.iter().position(|n| n.added == Some(k))).or_else(|| v.parse().ok()).or_else(|| {
                self.mv.as_ref()?.notifies.iter().position(|n| n.name.contains(&v) || n.props.to_string().contains(&v))
            });
        }
        if self.effects.values().any(|e| matches!(e, FxEntry::Loading)) {
            return;
        }
        // MS_AUTOSHOT_PLAY=<script> (see play.rs), MS_AUTOSHOT_PLAY_END=<session frame>: the Play tab, shot then
        if std::env::var_os("MS_AUTOSHOT_PLAY").is_some() {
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
            let ctx = ui.ctx().clone();
            self.open(&ctx, false);
        }
        self.autoshot_step(ui);
        if self.playing && self.sim_on && !self.play_on {
            if let Some((_, r)) = &self.sim {
                let dt = ui.input(|i| i.stable_dt).min(0.1);
                self.sim_f += dt * 60.0 * self.rate;
                if self.sim_f >= r.frames.len() as f32 {
                    self.sim_f = 0.0;
                }
            }
            ui.ctx().request_repaint();
        } else if self.playing {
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

/// the particle/Niagara system an effect notify plays (notify names are often custom, e.g. `P_ef_Pl13_kick_002`)
fn effect_asset(props: &serde_json::Value) -> Option<String> {
    props.as_object().into_iter().flat_map(|o| o.values()).find_map(|v| {
        let s = v.get("ObjectName")?.as_str()?;
        s.contains("System'").then(|| s.split('\'').nth(1).unwrap_or(s).to_string())
    })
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
    } else {
        return None;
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
    let setup = sim::Setup {
        pl: f.pl.clone(),
        attack: a.name.clone(),
        roots: f.script_roots.clone(),
        clone_of: f.clone_base.clone().map(|b| (f.pl.clone(), b)),
        action_param: p.apply(&format!("{}/ActionAttackParam.json", a.db_rel), &a.action_param),
        attack_param: p.apply(&format!("{}/AttackParam.json", a.db_rel), &a.attack_param),
        table: f.table.clone(),
        opts,
        damage_param: p.apply(&format!("{}/DamageParam.json", a.db_rel), &a.damage_param),
        hitboxes: Some(&hitfn),
        projectiles: Some(&prjfn),
        live,
    };
    let mut loader = |key: &str| -> anyhow::Result<Arc<sim::Loaded>> {
        let mut m = load_montage(fm, f, key, log)?;
        apply_timing(p, &mut m);
        for w in &m.warnings {
            log(format!("{key}: {w}"));
        }
        Ok(Arc::new(sim::Loaded { key: key.to_string(), montage: m.montage, notifies: m.notifies, clips: m.clips }))
    };
    sim::run(&setup, &mut loader)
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
    let mut hits: Vec<&data::Donor> = cat.iter().filter(|d| d.name.to_lowercase() == want).collect();
    hits.sort_by_key(|d| (!d.asset.contains(&format!("/{pl}/")), d.props.to_string().len()));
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

/// `k` names a parameter the copied notify has (an index one past a list's end adds an entry)
pub fn check_param(n: &project::NewNotify, k: &str) -> anyhow::Result<()> {
    let mut v = &n.shown_props();
    for s in project::parse_path(k) {
        let next = match (&s, v) {
            (project::Seg::Key(key), serde_json::Value::Object(o)) => o.get(key),
            (project::Seg::Idx(i), serde_json::Value::Array(a)) => a.get(*i).or(if *i == a.len() { a.last() } else { None }),
            _ => None,
        };
        v = match next {
            Some(x) => x,
            None => {
                let have: Vec<String> = param_leaves(&n.shown_props()).into_iter().map(|x| x.0).collect();
                anyhow::bail!("{} has no parameter {k} (it has: {})", n.name, if have.is_empty() { "none".into() } else { have.join(", ") });
            }
        };
    }
    if v.is_object() && !v.get("ObjectPath").is_some() || v.is_array() {
        anyhow::bail!("{k} is a group: set its fields ({k}.X, {k}[0]...)");
    }
    Ok(())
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
    )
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
const ADD_FIRST: [(&str, &str); 6] = [
    ("ANS_AttackCancelFlag", "Cancel window"),
    ("ANS_AttackMelee", "Hit window"),
    ("AN_PlayEffect_Niagara", "Effect"),
    ("ANS_PlayEffect_Niagara", "Effect (held)"),
    ("AN_PlaySound", "Sound"),
    ("AN_PlaySoundBattle", "Sound (battle)"),
];

/// the catalog's plainest notify of class `name`, this fighter's first
fn plainest<'a>(cat: &'a [data::Donor], name: &str, pl: &str) -> Option<&'a data::Donor> {
    cat.iter().filter(|d| d.name == name).min_by_key(|d| (!d.asset.contains(&format!("/{}/", pl.trim())), d.props.to_string().len()))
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

/// an added notify's values, editable; Some(changed copy) on an edit
fn notify_params(ui: &mut egui::Ui, a: &project::NewNotify, cat: &[data::Donor]) -> Option<project::NewNotify> {
    let mut out = None;
    let props = a.shown_props();
    let leaves = param_leaves(&props);
    if leaves.is_empty() {
        ui.label(egui::RichText::new("no values to set").weak());
        return None;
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
            if choices.len() > 1 {
                egui::ComboBox::from_id_salt(("np", k)).selected_text(v.rsplit("::").next().unwrap_or(v)).show_ui(ui, |ui| {
                    for ch in &choices {
                        if ui.selectable_label(ch == v, ch.rsplit("::").next().unwrap_or(ch)).clicked() {
                            nv = Some(ch.clone());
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
    out
}
