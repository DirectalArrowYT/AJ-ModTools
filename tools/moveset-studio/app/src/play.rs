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
    /// A on the pad (research/commands-and-attacks.md)
    pub jump: bool,
    /// LB on the pad: the game's default dash binding (confirmed by the user, 2026-12-16)
    pub dash: bool,
    /// the right stick flicked (the game's dodge, user 2026-12-16: any direction): its direction along the line,
    /// -1 away .. 1 toward; 0 not flicked
    pub dodge: f32,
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
            jump: self.jump || o.jump,
            dash: self.dash || o.dash,
            dodge: if self.dodge.abs() > o.dodge.abs() { self.dodge } else { o.dodge },
        }
    }
    /// the pad for the sim's commands and lever, given the previous frame's
    fn live(&self, prev: &Buttons, face: Option<usize>) -> LiveIn {
        LiveIn {
            pressed: face.is_some_and(|f| self.face(f) && !prev.face(f)),
            held: face.is_some_and(|f| self.face(f)),
            guard: self.guard,
            jump: self.jump,
            jump_pressed: self.jump && !prev.jump,
            dash: self.dash,
            dash_pressed: self.dash && !prev.dash,
            lever: self.walk,
        }
    }
    /// which of the three move buttons is down (0 attack, 1 quirk 1, 2 quirk 2)
    fn face(&self, i: usize) -> bool {
        [self.attack, self.quirk1, self.quirk2][i]
    }
}

/// the move a face button gives with the modifiers held, as the game maps them (research/commands-and-attacks.md:
/// RB + X Unblockable, RB + Y Counter attack, RB + B Plus Ultra, stick + Y / B Quirk 3 / 4; stick + X is plain Melee)
pub fn move_for(face: usize, up: bool, guard: bool) -> &'static str {
    match (face, up, guard) {
        (0, _, true) => "Unguardable",
        (1, _, true) => "ExMelee",
        (2, _, true) => "PlusUltra1",
        (1, true, _) => "ExUnique1",
        (2, true, _) => "ExUnique2",
        (0, ..) => "Melee",
        (1, ..) => "Unique1",
        _ => "Unique2",
    }
}

/// what the session runs next: a move (index into Fighter::attacks) or a Common action (movement)
#[derive(Clone, Debug, PartialEq)]
enum Next {
    Attack(usize),
    Action(String),
}

/// the fighter's dash timings (ActionParam ダッシュ.地上, Common's ガード可能経過時間): the exe's Dash rule 0x1457d41a0
/// opens DashJump at ジャンプ可能経過時間, Guard at ガード可能経過時間, stopping (DashEnd) at 最短時間, and ends the dash at
/// 最長時間 unless it is held
#[derive(Clone, Copy, Debug)]
pub struct DashTimes {
    pub jump: f32,
    pub guard: f32,
    pub dodge: f32,
    pub min: f32,
    pub max: f32,
}

impl DashTimes {
    pub fn of(char_param: &serde_json::Value) -> Self {
        let g = &char_param["ダッシュ"]["地上"];
        let n = |v: &serde_json::Value, d: f32| v.as_str().and_then(|s| s.parse().ok()).or(v.as_f64().map(|x| x as f32)).unwrap_or(d);
        DashTimes { jump: n(&g["ジャンプ可能経過時間"], 0.0), guard: n(&g["ガード可能経過時間"], 0.0), dodge: n(&g["ドッジ可能経過時間"], 0.0), min: n(&g["最短時間"], 0.0), max: n(&g["最長時間"], f32::MAX) }
    }
}

/// the fighter's air jumps and air dashes per airtime (ActionParam 空中ジャンプ.回数, ダッシュ.空中.回数): the exe
/// compares used against max counters (0x1458e0f90 +0x108 < +0x10c, 0x1458e0f80 +0x114 < +0x11c). That the maxes
/// are these keys and the counts reset on landing is ours (not traced)
fn air_counts(char_param: &serde_json::Value) -> (u32, u32) {
    let n = |v: &serde_json::Value| v.as_str().and_then(|s| s.parse().ok()).or(v.as_u64().map(|x| x as u32)).unwrap_or(0);
    (n(&char_param["空中ジャンプ"]["回数"]), n(&char_param["ダッシュ"]["空中"]["回数"]))
}

/// where the current run is, for the input rules: its action time (s), the shifts its Lua opened, ReturnToNormal
#[derive(Clone, Debug, Default)]
pub struct At {
    pub t: f32,
    pub shifts: Vec<String>,
    pub normal: bool,
    /// air jumps / air dashes left in this airtime
    pub air_jump: bool,
    pub air_chase: bool,
    /// this jump press follows another within FASTFALL_TAP (the fast fall's double tap)
    pub double_tap: bool,
}

/// the fast fall's double tap (user, 2026-12-16: jump tapped twice in the air): the most frames between the two
/// presses. Ours: the window isn't read from the exe
const FASTFALL_TAP: u32 = 15;

/// the shifts an action opens when it begins, from the exe: every battle action's reset (vtable +0x2f8, 0x1457d1750:
/// all closed, then Attack, Damage, Guard open), then the action class's own (vtable +0x300; ActionIdle 0x1457d12b0,
/// ActionRun 0x1457f4000, ...). Parkour / SlideWalk / Hover shifts are left out. An attack (Lua cancels) or a state
/// not listed gets the reset's set
pub fn default_open(state: &str, id: &str) -> bool {
    let (add, close): (&[&str], &[&str]) = match state {
        "Idle" => (&["Run", "Dodge", "JumpBegin", "DashBegin"], &[]),
        "Run" => (&["RunEnd", "JumpBegin", "DashBegin", "Dodge"], &[]),
        "RunEnd" => (&["Run", "JumpBegin", "DashBegin", "Dodge"], &[]),
        "DashBegin" | "Dash" => (&[], &["Guard"]),
        "DashEnd" => (&["DashJumpBegin", "AirDashJumpBegin", "DashBegin", "Dodge"], &[]),
        "JumpBegin" => (&["Dodge", "AirDodge"], &["Guard", "Attack", "AirChaseBegin"]),
        "JumpRise" => (&["Dodge", "AirDodge"], &["DashBegin", "Guard"]),
        "JumpTop" | "JumpFall" => (&["AirJumpBegin", "Hover", "DashBegin", "Dodge", "AirDodge", "FastFall", "Guard"], &[]),
        "Land" => (&["Dodge", "AirDodge"], &["Attack"]),
        "Guard" => (&["JustGuard", "DashBegin", "Dodge"], &["Guard"]),
        "AirGuard" => (&["DashBegin", "FastFall", "JustGuard", "AirDodge"], &["Guard"]),
        "AirJumpBegin" => (&["DashBegin", "Dodge", "AirDodge", "FastFall"], &["Guard"]),
        "AirChaseBegin" => (&[], &["Guard", "Attack"]),
        // 0x1457d0a10 branches on a flag we don't know (0x145807620(+0x1df8, 1)): set, FastFall and AirDodge open;
        // clear, FastFall and Attack close. Ours: the first
        "AirChase" => (&["FastFall", "AirDodge"], &["Guard"]),
        "AirChaseEnd" => (&["AirJumpBegin", "AirChaseBegin", "AirDodge", "DashBegin"], &[]),
        "DashJumpBegin" => (&["Dodge", "AirDodge"], &["Guard", "Attack", "AirChaseBegin", "DashBegin"]),
        "DashJumpRise" => (&["Dodge", "AirDodge", "FastFall"], &["DashBegin", "Guard"]),
        "FastFall" => (&[], &["Attack", "AirGuard", "Guard", "JumpBegin", "AirJumpBegin", "AirDodge"]),
        "Dodge" | "AirDodge" => (&[], &["Attack", "AirChaseBegin", "DashBegin", "AirJumpBegin", "Guard"]),
        _ => (&[], &[]),
    };
    !close.contains(&id) && (add.contains(&id) || matches!(id, "Attack" | "Damage" | "Guard"))
}

/// the movement action an input starts from movement state `state`, as the exe's input dispatcher 0x1457b7e20 does
/// (calib/HIT_RULES.md "Movement input"): Guard (cmd Guard) > DashBegin (cmd Dash) > jump (cmd Jump) > Run (lever, on
/// the ground) > RunEnd (no lever), each only when the current action has that shift open: its defaults from the exe
/// (default_open), what its Lua opened (SetEnableActionToShift: JumpRise's JumpTop, DashEnd's Run), the Dash rule's
/// timings, and Land after its ReturnToNormal acting as Idle. In the air: AirGuard (Guard open), AirChaseBegin
/// (DashBegin open, an air dash left: 0x1457b9040), AirJumpBegin (AirJumpBegin open, an air jump left: 0x1457b8890).
/// Dodge (0x1457b9520): a right-stick flick where Dodge (ground) / AirDodge (air) is open, and in a dash from
/// ドッジ可能経過時間. FastFall: jump double-tapped in the air where FastFall is open (checked first, as the exe does).
/// Dodge's gauge cost and penalty interval aren't modelled
fn from_idle(b: &Buttons, p: &Buttons, state: &str, ground: bool, at: &At, dash: &DashTimes) -> Option<Next> {
    let a = |s: &str| Some(Next::Action(s.into()));
    let (jump, dashp, lever) = (b.jump && !p.jump, b.dash && !p.dash, b.walk.abs() > 0.25);
    let dodge = b.dodge != 0.0 && p.dodge == 0.0;
    // Land's ReturnToNormal (着地.通常行動不許可時間) hands over to Idle
    let state = if state == "Land" && at.normal { "Idle" } else { state };
    let open = |x: &str| at.shifts.iter().any(|s| s == x) || default_open(state, x);
    if !ground {
        return match state {
            _ if jump && at.double_tap && open("FastFall") => a("FastFall"),
            _ if b.guard && open("Guard") => a("AirGuard"),
            _ if dodge && open("AirDodge") => a("AirDodge"),
            _ if dashp && open("DashBegin") && at.air_chase => a("AirChaseBegin"),
            _ if jump && open("AirJumpBegin") && at.air_jump => a("AirJumpBegin"),
            "JumpRise" if !b.jump && open("JumpTop") => a("JumpTop"),
            _ => None,
        };
    }
    match state {
        "Dash" if b.guard && at.t >= dash.guard => a("Guard"),
        "Dash" if dodge && at.t >= dash.dodge => a("Dodge"),
        "Dash" if jump && at.t >= dash.jump => a("DashJumpBegin"),
        // released after the shortest time (held, the dash goes on: the exe ends it at 最長時間 only when not held)
        "Dash" if !b.dash && at.t >= dash.min => a("DashEnd"),
        "Dash" => None,
        _ if b.guard && open("Guard") => a("Guard"),
        _ if dodge && open("Dodge") => a("Dodge"),
        _ if dashp && open("DashBegin") => a("DashBegin"),
        _ if jump && open("JumpBegin") => a("JumpBegin"),
        _ if jump && open("DashJumpBegin") => a("DashJumpBegin"),
        _ if lever && open("Run") => a("Run"),
        _ if !lever && state == "Run" && open("RunEnd") => a("RunEnd"),
        _ => None,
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

/// MS_AUTOSHOT_PLAY="<keys>@<from>-<to>,..." (keys J K L W S=shift A D, U jump, I dash, O / P dodge away / toward,
/// frames since the session started): scripted
/// input for tests, e.g. "J@10-12,J@30-32,K@70-72"
/// the buttons a key string names: J attack, K quirk 1, L quirk 2, W up, S guard, A/D walk away/toward,
/// U or space jump, I dash, O/P dodge away/toward (MS_AUTOSHOT_PLAY and the Combo tab's script)
pub fn buttons_of(k: &str) -> Buttons {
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
            ' ' | 'U' => bt.jump = true,
            'I' => bt.dash = true,
            'O' => bt.dodge = -1.0,
            'P' => bt.dodge = 1.0,
            _ => {}
        }
    }
    bt
}

fn script() -> Vec<(Buttons, u32, u32)> {
    let Ok(v) = std::env::var("MS_AUTOSHOT_PLAY") else { return Vec::new() };
    v.split(',')
        .filter_map(|it| {
            let (k, r) = it.trim().split_once('@')?;
            let (a, b) = r.split_once('-').unwrap_or((r, r));
            let bt = buttons_of(k);
            Some((bt, a.parse().ok()?, b.parse().ok()?))
        })
        .collect()
}

/// one frame of a live run, for the UI
pub struct Snap {
    /// index into Fighter::attacks (usize::MAX for a movement action)
    pub attack: usize,
    /// a movement action's name (DashBegin, Run, JumpRise, ...)
    pub action: Option<String>,
    /// the first frame of a new move: the UI starts a new run
    pub new_move: bool,
    /// the session frame (one-based, counted from the session's start, idle frames included)
    pub t: u32,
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
            let (rx, ry) = (p.value(Axis::RightStickX), p.value(Axis::RightStickY));
            // a flick: the stick pushed most of the way. Along the line: its x; straight up / down has no part along
            // the sim's one line, taken as away (ours: the ground dodge's anim is the back one, co062_JustAvoidB)
            let dodge = if rx.hypot(ry) > 0.7 { if rx.abs() > 0.3 { rx.signum() } else { -1.0 } } else { 0.0 };
            b = b.or(Buttons {
                attack: p.is_pressed(Button::West),
                quirk1: p.is_pressed(Button::North),
                quirk2: p.is_pressed(Button::East),
                guard: p.is_pressed(Button::RightTrigger) || p.is_pressed(Button::RightTrigger2),
                up: ly > 0.5 || p.is_pressed(Button::DPadUp),
                walk: if lx.abs() > 0.25 { lx } else if p.is_pressed(Button::DPadRight) { 1.0 } else if p.is_pressed(Button::DPadLeft) { -1.0 } else { 0.0 },
                jump: p.is_pressed(Button::South),
                dash: p.is_pressed(Button::LeftTrigger),
                dodge,
            });
        }
        *shared.pad.lock().unwrap() = name;
        b
    }
}

fn new_shared(project: crate::project::Project, opts: sim::Opts) -> Shared {
    Shared {
        keys: Mutex::new(Buttons::default()),
        project: Mutex::new(project),
        gap: Mutex::new(opts.target_dist),
        opts: Mutex::new(opts),
        stop: AtomicBool::new(false),
        pad: Mutex::new(None),
        status: Mutex::new("ready: press a move button".into()),
        t: Default::default(),
    }
}

/// start a session for fighter `f` (the UI then gets Msg::Live per frame)
pub fn start(fm: crate::import::Fmcli, f: Arc<Fighter>, project: crate::project::Project, opts: sim::Opts, tx: std::sync::mpsc::Sender<Msg>, ctx: egui::Context) -> Session {
    let shared = Arc::new(new_shared(project, opts));
    let sh = shared.clone();
    std::thread::spawn(move || {
        session(&fm, &f, &sh, None, &|snap| {
            let _ = tx.send(Msg::Live(Box::new(snap)));
            ctx.request_repaint();
        });
    });
    Session { shared }
}

/// a scripted session (the Combo tab): the same session as Play, fed only by `script` ((buttons, from, to) on
/// session frames), unpaced, until session frame `end`; every frame it makes
pub fn run_script(fm: &crate::import::Fmcli, f: &Arc<Fighter>, project: crate::project::Project, opts: sim::Opts, script: Vec<(Buttons, u32, u32)>, end: u32) -> Vec<Snap> {
    let sh = Arc::new(new_shared(project, opts));
    let out = std::cell::RefCell::new(Vec::new());
    session(fm, f, &sh, Some((script, end)), &|snap| out.borrow_mut().push(snap));
    out.into_inner()
}

/// the session loop: `scripted` = (script, last frame): no pad, keyboard or pacing; None: live (pad + keyboard,
/// paced to 60 fps, MS_AUTOSHOT_PLAY's script on top)
fn session(fm: &crate::import::Fmcli, f: &Arc<Fighter>, sh: &Arc<Shared>, scripted: Option<(Vec<(Buttons, u32, u32)>, u32)>, sink: &dyn Fn(Snap)) {
    {
        let mut pad = Pad { g: if scripted.is_some() { None } else { gilrs::Gilrs::new().ok() } };
        if pad.g.is_none() && scripted.is_none() {
            *sh.status.lock().unwrap() = "no gamepad support here (gilrs failed): keyboard only".into();
        }
        let tick = Duration::from_secs_f32(DT);
        let mut next = Instant::now();
        let end = scripted.as_ref().map(|(_, e)| *e);
        let pace = |next: &mut Instant| {
            let t = sh.t.fetch_add(1, Ordering::SeqCst) + 1;
            if let Some(e) = end {
                if t > e {
                    sh.stop.store(true, Ordering::SeqCst);
                }
                return;
            }
            *next += tick;
            let now = Instant::now();
            if *next > now {
                std::thread::sleep(*next - now);
            } else if now - *next > tick * 10 {
                // fell far behind (a slow move load): don't rush to catch up
                *next = now;
            }
        };
        // MS_AUTOSHOT_PLAY's script also turns on the play: log lines (tests)
        let debug = scripted.is_none() && std::env::var_os("MS_AUTOSHOT_PLAY").is_some();
        let scr = match &scripted {
            Some((s, _)) => s.clone(),
            None => script(),
        };
        let read = |pad: &mut Pad| -> Buttons {
            let t = sh.t.load(Ordering::SeqCst);
            let mut b = if scripted.is_some() { Buttons::default() } else { pad.read(sh).or(*sh.keys.lock().unwrap()) };
            for (x, a, z) in &scr {
                if (*a..=*z).contains(&t) {
                    b = b.or(*x);
                }
            }
            b
        };
        let mut prev = Buttons::default();
        let mut pending: Option<Next> = None;
        let attack_index = |name: &str| f.attacks.iter().position(|a| a.name == name);
        // the session's one dummy: its reaction, hit stop and combo scaling carry from move to move
        let carry: std::cell::RefCell<Option<crate::dummy::Dummy>> = Default::default();
        // the fighter's height, speeds and direction from run to run (movement chains: JumpBegin -> JumpRise -> ...)
        let body: std::cell::Cell<sim::Body> = Default::default();
        // the movement action that ran last (its End runs before the next action begins, as in the game)
        let mut prev_action: Option<String> = None;
        let cp = crate::char_param(fm, &f.pl);
        let dash = DashTimes::of(&cp);
        let air_max = air_counts(&cp);
        // air jumps / air dashes used since leaving the ground
        let mut air_used = (0u32, 0u32);
        // the session frame of the last jump press (the fast fall's double tap), the last dodge flick's direction
        let last_jump: std::cell::Cell<Option<u32>> = Default::default();
        let dodge_dir = std::cell::Cell::new(-1.0f32);
        // a jump press: whether it follows the last one within FASTFALL_TAP
        let tap = |b: &Buttons, p: &Buttons| -> bool {
            if b.dodge != 0.0 && p.dodge == 0.0 {
                dodge_dir.set(b.dodge);
            }
            if !(b.jump && !p.jump) {
                return false;
            }
            let t = sh.t.load(Ordering::SeqCst);
            last_jump.replace(Some(t)).is_some_and(|l| t - l <= FASTFALL_TAP)
        };
        let mut stance = sh.opts.lock().unwrap().dummy.clone().map(|d| d.describe());
        while !sh.stop.load(Ordering::SeqCst) {
            // a new dummy setting in the panel: a new dummy
            let now = sh.opts.lock().unwrap().dummy.clone().map(|d| d.describe());
            if now != stance {
                stance = now;
                *carry.borrow_mut() = None;
            }
            // idle: wait for an input that starts something
            let start = match pending.take() {
                Some(n) => Some(n),
                None => {
                    pace(&mut next);
                    let b = read(&mut pad);
                    let double_tap = tap(&b, &prev);
                    let mut s = from_idle(&b, &prev, "Idle", body.get().ground, &At { double_tap, ..Default::default() }, &dash);
                    for i in 0..3 {
                        if b.face(i) && !prev.face(i) {
                            let name = move_for(i, b.up, b.guard);
                            match attack_index(name) {
                                Some(a) => s = Some(Next::Attack(a)),
                                None => *sh.status.lock().unwrap() = format!("{} has no {name}", f.pl),
                            }
                        }
                    }
                    prev = b;
                    s
                }
            };
            let Some(start) = start else { continue };
            let (ai, action) = match &start {
                Next::Attack(a) => (*a, None),
                Next::Action(x) => (usize::MAX, Some(x.clone())),
            };
            if body.get().ground {
                air_used = (0, 0);
            }
            match action.as_deref() {
                Some("AirJumpBegin") => air_used.0 += 1,
                Some("AirChaseBegin") => air_used.1 += 1,
                _ => {}
            }
            let air_left = (air_used.0 < air_max.0, air_used.1 < air_max.1);
            // a dodge goes the way the stick was flicked (the exe sets the move direction from the command: 0x1458e8140)
            if matches!(action.as_deref(), Some("Dodge" | "AirDodge")) {
                body.set(sim::Body { dir: dodge_dir.get().signum(), ..body.get() });
            }
            let label = action.clone().unwrap_or_else(|| f.attacks[ai].name.clone());
            let face = (0..3).find(|i| prev.face(*i));
            let project = sh.project.lock().unwrap().clone();
            let mut opts = sh.opts.lock().unwrap().clone();
            opts.target_dist = *sh.gap.lock().unwrap();
            opts.press = sim::Press::None;
            opts.max_frames = if action.is_some() { 3600 } else { 900 };
            opts.ground = body.get().ground;
            *sh.status.lock().unwrap() = format!("playing {label}");
            if debug {
                eprintln!("play: frame {} starts {label} (gap {:.0} cm, z {:.0})", sh.t.load(Ordering::SeqCst), opts.target_dist, body.get().z);
            }
            // the latest frame, for the cancel check and the gap after the move
            let last: std::cell::RefCell<Option<(Frame, Vec<Arc<Loaded>>, Vec<Hit>)>> = Default::default();
            let next_run: std::cell::RefCell<Option<Next>> = Default::default();
            let first = std::cell::Cell::new(true);
            let pad_c = std::cell::RefCell::new(&mut pad);
            let prev_c = std::cell::Cell::new(prev);
            let next_c = std::cell::Cell::new(next);
            let input = |_fr: u32| -> Option<LiveIn> {
                // stopping, or something is queued: end this run (the dummy's leftover reaction too)
                if sh.stop.load(Ordering::SeqCst) || next_run.borrow().is_some() {
                    return None;
                }
                let mut n = next_c.get();
                pace(&mut n);
                next_c.set(n);
                let b = read(&mut pad_c.borrow_mut());
                let p = prev_c.replace(b);
                let double_tap = tap(&b, &p);
                let over = last.borrow().as_ref().is_none_or(|(f, ..)| f.anim.is_none() && f.n > 1);
                let ground = last.borrow().as_ref().is_none_or(|(f, ..)| f.ground);
                for i in 0..3 {
                    if !(b.face(i) && !p.face(i)) {
                        continue;
                    }
                    let name = move_for(i, b.up, b.guard);
                    let Some(to) = attack_index(name) else { continue };
                    if debug {
                        let l = last.borrow();
                        let d = l.as_ref().map(|(f, ms, h)| {
                            let m = f.anim.and_then(|i| ms.get(i));
                            let ws: Vec<String> = m.map(|m| m.notifies.iter().filter(|n| n.name.contains("Cancel")).map(|n| format!("{} {:.3}+{:.3} {}", n.name, n.t, n.dur, crate::roster::cancel_targets(&n.props).iter().map(|c| format!("{}({})", c.into, c.when)).collect::<Vec<_>>().join(","))).collect()).unwrap_or_default();
                            format!("f{} {} mt {:.3} hits {} {:?} lua {:?}", f.n, m.map(|m| m.key.clone()).unwrap_or_default(), f.mt, h.len(), ws, f.cancels)
                        });
                        eprintln!("play: press {name} at {:?}", d);
                    }
                    let ok = match &action {
                        // movement: where the action has Attack open (the exe's defaults: not JumpBegin, nor Land
                        // before its ReturnToNormal)
                        Some(x) => {
                            let l = last.borrow();
                            let (shifts, normal) = l.as_ref().map(|(f, ..)| (f.shifts.clone(), f.normal)).unwrap_or_default();
                            let x = if x == "Land" && normal { "Idle" } else { x.as_str() };
                            shifts.iter().any(|s| s == "Attack") || default_open(x, "Attack")
                        }
                        None => over || (!(Some(i) == face && to == ai) && cancel_ok(last.borrow().as_ref(), name)),
                    };
                    if ok {
                        *next_run.borrow_mut() = Some(Next::Attack(to));
                        return None;
                    }
                }
                // movement inputs: from movement states, and once an attack is over
                if let Some(x) = action.as_deref().or(over.then_some("Idle")) {
                    let mut at = last.borrow().as_ref().map(|(f, ..)| At { t: f.n as f32 * sim::DT, shifts: f.shifts.clone(), normal: f.normal, ..Default::default() }).unwrap_or_default();
                    (at.air_jump, at.air_chase) = air_left;
                    at.double_tap = double_tap;
                    if let Some(nx) = from_idle(&b, &p, x, ground, &at, &dash) {
                        *next_run.borrow_mut() = Some(nx);
                        return None;
                    }
                }
                Some(b.live(&p, face))
            };
            let emit = |fr: &Frame, ms: &[Arc<Loaded>], hits: &[Hit], notes: &[String]| {
                sink(Snap {
                    attack: ai,
                    action: action.clone(),
                    new_move: first.replace(false),
                    t: sh.t.load(Ordering::SeqCst),
                    frame: fr.clone(),
                    montages: ms.to_vec(),
                    hits: hits.to_vec(),
                    notes: notes.to_vec(),
                });
                *last.borrow_mut() = Some((fr.clone(), ms.to_vec(), hits.to_vec()));
            };
            let hooks = LiveHooks { input: &input, emit: &emit, carry: &carry, body: &body };
            let r = match &action {
                Some(x) => {
                    let name = match &prev_action {
                        Some(p) => format!("{x}|{p}"),
                        None => x.clone(),
                    };
                    crate::run_action_live(fm, f, &name, opts, &|_| {}, Some(&hooks))
                }
                None => crate::run_sim_live(fm, f, &project, ai, opts, &|_| {}, Some(&hooks)),
            };
            // a dodge doesn't turn the fighter: the next run faces the opponent again, its leftover speed kept
            if matches!(action.as_deref(), Some("Dodge" | "AirDodge")) {
                let bd = body.get();
                body.set(sim::Body { dir: 1.0, vh: bd.vh * bd.dir, ..bd });
            }
            prev_action = action.clone();
            prev = prev_c.get();
            next = next_c.get();
            if debug {
                if let Ok(run) = &r {
                    for h in &run.hits {
                        eprintln!("play: {} hit f{} {} scale {:.3} dmg {:.2} {}", run.attack, h.frame, h.row, h.scale, h.dmg, h.react.as_deref().unwrap_or("-"));
                    }
                    if !run.errors.is_empty() {
                        eprintln!("play: {label} errors: {:?}", run.errors);
                    }
                }
                let c = carry.borrow();
                let bd = body.get();
                eprintln!(
                    "play: {label} over at session f{} ({}); body z {:.0} vh {:.0} vz {:.0}; dummy {}",
                    sh.t.load(Ordering::SeqCst),
                    r.as_ref().map(|r| r.end.clone()).unwrap_or_else(|e| format!("{e:#}")),
                    bd.z,
                    bd.vh,
                    bd.vz,
                    c.as_ref().map(|d| format!("gap {:.0} react {} hitstop {} combo {:.2}", d.pos.dot(sim::FWD), d.react.as_ref().map(|(m, _)| format!("{} {}f left", m.act, m.frames)).unwrap_or("-".into()), d.hitstop, d.combo)).unwrap_or("none".into())
                );
            }
            // what runs next: what the player pressed, else the action the script shifted to (the game's own
            // chains: DashBegin -> Dash, JumpRise -> JumpTop -> JumpFall -> Land, ... -> Idle)
            let mut shifted = r.as_ref().ok().and_then(|r| r.shift.clone()).filter(|s| s != "Idle" && !s.is_empty());
            // ended in the air with nothing to run (an attack's return to Idle): fall (ours: the exe remaps the shift
            // through 0x1457b7370, not read)
            if shifted.is_none() && next_run.borrow().is_none() && r.is_ok() && !body.get().ground {
                shifted = Some("JumpFall".into());
            }
            match &r {
                Err(e) => {
                    *sh.status.lock().unwrap() = format!("{label}: {e:#}");
                    body.set(sim::Body::default());
                }
                Ok(_) => *sh.status.lock().unwrap() = "ready: press a move button".into(),
            }
            // the gap the move left: the carried dummy is already rebased to the attacker's new origin
            if let Some(d) = carry.borrow().as_ref() {
                *sh.gap.lock().unwrap() = d.pos.dot(sim::FWD).clamp(0.0, 3000.0);
            } else if let Some((fr, ..)) = last.borrow().as_ref() {
                if let Some(d) = &fr.dummy {
                    *sh.gap.lock().unwrap() = (d.pos - fr.pos).dot(sim::FWD).clamp(0.0, 3000.0);
                }
            }
            pending = next_run.into_inner().or(shifted.map(Next::Action));
        }
    }
}

/// the current frame allows a cancel into `into`, as the exe's check (0x14583cea0, calib/HIT_RULES.md "Cancels")
/// has it: an ANS_AttackCancelFlag window naming it, or a cancel the move's Lua opened
/// (action.SetHitAttackCancel("CF_Unique1", true) and the like); both write the same masks.
/// - always (DefaultCancel): open;
/// - on hit or block (HitCancel): once the attack made contact;
/// - on hit, not blocked (NotBlockedCancel): contact, and no hit of it was guarded (the attack's one blocked flag);
/// - a command the game maps to no CF bit opens nothing;
/// - a window limited to an awakening state is shut (the sim never awakens).
/// Not modelled: the check's +0x203 "no cancel" and +0x205 == 2 states (not identified), and a window's end clearing
/// a bit the Lua set on the same mask.
fn cancel_ok(last: Option<&(Frame, Vec<Arc<Loaded>>, Vec<Hit>)>, into: &str) -> bool {
    let Some((f, ms, hits)) = last else { return false };
    if crate::roster::cf_bit(into) == 0 {
        return false;
    }
    let (contact, blocked) = (!hits.is_empty(), hits.iter().any(|h| h.blocked));
    if f.cancels.iter().any(|(m, w)| m == into && allows(w, contact, blocked)) {
        return true;
    }
    let Some(m) = f.anim.and_then(|i| ms.get(i)) else { return false };
    let t = f.mt;
    m.notifies
        .iter()
        .filter(|n| !n.removed && n.name.starts_with("ANS_AttackCancelFlag") && n.t <= t + 1e-6 && n.t + n.dur > t)
        .any(|n| crate::roster::cancel_targets(&n.props).iter().any(|c| c.into == into && c.awaking.is_empty() && allows(c.when, contact, blocked)))
}

/// the exe's three masks: `when` is one of roster's ALWAYS / ON_CONTACT / ON_CLEAN_HIT
fn allows(when: &str, contact: bool, blocked: bool) -> bool {
    match when {
        crate::roster::ON_CONTACT => contact,
        crate::roster::ON_CLEAN_HIT => contact && !blocked,
        _ => true,
    }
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

#[cfg(test)]
mod cancel_toggle_tests {
    use super::*;
    use serde_json::json;

    fn window(t: f32, dur: f32, props: serde_json::Value) -> crate::data::Notify {
        crate::data::Notify { t, dur, name: "ANS_AttackCancelFlag".into(), props, ..Default::default() }
    }

    fn hit(blocked: bool) -> Hit {
        Hit { frame: 1, step: None, row: String::new(), dmg: 1.0, scale: 1.0, blocked, hs_atk: 0, hs_dmg: 0, react: None, react_src: String::new(), free: None }
    }

    /// a cancel the editor writes (a donor window with a Dash entry, `ExMelee` ticked through cancel_params, as the
    /// Cancels checklist's tick does) is the window the sim's cancel check reads, and only inside its time span
    #[test]
    fn a_ticked_counter_cancel_reaches_the_sim() {
        let donor = json!({ "CancelParam": [{ "UseCustomAttackCommand": "EUseAttackId::None", "Command": "ECommandId::Dash", "CancelPattern": "ECancelPattern::DefaultCancel" }] });
        let mut want = crate::roster::cancel_entries(&donor);
        want.push(("None".into(), "ExMelee".into(), "HitCancel".into()));
        let nn = crate::project::NewNotify {
            montage: "/Game/Synthetic/AM_Test".into(),
            donor: "/Game/Synthetic/AM_Donor".into(),
            donor_idx: 0,
            name: "ANS_AttackCancelFlag".into(),
            t: 0.2,
            dur: 0.3,
            params: crate::roster::cancel_params(&donor, &want),
            props: donor,
        };
        // what apply_timing hands the sim for an added notify
        let loaded = Arc::new(Loaded { key: "t".into(), montage: Default::default(), notifies: vec![window(nn.t, nn.dur, nn.shown_props())], clips: vec![] });
        let last = |mt: f32, hits: Vec<Hit>| Some((Frame { anim: Some(0), mt, ..Default::default() }, vec![loaded.clone()], hits));
        // before any hit "on hit" keeps the Counter attack shut, even inside the window
        assert!(!cancel_ok(last(0.3, vec![]).as_ref(), "ExMelee"));
        // after contact, inside the window: open
        assert!(cancel_ok(last(0.3, vec![hit(false)]).as_ref(), "ExMelee"));
        // outside the window: shut
        assert!(!cancel_ok(last(0.6, vec![hit(false)]).as_ref(), "ExMelee"));
        // the donor's own Dash entry still works, and a move nobody ticked stays shut
        assert!(cancel_ok(last(0.3, vec![]).as_ref(), "Dash"));
        assert!(!cancel_ok(last(0.3, vec![hit(false)]).as_ref(), "Unique1"));
    }
}
