//! Timeline helpers for building moves: the simple lanes (always shown, each with what its "+" adds), the text drawn
//! on a notify's bar, and the effect / sound picker the lanes and the value editor open.

use crate::data;
use crate::import::Fmcli;
use egui::Color32;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// a simple-timeline lane: its label (as main::simple_lane names it) and what its "+" adds: (notify class, menu text)
pub struct Lane {
    pub label: &'static str,
    /// shown on every move; the others only where the move has one (or added through the "More" row)
    pub always: bool,
    pub adds: &'static [(&'static str, &'static str)],
}

/// the "Slow motion" and "Hit-stop" presets of the Speed change lane: the montage speed inside the window
pub const SLOW_SPEED: f32 = 0.1;
pub const STOP_SPEED: f32 = 0.01;

/// the simple timeline's lanes, in order (index = main::simple_lane's sort order)
pub const LANES: [Lane; 14] = [
    Lane { label: "Hit window", always: true, adds: &[("ANS_AttackMelee", "Hit window")] },
    Lane { label: "Cancel window", always: true, adds: &[("ANS_AttackCancelFlag", "Cancel window")] },
    Lane { label: "Combo link", always: true, adds: &[("AN_NextEasyComboDetail", "Combo link")] },
    Lane { label: "Speed change", always: true, adds: &[("ANS_AnimSpeed", "Speed change"), ("ANS_AnimSpeed#slow", "Slow motion (x0.1)"), ("ANS_AnimSpeed#stop", "Hit-stop (1 frame, near standstill)")] },
    Lane {
        label: "Effects",
        always: true,
        adds: &[
            ("AN_PlayEffect_Niagara", "Niagara effect (plays once)"),
            ("ANS_PlayEffect_Niagara", "Niagara effect (held for the window)"),
            ("AN_PlayEffect", "Cascade effect (plays once; P_ef_ / PS_)"),
            ("ANS_PlayEffect", "Cascade effect (held for the window; P_ef_ / PS_)"),
        ],
    },
    Lane { label: "Sounds", always: true, adds: &[("AN_PlaySoundBattle", "Voice / battle sound"), ("AN_PlaySound", "Sound effect")] },
    Lane { label: "Face", always: true, adds: &[("ANS_ChangeFace", "Face change")] },
    Lane { label: "Super armor", always: false, adds: &[("ANS_EnableSuperArmor", "Super armor window"), ("AN_EnableSuperArmor", "Super armor (from here)")] },
    Lane {
        label: "Movement",
        always: false,
        adds: &[
            ("AN_SetAttackMoveSpeedH", "Set forward speed"),
            ("AN_SetAttackMoveSpeedV", "Set vertical speed"),
            ("AN_DisabledHoming", "Stop homing"),
            ("AN_MinimumTrackingMove", "Minimum tracking move"),
            ("AN_StartFall", "Start falling"),
            ("AN_SetAirialState", "Now in the air"),
            ("AN_SetGroundState", "Now on the ground"),
            ("AN_TurnAnimEnd", "Turning ends"),
        ],
    },
    Lane { label: "Projectiles", always: false, adds: &[("AN_ReserveProjectileGenerate", "Fire a projectile")] },
    Lane { label: "Recovery", always: false, adds: &[("AN_ReturnToNormal", "Return to normal (free to act)")] },
    Lane { label: "Camera / slow-mo", always: false, adds: &[("ANS_ChangeGameSpeed", "Slow motion window"), ("AN_PlayActionCameraPreset", "Camera preset")] },
    Lane { label: "Look", always: false, adds: &[("ANS_VisibleMaterial", "Hide / show a material"), ("ANS_EmissiveMaskScaleC", "Emissive glow")] },
    Lane { label: "Other", always: false, adds: &[] },
];

/// a parameter of a notify of class `class` that names an effect system: the kind of system it takes (`Template` is
/// Niagara's on the Niagara notifies, Cascade's otherwise, as data::effect_of reads it)
pub fn effect_key(class: &str, key: &str) -> Option<PickKind> {
    match key.rsplit('.').next().unwrap_or(key) {
        "NiagaraTemplate" | "NiagaraSystem" => Some(PickKind::Niagara),
        "Template" if class.contains("Niagara") => Some(PickKind::Niagara),
        "PSTemplate" | "Template" => Some(PickKind::Cascade),
        _ => None,
    }
}

/// a notify parameter that names a bone or socket
pub fn bone_key(key: &str) -> bool {
    matches!(key.rsplit('.').next().unwrap_or(key), "SocketName" | "Bone" | "AttachBone" | "BoneName")
}

/// the short text drawn on a notify's bar: the effect, the sound, where a cancel goes, the face, the speed
pub fn bar_label(n: &data::Notify) -> String {
    let p = &n.props;
    let s = |k: &str| p.get(k).and_then(|v| v.as_str()).unwrap_or("");
    if let Some((_, path)) = data::effect_of(p) {
        let name = path.rsplit('/').next().unwrap_or(&path);
        return name.trim_start_matches("NS_ef_").trim_start_matches("P_ef_").trim_start_matches("NS_").trim_start_matches("P_").to_string();
    }
    if !s("SoundName").is_empty() {
        return s("SoundName").to_string();
    }
    if !s("FaceAnimType").is_empty() {
        return s("FaceAnimType").rsplit("::").next().unwrap_or("").trim_start_matches("AM_").to_string();
    }
    if let Some(v) = p.get("Speed").and_then(|v| v.as_f64()) {
        return format!("x{v}");
    }
    let into = crate::roster::cancel_targets(p);
    if !into.is_empty() {
        let mut v: Vec<String> = into.iter().map(|c| c.into.clone()).collect();
        v.dedup();
        return format!("-> {}", v.join(", "));
    }
    String::new()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PickKind {
    Niagara,
    Cascade,
    Sound,
    /// an animation clip for the open move to play instead (its timeline kept)
    Clip,
    /// another montage for the open move's anim key (its own timeline)
    Montage,
}

/// the picker window: choose the value of parameter `key` of the project's added notify `target` (Clip / Montage:
/// `key` is the open move's anim key)
pub struct Picker {
    pub kind: PickKind,
    pub target: usize,
    pub key: String,
    pub query: String,
    /// 0 this fighter, 1 Common, 2 everything
    pub scope: u8,
}

impl Picker {
    pub fn new(kind: PickKind, target: usize, key: String) -> Self {
        Picker { kind, target, key, query: String::new(), scope: 0 }
    }
}

/// the effect lists on disk, per layer, stamped with the mount (a pak change lists again): one `fmcli ls` of the game's
/// content filtered here (three globbed runs took 4 s; this is 2.4 s cold and a file read after)
pub fn effect_list(fm: &Fmcli) -> (Vec<String>, Vec<String>) {
    let file = fm.cache.join("fx").join(format!("_effects.{}.txt", fm.layer().unwrap_or_else(|| "vanilla".into())));
    let sig = fm.mount_sig();
    if let Some(l) = read_effect_list(&file, &sig) {
        return l;
    }
    let lines = fm.ls("HeroGame/Content/**").unwrap_or_default();
    let l = split_effects(&lines);
    if !(l.0.is_empty() && l.1.is_empty()) {
        write_effect_list(&file, &sig, &l);
    }
    l
}

/// Niagara (NS_*) and Cascade systems (P_* in the base game, PS_* in some fighters') of an `ls` listing, as /Game paths
pub fn split_effects(lines: &[String]) -> (Vec<String>, Vec<String>) {
    let (mut ns, mut cascade) = (Vec::new(), Vec::new());
    for l in lines {
        let Some(p) = l.trim().strip_suffix(".uasset") else { continue };
        let Some(rest) = p.split_once("/Content/").map(|x| x.1) else { continue };
        let name = rest.rsplit('/').next().unwrap_or(rest);
        let game = format!("/Game/{rest}");
        if name.starts_with("NS_") {
            ns.push(game);
        } else if name.starts_with("P_") || name.starts_with("PS_") {
            cascade.push(game);
        }
    }
    for v in [&mut ns, &mut cascade] {
        v.sort_by_key(|p| p.to_lowercase());
        v.dedup();
    }
    (ns, cascade)
}

fn write_effect_list(file: &std::path::Path, sig: &str, l: &(Vec<String>, Vec<String>)) {
    let mut t = format!("{sig}\n");
    for p in &l.0 {
        t.push_str(&format!("N {p}\n"));
    }
    for p in &l.1 {
        t.push_str(&format!("C {p}\n"));
    }
    let _ = std::fs::create_dir_all(file.parent().unwrap_or(std::path::Path::new(".")));
    let _ = std::fs::write(file, t);
}

fn read_effect_list(file: &std::path::Path, sig: &str) -> Option<(Vec<String>, Vec<String>)> {
    let t = std::fs::read_to_string(file).ok()?;
    let mut it = t.lines();
    if it.next()? != sig {
        return None;
    }
    let (mut ns, mut cascade) = (Vec::new(), Vec::new());
    for l in it {
        match l.split_once(' ') {
            Some(("N", p)) => ns.push(p.to_string()),
            Some(("C", p)) => cascade.push(p.to_string()),
            _ => {}
        }
    }
    Some((ns, cascade))
}

/// every effect system in the game files (and the Paks layer's mods): (Niagara, Cascade) object paths, listed once
/// per layer in the background (fmcli ls, about a second)
fn effect_assets(fm: &Fmcli, ctx: &egui::Context) -> Option<Arc<(Vec<String>, Vec<String>)>> {
    static LISTS: Mutex<Option<HashMap<String, Option<Arc<(Vec<String>, Vec<String>)>>>>> = Mutex::new(None);
    // per layer and mount: a list read before the mods changed would offer effects export can no longer read
    let layer = format!("{}|{}", fm.layer().unwrap_or_default(), fm.mount_sig());
    let mut g = LISTS.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    if let Some(v) = m.get(&layer) {
        return v.clone();
    }
    m.insert(layer.clone(), None);
    let fm = fm.clone();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let both = Arc::new(effect_list(&fm));
        if std::env::var_os("MS_AUTOSHOT").is_some() {
            eprintln!("effect list: {} Niagara, {} Cascade", both.0.len(), both.1.len());
        }
        LISTS.lock().unwrap().get_or_insert_with(HashMap::new).insert(layer, Some(both));
        ctx.request_repaint();
    });
    None
}

/// every fighter's animation clips and montages (/Game paths), listed once per layer in the background
fn anim_assets(fm: &Fmcli, ctx: &egui::Context) -> Option<Arc<(Vec<String>, Vec<String>)>> {
    static LISTS: Mutex<Option<HashMap<String, Option<Arc<(Vec<String>, Vec<String>)>>>>> = Mutex::new(None);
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
        let (mut clips, mut montages) = (Vec::new(), Vec::new());
        for l in fm.ls("HeroGame/Content/Character/Player/*/Animation/**").unwrap_or_default() {
            let Some(p) = l.strip_suffix(".uasset") else { continue };
            let Some(rest) = p.split_once("/Content/").map(|x| x.1) else { continue };
            let name = rest.rsplit('/').next().unwrap_or(rest);
            let path = format!("/Game/{rest}");
            if name.starts_with("AM_") {
                montages.push(path);
            } else if !name.starts_with("BS_") && !name.starts_with("ABP_") && !name.starts_with("SK_") && !name.starts_with("PA_") {
                clips.push(path);
            }
        }
        clips.sort();
        montages.sort();
        LISTS.lock().unwrap().get_or_insert_with(HashMap::new).insert(layer, Some(Arc::new((clips, montages))));
        ctx.request_repaint();
    });
    None
}

/// the picker has what it lists (the effect and anim lists are read in the background)
pub fn picker_ready(fm: &Fmcli, ctx: &egui::Context, p: &Picker) -> bool {
    match p.kind {
        PickKind::Sound => crate::sound::cues(fm, ctx).is_some(),
        PickKind::Clip | PickKind::Montage => anim_assets(fm, ctx).is_some(),
        _ => effect_assets(fm, ctx).is_some(),
    }
}

/// every cue in the game's Sound folder, plus any SoundName the cached fighters' notifies play that isn't one
fn sound_names(cat: &[data::Donor], cues: &crate::sound::Cues) -> Vec<String> {
    let mut v: Vec<String> = cat.iter().filter_map(|d| d.props.get("SoundName").and_then(|x| x.as_str()).map(String::from)).filter(|s| !s.is_empty()).collect();
    v.extend(cues.keys().cloned());
    v.sort_by_key(|s| s.to_lowercase());
    v.dedup();
    v
}

/// the effects of `kind` the cached notifies play: this fighter's first, then by how many notifies play them
fn used_effects(cat: &[data::Donor], kind: PickKind, pl: &str) -> Vec<String> {
    let want = if kind == PickKind::Niagara { "Niagara" } else { "Cascade" };
    let mut count: HashMap<String, (bool, usize)> = HashMap::new();
    let mine = format!("/{}/", pl.trim());
    for d in cat {
        if let Some((k, path)) = data::effect_of(&d.props) {
            if k == want {
                let e = count.entry(path).or_default();
                e.0 |= d.asset.contains(&mine);
                e.1 += 1;
            }
        }
    }
    let mut v: Vec<(String, (bool, usize))> = count.into_iter().collect();
    v.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then(b.1 .1.cmp(&a.1 .1)).then(a.0.cmp(&b.0)));
    v.into_iter().map(|x| x.0).collect()
}

/// the picker window, while one is open; Some((kind, target, key, value)) when something is picked
pub fn picker_window(ctx: &egui::Context, picker: &mut Option<Picker>, fm: &Fmcli, pl: &str, cat: &[data::Donor], current: &str) -> Option<(PickKind, usize, String, String)> {
    let p = picker.as_mut()?;
    let mut open = true;
    let mut out = None;
    let title = match p.kind {
        PickKind::Niagara => "Pick a Niagara effect",
        PickKind::Cascade => "Pick a Cascade effect",
        PickKind::Sound => "Pick a sound",
        PickKind::Clip => "Play another animation (keeps this move's timeline)",
        PickKind::Montage => "Use another montage (with its own timeline)",
    };
    egui::Window::new(title).open(&mut open).default_width(520.0).default_height(520.0).collapsible(false).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
        let sounds;
        let fx;
        let anims;
        let used;
        let effect_kind = matches!(p.kind, PickKind::Niagara | PickKind::Cascade);
        let all: &[String] = match p.kind {
            k @ (PickKind::Niagara | PickKind::Cascade) if p.scope == 3 => {
                used = used_effects(cat, k, pl);
                &used
            }
            PickKind::Sound => match crate::sound::cues(fm, ctx) {
                Some(c) => {
                    sounds = sound_names(cat, &c);
                    &sounds
                }
                None => {
                    ui.spinner();
                    ui.label("listing the game's sounds...");
                    return;
                }
            },
            k @ (PickKind::Clip | PickKind::Montage) => match anim_assets(fm, ctx) {
                Some(l) => {
                    anims = l;
                    if k == PickKind::Clip { &anims.0 } else { &anims.1 }
                }
                None => {
                    ui.spinner();
                    ui.label("listing the fighters' animations...");
                    return;
                }
            },
            k => match effect_assets(fm, ctx) {
                Some(l) => {
                    fx = l;
                    if k == PickKind::Niagara { &fx.0 } else { &fx.1 }
                }
                None => {
                    ui.spinner();
                    ui.label("listing the game's effects...");
                    return;
                }
            },
        };
        ui.horizontal(|ui| {
            ui.label("search");
            let r = ui.add(egui::TextEdit::singleline(&mut p.query).desired_width(240.0).hint_text("words, e.g. explosion hand"));
            if r.gained_focus() || p.query.is_empty() {
                r.request_focus();
            }
            ui.selectable_value(&mut p.scope, 0, pl).on_hover_text("this fighter's");
            ui.selectable_value(&mut p.scope, 1, "Common");
            ui.selectable_value(&mut p.scope, 2, "All");
            if effect_kind {
                ui.selectable_value(&mut p.scope, 3, "Used in moves").on_hover_text("effects the cached fighters' moves play, this fighter's first, then the most used");
            }
        });
        if !current.is_empty() {
            ui.label(egui::RichText::new(format!("now: {current}")).small().weak());
        }
        let words: Vec<String> = p.query.to_lowercase().split_whitespace().map(String::from).collect();
        let pl_l = pl.to_lowercase();
        let hits: Vec<&String> = all
            .iter()
            .filter(|s| {
                let l = s.to_lowercase();
                let scoped = match p.scope {
                    3 => true,
                    0 => l.contains(&format!("/{pl_l}/")) || (!matches!(p.kind, PickKind::Clip | PickKind::Montage) && l.contains(&pl_l)),
                    1 => l.contains("common") || (p.kind == PickKind::Sound && l.starts_with("se") && !l.starts_with("sepl")),
                    _ => true,
                };
                scoped && words.iter().all(|w| l.contains(w.as_str()))
            })
            .collect();
        ui.label(egui::RichText::new(format!("{} of {}", hits.len(), all.len())).small().weak());
        match p.kind {
            PickKind::Sound => {
                let st = crate::sound::status();
                ui.label(egui::RichText::new(if st.is_empty() { "▶ plays a cue (its sheet is read from the game once)".to_string() } else { st }).small().weak());
            }
            PickKind::Clip | PickKind::Montage if p.scope != 0 => {
                ui.colored_label(Color32::YELLOW, "another fighter's animation plays in the game only if its skeleton matches this fighter's (not checked)");
            }
            _ => {}
        }
        ui.separator();
        let row_h = ui.text_style_height(&egui::TextStyle::Body) + 4.0;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, hits.len(), |ui, range| {
            for s in &hits[range] {
                let short = s.rsplit('/').next().unwrap_or(s);
                let r = if p.kind == PickKind::Sound {
                    ui.horizontal(|ui| {
                        if ui.small_button("▶").on_hover_text("play").clicked() {
                            crate::sound::play(fm, ctx, s);
                        }
                        ui.selectable_label(s.as_str() == current, short)
                    })
                    .inner
                } else {
                    ui.selectable_label(s.as_str() == current, short)
                };
                let r = if short != s.as_str() { r.on_hover_text(s.as_str()) } else { r };
                if r.clicked() {
                    out = Some((p.kind, p.target, p.key.clone(), s.to_string()));
                }
            }
        });
    });
    if !open || out.is_some() {
        *picker = None;
    }
    out
}

/// the lane colour for a notify bar
pub fn bar_colour(n: &data::Notify) -> Color32 {
    match n.name.as_str() {
        s if s.starts_with("ANS_AttackMelee") => Color32::from_rgb(220, 70, 60),
        s if s.contains("Cancel") => Color32::from_rgb(70, 140, 220),
        s if s.contains("Speed") => Color32::from_rgb(200, 170, 60),
        s if s.contains("Combo") => Color32::from_rgb(170, 110, 220),
        _ if data::effect_of(&n.props).is_some() => Color32::from_rgb(230, 130, 50),
        s if s.contains("Sound") || s.starts_with("Se") || s.starts_with("Vo") => Color32::from_rgb(80, 190, 190),
        _ if !n.clip.is_empty() => Color32::from_rgb(90, 180, 110),
        _ => Color32::from_gray(150),
    }
}

#[cfg(test)]
mod effect_list_tests {
    use super::*;

    #[test]
    fn listing_split_and_cache_follows_the_mount() {
        let lines: Vec<String> = [
            "mounted 3 archives",
            "HeroGame/Content/Effect/Pl99/Effect/NS_ef_b.uasset",
            "HeroGame/Content/Effect/Pl99/Effect/NS_ef_a.uasset",
            "HeroGame/Content/Effect/Common/P_ef_old.uasset",
            "HeroGame/Content/Character/Player/Pl98/Effect/PS_Pl98_x.uasset",
            "HeroGame/Content/Effect/Pl99/Effect/NS_ef_a.uasset",
            "HeroGame/Content/Effect/Pl99/Material/MI_ef_m.uasset",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let l = split_effects(&lines);
        assert_eq!(l.0, vec!["/Game/Effect/Pl99/Effect/NS_ef_a", "/Game/Effect/Pl99/Effect/NS_ef_b"]);
        assert_eq!(l.1, vec!["/Game/Character/Player/Pl98/Effect/PS_Pl98_x", "/Game/Effect/Common/P_ef_old"]);
        let f = std::env::temp_dir().join(format!("ms-effects-{}.txt", std::process::id()));
        write_effect_list(&f, "mount-A", &l);
        assert_eq!(read_effect_list(&f, "mount-A"), Some(l));
        // a pak was added, replaced or removed: the mount stamp differs and the list is read again
        assert_eq!(read_effect_list(&f, "mount-B"), None);
        let _ = std::fs::remove_file(&f);
    }
}
