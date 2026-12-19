//! Full > "Edit Lua...": the move's Lua (ActionAttack<move>.lua) in a code window. Save writes the project's copy
//! (`<project>/lua/...`, the one --lua and steps +/- make), which the training stage runs and export ships; "Back to
//! the game's" drops that copy. Saves go through the project's undo like every other edit.
use crate::{data, import, App, Fighter};
use egui::text::{CCursor, CCursorRange, LayoutJob};
use egui::{Color32, FontId, TextFormat};
use std::path::PathBuf;

/// the open Lua window; kept when closed so unsaved text comes back on reopen (same fighter and move)
pub struct LuaEdit {
    pl: String,
    attack: String,
    pub open: bool,
    /// the project's copy (written on save)
    path: PathBuf,
    /// what's on disk now: the project's copy, else the game's (mods / a Deluxe clone's base)
    disk: String,
    /// the game's own, for "same as the game's" and Back to the game's
    game: Option<String>,
    text: String,
    check: Check,
    checked: String,
    /// line to scroll to (1-based) on the next frame
    goto: Option<usize>,
    polled: f64,
}

#[derive(Default, PartialEq, Debug)]
pub struct Check {
    /// (line, message) when the text doesn't compile
    pub syntax: Option<(usize, String)>,
    /// (line, why): anim keys not in the fighter's table, dx keys where the game can't play them
    pub lints: Vec<(usize, String)>,
}

fn rel(pl: &str, attack: &str) -> String {
    format!("{}/Script/Character/Player/{pl}/Battle/Action/Attack/ActionAttack{attack}.lua", import::C)
}

/// the game's copy of the move's Lua: the fighter's script roots (mods, then the game) without the project's
fn game_lua(f: &Fighter, a: &data::Attack, own_dir: &std::path::Path) -> Option<String> {
    let whos: Vec<&str> = std::iter::once(f.pl.as_str()).chain(f.clone_base.as_deref()).collect();
    f.script_roots.iter().filter(|r| r.as_path() != own_dir).flat_map(|r| whos.iter().map(move |w| r.join(rel(w, &a.name)))).find_map(|c| std::fs::read(c).ok()).map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// compile `text` (not run) and lint it: anim keys (`...AnimationId::<key>`) the fighter's table lacks, and the dx
/// rules export warns about. `keys`: the fighter's anim table keys
pub fn check(text: &str, name: &str, keys: &dyn Fn(&str) -> bool) -> Check {
    // the game's files start with a UTF-8 BOM, which Lua's own loader doesn't take (the game's skips it)
    let code = text.strip_prefix('\u{feff}').unwrap_or(text);
    let syntax = match mlua::Lua::new().load(code).set_name(format!("={name}")).into_function() {
        Ok(_) => None,
        Err(e) => {
            let m = e.to_string();
            // "<name>:<line>: <msg>"
            let rest = m.split_once(&format!("{name}:")).map(|x| x.1).unwrap_or(&m);
            let (ln, msg) = rest.split_once(':').and_then(|(l, r)| l.trim().parse::<usize>().ok().map(|l| (l, r.trim().to_string()))).unwrap_or((0, m.clone()));
            Some((ln, msg.lines().next().unwrap_or("").to_string()))
        }
    };
    let mut lints = Vec::new();
    for (i, l) in text.lines().enumerate() {
        let code = strip_comment(l);
        let mut s = code;
        while let Some(p) = s.find("AnimationId::") {
            let k: String = s[p + 13..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            if !k.is_empty() && !keys(&k) {
                lints.push((i + 1, format!("anim key {k} isn't in this fighter's anim table (the game plays nothing)")));
            }
            s = &s[p + 13..];
        }
    }
    lints.extend(crate::steps::dx_lint(text));
    lints.sort_by_key(|x| x.0);
    Check { syntax, lints }
}

/// a line without its `--` comment (quotes respected)
fn strip_comment(l: &str) -> &str {
    let b = l.as_bytes();
    let mut q: Option<u8> = None;
    let mut i = 0;
    while i < b.len() {
        match (q, b[i]) {
            (Some(_), b'\\') => i += 1,
            (Some(c), x) if x == c => q = None,
            (None, b'"' | b'\'') => q = Some(b[i]),
            (None, b'-') if b.get(i + 1) == Some(&b'-') => return &l[..i],
            _ => {}
        }
        i += 1;
    }
    l
}

/// `function <name>(` lines: (line, name)
pub fn functions(text: &str) -> Vec<(usize, String)> {
    text.lines()
        .enumerate()
        .filter_map(|(i, l)| {
            let t = l.trim_start().strip_prefix("local ").unwrap_or(l.trim_start());
            let n = t.strip_prefix("function ")?.split('(').next()?.trim();
            (!n.is_empty()).then(|| (i + 1, n.to_string()))
        })
        .collect()
}

const KEYWORDS: [&str; 22] = [
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "goto", "if", "in", "local", "nil", "not", "or", "repeat", "return", "then",
    "true", "until", "while",
];

/// Lua colouring: comments, strings, numbers, keywords (block comments / long strings included)
pub fn highlight(text: &str, font: FontId, dark: bool) -> LayoutJob {
    let (plain, kw, st, cm, num) = if dark {
        (Color32::from_gray(215), Color32::from_rgb(200, 140, 230), Color32::from_rgb(160, 210, 130), Color32::from_gray(120), Color32::from_rgb(230, 180, 110))
    } else {
        (Color32::from_gray(30), Color32::from_rgb(130, 40, 170), Color32::from_rgb(40, 120, 30), Color32::from_gray(130), Color32::from_rgb(170, 90, 0))
    };
    let mut job = LayoutJob::default();
    let fmt = |c: Color32| TextFormat { font_id: font.clone(), color: c, ..Default::default() };
    let b = text.as_bytes();
    let mut i = 0;
    let push = |job: &mut LayoutJob, from: usize, to: usize, c: Color32| job.append(&text[from..to], 0.0, fmt(c));
    while i < b.len() {
        let s = i;
        let c = b[i];
        if c == b'-' && b.get(i + 1) == Some(&b'-') {
            if text[i + 2..].starts_with("[[") {
                i = text[i + 4..].find("]]").map(|e| i + 4 + e + 2).unwrap_or(b.len());
            } else {
                i = text[i..].find('\n').map(|e| i + e).unwrap_or(b.len());
            }
            push(&mut job, s, i, cm);
        } else if c == b'[' && b.get(i + 1) == Some(&b'[') {
            i = text[i + 2..].find("]]").map(|e| i + 2 + e + 2).unwrap_or(b.len());
            push(&mut job, s, i, st);
        } else if c == b'"' || c == b'\'' {
            i += 1;
            while i < b.len() && b[i] != c && b[i] != b'\n' {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i = (i + 1).min(b.len());
            push(&mut job, s, i, st);
        } else if c.is_ascii_digit() {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'.') {
                i += 1;
            }
            push(&mut job, s, i, num);
        } else if c.is_ascii_alphabetic() || c == b'_' {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            push(&mut job, s, i, if KEYWORDS.contains(&&text[s..i]) { kw } else { plain });
        } else {
            // up to the next token start (keeps multi-byte chars whole)
            i += 1;
            while i < b.len() && !(b[i].is_ascii_alphanumeric() || matches!(b[i], b'_' | b'"' | b'\'' | b'-' | b'[')) {
                i += 1;
            }
            while !text.is_char_boundary(i) {
                i += 1;
            }
            push(&mut job, s, i, plain);
        }
    }
    job
}

impl App {
    /// open (or bring back) the Lua window for the open move
    pub(crate) fn lua_open(&mut self, f: &Fighter, a: &data::Attack) {
        if self.lua_edit.as_ref().is_some_and(|e| e.pl == f.pl && e.attack == a.name) {
            self.lua_edit.as_mut().unwrap().open = true;
            return;
        }
        let path = self.project.lua_dir().join(rel(&f.pl, &a.name));
        let game = game_lua(f, a, &self.project.lua_dir());
        let disk = std::fs::read_to_string(&path).ok().or_else(|| game.clone());
        let Some(disk) = disk else {
            self.status = format!("no ActionAttack{}.lua found for {}", a.name, f.pl);
            return;
        };
        let mut text = disk.clone();
        // MS_AUTOSHOT_LUA=<line>[:<text>]: go to that line; <text> replaces the line (unsaved), to show the checks
        let shot = std::env::var("MS_AUTOSHOT_LUA").ok();
        let (goto, put) = match shot.as_deref().map(|v| v.split_once(':').unwrap_or((v, ""))) {
            Some((l, t)) => (l.parse::<usize>().ok().filter(|l| *l > 0), t.to_string()),
            None => (None, String::new()),
        };
        if let (Some(ln), false) = (goto, put.is_empty()) {
            text = text.lines().enumerate().map(|(i, l)| if i + 1 == ln { put.as_str() } else { l }).collect::<Vec<_>>().join("\n") + "\n";
        }
        self.lua_edit = Some(LuaEdit { pl: f.pl.clone(), attack: a.name.clone(), open: true, path, text, disk, game, check: Check::default(), checked: String::new(), goto, polled: 0.0 });
    }

    pub(crate) fn lua_window(&mut self, ctx: &egui::Context) {
        let Some(e) = self.lua_edit.as_mut() else { return };
        if !e.open {
            return;
        }
        let f = self.fighter.clone();
        let own = e.path.is_file();
        // the copy changed on disk (steps +/-, undo, --lua): follow it when nothing is typed
        let now = ctx.input(|i| i.time);
        if now - e.polled > 1.0 {
            e.polled = now;
            let d = std::fs::read_to_string(&e.path).ok().or_else(|| e.game.clone()).unwrap_or_default();
            if d != e.disk {
                if e.text == e.disk {
                    e.text = d.clone();
                }
                e.disk = d;
            }
        }
        if e.checked != e.text {
            let name = format!("ActionAttack{}.lua", e.attack);
            e.check = match &f {
                Some(f) if f.pl == e.pl => check(&e.text, &name, &|k| f.table.contains_key(k)),
                _ => check(&e.text, &name, &|_| true),
            };
            e.checked = e.text.clone();
        }
        let unsaved = e.text != e.disk;
        let mut open = true;
        let (mut save, mut drop_copy) = (false, false);
        let title = format!("Lua: ActionAttack{}.lua{}", e.attack, if unsaved { " *" } else { "" });
        egui::Window::new(title).id(egui::Id::new("lua_edit")).open(&mut open).default_size([760.0, 620.0]).resizable(true).show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                let state = if !own {
                    "the game's (Save makes the project's copy)"
                } else if e.game.as_deref() == Some(e.disk.as_str()) {
                    "project copy, same as the game's"
                } else {
                    "project copy, edited"
                };
                ui.label(egui::RichText::new(format!("{} · {state}", e.pl)).weak());
                let fns = functions(&e.text);
                egui::ComboBox::from_id_salt("lua_fns").selected_text("Go to function").width(220.0).show_ui(ui, |ui| {
                    for (ln, n) in &fns {
                        if ui.selectable_label(false, n).clicked() {
                            e.goto = Some(*ln);
                        }
                    }
                });
            });
            ui.horizontal(|ui| {
                let can = !e.check.syntax.is_some() && unsaved;
                if ui.add_enabled(can, egui::Button::new("Save")).on_hover_text("Ctrl+S: write the project's copy; the training stage reruns and export ships it").clicked() {
                    save = true;
                }
                if ui.add_enabled(unsaved, egui::Button::new("Discard")).on_hover_text("back to what's saved").clicked() {
                    e.text = e.disk.clone();
                }
                if own && ui.button("Back to the game's").on_hover_text("drop the project's copy of this Lua (Ctrl+Z brings it back)").clicked() {
                    drop_copy = true;
                }
            });
            match &e.check.syntax {
                Some((ln, m)) => {
                    if ui.link(egui::RichText::new(format!("line {ln}: {m} (Save is off until it compiles)")).color(Color32::from_rgb(230, 110, 90))).clicked() {
                        e.goto = Some(*ln);
                    }
                }
                None => {
                    ui.label(egui::RichText::new("compiles").weak().small());
                }
            }
            for (ln, why) in e.check.lints.iter().take(6) {
                if ui.link(egui::RichText::new(format!("line {ln}: {why}")).color(Color32::YELLOW).small()).clicked() {
                    e.goto = Some(*ln);
                }
            }
            if e.check.lints.len() > 6 {
                ui.label(egui::RichText::new(format!("{} more warnings", e.check.lints.len() - 6)).weak().small());
            }
            ui.separator();
            let font = egui::TextStyle::Monospace.resolve(ui.style());
            let dark = ui.visuals().dark_mode;
            let id = egui::Id::new("lua_edit_text");
            // the jump target: the cursor to the line's start, the scroll to it after the layout below
            let goto = e.goto.take().map(|ln| e.text.lines().take(ln.saturating_sub(1)).map(|l| l.chars().count() + 1).sum::<usize>());
            if let Some(idx) = goto {
                let mut st = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
                st.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(idx))));
                st.store(ctx, id);
                ctx.memory_mut(|m| m.request_focus(id));
            }
            egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    // the line numbers are painted per laid-out row (rows with Japanese text are taller)
                    let digits = e.text.lines().count().max(1).to_string().len().max(3) as f32;
                    let gutter = digits * ui.fonts_mut(|f| f.glyph_width(&font, '0')) + 10.0;
                    ui.add_space(gutter);
                    let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, wrap: f32| {
                        let mut job = highlight(buf.as_str(), font.clone(), dark);
                        job.wrap.max_width = wrap;
                        ui.fonts_mut(|f| f.layout_job(job))
                    };
                    let out = egui::TextEdit::multiline(&mut e.text).id(id).code_editor().desired_width(f32::INFINITY).lock_focus(true).layouter(&mut layouter).show(ui);
                    let (x, mut n, mut new_line) = (out.galley_pos.x - 8.0, 0usize, true);
                    let clip = ui.clip_rect();
                    for r in &out.galley.rows {
                        if new_line {
                            n += 1;
                            let y = out.galley_pos.y + r.pos.y;
                            if y + 30.0 >= clip.top() && y - 30.0 <= clip.bottom() {
                                ui.painter().text(egui::pos2(x, y), egui::Align2::RIGHT_TOP, n.to_string(), font.clone(), Color32::from_gray(110));
                            }
                        }
                        new_line = r.ends_with_newline;
                    }
                    if let Some(idx) = goto {
                        let r = out.galley.pos_from_cursor(CCursor::new(idx)).translate(out.galley_pos.to_vec2());
                        ui.scroll_to_rect(r, Some(egui::Align::Center));
                    }
                });
            });
            if ui.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::S))) && e.check.syntax.is_none() && unsaved {
                save = true;
            }
        });
        e.open = open;
        if save {
            let r = e.path.parent().map(std::fs::create_dir_all).unwrap_or(Ok(())).and_then(|_| std::fs::write(&e.path, &e.text));
            match r {
                Ok(()) => {
                    e.disk = e.text.clone();
                    self.status = format!("ActionAttack{}.lua saved to the project", e.attack);
                    self.dirty = true;
                    self.reload = true;
                }
                Err(err) => self.status = format!("Lua save failed: {err}"),
            }
        }
        if drop_copy {
            let _ = std::fs::remove_file(&e.path);
            let g = e.game.clone().unwrap_or_default();
            e.text = g.clone();
            e.disk = g;
            self.status = format!("ActionAttack{}.lua: back to the game's", e.attack);
            self.dirty = true;
            self.reload = true;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn check_finds_syntax_keys_and_functions() {
        let src = "-- step 1\nfunction ActionAttackMelee_Ground_1()\n  Attack.PlayAnimation(\"EPl001TestAnimationId::at001_A\") -- \"EPl001TestAnimationId::nope\"\n  Attack.PlayAnimation(\"EPl001TestAnimationId::at099_B\")\nend\nlocal function helper(x)\n  return x\nend\n";
        let keys = |k: &str| k == "at001_A";
        let c = super::check(src, "T.lua", &keys);
        assert_eq!(c.syntax, None);
        assert_eq!(c.lints.len(), 1, "{:?}", c.lints);
        assert_eq!(c.lints[0].0, 4);
        assert!(c.lints[0].1.contains("at099_B"));
        assert_eq!(super::functions(src), vec![(2, "ActionAttackMelee_Ground_1".to_string()), (6, "helper".to_string())]);
        let bad = super::check("function f()\n  if x then\n    y()\nend\n", "T.lua", &keys);
        let (ln, m) = bad.syntax.expect("a missing end doesn't compile");
        assert!(ln >= 4, "{ln} {m}");
        // the highlighter keeps every byte, multi-byte text included
        let t = "-- コメント\nlocal s = \"文字\" .. [[x]] + 1.5\n";
        let job = super::highlight(t, egui::FontId::monospace(12.0), true);
        assert_eq!(job.text, t);
    }
}
