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
    /// also: the frame's montage (index into the run's montages) and time in it, and the mesh-to-world move that
    /// places that montage's pose (effects on its sockets go through it)
    pub(crate) fn sim_pose(&self, f: &crate::Fighter) -> Option<(Vec<Mat4>, Vec<data::Hitbox>, bool, Vec3, Option<(usize, f32)>, Mat4)> {
        let (r, fr) = self.sim_frame()?;
        let mut pose = f.skel.bind_global.clone();
        let mut root = Vec3::ZERO;
        let mut playing = None;
        if let Some((i, l)) = fr.anim.and_then(|i| r.montages.get(i).map(|l| (i, l))) {
            // between frames: ease through the frame's montage time for smooth playback
            let mt = fr.mt + if fr.freeze { 0.0 } else { self.sim_f.fract() * fr.rate * DT };
            (pose, root) = pose_loaded(&f.skel, l, mt);
            playing = Some((i, mt));
        }
        let off = Mat4::from_translation(fr.pos - root);
        for m in pose.iter_mut() {
            *m = off * *m;
        }
        let mut hb = Vec::new();
        // the Combo tab's run holds several moves: each frame's own
        let (ai, air) = if self.combo_on {
            let i = (self.sim_f.max(0.0) as usize).min(r.frames.len().saturating_sub(1));
            (self.combo.attacks.get(i).copied().unwrap_or(usize::MAX), !fr.ground)
        } else {
            (self.sim.as_ref().map_or(usize::MAX, |(ai, _)| *ai), !r.opts.ground)
        };
        if let (Some(step), Some(a)) = (fr.step, f.attacks.get(ai)) {
            let mut a = a.clone();
            a.attack_param = self.project.apply(&format!("{}/AttackParam.json", a.db_rel), &a.attack_param);
            hb = a.hitboxes(step, air).1;
        }
        Some((pose, hb, fr.hit, fr.pos, playing, off))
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
                    o.dummy = Some(crate::dummy::DummyOpts { stance: s, tech, wall: o.dummy.as_ref().and_then(|d| d.wall), walls: Vec::new() });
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
            self.sim_loop = SimLoop::default();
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
                o.dummy = Some(crate::dummy::DummyOpts { stance: crate::dummy::Stance::Stand, tech: false, wall: None, walls: Vec::new() });
            }
            self.play = Some(crate::play::start(self.fm.clone(), f.clone(), self.project.clone(), o, self.tx.clone(), ui.ctx().clone()));
        }
        let sh = self.play.as_ref().unwrap().shared.clone();
        // keyboard: J/K/L = Attack/Quirk 1/Quirk 2, W = up, Shift = guard, A/D walk, Space jump, I dash, Left/Right
        // arrow dodge (not while typing in a field)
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
                    jump: i.key_down(Key::Space),
                    dash: i.key_down(Key::I),
                    dodge: if i.key_down(Key::ArrowRight) { 1.0 } else if i.key_down(Key::ArrowLeft) { -1.0 } else { 0.0 },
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
                "Pad: X Attack, Y Quirk 1, B Quirk 2, RB/RT Guard, A Jump (double tap in the air: fast fall), LB Dash,\n\
                 right stick flick Dodge, stick up = Up, stick left/right walk.\n\
                 Keyboard: J Attack, K Quirk 1, L Quirk 2, Shift Guard, Space Jump, I Dash, Left/Right arrow Dodge,\n\
                 W Up, A/D walk.\n\
                 Up + a button and Guard + a button give the move list's moves (Up + Quirk 1 = Quirk 3, ...).",
            );
            ui.separator();
            ui.label("dummy:");
            let o = &mut self.sim_opts;
            let st = o.dummy.as_ref().map(|d| d.stance.clone()).unwrap_or(crate::dummy::Stance::Stand);
            for (s, name) in [(crate::dummy::Stance::Stand, "stand"), (crate::dummy::Stance::Guard, "guard"), (crate::dummy::Stance::Air, "air")] {
                if ui.selectable_label(st == s, name).clicked() {
                    let tech = o.dummy.as_ref().is_some_and(|d| d.tech);
                    o.dummy = Some(crate::dummy::DummyOpts { stance: s, tech, wall: None, walls: Vec::new() });
                }
            }
            ui.separator();
            let mut gap = *sh.gap.lock().unwrap();
            if ui.add(egui::DragValue::new(&mut gap).range(0.0..=3000.0).speed(5.0).prefix("gap ").suffix(" cm"))
                .on_hover_text("distance to the dummy; walking changes it (walk speed unmeasured)").changed()
            {
                *sh.gap.lock().unwrap() = gap;
            }
            ui.checkbox(&mut self.show_hitboxes, "hitboxes").on_hover_text("hitbox spheres, here, on Montage and Training stage, and in GIFs");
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
        ui.small("Live: moves and movement (A/D run, Space jump, I dash, Shift guard) run the game's Lua; the dummy \
                  carries from move to move and reacts through the game's damage Lua where there's no recording. \
                  Unmeasured: which input starts which movement action, the dummy's guard reactions, air / wall / \
                  down reaction variants. Panel edits apply on the next move.");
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
        if self.sim.is_none() {
            return;
        }
        // a finished run: a GIF of it (Play's live run changes as it plays)
        if !self.play_on {
            ui.horizontal(|ui| self.gif_controls(ui));
        }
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
            ui.checkbox(&mut self.show_hitboxes, "hitboxes").on_hover_text("hitbox spheres, here, on Montage and Play, and in GIFs");
            ui.checkbox(&mut self.show_effects, "effects").on_hover_text("the effect notifies of the montage each frame plays, as on Montage");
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
        // loop points: replay a part while editing; the run is replayed, so each pass starts from the same state
        {
            let (keys_m, keys_s): (Vec<Option<String>>, Vec<Option<String>>) = run.frames.iter().map(|f| (f.anim.map(|_| run.montage_name(f)), f.step.map(|s| format!("{s}  {}", f.row)))).unzip();
            let mf: Vec<u32> = run.frames.iter().map(|f| f.mframe).collect();
            ui.horizontal_wrapped(|ui| {
                let l = &mut self.sim_loop;
                ui.checkbox(&mut l.on, "loop").on_hover_text("play the looped frames over and over (set them below or Shift + drag on the timeline); edit values meanwhile, each pass shows the re-run");
                if ui.small_button("in").on_hover_text("the loop starts at this frame").clicked() {
                    let b = if l.set { l.b.max(cur) } else { n - 1 };
                    l.set_range(cur, b);
                }
                if ui.small_button("out").on_hover_text("the loop ends at this frame").clicked() {
                    let a = if l.set { l.a.min(cur) } else { 0 };
                    l.set_range(a, cur);
                }
                if ui.small_button("this part").on_hover_text("loop the montage playing now (one part of a combo string)").clicked() {
                    if let Some((a, b)) = part_around(&keys_m, &mf, cur) {
                        l.set_range(a, b);
                    }
                }
                if ui.small_button("this step").on_hover_text("loop the DB step playing now").clicked() {
                    if let Some((a, b)) = part_around(&keys_s, &mf, cur) {
                        l.set_range(a, b);
                    }
                }
                if l.set {
                    ui.label(format!("frames {}-{}", l.a + 1, l.b.min(n - 1) + 1));
                    if ui.small_button("clear").clicked() {
                        *l = SimLoop::default();
                    }
                }
            });
        }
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
                    Some((o, lane)) if o < 4 || (o == 6 && full) => Some((o, lane.to_string(), x.name.clone())),
                    Some((o, _)) if o >= 7 && full => Some((20, x.name.trim_start_matches("ANS_").to_string(), x.name.clone())),
                    None if full => Some((20, x.name.trim_start_matches("ANS_").to_string(), x.name.clone())),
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
        // frame data (DESIGN.md 9d layer 4): this run, plus the other stance's advantage (not for a combo run:
        // its results say it per hit)
        let fd = run.frame_data();
        let show_fd = !self.combo_on;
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
        if show_fd {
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
        }
        egui::ScrollArea::vertical().id_salt("sim_tl").show(ui, |ui| {
            let (resp, p) = ui.allocate_painter(egui::vec2(ui.available_width(), h), Sense::click_and_drag());
            let r = resp.rect;
            let x0 = r.left() + label_w;
            let w = (r.width() - label_w - 8.0).max(10.0);
            let fw = w / n as f32;
            let tx = |i: usize| x0 + i as f32 * fw;
            p.rect_filled(r, 0.0, Color32::from_gray(24));
            let tick = tick_step(n, fw);
            let mut fr_i = 0;
            while fr_i < n {
                let x = tx(fr_i);
                p.line_segment([egui::pos2(x, r.top()), egui::pos2(x, r.bottom())], Stroke::new(1.0_f32, Color32::from_gray(38)));
                p.text(egui::pos2(x + 2.0, r.top() + 1.0), egui::Align2::LEFT_TOP, format!("{}", fr_i + 1), egui::FontId::monospace(10.0), Color32::GRAY);
                fr_i += tick;
            }
            let row_y = |ri: usize| r.top() + (ri as f32 + 1.0) * row_h;
            for ri in 0..rows {
                let y = row_y(ri);
                if ri % 2 == 1 {
                    p.rect_filled(egui::Rect::from_min_size(egui::pos2(r.left(), y), egui::vec2(r.width(), row_h)), 0.0, Color32::from_gray(28));
                }
                let name = if ri < fixed.len() { fixed[ri].to_string() } else { lanes[ri - fixed.len()].1.clone() };
                let lr = egui::Rect::from_min_max(egui::pos2(r.left() + 4.0, y), egui::pos2(x0 - 4.0, y + row_h));
                fit_label(&p, lr, name, 11.0, Color32::from_gray(200));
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
                fit_label(&p, rc.shrink2(egui::vec2(3.0, 0.0)), k.trim_start_matches("AM_").to_string(), 10.0, Color32::WHITE);
            }
            for (j, (i, len, k)) in runs(&|f: &sim::Frame| f.step.map(|s| format!("{s}  {}", f.row))).into_iter().enumerate() {
                let rc = cell(i, 1, len);
                p.rect_filled(rc, 2.0, palette[(j + 2) % palette.len()]);
                fit_label(&p, rc.shrink2(egui::vec2(3.0, 0.0)), k, 10.0, Color32::WHITE);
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
            // loop range
            if self.sim_loop.set {
                let (a, b) = (self.sim_loop.a.min(n - 1), self.sim_loop.b.min(n - 1));
                let col = if self.sim_loop.on { Color32::from_rgb(90, 200, 120) } else { Color32::from_gray(110) };
                p.rect_filled(egui::Rect::from_min_max(egui::pos2(tx(a), r.top()), egui::pos2(tx(b + 1), r.bottom())), 0.0, col.gamma_multiply(0.16));
                for x in [tx(a), tx(b + 1)] {
                    p.line_segment([egui::pos2(x, r.top()), egui::pos2(x, r.bottom())], Stroke::new(2.0_f32, col));
                }
            }
            // cursor
            let x = tx(cur) + fw * self.sim_f.fract();
            p.line_segment([egui::pos2(x, r.top()), egui::pos2(x, r.bottom())], Stroke::new(1.5_f32, Color32::WHITE));
            if let Some(pos) = resp.interact_pointer_pos() {
                let at = ((pos.x - x0) / fw).floor().clamp(0.0, n as f32 - 1.0);
                if pos.x >= x0 && resp.dragged() && ui.input(|i| i.modifiers.shift) {
                    // Shift + drag: the loop, from where the drag began to here
                    let from = resp.drag_started().then_some(at).or_else(|| ui.memory(|m| m.data.get_temp::<usize>(egui::Id::new("loop_from")).map(|v| v as f32))).unwrap_or(at);
                    ui.memory_mut(|m| m.data.insert_temp(egui::Id::new("loop_from"), from as usize));
                    self.sim_loop.set_range(from as usize, at as usize);
                } else if pos.x >= x0 && (resp.clicked() || resp.dragged()) {
                    seek = Some(at);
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

/// frames between the timeline's frame numbers: the smallest of 1, 2, 5, 10, 20, 50, ... that leaves room for a
/// number as wide as the run's last one (labels never overlap at any width)
pub(crate) fn tick_step(n: usize, fw: f32) -> usize {
    let need = 6.5 * (n.max(1).to_string().len() as f32) + 6.0; // monospace 10: ~6 px a digit, plus a gap
    let mut step = 1usize;
    for m in [2, 5, 2].iter().cycle() {
        if step as f32 * fw >= need || step >= n.max(1) {
            return step.min(n.max(1));
        }
        step *= m;
    }
    unreachable!()
}

/// a label inside `rc`: cut to its width with "…", and left out when not even one letter fits, so a short bar's
/// name never runs into the next bar (and a long lane name never into the frames)
pub(crate) fn fit_label(p: &egui::Painter, rc: egui::Rect, text: String, size: f32, c: Color32) {
    if rc.width() < size {
        return;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text, egui::FontId::proportional(size), c);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rc.width());
    let g = p.layout_job(job);
    p.galley(egui::pos2(rc.left(), rc.center().y - g.size().y / 2.0), g, c);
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
    // the mesh faces +Y: turned onto the dummy's facing (toward the attacker's start, -Y, until a reaction turns it)
    let yaw = if d.face.length() > 0.5 { (-d.face.x).atan2(d.face.y) } else { std::f32::consts::PI };
    let off = Mat4::from_translation(d.pos) * Mat4::from_rotation_z(yaw) * Mat4::from_translation(-root);
    for m in pose.iter_mut() {
        *m = off * *m;
    }
    pose
}

#[cfg(test)]
mod label_tests {
    use super::tick_step;

    #[test]
    fn frame_numbers_never_overlap() {
        for n in [1usize, 9, 60, 230, 999, 4000] {
            for fw in [0.2f32, 1.0, 2.6, 4.0, 12.0, 40.0] {
                let s = tick_step(n, fw);
                assert!(s >= 1 && s <= n.max(1), "n {n} fw {fw}: {s}");
                // room for the widest number, unless one number is all there is
                let need = 6.5 * n.to_string().len() as f32 + 6.0;
                assert!(s as f32 * fw >= need || s >= n, "n {n} fw {fw}: {s}");
            }
        }
        // the same spacing as before where it fit: 10 on a short run at ~4 px a frame
        assert_eq!(tick_step(230, 4.0), 10);
        assert_eq!(tick_step(60, 40.0), 1);
    }
}

/// loop points on the Training stage's run: the playhead wraps from the out frame back to the in frame, so a part
/// (jab 3 of a combo, a frame range) plays over and over while its values are edited. Frames are 0-based indexes into the
/// run. A run is a fixed list of frames, replayed: going back to the in frame restores exactly what the run had there (the
/// fighter, the dummy, the script's events and the montage time are all in the frame), and an edit re-runs the whole script
/// from frame 1 in the background, so the next pass shows the new run.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SimLoop {
    pub on: bool,
    pub set: bool,
    pub a: usize,
    pub b: usize,
}

impl SimLoop {
    /// the frames looped (in, out inclusive), cut to a run of `n` frames: None when off, unset or no frames
    pub fn range(&self, n: usize) -> Option<(usize, usize)> {
        if !self.on || !self.set || n == 0 {
            return None;
        }
        let b = self.b.min(n - 1);
        Some((self.a.min(b), b))
    }

    /// the playhead after `adv` more frames: wraps from past the out frame to the in frame (carrying the part of a frame
    /// that went over), else from past the run's end to its start
    pub fn advance(&self, f: f32, adv: f32, n: usize) -> f32 {
        let f = f + adv;
        if let Some((a, b)) = self.range(n) {
            let end = (b + 1) as f32;
            if f >= end {
                return a as f32 + (f - end).rem_euclid(end - a as f32);
            }
        }
        if f >= n as f32 {
            0.0
        } else {
            f
        }
    }

    pub fn set_range(&mut self, a: usize, b: usize) {
        (self.a, self.b, self.set, self.on) = (a.min(b), a.max(b), true, true);
    }
}

/// the frames of the part around `cur`: the run of frames with the same key (a montage, a DB step) that no montage restart
/// (`mframe` back at 1) cuts, as the timeline's rows draw them
pub fn part_around(keys: &[Option<String>], mframe: &[u32], cur: usize) -> Option<(usize, usize)> {
    let k = keys.get(cur)?.as_ref()?;
    let same = |i: usize| keys.get(i).is_some_and(|x| x.as_ref() == Some(k));
    let (mut a, mut b) = (cur, cur);
    while a > 0 && same(a - 1) && mframe[a] != 1 {
        a -= 1;
    }
    while same(b + 1) && mframe[b + 1] != 1 {
        b += 1;
    }
    Some((a, b))
}

#[cfg(test)]
mod loop_tests {
    use super::*;

    #[test]
    fn playhead_wraps_to_the_in_frame_and_repeats() {
        let mut l = SimLoop::default();
        // off: the whole run, back to 0 at its end
        assert_eq!(l.advance(9.5, 1.0, 10), 0.0);
        l.set_range(3, 5);
        assert_eq!(l.range(10), Some((3, 5)));
        // past frame 5 -> back to 3, keeping the part of a frame that went over
        let w = l.advance(5.75, 0.5, 10);
        assert!((w - 3.25).abs() < 1e-5, "{w}");
        // many ticks of 0.37 frames: the playhead only ever shows frames 3..=5, and each pass shows the same ones
        let (mut f, mut seen) = (4.0_f32, Vec::new());
        for _ in 0..200 {
            f = l.advance(f, 0.37, 10);
            assert!((3.0..6.0).contains(&f), "{f}");
            seen.push(f as usize);
        }
        assert!(seen.windows(2).all(|w| w[1] == w[0] || w[1] == w[0] + 1 || (w[0] == 5 && w[1] == 3)));
        assert!(seen.iter().filter(|&&x| x == 3).count() > 10);
    }

    #[test]
    fn range_follows_a_re_run() {
        let mut l = SimLoop::default();
        l.set_range(40, 20);
        assert_eq!((l.a, l.b), (20, 40));
        // an edit re-runs the move and the run is shorter: the loop is cut to it, never out of range
        assert_eq!(l.range(30), Some((20, 29)));
        assert_eq!(l.range(10), Some((9, 9)));
        assert_eq!(l.range(0), None);
        let w = l.advance(9.2, 1.0, 10);
        assert!((w - 9.2).abs() < 1e-4, "{w}");
        l.on = false;
        assert_eq!(l.range(30), None);
    }

    #[test]
    fn part_around_stops_at_a_montage_restart() {
        let k = |s: &str| Some(s.to_string());
        // frames: jab1 x3, jab2 x2 (a restart at its first frame), jab2 again x2 (the same montage restarted), no montage
        let keys = vec![k("a"), k("a"), k("a"), k("b"), k("b"), k("b"), k("b"), None];
        let mf = vec![1, 2, 3, 1, 2, 1, 2, 0];
        assert_eq!(part_around(&keys, &mf, 1), Some((0, 2)));
        assert_eq!(part_around(&keys, &mf, 4), Some((3, 4)));
        assert_eq!(part_around(&keys, &mf, 5), Some((5, 6)));
        assert_eq!(part_around(&keys, &mf, 7), None);
    }
}
