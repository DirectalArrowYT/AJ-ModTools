//! Play tab: the training stage played live. A background thread runs the same Lua sim as the Training stage tab
//! (sim::run with live hooks), paced to 60 fps, with the pad (gilrs) or the keyboard pressing the buttons. Each
//! button press starts the move it maps to; a press inside an open cancel window (ANS_AttackCancelFlag whose
//! CancelParam names the move, and whose pattern the hits so far allow) cancels into it. Every move starts from the
//! project as it is then, so panel edits apply on the next move.

use crate::dummy::Hit;
use crate::sim::{self, Frame, Loaded, LiveHooks, LiveIn, DT};
use crate::{Fighter, Msg};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// the buttons a move can be bound to (AJ's pad layout: Attack, Quirk 1, Quirk 2; Up and Guard change the move)
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Buttons {
    pub attack: bool,
    pub quirk1: bool,
    pub quirk2: bool,
    pub guard: bool,
    pub up: bool,
    /// walk, -1..1 (forward = toward the dummy)
    pub walk: f32,
}

impl Buttons {
    fn or(self, o: Buttons) -> Buttons {
        Buttons {
            attack: self.attack || o.attack,
            quirk1: self.quirk1 || o.quirk1,
            quirk2: self.quirk2 || o.quirk2,
            guard: self.guard || o.guard,
            up: self.up || o.up,
            walk: if self.walk.abs() > o.walk.abs() { self.walk } else { o.walk },
        }
    }
    /// which of the three move buttons is down (0 attack, 1 quirk 1, 2 quirk 2)
    fn face(&self, i: usize) -> bool {
        [self.attack, self.quirk1, self.quirk2][i]
    }
}

/// the move a face button gives with the modifiers held (the move list's inputs: Up + Quirk 1 = ExUnique1,
/// Guard + Quirk 2 = PlusUltra1, ...)
pub fn move_for(face: usize, up: bool, guard: bool) -> &'static str {
    match (face, up, guard) {
        (0, _, true) => "Unguardable",
        (1, _, true) => "GuardCancel",
        (2, _, true) => "PlusUltra1",
        (0, true, _) => "ExMelee",
        (1, true, _) => "ExUnique1",
        (2, true, _) => "ExUnique2",
        (0, ..) => "Melee",
        (1, ..) => "Unique1",
        _ => "Unique2",
    }
}

/// what the UI shares with the session thread
pub struct Shared {
    pub keys: Mutex<Buttons>,
    pub project: Mutex<crate::project::Project>,
    pub opts: Mutex<sim::Opts>,
    pub stop: AtomicBool,
    /// a pad is connected (its name)
    pub pad: Mutex<Option<String>>,
    /// the distance to the dummy now, and what the session is doing
    pub gap: Mutex<f32>,
    pub status: Mutex<String>,
    /// frames since the session started
    pub t: std::sync::atomic::AtomicU32,
}

/// MS_AUTOSHOT_PLAY="<keys>@<from>-<to>,..." (keys J K L W S=shift A D, frames since the session started): scripted
/// input for tests, e.g. "J@10-12,J@30-32,K@70-72"
fn script() -> Vec<(Buttons, u32, u32)> {
    let Ok(v) = std::env::var("MS_AUTOSHOT_PLAY") else { return Vec::new() };
    v.split(',')
        .filter_map(|it| {
            let (k, r) = it.trim().split_once('@')?;
            let (a, b) = r.split_once('-').unwrap_or((r, r));
            let mut bt = Buttons::default();
            for c in k.chars() {
                match c.to_ascii_uppercase() {
                    'J' => bt.attack = true,
                    'K' => bt.quirk1 = true,
                    'L' => bt.quirk2 = true,
                    'W' => bt.up = true,
                    'S' => bt.guard = true,
                    'A' => bt.walk = -1.0,
                    'D' => bt.walk = 1.0,
                    _ => {}
                }
            }
            Some((bt, a.parse().ok()?, b.parse().ok()?))
        })
        .collect()
}

/// one frame of a live run, for the UI
pub struct Snap {
    pub attack: usize,
    /// the first frame of a new move: the UI starts a new run
    pub new_move: bool,
    pub frame: Frame,
    pub montages: Vec<Arc<Loaded>>,
    pub hits: Vec<Hit>,
    pub notes: Vec<String>,
}

pub struct Session {
    pub shared: Arc<Shared>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
    }
}

/// unmeasured: walking speed between moves (cm/s)
const WALK: f32 = 450.0;

struct Pad {
    g: Option<gilrs::Gilrs>,
}

impl Pad {
    fn read(&mut self, shared: &Shared) -> Buttons {
        let Some(g) = self.g.as_mut() else { return Buttons::default() };
        while g.next_event().is_some() {}
        let mut b = Buttons::default();
        let mut name = None;
        for (_, p) in g.gamepads() {
            if !p.is_connected() {
                continue;
            }
            use gilrs::{Axis, Button};
            name.get_or_insert_with(|| p.name().to_string());
            let lx = p.value(Axis::LeftStickX);
            let ly = p.value(Axis::LeftStickY);
            b = b.or(Buttons {
                attack: p.is_pressed(Button::West),
                quirk1: p.is_pressed(Button::North),
                quirk2: p.is_pressed(Button::East),
                guard: p.is_pressed(Button::RightTrigger) || p.is_pressed(Button::RightTrigger2),
                up: ly > 0.5 || p.is_pressed(Button::DPadUp),
                walk: if lx.abs() > 0.25 { lx } else if p.is_pressed(Button::DPadRight) { 1.0 } else if p.is_pressed(Button::DPadLeft) { -1.0 } else { 0.0 },
            });
        }
        *shared.pad.lock().unwrap() = name;
        b
    }
}

/// start a session for fighter `f` (the UI then gets Msg::Live per frame)
pub fn start(fm: crate::import::Fmcli, f: Arc<Fighter>, project: crate::project::Project, opts: sim::Opts, tx: std::sync::mpsc::Sender<Msg>, ctx: egui::Context) -> Session {
    let shared = Arc::new(Shared {
        keys: Mutex::new(Buttons::default()),
        project: Mutex::new(project),
        gap: Mutex::new(opts.target_dist),
        opts: Mutex::new(opts),
        stop: AtomicBool::new(false),
        pad: Mutex::new(None),
        status: Mutex::new("ready: press a move button".into()),
        t: Default::default(),
    });
    let sh = shared.clone();
    std::thread::spawn(move || {
        let mut pad = Pad { g: gilrs::Gilrs::new().ok() };
        if pad.g.is_none() {
            *sh.status.lock().unwrap() = "no gamepad support here (gilrs failed): keyboard only".into();
        }
        let tick = Duration::from_secs_f32(DT);
        let mut next = Instant::now();
        let pace = |next: &mut Instant| {
            sh.t.fetch_add(1, Ordering::SeqCst);
            *next += tick;
            let now = Instant::now();
            if *next > now {
                std::thread::sleep(*next - now);
            } else if now - *next > tick * 10 {
                // fell far behind (a slow move load): don't rush to catch up
                *next = now;
            }
        };
        let scr = script();
        let read = |pad: &mut Pad| -> Buttons {
            let t = sh.t.load(Ordering::SeqCst);
            let mut b = pad.read(&sh).or(*sh.keys.lock().unwrap());
            for (x, a, z) in &scr {
                if (*a..=*z).contains(&t) {
                    b = b.or(*x);
                }
            }
            b
        };
        let mut prev = Buttons::default();
        let mut pending: Option<usize> = None;
        let attack_index = |name: &str| f.attacks.iter().position(|a| a.name == name);
        while !sh.stop.load(Ordering::SeqCst) {
            // idle: walk, wait for a move button
            let start = match pending.take() {
                Some(a) => Some(a),
                None => {
                    pace(&mut next);
                    let b = read(&mut pad);
                    if b.walk != 0.0 {
                        let mut g = sh.gap.lock().unwrap();
                        *g = (*g - b.walk * WALK * DT).clamp(0.0, 3000.0);
                    }
                    let mut s = None;
                    for i in 0..3 {
                        if b.face(i) && !prev.face(i) {
                            let name = move_for(i, b.up, b.guard);
                            match attack_index(name) {
                                Some(a) => s = Some(a),
                                None => *sh.status.lock().unwrap() = format!("{} has no {name}", f.pl),
                            }
                        }
                    }
                    prev = b;
                    s
                }
            };
            let Some(ai) = start else { continue };
            let face = (0..3).find(|i| prev.face(*i)).unwrap_or(0);
            let project = sh.project.lock().unwrap().clone();
            let mut opts = sh.opts.lock().unwrap().clone();
            opts.target_dist = *sh.gap.lock().unwrap();
            opts.press = sim::Press::None;
            opts.max_frames = 900;
            *sh.status.lock().unwrap() = format!("playing {}", f.attacks[ai].name);
            if !scr.is_empty() {
                eprintln!("play: frame {} starts {} (gap {:.0} cm)", sh.t.load(Ordering::SeqCst), f.attacks[ai].name, opts.target_dist);
            }
            // the latest frame, for the cancel check and the gap after the move
            let last: std::cell::RefCell<Option<(Frame, Vec<Arc<Loaded>>, Vec<Hit>)>> = Default::default();
            let next_move: std::cell::Cell<Option<usize>> = Default::default();
            let first = std::cell::Cell::new(true);
            let pad_c = std::cell::RefCell::new(&mut pad);
            let prev_c = std::cell::Cell::new(prev);
            let next_c = std::cell::Cell::new(next);
            let input = |_fr: u32| -> Option<LiveIn> {
                // stopping, or a move is queued: end this run (the dummy's leftover reaction too)
                if sh.stop.load(Ordering::SeqCst) || next_move.get().is_some() {
                    return None;
                }
                let mut n = next_c.get();
                pace(&mut n);
                next_c.set(n);
                let b = read(&mut pad_c.borrow_mut());
                let p = prev_c.replace(b);
                let over = last.borrow().as_ref().is_none_or(|(f, ..)| f.anim.is_none() && f.n > 1);
                for i in 0..3 {
                    if !(b.face(i) && !p.face(i)) {
                        continue;
                    }
                    let name = move_for(i, b.up, b.guard);
                    let Some(to) = attack_index(name) else { continue };
                    let same = i == face && to == ai;
                    if !scr.is_empty() {
                        let l = last.borrow();
                        let d = l.as_ref().map(|(f, ms, h)| {
                            let m = f.anim.and_then(|i| ms.get(i));
                            let ws: Vec<String> = m.map(|m| m.notifies.iter().filter(|n| n.name.contains("Cancel")).map(|n| format!("{} {:.3}+{:.3} {}", n.name, n.t, n.dur, crate::roster::cancel_targets(&n.props).iter().map(|c| format!("{}({})", c.into, c.when)).collect::<Vec<_>>().join(","))).collect()).unwrap_or_default();
                            format!("f{} {} mt {:.3} hits {} {:?}", f.n, m.map(|m| m.key.clone()).unwrap_or_default(), f.mt, h.len(), ws)
                        });
                        eprintln!("play: press {name} at {:?}", d);
                    }
                    if over || (!same && cancel_ok(last.borrow().as_ref(), name)) {
                        next_move.set(Some(to));
                        return None;
                    }
                }
                Some(LiveIn { pressed: b.face(face) && !p.face(face), held: b.face(face) })
            };
            let emit = |fr: &Frame, ms: &[Arc<Loaded>], hits: &[Hit], notes: &[String]| {
                let _ = tx.send(Msg::Live(Box::new(Snap {
                    attack: ai,
                    new_move: first.replace(false),
                    frame: fr.clone(),
                    montages: ms.to_vec(),
                    hits: hits.to_vec(),
                    notes: notes.to_vec(),
                })));
                ctx.request_repaint();
                *last.borrow_mut() = Some((fr.clone(), ms.to_vec(), hits.to_vec()));
            };
            let hooks = LiveHooks { input: &input, emit: &emit };
            let r = crate::run_sim_live(&fm, &f, &project, ai, opts, &|_| {}, Some(&hooks));
            prev = prev_c.get();
            next = next_c.get();
            if let Err(e) = r {
                *sh.status.lock().unwrap() = format!("{}: {e:#}", f.attacks[ai].name);
            } else {
                *sh.status.lock().unwrap() = "ready: press a move button".into();
            }
            // the gap the move left (the next move starts with the dummy there; its state resets)
            if let Some((fr, ..)) = last.borrow().as_ref() {
                if let Some(d) = &fr.dummy {
                    *sh.gap.lock().unwrap() = (d.pos - fr.pos).dot(sim::FWD).clamp(0.0, 3000.0);
                }
            }
            pending = next_move.get();
        }
    });
    Session { shared }
}

/// the current frame is inside an ANS_AttackCancelFlag window naming `into`, and the hits so far allow its pattern
fn cancel_ok(last: Option<&(Frame, Vec<Arc<Loaded>>, Vec<Hit>)>, into: &str) -> bool {
    let Some((f, ms, hits)) = last else { return false };
    let Some(m) = f.anim.and_then(|i| ms.get(i)) else { return false };
    let t = f.mt;
    let landed = hits.iter().any(|h| !h.blocked);
    let blocked = hits.iter().any(|h| h.blocked);
    m.notifies.iter().filter(|n| !n.removed && n.name.starts_with("ANS_AttackCancelFlag") && n.t <= t + 1e-6 && n.t + n.dur > t).any(|n| {
        crate::roster::cancel_targets(&n.props).iter().any(|c| {
            c.into == into
                && match c.when {
                    "on hit" => landed || blocked,
                    "on hit, not blocked" => landed,
                    "on block" => blocked,
                    _ => true,
                }
        })
    })
}

/// the parity line for `pl` (simcheck::parity), computed once in the background; None while it runs
pub fn parity_line(pl: &str, ctx: &egui::Context) -> Option<String> {
    use std::collections::HashMap;
    static LINES: std::sync::OnceLock<Mutex<HashMap<String, Option<String>>>> = std::sync::OnceLock::new();
    let lines = LINES.get_or_init(Default::default);
    let mut m = lines.lock().unwrap();
    match m.get(pl) {
        Some(l) => l.clone(),
        None => {
            m.insert(pl.to_string(), None);
            let (pl, ctx) = (pl.to_string(), ctx.clone());
            std::thread::spawn(move || {
                let l = crate::simcheck::parity(&pl);
                lines.lock().unwrap().insert(pl, Some(l));
                ctx.request_repaint();
            });
            None
        }
    }
}
