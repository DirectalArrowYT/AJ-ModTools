//! The Quick panel's step table: every step of the open move on one grid (startup, active, free at, damage,
//! hitstun, cancels), edited in place. The other steps' montages load in the background; the open step is the
//! one in the viewport.

use crate::data;
use crate::project::{self, Project};
use crate::{is_cancel_window, notify_lane, roster, App, Fighter, Move, Msg, Seg};
use egui::Color32;
use std::sync::Arc;

/// one step's montage timing in frames (1-based, as the Quick panel's Timing shows them)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepTimes {
    /// the first frame a hit window is on
    pub startup: Option<u32>,
    /// frames any hit window is on (overlaps counted once)
    pub active: u32,
    /// how many hit windows
    pub windows: usize,
    /// AN_AnimEnd's frame: the player can act again
    pub free_at: Option<u32>,
    /// the part's last frame
    pub length: u32,
}

/// `hits`: (start, length) of each hit window, seconds; `anim_end`: AN_AnimEnd's time; `len`: the part's length;
/// `frame`: seconds -> 1-based frame (Montage::frame). A window covers frames f(t) .. f(t + dur), end excluded.
pub fn step_times(hits: &[(f32, f32)], anim_end: Option<f32>, len: f32, frame: impl Fn(f32) -> f32) -> StepTimes {
    let mut spans: Vec<(u32, u32)> = hits
        .iter()
        .map(|(t, d)| (frame(*t).round().max(1.0) as u32, frame(t + d).round().max(1.0) as u32))
        .map(|(a, b)| (a, b.max(a + 1)))
        .collect();
    spans.sort();
    let mut active = 0;
    let mut upto = 0;
    for (a, b) in &spans {
        let a = (*a).max(upto);
        if *b > a {
            active += b - a;
        }
        upto = upto.max(*b);
    }
    StepTimes {
        startup: spans.first().map(|s| s.0),
        active,
        windows: spans.len(),
        free_at: anim_end.map(|t| frame(t).round() as u32),
        length: (frame(len) - 1.0).round().max(0.0) as u32,
    }
}

/// the steps of one move, loaded for the table: (fighter, attack, anim count) they're for, and each step's move
#[derive(Default)]
pub struct StepCache {
    key: Option<(usize, usize, usize, usize)>,
    pub moves: Vec<Option<Result<Move, String>>>,
}

/// what a click or edit in the table asks for, done after the panel is drawn
pub enum StepAct {
    Open(usize),
    /// (step, notify index, start, length) seconds, on that step's montage
    Retime(Vec<(usize, usize, f32, f32)>),
}

fn hit_windows(m: &Move) -> Vec<usize> {
    (0..m.notifies.len())
        .filter(|&i| {
            let n = &m.notifies[i];
            !n.removed && n.clip.is_empty() && (n.idx.is_some() || n.added.is_some()) && matches!(notify_lane(n), Some((0, _)))
        })
        .collect()
}

fn anim_end(m: &Move) -> Option<usize> {
    m.notifies.iter().position(|n| n.name == "AN_AnimEnd" && !n.removed && (n.idx.is_some() || n.added.is_some()))
}

pub fn times_of(m: &Move) -> StepTimes {
    let hits: Vec<(f32, f32)> = hit_windows(m).iter().map(|&i| (m.notifies[i].t, m.notifies[i].dur)).collect();
    step_times(&hits, anim_end(m).map(|i| m.notifies[i].t), m.montage.length, |t| m.montage.frame(t))
}

impl App {
    /// load the open move's other steps when the move (or the fighter) changed; the table shows them as they come
    pub(crate) fn step_table_load(&mut self, ctx: &egui::Context) {
        let (Some(f), Some(m)) = (self.fighter.clone(), self.mv.as_ref()) else { return };
        let Some(a) = f.attacks.get(m.attack) else { return };
        let key = (Arc::as_ptr(&f) as usize, m.attack, a.anims.len(), self.project.montage_ops().len());
        if self.step_tab.key == Some(key) {
            return;
        }
        self.step_tab.key = Some(key);
        self.step_tab.moves = (0..a.anims.len()).map(|_| None).collect();
        let (fm, tx, ctx, attack) = (self.fm.clone(), self.tx.clone(), ctx.clone(), m.attack);
        std::thread::spawn(move || {
            for anim in 0..f.attacks[attack].anims.len() {
                let r = crate::load_move(&fm, &f, attack, anim, &|_| {}).map_err(|e| format!("{e:#}"));
                let _ = tx.send(Msg::StepMove(key, anim, Box::new(r)));
                ctx.request_repaint();
            }
        });
    }

    pub(crate) fn step_move_loaded(&mut self, key: (usize, usize, usize, usize), anim: usize, r: Result<Move, String>) {
        if self.step_tab.key != Some(key) {
            return;
        }
        if let Some(s) = self.step_tab.moves.get_mut(anim) {
            *s = Some(r);
        }
    }

    pub(crate) fn step_act(&mut self, ctx: &egui::Context, act: StepAct) {
        match act {
            StepAct::Open(anim) => {
                if let Some(m) = &self.mv {
                    let attack = m.attack;
                    self.pick(ctx, attack, anim);
                }
            }
            StepAct::Retime(v) => {
                let cur = self.mv.as_ref().map(|m| m.anim);
                for (anim, i, t, d) in v {
                    if Some(anim) == cur {
                        if let Some(m) = self.mv.as_ref() {
                            crate::retime_in(&mut self.project, m, i, t, d);
                        }
                    } else if let Some(Some(Ok(m))) = self.step_tab.moves.get(anim) {
                        crate::retime_in(&mut self.project, m, i, t, d);
                    }
                }
                self.apply_timing();
                self.dirty = true;
            }
        }
    }
}

/// a DB number in one grid cell (yellow when edited, the vanilla value and ↺ on hover / right-click)
fn db_num(ui: &mut egui::Ui, proj: &mut Project, file: &str, vanilla: &serde_json::Value, path: &[Seg], speed: f64, what: &str) -> bool {
    let Some(van) = project::get(vanilla, path).and_then(project::scalar_text) else {
        ui.label("-");
        return false;
    };
    let edited = proj.edit_for(file, path).map(|e| e.new.clone());
    let cur = edited.clone().unwrap_or_else(|| van.clone());
    let (Ok(mut x), Ok(_)) = (cur.parse::<f64>(), van.parse::<f64>()) else {
        ui.label(cur);
        return false;
    };
    let mut new = None;
    ui.horizontal(|ui| {
        if edited.is_some() {
            ui.visuals_mut().widgets.inactive.fg_stroke.color = Color32::from_rgb(255, 200, 60);
        }
        let r = ui.add(egui::DragValue::new(&mut x).speed(speed).min_decimals(0).max_decimals(3));
        if r.changed() {
            new = Some(crate::fmt_num(x));
        }
        let tip = format!("{what}\n{} {}{}", file.rsplit('/').next().unwrap_or(file), project::path_text(path), if edited.is_some() { format!("\nvanilla {van}") } else { String::new() });
        r.on_hover_text(tip);
        if edited.is_some() && ui.small_button("↺").on_hover_text(format!("back to vanilla ({van})")).clicked() {
            new = Some(van.clone());
        }
    });
    match new {
        Some(n) => {
            proj.set(file, path, &van, &n);
            true
        }
        None => false,
    }
}

/// the table. `cur`: the open step's move (the viewport's, with its edits); the others come from `cache`.
/// Returns whether a DB value changed, and a step to open or windows to move.
pub fn show(ui: &mut egui::Ui, proj: &mut Project, f: &Fighter, a: &data::Attack, cur: &Move, cache: &mut StepCache, act: &mut Option<StepAct>) -> bool {
    let mut changed = false;
    // the cached steps follow the project's timing edits
    for m in cache.moves.iter_mut().flatten().flatten() {
        crate::apply_timing(proj, m);
    }
    let dp_file = format!("{}/DamageParam.json", a.db_rel);
    egui::CollapsingHeader::new(format!("All steps ({})", a.anims.len())).id_salt("q_steps").default_open(true).show(ui, |ui| {
        ui.label(
            egui::RichText::new(
                "Frames from the montages (startup: the first hit frame; active: frames a hit window is on). \
                 Damage and hitstun are the first hitbox's damage row. Drag or type a cell; click a step to open it.",
            )
            .small()
            .weak(),
        );
        egui::ScrollArea::horizontal().auto_shrink([false, true]).id_salt("q_steps_sa").show(ui, |ui| {
            egui::Grid::new("q_steps_grid").striped(true).show(ui, |ui| {
                for (h, tip) in [
                    ("Step", "click a step to open it"),
                    ("Startup", "the first frame a montage hit window is on (none: the step's hits come from its Lua or it has none; the Frame data box runs the sim)"),
                    ("Active", "frames a hit window is on"),
                    ("Free at", "the frame the player can act again (AN_AnimEnd)"),
                    ("Damage", "the first hitbox's damage row: DamageValue"),
                    ("Hitstun +", "the first hitbox's damage row: AdditionalFrame, frames on top of the reaction"),
                    ("Cancels into", "what the step's cancel windows open; edit them with the step open"),
                ] {
                    ui.strong(h).on_hover_text(tip);
                }
                ui.end_row();
                for (anim, ma) in a.anims.iter().enumerate() {
                    let m: Option<&Move> = if anim == cur.anim {
                        Some(cur)
                    } else {
                        match cache.moves.get(anim) {
                            Some(Some(Ok(m))) => Some(m),
                            _ => None,
                        }
                    };
                    let name = roster::anim_title(&a.name, &f.moves, &a.anims, anim);
                    let short = name.rsplit(" — ").next().unwrap_or(&name).to_string();
                    let lab = egui::RichText::new(&short);
                    let lab = if anim == cur.anim { lab.strong().color(Color32::from_rgb(255, 220, 80)) } else { lab };
                    if ui.add(egui::Label::new(lab).sense(egui::Sense::click())).on_hover_text(format!("{name}\n{}\nclick: open this step", ma.key)).clicked() && anim != cur.anim {
                        *act = Some(StepAct::Open(anim));
                    }
                    match m {
                        Some(m) => {
                            let st = times_of(m);
                            let mo = &m.montage;
                            let total = st.length as f32;
                            let hits = hit_windows(m);
                            // startup: moves every hit window by the same frames (their lengths and gaps kept)
                            match st.startup {
                                Some(s) => {
                                    let mut v = s as f32;
                                    let r = ui.add(egui::DragValue::new(&mut v).range(1.0..=total.max(1.0)).speed(0.1).max_decimals(0));
                                    r.clone().on_hover_text(if hits.len() > 1 { "the first hit frame; moves all the step's hit windows together" } else { "the first hit frame; moves the hit window" });
                                    if r.changed() && v.round() as u32 != s {
                                        let dt = mo.time_of_frame(v.round()) - mo.time_of_frame(s as f32);
                                        *act = Some(StepAct::Retime(hits.iter().map(|&i| (anim, i, m.notifies[i].t + dt, m.notifies[i].dur)).collect()));
                                    }
                                }
                                None => {
                                    ui.label(egui::RichText::new("none").weak());
                                }
                            }
                            // active: the length of a single hit window; with several, read-only
                            if hits.len() == 1 {
                                let n = &m.notifies[hits[0]];
                                let mut v = st.active as f32;
                                let r = ui.add(egui::DragValue::new(&mut v).range(1.0..=total.max(1.0)).speed(0.1).max_decimals(0));
                                r.clone().on_hover_text("frames the hit window is on; moves its end");
                                if r.changed() && v.round() as u32 != st.active {
                                    let f0 = mo.frame(n.t).round();
                                    let t1 = mo.time_of_frame(f0 + v.round());
                                    *act = Some(StepAct::Retime(vec![(anim, hits[0], n.t, (t1 - n.t).max(1.0 / 240.0))]));
                                }
                            } else if hits.is_empty() {
                                ui.label("-");
                            } else {
                                ui.label(format!("{}", st.active)).on_hover_text(format!("{} hit windows: edit each in Timing with this step open", hits.len()));
                            }
                            match (st.free_at, anim_end(m)) {
                                (Some(fa), Some(i)) => {
                                    let mut v = fa as f32;
                                    let r = ui.add(egui::DragValue::new(&mut v).range(1.0..=total + 1.0).speed(0.1).max_decimals(0));
                                    r.clone().on_hover_text("the frame the player can act again (AN_AnimEnd)");
                                    if r.changed() && v.round() as u32 != fa {
                                        *act = Some(StepAct::Retime(vec![(anim, i, mo.time_of_frame(v.round()), 0.0)]));
                                    }
                                }
                                _ => {
                                    ui.label(format!("end f{}", st.length + 1)).on_hover_text("no AN_AnimEnd: free at the part's end");
                                }
                            }
                        }
                        None => {
                            let t = match cache.moves.get(anim) {
                                Some(Some(Err(_))) => egui::RichText::new("not loaded").color(Color32::from_rgb(220, 110, 90)),
                                _ => egui::RichText::new("loading..").weak(),
                            };
                            let tip = match cache.moves.get(anim) {
                                Some(Some(Err(e))) => e.clone(),
                                _ => String::new(),
                            };
                            ui.label(t).on_hover_text(tip);
                            ui.label("");
                            ui.label("");
                        }
                    }
                    // damage and hitstun: the step's first hitbox's damage row (DB, no montage needed)
                    let row = ma.step.and_then(|s| {
                        let (key, hb) = a.hitboxes(s, ma.key.to_lowercase().contains("air"));
                        let first = hb.first()?.damage_row.clone();
                        let ap = format!("{}/AttackParam.json", a.db_rel);
                        let path = vec![Seg::Key(key), Seg::Key("コリジョン".into()), Seg::Idx(0), Seg::Key("ダメージ設定".into())];
                        Some(proj.edit_for(&ap, &path).map(|e| e.new.clone()).unwrap_or(first))
                    });
                    match row.filter(|r| a.damage_param.get(r).is_some()) {
                        Some(r) => {
                            let p = |k: &str| vec![Seg::Key(r.clone()), Seg::Key("Group_Basic".into()), Seg::Key(k.into())];
                            let shared = a.anims.iter().filter(|o| o.step.is_some()).count() > 1;
                            let what = format!("damage row {r}{}", if shared { " (other steps or hitboxes may use the same row)" } else { "" });
                            changed |= db_num(ui, proj, &dp_file, &a.damage_param, &p("DamageValue"), 0.1, &format!("health taken per hit\n{what}"));
                            changed |= db_num(ui, proj, &dp_file, &a.damage_param, &p("AdditionalFrame"), 0.1, &format!("frames the target stays stunned after the hitstop, on top of its reaction\n{what}"));
                        }
                        None => {
                            ui.label("-");
                            ui.label("-");
                        }
                    }
                    // cancels: what this step's cancel windows open (edit them with the step open)
                    let into: Vec<String> = m
                        .map(|m| {
                            let mut v: Vec<String> = Vec::new();
                            for n in m.notifies.iter().filter(|n| is_cancel_window(n)) {
                                for c in roster::cancel_targets(&n.props) {
                                    let l = roster::into_label(&c.into, &f.moves);
                                    if !v.contains(&l) {
                                        v.push(l);
                                    }
                                }
                            }
                            v
                        })
                        .unwrap_or_default();
                    let t = if into.is_empty() { "-".to_string() } else if into.len() > 3 { format!("{} +{}", into[..3].join(", "), into.len() - 3) } else { into.join(", ") };
                    ui.label(egui::RichText::new(t).color(Color32::from_rgb(110, 160, 230))).on_hover_text(if into.is_empty() { "no cancel window".to_string() } else { into.join("\n") });
                    ui.end_row();
                }
            });
        });
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a 60 fps montage: frame(t) = t * 60 + 1
    fn fr(t: f32) -> f32 {
        t * 60.0 + 1.0
    }

    #[test]
    fn step_times_from_windows() {
        let s = |f: f32| (f - 1.0) / 60.0;
        // one window f14..f17 (3 active), free at f40, 50 frames long
        let t = step_times(&[(s(14.0), 3.0 / 60.0)], Some(s(40.0)), s(51.0), fr);
        assert_eq!(t, StepTimes { startup: Some(14), active: 3, windows: 1, free_at: Some(40), length: 50 });
        // two overlapping windows f10..f15 and f13..f20, one apart f25..f27: 10 + 2 active, startup the earliest
        let t = step_times(&[(s(25.0), 2.0 / 60.0), (s(10.0), 5.0 / 60.0), (s(13.0), 7.0 / 60.0)], None, s(61.0), fr);
        assert_eq!((t.startup, t.active, t.windows, t.free_at, t.length), (Some(10), 12, 3, None, 60));
        // no hit window; a zero-length window still counts its frame
        assert_eq!(step_times(&[], Some(s(20.0)), s(31.0), fr).startup, None);
        assert_eq!(step_times(&[(s(5.0), 0.0)], None, s(31.0), fr).active, 1);
    }
}
