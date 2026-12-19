//! The Combo tab: a scripted input string (combo.rs) run through the Play session, then scrubbed like Training
//! stage, with the per-hit results and a sweep for one input's working window.

use crate::combo::{self, Link, Script};
use crate::{App, Msg};
use egui::{Color32, Sense, Stroke};
use std::path::PathBuf;

#[derive(Default)]
pub struct ComboState {
    pub scripts: Vec<Script>,
    pub cur: usize,
    /// the project dir the scripts came from (another project: load its own)
    pub(crate) loaded_for: Option<PathBuf>,
    pub outcome: Option<combo::Outcome>,
    /// the attack index of each merged frame (hitboxes), usize::MAX: none
    pub attacks: Vec<usize>,
    pub busy: bool,
    pub dirty: bool,
    /// bumped per run: late results of an older run are dropped
    pub gen: u64,
    pub win_span: u32,
    /// (row, connecting ranges, every try)
    pub window: Option<(usize, Vec<(u32, u32)>, Vec<combo::Try>)>,
    pub win_busy: bool,
    pub status: String,
    /// the inputs lane's drag: (row, its frame and the pointer's x at the start)
    drag: Option<(usize, u32, f32)>,
    /// MS_AUTOSHOT_COMBO: a script that isn't saved
    pub transient: bool,
    /// fingerprint of the project edits the last run was started with: an edit that changes it (a toggled cancel,
    /// retimed window, DB value) re-runs the script
    proj_stamp: u64,
}

/// a fingerprint of the project edits the sims read (timing, added notifies, DB edits and adds)
pub(crate) fn project_stamp(p: &crate::project::Project) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!("{:?}{:?}{:?}{:?}", p.timing, p.notifies, p.edits, p.adds).hash(&mut h);
    h.finish()
}

impl App {
    fn combo_script(&self) -> Option<&Script> {
        self.combo.scripts.get(self.combo.cur)
    }

    /// run the current script in the background
    pub(crate) fn start_combo(&mut self, ctx: &egui::Context) {
        let (Some(f), Some(s)) = (self.fighter.clone(), self.combo_script().cloned()) else { return };
        let (fm, tx, ctx, p) = (self.fm.clone(), self.tx.clone(), ctx.clone(), self.project.clone());
        let mut opts = self.sim_opts.clone();
        opts.dummy.get_or_insert_with(Default::default);
        let hp = combo_hp(&f);
        self.combo.gen += 1;
        let gen = self.combo.gen;
        self.combo.dirty = false;
        self.combo.proj_stamp = project_stamp(&self.project);
        self.combo.busy = true;
        std::thread::spawn(move || {
            let m = combo::run(&fm, &f, p, opts, &s, hp);
            let _ = tx.send(Msg::Combo(gen, Box::new(m)));
            ctx.request_repaint();
        });
    }

    pub(crate) fn start_window(&mut self, row: usize, ctx: &egui::Context) {
        let (Some(f), Some(s)) = (self.fighter.clone(), self.combo_script().cloned()) else { return };
        let (fm, tx, ctx, p) = (self.fm.clone(), self.tx.clone(), ctx.clone(), self.project.clone());
        let mut opts = self.sim_opts.clone();
        opts.dummy.get_or_insert_with(Default::default);
        let hp = combo_hp(&f);
        let (gen, span) = (self.combo.gen, self.combo.win_span.max(1));
        self.combo.win_busy = true;
        self.combo.window = None;
        std::thread::spawn(move || {
            let (ranges, tried) = combo::window(&fm, &f, p, opts, &s, row, span, hp);
            let _ = tx.send(Msg::ComboWindow(gen, row, ranges, tried));
            ctx.request_repaint();
        });
    }

    /// a finished run: show it like a Training-stage run
    pub(crate) fn combo_done(&mut self, gen: u64, m: combo::Merged) {
        if gen != self.combo.gen || !self.combo_on {
            return;
        }
        self.combo.busy = false;
        let first = m.attacks.iter().copied().find(|a| *a != usize::MAX).unwrap_or(usize::MAX);
        self.combo.status = format!("{} frames, {} hits", m.run.frames.len(), m.outcome.hits.len());
        if std::env::var_os("MS_AUTOSHOT_COMBO").is_some() {
            for l in m.outcome.lines() {
                eprintln!("autoshot combo: {l}");
            }
        }
        self.combo.outcome = Some(m.outcome);
        self.combo.attacks = m.attacks;
        self.sim_f = self.sim_f.min(m.run.frames.len().saturating_sub(1) as f32);
        self.sim = Some((first, m.run));
        self.sim_alt = None;
        self.new_sim_gen();
    }

    fn combo_changed(&mut self) {
        self.combo.dirty = true;
        self.combo.window = None;
        if self.combo.transient {
            return;
        }
        match combo::save(&self.project.dir, &self.combo.scripts) {
            Ok(()) => {}
            Err(e) => self.combo.status = format!("not saved: {e:#}"),
        }
    }

    pub(crate) fn combo_timeline(&mut self, ui: &mut egui::Ui) {
        if self.combo.loaded_for.as_ref() != Some(&self.project.dir) && !self.combo.transient {
            self.combo.loaded_for = Some(self.project.dir.clone());
            self.combo.scripts = combo::load(&self.project.dir);
            self.combo.cur = 0;
            self.combo.outcome = None;
            self.combo.dirty = true;
        }
        if self.combo.scripts.is_empty() {
            self.combo.scripts.push(Script::new("combo 1"));
        }
        if self.combo.win_span == 0 {
            self.combo.win_span = 10;
        }
        self.combo.cur = self.combo.cur.min(self.combo.scripts.len() - 1);
        let mut changed = false;
        // a committed edit to a row's frame (Enter, focus left, a drag released, -1/+1, a row added or removed):
        // only then do the rows go back into frame order, so a row never moves under the user while typing
        let mut resort = false;
        // the script picker
        ui.horizontal_wrapped(|ui| {
            let names: Vec<String> = self.combo.scripts.iter().map(|s| s.name.clone()).collect();
            let mut cur = self.combo.cur;
            egui::ComboBox::from_id_salt("combo_pick").selected_text(names[cur].clone()).show_ui(ui, |ui| {
                for (i, n) in names.iter().enumerate() {
                    ui.selectable_value(&mut cur, i, n);
                }
            });
            if cur != self.combo.cur {
                self.combo.cur = cur;
                self.combo.dirty = true;
                self.combo.window = None;
            }
            let s = &mut self.combo.scripts[self.combo.cur];
            changed |= ui
                .add(egui::TextEdit::singleline(&mut s.name).desired_width(120.0))
                .on_hover_text("the route's name (saved in the project's combos.txt)")
                .lost_focus();
            if ui.button("New").on_hover_text("a new route: one attack press").clicked() {
                let n = self.combo.scripts.len() + 1;
                self.combo.scripts.push(Script::new(&format!("combo {n}")));
                self.combo.cur = self.combo.scripts.len() - 1;
                changed = true;
            }
            if ui.button("Copy").on_hover_text("a copy of this route, to try a variation").clicked() {
                let mut c = self.combo.scripts[self.combo.cur].clone();
                c.name += " copy";
                self.combo.scripts.push(c);
                self.combo.cur = self.combo.scripts.len() - 1;
                changed = true;
            }
            if ui.add_enabled(self.combo.scripts.len() > 1, egui::Button::new("Delete")).clicked() {
                self.combo.scripts.remove(self.combo.cur);
                self.combo.cur = self.combo.cur.saturating_sub(1);
                changed = true;
            }
            ui.separator();
            let s = &mut self.combo.scripts[self.combo.cur];
            changed |= ui
                .add(egui::DragValue::new(&mut s.run_on).range(0..=600).prefix("run on ").suffix("f"))
                .on_hover_text("frames the run goes on after the last input")
                .changed();
            ui.separator();
            let busy = self.combo.busy;
            if ui.add_enabled(!busy, egui::Button::new(if busy { "running.." } else { "Run" })).clicked() {
                self.combo.dirty = true;
            }
            ui.label(&self.combo.status);
        });
        // dummy stance etc. are the Training stage's: one line to say so
        ui.small(format!(
            "Keys: J attack, K quirk 1, L quirk 2, W up, S guard, A/D walk away/toward, U jump, I dash, O/P dodge away/toward \
             (combine: WJ = up + attack). Frames are session frames (60 fps) from 1. Dummy: {} (set on Training stage).",
            self.sim_opts.dummy.as_ref().map(|d| d.describe()).unwrap_or("stand".into())
        ));
        // the input table
        let mut remove = None;
        let mut window = None;
        egui::Grid::new("combo_rows").striped(true).show(ui, |ui| {
            ui.strong("#");
            ui.strong("frame");
            ui.strong("");
            ui.strong("action");
            ui.strong("hold");
            ui.strong("");
            ui.end_row();
            let n = self.combo.scripts[self.combo.cur].rows.len();
            for i in 0..n {
                let r = &mut self.combo.scripts[self.combo.cur].rows[i];
                ui.label(format!("{}", i + 1));
                // slow drag: a click to type in it can't nudge the frame (20 px per frame; under egui's click
                // distance it's no drag at all)
                let fr = ui.add(egui::DragValue::new(&mut r.frame).range(1..=9999).speed(0.05)).on_hover_text(
                    "click to type a frame (the list re-sorts on Enter or when you click away), or drag sideways slowly",
                );
                changed |= fr.changed();
                resort |= fr.drag_stopped() || fr.lost_focus();
                ui.horizontal(|ui| {
                    if ui.small_button("-1").on_hover_text("one frame earlier, and re-run").clicked() && r.frame > 1 {
                        r.frame -= 1;
                        changed = true;
                        resort = true;
                    }
                    if ui.small_button("+1").on_hover_text("one frame later, and re-run").clicked() {
                        r.frame += 1;
                        changed = true;
                        resort = true;
                    }
                });
                ui.horizontal(|ui| {
                let help = combo::ACTIONS.iter().map(|a| format!("{}: {}", a.0, a.1)).collect::<Vec<_>>().join("\n");
                changed |= ui
                    .add(egui::TextEdit::singleline(&mut r.keys).desired_width(90.0))
                    .on_hover_text(format!("game actions joined by +, e.g. X, Up+X, Jump+Fwd:\n{help}"))
                    .lost_focus();
                ui.menu_button("▾", |ui| {
                    for (name, what) in combo::ACTIONS {
                        if ui.button(name).on_hover_text(what).clicked() {
                            // pick = the row's action (a held direction or jump added with +)
                            let add = matches!(name, "Up" | "Guard" | "Fwd" | "Back" | "Jump" | "Dash" | "DodgeFwd" | "DodgeBack") && !r.keys.trim().is_empty();
                            r.keys = if add { format!("{}+{name}", r.keys.trim()) } else { name.to_string() };
                            changed = true;
                            ui.close_menu();
                        }
                    }
                });
                });
                changed |= ui.add(egui::DragValue::new(&mut r.hold).range(1..=600).suffix("f")).changed();
                ui.horizontal(|ui| {
                    if ui.small_button("x").on_hover_text("remove this input").clicked() {
                        remove = Some(i);
                    }
                    if ui
                        .add_enabled(!self.combo.win_busy, egui::Button::new("window").small())
                        .on_hover_text("move this input alone, frame by frame, and show where the whole string still connects")
                        .clicked()
                    {
                        window = Some(i);
                    }
                });
                ui.end_row();
            }
        });
        ui.horizontal(|ui| {
            if ui.button("+ input").on_hover_text("an attack press 20 frames after the last input").clicked() {
                let s = &mut self.combo.scripts[self.combo.cur];
                let f = s.rows.iter().map(|r| r.frame).max().unwrap_or(0) + 20;
                s.rows.push(combo::Row { frame: f, keys: "X".into(), hold: 1 });
                changed = true;
                resort = true;
            }
            ui.add(egui::DragValue::new(&mut self.combo.win_span).range(1..=60).prefix("window ±").suffix("f"))
                .on_hover_text("how far the window sweep moves the input either side");
            if self.combo.win_busy {
                ui.label("sweeping..");
            }
        });
        if let Some(i) = remove {
            self.combo.scripts[self.combo.cur].rows.remove(i);
            changed = true;
            resort = true;
        }
        if resort {
            self.combo.scripts[self.combo.cur].sort_rows();
            // a sweep's row number was for the old order
            self.combo.window = None;
        }
        if changed || resort {
            self.combo_changed();
        }
        if let Some(i) = window {
            self.start_window(i, ui.ctx());
        }
        // the sim reads the project's windows and values: an edit made since the last run re-runs it
        if self.dirty && !self.combo.dirty && project_stamp(&self.project) != self.combo.proj_stamp {
            self.combo.dirty = true;
        }
        if self.combo.dirty && !self.combo.busy {
            self.start_combo(ui.ctx());
        }
        // the sweep's answer
        if let Some((row, ranges, tried)) = &self.combo.window {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.strong(format!("input {} window: {}", row + 1, combo::ranges_text(ranges, tried)));
                ui.horizontal_wrapped(|ui| {
                    for t in tried {
                        let c = if t.ok {
                            Color32::from_rgb(110, 200, 110)
                        } else if t.drops > 0 {
                            Color32::from_rgb(220, 110, 90)
                        } else {
                            Color32::GRAY
                        };
                        ui.colored_label(c, format!("f{} {}h{}", t.frame, t.hits, if t.drops > 0 { "/drop" } else { "" }))
                            .on_hover_text(format!("{} hits, {} drops", t.hits, t.drops));
                    }
                });
            });
        }
        // results
        if let Some(o) = &self.combo.outcome {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button(if self.show_results { "▼ Results" } else { "▶ Results" })
                        .on_hover_text("fold the hit list away (the totals stay); the choice is remembered")
                        .clicked()
                    {
                        self.show_results = !self.show_results;
                    }
                    ui.separator();
                    ui.strong(format!("best string {} hit{}, {:.2} damage", o.best.0, if o.best.0 == 1 { "" } else { "s" }, o.best.1));
                    ui.label(format!("total {:.2}", o.total_dmg));
                    ui.label(format!(
                        "{} drop{}, {} whiff{}",
                        o.drops(),
                        if o.drops() == 1 { "" } else { "s" },
                        o.whiffs(),
                        if o.whiffs() == 1 { "" } else { "s" }
                    ));
                })
                .response
                .on_hover_text(
                    "a hit combos when it lands before the dummy's first free frame from the hit before (the reaction's \
                     length from the game's damage Lua). Damage is after the game's combo scaling.",
                );
                let mut seek = None;
                if self.show_results {
                egui::ScrollArea::vertical().id_salt("combo_res").max_height(160.0).show(ui, |ui| {
                    for (i, r) in o.runs.iter().enumerate() {
                        let l = format!("f{} {}{}", r.start, r.label, if r.attack && r.hits == 0 { "  WHIFF" } else { "" });
                        let c = if r.attack && r.hits == 0 { Color32::from_rgb(220, 160, 90) } else { Color32::from_gray(210) };
                        if ui.add(egui::Label::new(egui::RichText::new(l).color(c).strong()).sense(Sense::click())).clicked() {
                            seek = Some(r.start);
                        }
                        for h in o.hits.iter().filter(|h| h.run == i) {
                            let c = match h.link {
                                Link::Drop { .. } => Color32::from_rgb(230, 100, 80),
                                Link::Unknown => Color32::from_rgb(230, 190, 90),
                                _ if h.blocked => Color32::GRAY,
                                _ => Color32::from_rgb(130, 210, 130),
                            };
                            if ui
                                .add(egui::Label::new(egui::RichText::new(format!("    {}", h.line())).color(c).monospace()).sense(Sense::click()))
                                .on_hover_text("click: go to this hit")
                                .clicked()
                            {
                                seek = Some(h.t);
                            }
                        }
                    }
                });
                for w in &o.open {
                    ui.colored_label(Color32::from_rgb(230, 190, 90), format!("(open: {w})"));
                }
                }
                if let Some(t) = seek {
                    self.sim_f = t.saturating_sub(1) as f32;
                    self.playing = false;
                }
            });
        }
        if self.sim.is_none() {
            ui.label(if self.combo.busy {
                "running the script.."
            } else {
                "Run plays the script through the Play tab's sim."
            });
            return;
        }
        self.combo_lane(ui);
        self.sim_lanes(ui);
    }

    /// the script's inputs on the run's frames (drag a bar to move its input), hits below them
    fn combo_lane(&mut self, ui: &mut egui::Ui) {
        let Some((_, run)) = self.sim.as_ref() else { return };
        let n = run.frames.len().max(1);
        let Some(o) = self.combo.outcome.clone() else { return };
        let rows = self.combo.scripts[self.combo.cur].rows.clone();
        let row_h = 16.0;
        let label_w = 150.0;
        let (resp, p) = ui.allocate_painter(egui::vec2(ui.available_width(), row_h * 2.0 + 4.0), Sense::click_and_drag());
        let r = resp.rect;
        let x0 = r.left() + label_w;
        let w = (r.width() - label_w - 8.0).max(10.0);
        let fw = w / n as f32;
        let tx = |f: u32| x0 + (f.saturating_sub(1)) as f32 * fw;
        p.rect_filled(r, 0.0, Color32::from_gray(24));
        p.text(
            egui::pos2(r.left() + 4.0, r.top() + row_h / 2.0),
            egui::Align2::LEFT_CENTER,
            "Inputs",
            egui::FontId::proportional(11.0),
            Color32::from_gray(200),
        );
        p.text(
            egui::pos2(r.left() + 4.0, r.top() + row_h * 1.5),
            egui::Align2::LEFT_CENTER,
            "Hits",
            egui::FontId::proportional(11.0),
            Color32::from_gray(200),
        );
        let bar = |row: &combo::Row| {
            egui::Rect::from_min_max(
                egui::pos2(tx(row.frame), r.top() + 2.0),
                egui::pos2(tx(row.frame + row.hold.max(1)).max(tx(row.frame) + 3.0), r.top() + row_h - 2.0),
            )
        };
        for row in &rows {
            let rc = bar(row);
            p.rect_filled(rc, 2.0, Color32::from_rgb(90, 120, 190));
            p.text(
                rc.left_center() + egui::vec2(2.0, 0.0),
                egui::Align2::LEFT_CENTER,
                &row.keys,
                egui::FontId::proportional(10.0),
                Color32::WHITE,
            );
        }
        for h in &o.hits {
            let c = match h.link {
                Link::Drop { .. } => Color32::from_rgb(230, 100, 80),
                Link::Unknown => Color32::from_rgb(230, 190, 90),
                _ if h.blocked => Color32::GRAY,
                _ => Color32::from_rgb(130, 210, 130),
            };
            let x = tx(h.t);
            p.rect_filled(
                egui::Rect::from_min_max(egui::pos2(x, r.top() + row_h + 2.0), egui::pos2(x + fw.max(2.0), r.top() + row_h * 2.0 - 2.0)),
                0.0,
                c,
            );
            // the dummy's stun after it, faint
            if let Some(fa) = h.free_at {
                let y = r.top() + row_h * 2.0 - 3.0;
                p.line_segment([egui::pos2(x, y), egui::pos2(tx(fa).min(r.right()), y)], Stroke::new(2.0, c.gamma_multiply(0.5)));
            }
        }
        let cur = self.sim_f.max(0.0) as u32 + 1;
        let cx = tx(cur) + fw / 2.0;
        p.line_segment([egui::pos2(cx, r.top()), egui::pos2(cx, r.bottom())], Stroke::new(1.5, Color32::from_rgb(255, 220, 80)));
        // drag a bar: move its input; click elsewhere: seek
        let at_frame = |x: f32| (((x - x0) / fw).floor() as i64 + 1).clamp(1, 9999) as u32;
        if resp.drag_started() {
            if let Some(pos) = resp.interact_pointer_pos() {
                self.combo.drag = rows.iter().position(|row| bar(row).expand(2.0).contains(pos)).map(|i| (i, rows[i].frame, pos.x));
            }
        }
        if let (Some((i, f0, x)), Some(pos)) = (self.combo.drag, resp.interact_pointer_pos()) {
            if resp.dragged() {
                let nf = (f0 as i64 + ((pos.x - x) / fw).round() as i64).clamp(1, 9999) as u32;
                if let Some(row) = self.combo.scripts[self.combo.cur].rows.get_mut(i) {
                    row.frame = nf;
                }
            }
        }
        if resp.drag_stopped() && self.combo.drag.take().is_some() {
            self.combo.scripts[self.combo.cur].sort_rows();
            self.combo_changed();
        } else if self.combo.drag.is_none() && (resp.clicked() || resp.dragged()) {
            if let Some(pos) = resp.interact_pointer_pos() {
                if pos.x >= x0 {
                    self.sim_f = (at_frame(pos.x) - 1).min(n as u32 - 1) as f32;
                    self.playing = false;
                }
            }
        }
        resp.on_hover_text("drag an input to move it (re-runs on release); click to go to a frame");
    }
}

/// the dummy's HP (the victim's, as Play uses)
fn combo_hp(f: &crate::Fighter) -> Option<f32> {
    let pl = crate::victim_loaded(f).map(|v| v.pl.clone()).unwrap_or_else(|| f.pl.clone());
    crate::body_cached(&pl).and_then(|b| b.hp).or_else(|| crate::dummy::hp(&pl))
}

#[cfg(test)]
mod stamp_tests {
    use super::project_stamp;
    use crate::project::{NewNotify, Project};

    #[test]
    fn a_cancel_edit_changes_the_projects_stamp() {
        let mut p = Project { dir: Default::default(), name: "t".into(), edits: vec![], timing: vec![], notifies: vec![], fx: vec![], fx_copies: vec![], aura: vec![], cam: vec![], adds: vec![], vanilla: false };
        let before = project_stamp(&p);
        assert_eq!(before, project_stamp(&p.clone()));
        p.notifies.push(NewNotify { montage: "/Game/Synthetic/AM".into(), donor: "/Game/Synthetic/D".into(), donor_idx: 0, name: "ANS_AttackCancelFlag".into(), t: 0.1, dur: 0.2, props: serde_json::json!({}), params: vec![] });
        let one = project_stamp(&p);
        assert_ne!(before, one);
        p.notifies[0].params.push(("CancelParam[0].Command".into(), "ExMelee".into()));
        assert_ne!(one, project_stamp(&p));
    }
}
