//! Training stage in the window (DESIGN.md 9d, phase 1): run the open move's Lua in the background, then
//! play / step / scrub the result frame by frame. The timeline shows one column per game frame (60 fps):
//! which montage plays, the DB step, hit frames, notify windows, script events and stub calls.

use crate::sim::{self, Fid, Press, Run, DT};
use crate::{data, simple_lane, App, Msg};
use egui::{Color32, Sense, Stroke};
use glam::{Mat4, Vec3};

impl App {
    /// start a run of the open move with the current inputs (background thread)
    pub(crate) fn start_sim(&mut self, ctx: &egui::Context) {
        let (Some(f), Some(m)) = (self.fighter.clone(), self.mv.as_ref()) else { return };
        let attack = m.attack;
        let (fm, tx, ctx, p, opts) = (self.fm.clone(), self.tx.clone(), ctx.clone(), self.project.clone(), self.sim_opts.clone());
        self.sim_dirty = false;
        self.sim_busy = true;
        std::thread::spawn(move || {
            let log = |s: String| {
                let _ = tx.send(Msg::Log(s));
                ctx.request_repaint();
            };
            // the same move against the other stance, for the on-hit and on-block advantage side by side
            let alt = opts.dummy.as_ref().filter(|d| matches!(d.stance, crate::dummy::Stance::Stand | crate::dummy::Stance::Guard)).and_then(|d| {
                let mut o = opts.clone();
                let mut dd = d.clone();
                dd.stance = if d.stance == crate::dummy::Stance::Guard { crate::dummy::Stance::Stand } else { crate::dummy::Stance::Guard };
                o.dummy = Some(dd);
                crate::run_sim(&fm, &f, &p, attack, o, &|_| {}).ok().map(|r| r.frame_data())
            });
            let r = crate::run_sim(&fm, &f, &p, attack, opts, &log).map(|r| (attack, r, alt));
            let _ = tx.send(Msg::Sim(r));
            ctx.request_repaint();
        });
    }

    pub(crate) fn sim_frame(&self) -> Option<(&Run, &sim::Frame)> {
        let (_, r) = self.sim.as_ref()?;
        let i = (self.sim_f.max(0.0) as usize).min(r.frames.len().checked_sub(1)?);
        Some((r, &r.frames[i]))
    }

    /// the pose for the current sim frame: (bone globals with the sim position applied, hitboxes, hit open)
    pub(crate) fn sim_pose(&self, f: &crate::Fighter) -> Option<(Vec<Mat4>, Vec<data::Hitbox>, bool, Vec3)> {
        let (r, fr) = self.sim_frame()?;
        let mut pose = f.skel.bind_global.clone();
        let mut root = Vec3::ZERO;
        if let Some(l) = fr.anim.and_then(|i| r.montages.get(i)) {
            // between frames: ease through the frame's montage time for smooth playback
            let mt = fr.mt + if fr.freeze { 0.0 } else { self.sim_f.fract() * fr.rate * DT };
            (pose, root) = pose_loaded(&f.skel, l, mt);
        }
        let off = Mat4::from_translation(fr.pos - root);
        for m in pose.iter_mut() {
            *m = off * *m;
        }
        let mut hb = Vec::new();
        if let (Some(step), Some(a)) = (fr.step, self.sim.as_ref().and_then(|(ai, _)| f.attacks.get(*ai))) {
            let mut a = a.clone();
            a.attack_param = self.project.apply(&format!("{}/AttackParam.json", a.db_rel), &a.attack_param);
            hb = a.hitboxes(step, !r.opts.ground).1;
        }
        Some((pose, hb, fr.hit, fr.pos))
    }

    pub(crate) fn sim_timeline(&mut self, ui: &mut egui::Ui) {
        let before = self.sim_opts.clone();
        ui.horizontal_wrapped(|ui| {
            let o = &mut self.sim_opts;
            ui.selectable_value(&mut o.ground, true, "ground");
            ui.selectable_value(&mut o.ground, false, "air");
            ui.separator();
            ui.label("button:");
            let mash = o.press == Press::Mash;
            if ui.selectable_label(mash, "mash").on_hover_text("pressed every frame: combo strings play through").clicked() {
                o.press = Press::Mash;
            }
            if ui.selectable_label(o.press == Press::None, "once").on_hover_text("pressed once: the first part only").clicked() {
                o.press = Press::None;
            }
            ui.add(egui::DragValue::new(&mut o.hold).range(0..=600).prefix("hold ").suffix("f"))
                .on_hover_text("frames the button stays held (charge / hold moves)");
            ui.separator();
            ui.label("dummy:");
            let st = o.dummy.as_ref().map(|d| d.stance.clone());
            if ui.selectable_label(st.is_none(), "off").on_hover_text("no dummy: the on hit / blocked boxes answer the script").clicked() {
                o.dummy = None;
            }
            let tech = o.dummy.as_ref().is_some_and(|d| d.tech);
            for (s, name, tip) in [
                (crate::dummy::Stance::Stand, "stand", "stands still"),
                (crate::dummy::Stance::Air, "air", "jumps on frame 1 (the measured jump)"),
                (crate::dummy::Stance::Guard, "guard", "holds guard"),
            ] {
                if ui.selectable_label(st.as_ref() == Some(&s), name).on_hover_text(tip).clicked() {
                    o.dummy = Some(crate::dummy::DummyOpts { stance: s, tech, wall: o.dummy.as_ref().and_then(|d| d.wall) });
                }
            }
            ui.add_enabled(false, egui::SelectableLabel::new(false, "crouch")).on_disabled_hover_text("the game has no crouch");
            if let Some(d) = o.dummy.as_mut() {
                ui.checkbox(&mut d.tech, "tech").on_hover_text("mashes jump while hit (recovers early, as recorded)");
                let mut wall = d.wall.is_some();
                if ui.checkbox(&mut wall, "wall").on_hover_text("a stage wall behind the dummy: it stops the dummy, then holds the attacker back").changed() {
                    d.wall = wall.then_some(400.0);
                }
                if let Some(w) = d.wall.as_mut() {
                    ui.add(egui::DragValue::new(w).range(0.0..=5000.0).speed(5.0).suffix(" cm"));
                }
                ui.label(format!("(stand at target {:.0} cm)", o.target_dist));
            }
            ui.separator();
            ui.add_enabled_ui(o.dummy.is_none(), |ui| {
                ui.checkbox(&mut o.hit, "on hit").on_hover_text("the script's hit checks answer yes (without a dummy)");
                ui.checkbox(&mut o.blocked, "blocked");
            });
            ui.checkbox(&mut o.rising, "Rising");
            ui.add(egui::DragValue::new(&mut o.target_dist).range(0.0..=3000.0).speed(5.0).prefix("target ").suffix(" cm"))
                .on_hover_text("opponent distance straight ahead (tracking, approach moves)");
            ui.separator();
            if ui.add_enabled(!self.sim_busy, egui::Button::new(if self.sim_busy { "running.." } else { "Run" })).clicked() {
                self.sim_dirty = true;
            }
        });
        if self.sim_opts != before {
            self.sim_dirty = true;
        }
        if self.sim.as_ref().is_some_and(|(ai, _)| Some(*ai) != self.mv.as_ref().map(|m| m.attack)) {
            self.sim = None;
            self.sim_dirty = true;
        }
        if self.sim.is_none() {
            ui.label(if self.sim_busy { "running the move's Lua.." } else { "Run plays the move's Lua frame by frame (60 fps), with the inputs above." });
            return;
        }
        self.sim_lanes(ui);
    }

    /// the Play tab: a live session (start / stop, bindings, dummy), then the lanes of the move being played
    pub(crate) fn play_timeline(&mut self, ui: &mut egui::Ui) {
        let Some(f) = self.fighter.clone() else { return };
        if self.play.is_none() {
            let mut o = self.sim_opts.clone();
            if o.dummy.is_none() {
                o.dummy = Some(crate::dummy::DummyOpts { stance: crate::dummy::Stance::Stand, tech: false, wall: None });
            }
            self.play = Some(crate::play::start(self.fm.clone(), f.clone(), self.project.clone(), o, self.tx.clone(), ui.ctx().clone()));
        }
        let sh = self.play.as_ref().unwrap().shared.clone();
        // keyboard: J/K/L = Attack/Quirk 1/Quirk 2, W = up, Shift = guard, A/D walk (not while typing in a field)
        let keys = if ui.ctx().egui_wants_keyboard_input() {
            crate::play::Buttons::default()
        } else {
            ui.input(|i| {
                use egui::Key;
                crate::play::Buttons {
                    attack: i.key_down(Key::J),
                    quirk1: i.key_down(Key::K),
                    quirk2: i.key_down(Key::L),
                    up: i.key_down(Key::W),
                    guard: i.modifiers.shift,
                    walk: if i.key_down(Key::D) { 1.0 } else if i.key_down(Key::A) { -1.0 } else { 0.0 },
                }
            })
        };
        *sh.keys.lock().unwrap() = keys;
        // panel edits reach the next move
        let now = ui.input(|i| i.time);
        if now - self.play_sync > 0.25 {
            self.play_sync = now;
            *sh.project.lock().unwrap() = self.project.clone();
        }
        let before = self.sim_opts.dummy.clone();
        ui.horizontal_wrapped(|ui| {
            let pad = sh.pad.lock().unwrap().clone();
            ui.label(match &pad {
                Some(n) => format!("pad: {n}"),
                None => "no pad: keyboard".into(),
            }).on_hover_text(
                "Pad: X Attack, Y Quirk 1, B Quirk 2, RB/RT Guard, stick up = Up, stick left/right walk.\n\
                 Keyboard: J Attack, K Quirk 1, L Quirk 2, Shift Guard, W Up, A/D walk.\n\
                 Up + a button and Guard + a button give the move list's moves (Up + Quirk 1 = Quirk 3, ...).",
            );
            ui.separator();
            ui.label("dummy:");
            let o = &mut self.sim_opts;
            let st = o.dummy.as_ref().map(|d| d.stance.clone()).unwrap_or(crate::dummy::Stance::Stand);
            for (s, name) in [(crate::dummy::Stance::Stand, "stand"), (crate::dummy::Stance::Guard, "guard"), (crate::dummy::Stance::Air, "air")] {
                if ui.selectable_label(st == s, name).clicked() {
                    let tech = o.dummy.as_ref().is_some_and(|d| d.tech);
                    o.dummy = Some(crate::dummy::DummyOpts { stance: s, tech, wall: None });
                }
            }
            ui.separator();
            let mut gap = *sh.gap.lock().unwrap();
            if ui.add(egui::DragValue::new(&mut gap).range(0.0..=3000.0).speed(5.0).prefix("gap ").suffix(" cm"))
                .on_hover_text("distance to the dummy; walking changes it (walk speed unmeasured)").changed()
            {
                *sh.gap.lock().unwrap() = gap;
            }
            ui.checkbox(&mut self.show_hitboxes, "hitboxes");
            ui.separator();
            ui.label(sh.status.lock().unwrap().clone());
        });
        if self.sim_opts.dummy != before {
            let mut o = sh.opts.lock().unwrap();
            o.dummy = self.sim_opts.dummy.clone().or(o.dummy.clone());
        }
        match crate::play::parity_line(&f.pl, ui.ctx()) {
            Some(l) => {
                let col = if l.contains("no AJBot recordings") { egui::Color32::from_rgb(230, 170, 60) } else { egui::Color32::from_rgb(140, 200, 140) };
                ui.colored_label(col, egui::RichText::new(l).small())
                    .on_hover_text("the same sim replayed against the AJBot recordings of this fighter (--sim-check); held out = recordings the rules were not fitted on");
            }
            None => {
                ui.small("parity: checking the sim against the recordings..");
            }
        }
        ui.small("Live: each move runs the same Lua sim as the Training stage. Unmeasured here: walk speed; the dummy's \
                  state resets at each new move (it stands at the gap the last move left); jump, dash and guard are not \
                  played. Panel edits apply on the next move.");
        if self.sim.is_none() {
            ui.label("press a move button (pad or keyboard: J/K/L)");
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
            return;
        }
        self.sim_lanes(ui);
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
    }

    /// the run's frame data, play controls and lanes
    pub(crate) fn sim_lanes(&mut self, ui: &mut egui::Ui) {
        let Some((_, run)) = self.sim.as_ref() else { return };
        let n = run.frames.len().max(1);
        let cur = (self.sim_f.max(0.0) as usize).min(n - 1);
        let fr = &run.frames[cur];
        ui.horizontal(|ui| {
            if ui.button(if self.playing { "Pause" } else { "Play" }).clicked() {
                self.playing = !self.playing;
            }
            if ui.button("|<").clicked() {
                self.sim_f = 0.0;
            }
            if ui.button("< frame").clicked() {
                self.sim_f = (cur as f32 - 1.0).max(0.0);
                self.playing = false;
            }
            if ui.button("frame >").clicked() {
                self.sim_f = (cur as f32 + 1.0).min(n as f32 - 1.0);
                self.playing = false;
            }
            ui.add(egui::Slider::new(&mut self.rate, 0.05..=2.0).text("rate"));
            ui.checkbox(&mut self.show_hitboxes, "hitboxes");
            ui.label(format!(
                "frame {} / {}   {} f{}   step {}{}",
                fr.n,
                run.frames.len(),
                run.montage_name(fr),
                fr.mframe,
                fr.step.map(|s| s.to_string()).unwrap_or("-".into()),
                if fr.hit { "   HIT" } else { "" }
            ));
            if let Some(d) = &fr.dummy {
                ui.label(format!("dummy {}{}   hits {}", d.act, if d.hitstop { " (hit stop)" } else { "" }, run.hits.iter().filter(|h| h.frame <= fr.n).count()));
            }
        });
        // lanes
        let full = self.full || self.tl_advanced;
        let mut lanes: Vec<(u8, String)> = Vec::new();
        let windows_at = |f: &sim::Frame| -> Vec<(u8, String, String)> {
            let Some(l) = f.anim.and_then(|i| run.montages.get(i)) else { return Vec::new() };
            let (a, b) = (f.mt, f.mt + (f.rate * DT).max(1e-5));
            l.notifies
                .iter()
                .filter(|x| !x.removed && x.dur > 0.0 && x.t < b && x.t + x.dur > a)
                .filter_map(|x| match simple_lane(&x.name) {
                    Some((o, lane)) if o != 4 && o != 5 && (o != 6 || full) => Some((o, lane.to_string(), x.name.clone())),
                    None if full => Some((7, x.name.trim_start_matches("ANS_").to_string(), x.name.clone())),
                    _ => None,
                })
                .collect()
        };
        for f in &run.frames {
            for (o, l, _) in windows_at(f) {
                if !lanes.iter().any(|x| x.1 == l) {
                    lanes.push((o, l));
                }
            }
        }
        lanes.sort();
        let mut fixed = vec!["Montage", "DB step", "Script events", "Stub calls"];
        // projectiles: one row, lit while any is alive (bright: collisions on, red: it hit the dummy)
        let prj_row = run.frames.iter().any(|f| !f.prj.is_empty()).then(|| {
            fixed.push("Projectiles");
            fixed.len() - 1
        });
        let row_h = 16.0;
        let label_w = 150.0;
        let rows = fixed.len() + lanes.len();
        let h = (rows as f32 + 1.2) * row_h;
        let mut seek: Option<f32> = None;
        // frame data (DESIGN.md 9d layer 4): this run, plus the other stance's advantage
        let fd = run.frame_data();
        let o = |v: Option<u32>| v.map(|x| x.to_string()).unwrap_or("-".into());
        let adv = |d: Option<&sim::FrameData>| match d {
            Some(d) => match d.adv {
                Some(a) => format!("{}{a}", if a > 0 { "+" } else { "" }),
                None => "unmeasured".to_string(),
            },
            None => "-".to_string(),
        };
        let (on_hit, on_block) = if fd.blocked { (self.sim_alt.as_ref(), Some(&fd)) } else { (Some(&fd), self.sim_alt.as_ref()) };
        let dmg = if fd.blocked { self.sim_alt.as_ref().unwrap_or(&fd) } else { &fd };
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong("Frame data");
                ui.separator();
                ui.label(format!("startup {}", o(fd.startup)));
                ui.label(format!("active {}", fd.active));
                ui.label(format!("recovery {}", o(fd.recovery)));
                ui.separator();
                ui.strong(format!("on hit {}", adv(on_hit)));
                ui.strong(format!("on block {}", adv(on_block)));
                ui.separator();
                ui.label(format!("damage {:.2} ({} hit{}, after scaling)", dmg.damage, dmg.hits, if dmg.hits == 1 { "" } else { "s" }));
            })
            .response
            .on_hover_text(
                "startup: first frame a hitbox (or a projectile's collision) is on. active: frames with one on. \
                 recovery: frames from the last active one to the attacker's first free frame (the move's end). \
                 advantage: the dummy's first free frame minus the attacker's (plus: the attacker acts first), \
                 the dummy at the same spacing standing (on hit, teching a knockdown) or guarding (on block).",
            );
            let mut why: Vec<&String> = fd.why.iter().collect();
            if let Some(a) = &self.sim_alt {
                why.extend(a.why.iter());
            }
            why.dedup();
            for w in why {
                ui.colored_label(Color32::from_rgb(230, 190, 90), format!("({w})"));
            }
        });
        egui::ScrollArea::vertical().id_salt("sim_tl").show(ui, |ui| {
            let (resp, p) = ui.allocate_painter(egui::vec2(ui.available_width(), h), Sense::click_and_drag());
            let r = resp.rect;
            let x0 = r.left() + label_w;
            let w = (r.width() - label_w - 8.0).max(10.0);
            let fw = w / n as f32;
            let tx = |i: usize| x0 + i as f32 * fw;
            p.rect_filled(r, 0.0, Color32::from_gray(24));
            let mut fr_i = 0;
            while fr_i < n {
                let x = tx(fr_i);
                p.line_segment([egui::pos2(x, r.top()), egui::pos2(x, r.bottom())], Stroke::new(1.0_f32, Color32::from_gray(38)));
                p.text(egui::pos2(x + 2.0, r.top() + 1.0), egui::Align2::LEFT_TOP, format!("{}", fr_i + 1), egui::FontId::monospace(10.0), Color32::GRAY);
                fr_i += if n > 300 { 30 } else { 10 };
            }
            let row_y = |ri: usize| r.top() + (ri as f32 + 1.0) * row_h;
            for ri in 0..rows {
                let y = row_y(ri);
                if ri % 2 == 1 {
                    p.rect_filled(egui::Rect::from_min_size(egui::pos2(r.left(), y), egui::vec2(r.width(), row_h)), 0.0, Color32::from_gray(28));
                }
                let name = if ri < fixed.len() { fixed[ri].to_string() } else { lanes[ri - fixed.len()].1.clone() };
                p.text(egui::pos2(r.left() + 4.0, y + row_h / 2.0), egui::Align2::LEFT_CENTER, name, egui::FontId::proportional(11.0), Color32::from_gray(200));
            }
            let cell = |i: usize, ri: usize, len: usize| {
                let y = row_y(ri);
                egui::Rect::from_min_max(egui::pos2(tx(i), y + 2.0), egui::pos2(tx(i + len).max(tx(i) + 1.5), y + row_h - 2.0))
            };
            // montage and step runs, labelled
            let runs = |key: &dyn Fn(&sim::Frame) -> Option<String>| {
                let mut v: Vec<(usize, usize, String)> = Vec::new();
                for (i, f) in run.frames.iter().enumerate() {
                    let k = key(f);
                    match (v.last_mut(), k) {
                        (Some(l), Some(k)) if l.2 == k && l.0 + l.1 == i && f.mframe != 1 => l.1 += 1,
                        (_, Some(k)) => v.push((i, 1, k)),
                        _ => {}
                    }
                }
                v
            };
            let palette = [Color32::from_rgb(70, 110, 160), Color32::from_rgb(110, 80, 150), Color32::from_rgb(60, 130, 120), Color32::from_rgb(140, 100, 60)];
            for (j, (i, len, k)) in runs(&|f: &sim::Frame| f.anim.map(|_| run.montage_name(f))).into_iter().enumerate() {
                let rc = cell(i, 0, len);
                p.rect_filled(rc, 2.0, palette[j % palette.len()]);
                p.text(rc.left_center() + egui::vec2(3.0, 0.0), egui::Align2::LEFT_CENTER, k.trim_start_matches("AM_"), egui::FontId::proportional(10.0), Color32::WHITE);
            }
            for (j, (i, len, k)) in runs(&|f: &sim::Frame| f.step.map(|s| format!("{s}  {}", f.row))).into_iter().enumerate() {
                let rc = cell(i, 1, len);
                p.rect_filled(rc, 2.0, palette[(j + 2) % palette.len()]);
                p.text(rc.left_center() + egui::vec2(3.0, 0.0), egui::Align2::LEFT_CENTER, k, egui::FontId::proportional(10.0), Color32::WHITE);
            }
            for (i, f) in run.frames.iter().enumerate() {
                let interesting: Vec<&String> = f.events.iter().filter(|e| !e.starts_with("notify ")).collect();
                if !interesting.is_empty() {
                    p.rect_filled(cell(i, 2, 1), 0.0, Color32::from_rgb(220, 220, 120));
                }
                if !f.stubs.is_empty() {
                    p.rect_filled(cell(i, 3, 1), 0.0, Color32::from_rgb(200, 120, 50));
                }
                if let (Some(ri), false) = (prj_row, f.prj.is_empty()) {
                    let c = if f.prj.iter().any(|x| x.hit) {
                        Color32::from_rgb(235, 60, 50)
                    } else if f.prj.iter().any(|x| x.active) {
                        Color32::from_rgb(240, 150, 40)
                    } else {
                        Color32::from_rgb(110, 80, 40)
                    };
                    p.rect_filled(cell(i, ri, 1), 0.0, c);
                }
                for (_, l, raw) in windows_at(f) {
                    let Some(li) = lanes.iter().position(|x| x.1 == l) else { continue };
                    let c = match raw.as_str() {
                        s if s.starts_with("ANS_AttackMelee") => Color32::from_rgb(220, 70, 60),
                        s if s.contains("Cancel") => Color32::from_rgb(70, 140, 220),
                        s if s.contains("Speed") => Color32::from_rgb(200, 170, 60),
                        s if s.contains("Shift") || s.contains("Combo") => Color32::from_rgb(170, 110, 220),
                        _ => Color32::from_gray(150),
                    };
                    p.rect_filled(cell(i, fixed.len() + li, 1), 0.0, c);
                }
            }
            // cursor
            let x = tx(cur) + fw * self.sim_f.fract();
            p.line_segment([egui::pos2(x, r.top()), egui::pos2(x, r.bottom())], Stroke::new(1.5_f32, Color32::WHITE));
            if let Some(pos) = resp.interact_pointer_pos() {
                if pos.x >= x0 && (resp.clicked() || resp.dragged()) {
                    seek = Some(((pos.x - x0) / fw).floor().clamp(0.0, n as f32 - 1.0));
                    self.playing = false;
                }
            }
            if let Some(pos) = resp.hover_pos() {
                if pos.x >= x0 {
                    let i = (((pos.x - x0) / fw) as usize).min(n - 1);
                    let f = &run.frames[i];
                    let mut tip = format!("frame {}: {} f{}  (montage {:.4}s, rate {:.2})", f.n, run.montage_name(f), f.mframe, f.mt, f.rate);
                    for e in &f.events {
                        tip.push_str(&format!("\n{e}"));
                    }
                    if !f.stubs.is_empty() {
                        tip.push_str(&format!("\nstub calls: {}", f.stubs.join(", ")));
                    }
                    for x in &f.prj {
                        tip.push_str(&format!("\nprojectile {} {}: r {:.0} cm{}{}", x.id, x.name, x.r, if x.active { "" } else { " (no collision)" }, if x.hit { ", HIT" } else { "" }));
                    }
                    resp.on_hover_text(tip);
                }
            }
            // what the run means
            ui.label(format!("end: {}", run.end));
            for e in &run.errors {
                ui.colored_label(Color32::from_rgb(240, 110, 90), e);
            }
            for n in &run.notes {
                ui.colored_label(Color32::from_rgb(230, 190, 90), format!("note: {n}"));
            }
            let stubs = run.calls.iter().filter(|c| c.1.fid == Fid::Stub).count();
            let approx = run.calls.iter().filter(|c| c.1.fid == Fid::Approx).count();
            egui::CollapsingHeader::new(format!("natives: {} called, {stubs} stub (unknown), {approx} approx (not measured)", run.calls.len()))
                .id_salt("sim_natives")
                .show(ui, |ui| {
                    egui::Grid::new("sim_calls").striped(true).show(ui, |ui| {
                        for (name, c) in &run.calls {
                            let col = match c.fid {
                                Fid::Stub => Color32::from_rgb(220, 130, 60),
                                Fid::Approx => Color32::from_rgb(220, 200, 90),
                                _ => Color32::from_gray(190),
                            };
                            ui.colored_label(col, c.fid.tag());
                            ui.monospace(name);
                            ui.label(format!("x{}  from f{}  -> {}", c.count, c.first, c.ret));
                            ui.end_row();
                        }
                    });
                });
        });
        if let Some(s) = seek {
            self.sim_f = s;
        }
    }
}

/// the skeleton posed by a sim montage at montage time `mt`, and the root motion xy the pose carries (the sim
/// position has it already: subtract it to place the pose)
pub(crate) fn pose_loaded(skel: &crate::skel::Skeleton, l: &sim::Loaded, mt: f32) -> (Vec<Mat4>, Vec3) {
    let mut pose = skel.bind_global.clone();
    let mut root = Vec3::ZERO;
    if let Some(ci) = l.clips.iter().position(|c| mt >= c.seg.start_pos && mt < c.seg.start_pos + c.seg.len()).or(l.clips.len().checked_sub(1)) {
        let c = &l.clips[ci];
        if let Some((a, map)) = &c.anim {
            let ct = c.seg.clip_time(mt.min(c.seg.start_pos + c.seg.len()));
            pose = skel.pose(Some((a, map)), ct * a.fps);
        }
    }
    if let Some((_, p)) = l.root_at(mt) {
        root = Vec3::new(p.x, p.y, 0.0);
    }
    (pose, root)
}

/// the dummy's pose on a sim frame: its anim, turned to face the attacker, at its position
pub(crate) fn dummy_pose(skel: &crate::skel::Skeleton, r: &sim::Run, d: &crate::dummy::DFrame) -> Vec<Mat4> {
    let (mut pose, root) = match d.anim.and_then(|i| r.montages.get(i)) {
        Some(l) => pose_loaded(skel, l, d.mt),
        None => (skel.bind_global.clone(), Vec3::ZERO),
    };
    let off = Mat4::from_translation(d.pos) * Mat4::from_rotation_z(std::f32::consts::PI) * Mat4::from_translation(-root);
    for m in pose.iter_mut() {
        *m = off * *m;
    }
    pose
}
