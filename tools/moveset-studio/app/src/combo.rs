//! Combo tester: a scripted input string (rows of frame, buttons, hold) played through the same session loop as
//! the Play tab (play::run_script), the runs merged into one Training-stage run to scrub, and per-hit results:
//! connected / blocked, the combo count, damage after scaling, the dummy's stun left at the next hit, or where the
//! string drops. Every rule comes from the sim (the moves' Lua, the dummy's reaction Lua); nothing is fitted here.
//! Saved per project in combos.txt:
//!   combo <name>
//!   runon <frames>
//!   <frame> <actions> <hold>   (game actions joined by +, e.g. X, Up+X, CA, Jump+Fwd; see ACTIONS. Files from before
//!                              the `# actions` line hold keyboard letters (J, WJ, SK) and are converted on load)

use crate::play::{self, Snap};
use crate::sim::{self, Run};
use crate::Fighter;
use anyhow::Result;
use glam::Vec3;
use std::path::Path;
use std::sync::Arc;

/// one scripted input: `keys` held from session frame `frame` for `hold` frames
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub frame: u32,
    pub keys: String,
    pub hold: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Script {
    pub name: String,
    pub rows: Vec<Row>,
    /// frames the run goes on after the last input (the last hit's reaction plays out)
    pub run_on: u32,
}

impl Script {
    pub fn new(name: &str) -> Script {
        Script {
            name: name.into(),
            rows: vec![Row { frame: 1, keys: "X".into(), hold: 1 }],
            run_on: 90,
        }
    }

    /// the session's last frame
    pub fn end(&self) -> u32 {
        self.rows.iter().map(|r| r.frame + r.hold.max(1) - 1).max().unwrap_or(1) + self.run_on
    }

    /// (buttons, from, to) on session frames, for play::run_script
    /// in frame order, whatever order the rows are in (the Combo tab keeps rows in place while one is edited)
    pub fn inputs(&self) -> Vec<(play::Buttons, u32, u32)> {
        let mut v: Vec<(play::Buttons, u32, u32)> = self
            .rows
            .iter()
            .filter(|r| r.frame >= 1)
            .map(|r| (action_buttons(&r.keys), r.frame, r.frame + r.hold.max(1) - 1))
            .collect();
        v.sort_by_key(|i| i.1);
        v
    }

    /// put the rows in frame order (stable: equal frames keep their order). Only on a committed edit.
    pub fn sort_rows(&mut self) {
        self.rows.sort_by_key(|r| r.frame);
    }

    /// `J@1 J@20-22 K@60`: the MS_AUTOSHOT_PLAY form (key@frame or key@from-to)
    pub fn parse_short(name: &str, s: &str) -> Result<Script> {
        let mut rows = Vec::new();
        for it in s.split([',', ' ']).filter(|x| !x.trim().is_empty()) {
            let (k, r) = it.trim().split_once('@').ok_or_else(|| anyhow::anyhow!("{it}: keys@frame or keys@from-to"))?;
            let (a, b) = r.split_once('-').unwrap_or((r, r));
            let (a, b): (u32, u32) = (a.parse()?, b.parse()?);
            anyhow::ensure!(a >= 1 && b >= a, "{it}: frames start at 1, from <= to");
            rows.push(Row {
                frame: a,
                keys: k.to_string(),
                hold: b - a + 1,
            });
        }
        anyhow::ensure!(!rows.is_empty(), "no inputs in {s:?}");
        Ok(Script { name: name.into(), rows, run_on: 90 })
    }
}

/// the game actions an input row names, with what each holds (the pad: X attack, Y Quirk 1, B Quirk 2; RB guard, the
/// stick up / toward / away). Names are case-insensitive and joined with `+`
pub const ACTIONS: [(&str, &str); 17] = [
    ("X", "attack (X)"),
    ("RA", "Rising Action: guard + jump (RB + A)"),
    ("Q1", "Quirk 1 (Y)"),
    ("Q2", "Quirk 2 (B)"),
    ("TQ1", "Tilt Quirk 1: stick up + Y"),
    ("TQ2", "Tilt Quirk 2: stick up + B"),
    ("CA", "Counter attack: guard + Y"),
    ("PU", "Plus Ultra: guard + B"),
    ("UB", "Unblockable: guard + X (RB + X)"),
    ("Jump", "jump (A)"),
    ("Dash", "dash (LB)"),
    ("Up", "stick up"),
    ("Guard", "guard (RB)"),
    ("Fwd", "stick toward the dummy"),
    ("Back", "stick away from the dummy"),
    ("DodgeFwd", "right stick flick toward"),
    ("DodgeBack", "right stick flick away"),
];

fn is_action(t: &str) -> bool {
    ACTIONS.iter().any(|a| a.0.eq_ignore_ascii_case(t))
}

/// the buttons an input row holds: action names joined by `+`; a string that isn't all action names is read as the
/// old keyboard letters (J K L W S A D U I O P), so a hand-typed or older row still plays
pub fn action_buttons(keys: &str) -> play::Buttons {
    let parts: Vec<&str> = keys.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.is_empty() || !parts.iter().all(|p| is_action(p)) {
        return play::buttons_of(keys);
    }
    let mut b = play::Buttons::default();
    for p in parts {
        match p.to_ascii_lowercase().as_str() {
            "x" => b.attack = true,
            "ra" => (b.guard, b.jump) = (true, true),
            "q1" => b.quirk1 = true,
            "q2" => b.quirk2 = true,
            "tq1" => (b.up, b.quirk1) = (true, true),
            "tq2" => (b.up, b.quirk2) = (true, true),
            "ca" => (b.guard, b.quirk1) = (true, true),
            "pu" => (b.guard, b.quirk2) = (true, true),
            "ub" => (b.guard, b.attack) = (true, true),
            "jump" => b.jump = true,
            "dash" => b.dash = true,
            "up" => b.up = true,
            "guard" => b.guard = true,
            "fwd" => b.walk = 1.0,
            "back" => b.walk = -1.0,
            "dodgefwd" => b.dodge = 1.0,
            "dodgeback" => b.dodge = -1.0,
            _ => {}
        }
    }
    b
}

/// the action names for a button state (the shortest: Guard + Y is CA, Up + Y is TQ1, ...); "" when none is held
pub fn actions_of(mut b: play::Buttons) -> String {
    let mut v: Vec<&str> = Vec::new();
    let mut take = |on: &mut bool| std::mem::take(on);
    if b.guard && b.attack {
        (b.guard, b.attack) = (false, false);
        v.push("UB");
    } else if b.guard && b.quirk1 {
        (b.guard, b.quirk1) = (false, false);
        v.push("CA");
    } else if b.guard && b.quirk2 {
        (b.guard, b.quirk2) = (false, false);
        v.push("PU");
    } else if b.up && b.quirk1 {
        (b.up, b.quirk1) = (false, false);
        v.push("TQ1");
    } else if b.up && b.quirk2 {
        (b.up, b.quirk2) = (false, false);
        v.push("TQ2");
    }
    // stick up changes only the Quirk buttons (TQ1 / TQ2): with X it is just the attack
    if b.attack {
        b.up = false;
    }
    if b.guard && b.jump {
        (b.guard, b.jump) = (false, false);
        v.push("RA");
    }
    if take(&mut b.attack) {
        v.push("X");
    }
    if take(&mut b.quirk1) {
        v.push("Q1");
    }
    if take(&mut b.quirk2) {
        v.push("Q2");
    }
    if take(&mut b.up) {
        v.push("Up");
    }
    if take(&mut b.guard) {
        v.push("Guard");
    }
    if take(&mut b.jump) {
        v.push("Jump");
    }
    if take(&mut b.dash) {
        v.push("Dash");
    }
    if b.walk > 0.0 {
        v.push("Fwd");
    } else if b.walk < 0.0 {
        v.push("Back");
    }
    if b.dodge > 0.0 {
        v.push("DodgeFwd");
    } else if b.dodge < 0.0 {
        v.push("DodgeBack");
    }
    v.join("+")
}

/// an old keyboard-letter string (J, WJ, SK) as action names
pub fn legacy_to_actions(keys: &str) -> String {
    actions_of(play::buttons_of(keys))
}

const MARK: &str = "# actions";

/// `<project>/combos.txt`
pub fn path(dir: &Path) -> std::path::PathBuf {
    dir.join("combos.txt")
}

pub fn parse(text: &str) -> Vec<Script> {
    // files without the marker line hold keyboard letters (a "PU" there is dodge + jump): convert them
    let legacy = !text.lines().any(|l| l.trim() == MARK);
    let mut out: Vec<Script> = Vec::new();
    for l in text.lines() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if let Some(n) = l.strip_prefix("combo ") {
            out.push(Script {
                name: n.trim().into(),
                rows: Vec::new(),
                run_on: 90,
            });
            continue;
        }
        let Some(s) = out.last_mut() else { continue };
        if let Some(n) = l.strip_prefix("runon ") {
            s.run_on = n.trim().parse().unwrap_or(90);
            continue;
        }
        let w: Vec<&str> = l.split_whitespace().collect();
        if let (Some(f), Some(k)) = (w.first().and_then(|x| x.parse().ok()), w.get(1)) {
            s.rows.push(Row {
                frame: f,
                keys: if legacy { legacy_to_actions(k) } else { k.to_string() },
                hold: w.get(2).and_then(|x| x.parse().ok()).unwrap_or(1),
            });
        }
    }
    out
}

pub fn text(scripts: &[Script]) -> String {
    let mut s = format!("# Moveset Studio combo scripts: <frame> <actions> <hold frames>\n{MARK}\n");
    for c in scripts {
        s += &format!("combo {}\nrunon {}\n", c.name, c.run_on);
        for r in &c.rows {
            s += &format!("{} {} {}\n", r.frame, r.keys, r.hold.max(1));
        }
    }
    s
}

pub fn load(dir: &Path) -> Vec<Script> {
    std::fs::read_to_string(path(dir)).map(|t| parse(&t)).unwrap_or_default()
}

pub fn save(dir: &Path, scripts: &[Script]) -> Result<()> {
    anyhow::ensure!(!dir.as_os_str().is_empty(), "no project open: combos are saved in the project");
    std::fs::write(path(dir), text(scripts))?;
    Ok(())
}

/// how a hit relates to the one before it
#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    /// starts a string
    First,
    /// lands while the dummy is still in stun from the last hit: `left` frames of stun were left
    Combo { left: u32 },
    /// the dummy was free at `free` (session frame) before this hit came at `at`. `scaled_on`: the dummy didn't
    /// act, so it was still in its reaction and the sim's combo scaling went on (it resets once the reaction ends)
    Drop { free: u32, at: u32, scaled_on: bool },
    /// the last hit's stun length isn't measured (its reaction has no length in the sim)
    Unknown,
}

#[derive(Clone, Debug)]
pub struct HitResult {
    /// session frame (one-based)
    pub t: u32,
    /// index into Outcome::runs
    pub run: usize,
    /// the move (attack name)
    pub mv: String,
    pub row: String,
    pub blocked: bool,
    pub dmg: f32,
    pub scale: f32,
    pub react: Option<String>,
    /// the dummy's first free frame after this hit (session frame), where the reaction's length is known
    pub free_at: Option<u32>,
    pub link: Link,
    /// the combo count after this hit (1 = a string's first hit)
    pub count: u32,
}

/// one run of the session: an attack or a movement action
#[derive(Clone, Debug)]
pub struct RunResult {
    pub label: String,
    pub attack: bool,
    pub start: u32,
    pub hits: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Outcome {
    pub hits: Vec<HitResult>,
    pub runs: Vec<RunResult>,
    /// the longest string's hit count and its damage
    pub best: (u32, f32),
    pub total_dmg: f32,
    /// things the sim doesn't model yet that this result leans on
    pub open: Vec<String>,
}

impl Outcome {
    pub fn drops(&self) -> usize {
        self.hits.iter().filter(|h| matches!(h.link, Link::Drop { .. })).count()
    }
    pub fn whiffs(&self) -> usize {
        self.runs.iter().filter(|r| r.attack && r.hits == 0).count()
    }

    pub fn lines(&self) -> Vec<String> {
        let mut v = Vec::new();
        for (i, r) in self.runs.iter().enumerate() {
            v.push(format!("f{:<4} {}{}", r.start, r.label, if r.attack && r.hits == 0 { "   WHIFF" } else { "" }));
            for h in self.hits.iter().filter(|h| h.run == i) {
                v.push(format!("   {}", h.line()));
            }
        }
        v.push(format!(
            "best string: {} hit{}, {:.2} damage; total {:.2}; {} drop{}, {} whiff{}",
            self.best.0,
            if self.best.0 == 1 { "" } else { "s" },
            self.best.1,
            self.total_dmg,
            self.drops(),
            if self.drops() == 1 { "" } else { "s" },
            self.whiffs(),
            if self.whiffs() == 1 { "" } else { "s" }
        ));
        for o in &self.open {
            v.push(format!("open: {o}"));
        }
        v
    }
}

impl HitResult {
    pub fn line(&self) -> String {
        let link = match &self.link {
            Link::First => "starts".to_string(),
            Link::Combo { left } if self.blocked => format!("blockstring {} ({left}f block stun left)", self.count),
            Link::Combo { left } => format!("combo {} ({left}f stun left)", self.count),
            Link::Drop { free, at, scaled_on } => format!(
                "DROPS here: dummy free at f{free}, next hit at f{at} ({} late){}",
                at - free,
                if *scaled_on { "; a dummy that doesn't act is still in its reaction, so the scaling goes on" } else { "" }
            ),
            Link::Unknown => "unmeasured link (last reaction's length unknown)".to_string(),
        };
        format!(
            "f{:<4} {:<14} {}  dmg {:.2} (x{:.2})  {}  free {}  {}",
            self.t,
            self.row,
            if self.blocked { "BLOCKED" } else { "hit" },
            self.dmg,
            self.scale,
            self.react.as_deref().unwrap_or("-"),
            self.free_at.map(|f| format!("f{f}")).unwrap_or("?".into()),
            link
        )
    }
}

/// everything a scripted session made: one Run to scrub (frames on session frames, idle waits filled with the
/// previous pose), the attack index per frame (usize::MAX: none), and the results
pub struct Merged {
    pub run: Run,
    pub attacks: Vec<usize>,
    pub outcome: Outcome,
}

/// play `script` through the Play tab's session and merge it
pub fn run(fm: &crate::import::Fmcli, f: &Arc<Fighter>, project: crate::project::Project, opts: sim::Opts, script: &Script, hp: Option<f32>) -> Merged {
    let snaps = play::run_script(fm, f, project, opts.clone(), script.inputs(), script.end());
    merge(f, snaps, opts, &script.name, hp)
}

pub fn merge(f: &Fighter, snaps: Vec<Snap>, opts: sim::Opts, name: &str, hp: Option<f32>) -> Merged {
    // group by run
    let mut groups: Vec<Vec<Snap>> = Vec::new();
    for s in snaps {
        if s.new_move || groups.is_empty() {
            groups.push(Vec::new());
        }
        groups.last_mut().unwrap().push(s);
    }
    let mut run = Run {
        attack: format!("combo {name}"),
        opts,
        frames: Vec::new(),
        montages: Vec::new(),
        calls: Vec::new(),
        log: Vec::new(),
        errors: Vec::new(),
        notes: Vec::new(),
        end: "script over".into(),
        end_frame: None,
        shift: None,
        hits: Vec::new(),
        hp,
        free_after: None,
    };
    let mut attacks: Vec<usize> = Vec::new();
    let mut out = Outcome::default();
    // where this run's origin sits in the session's world: each run starts the attacker at the origin and the
    // carried dummy is rebased by the last run's flat end position (play.rs / dummy carry_over)
    let mut origin = Vec3::ZERO;
    // (session frame, move, hit) of every hit, for the links
    let mut all: Vec<(u32, usize, crate::dummy::Hit)> = Vec::new();
    for g in groups {
        let Some(last) = g.last() else { continue };
        let ai = g[0].attack;
        let label = g[0].action.clone().unwrap_or_else(|| f.attacks.get(ai).map(|a| a.name.clone()).unwrap_or_default());
        let mbase = run.montages.len();
        run.montages.extend(last.montages.iter().cloned());
        let hbase = run.hits.len();
        // run-local frame -> session frame
        let mut at: Vec<(u32, u32)> = Vec::new();
        let start = (run.frames.len() as u32 + 1).max(g[0].t);
        for s in &g {
            let t = (run.frames.len() as u32 + 1).max(s.t);
            // the idle wait before it: hold the last pose, frozen (before the first move: the first move's first pose)
            while (run.frames.len() as u32 + 1) < t {
                let mut p = run.frames.last().cloned().unwrap_or_else(|| {
                    let mut p = s.frame.clone();
                    p.anim = p.anim.map(|i| i + mbase);
                    p.mt = 0.0;
                    p.dummy = None;
                    p
                });
                p.n = run.frames.len() as u32 + 1;
                p.hit = false;
                p.step = None;
                p.events.clear();
                p.stubs.clear();
                p.dhit = None;
                p.freeze = true;
                p.prj.clear();
                run.frames.push(p);
                attacks.push(usize::MAX);
            }
            let mut fr = s.frame.clone();
            at.push((fr.n, t));
            fr.n = t;
            fr.anim = fr.anim.map(|i| i + mbase);
            fr.dhit = fr.dhit.map(|i| i + hbase);
            fr.pos += origin;
            if let Some(d) = fr.dummy.as_mut() {
                d.pos += origin;
                d.anim = d.anim.map(|i| i + mbase);
            }
            for p in fr.prj.iter_mut() {
                p.pos += origin;
            }
            run.frames.push(fr);
            attacks.push(ai);
        }
        let to_t = |n: u32| match at.iter().rev().find(|(a, _)| *a <= n) {
            Some((a, t)) => t + (n - a),
            None => at.first().map_or(n, |(_, t)| *t),
        };
        let ri = out.runs.len();
        for h in &last.hits {
            let mut h = h.clone();
            let t = to_t(h.frame);
            h.frame = t;
            all.push((t, ri, h.clone()));
            run.hits.push(h);
        }
        for n in &last.notes {
            if !run.notes.contains(n) {
                run.notes.push(n.clone());
            }
        }
        out.runs.push(RunResult {
            label: label.clone(),
            attack: g[0].action.is_none(),
            start,
            hits: last.hits.len(),
        });
        let end = last.frame.pos;
        origin += Vec3::new(end.x, end.y, 0.0);
    }
    // links: a hit combos if it lands before the dummy's first free frame from the hit before it
    let mut prev_free: Option<Option<u32>> = None;
    let mut prev_scale = 1.0f32;
    let mut count = 0u32;
    let mut cur_dmg = 0.0f32;
    for (t, ri, h) in &all {
        let free_at = h.free.map(|x| t + x);
        let link = match prev_free {
            None => Link::First,
            Some(None) => Link::Unknown,
            Some(Some(free)) if *t < free => Link::Combo { left: free - t },
            Some(Some(free)) => Link::Drop { free, at: *t, scaled_on: h.scale < 1.0 && h.scale <= prev_scale },
        };
        match link {
            Link::First | Link::Drop { .. } => {
                count = 1;
                cur_dmg = 0.0;
            }
            _ => count += 1,
        }
        cur_dmg += h.dmg;
        if count > out.best.0 || (count == out.best.0 && cur_dmg > out.best.1) {
            out.best = (count, cur_dmg);
        }
        out.total_dmg += h.dmg;
        if h.free.is_none() {
            let o = format!(
                "{}: the dummy's {} reaction has no measured length, so links after it are unknown",
                h.row,
                h.react.as_deref().unwrap_or("?")
            );
            if !out.open.contains(&o) {
                out.open.push(o);
            }
        }
        out.hits.push(HitResult {
            t: *t,
            run: *ri,
            mv: out.runs[*ri].label.clone(),
            row: h.row.clone(),
            blocked: h.blocked,
            dmg: h.dmg,
            scale: h.scale,
            react: h.react.clone(),
            free_at,
            link,
            count,
        });
        prev_free = Some(free_at);
        prev_scale = h.scale;
    }
    out.open.extend(run.notes.iter().cloned());
    run.end_frame = Some(run.frames.len() as u32);
    Merged { run, attacks, outcome: out }
}

/// one try of a window sweep: the row's frame, the hits that landed or were blocked, drops
#[derive(Clone, Debug, PartialEq)]
pub struct Try {
    pub frame: u32,
    pub hits: usize,
    pub drops: usize,
    /// the string connects: no drop, and as many hits as any try lands
    pub ok: bool,
}

/// move row `row` alone (the rest kept) over `span` frames either side of its scripted frame and run each.
/// Returns every try and the frame ranges where the whole string connects (no drop, as many hits as any try)
pub fn window(fm: &crate::import::Fmcli, f: &Arc<Fighter>, project: crate::project::Project, opts: sim::Opts, script: &Script, row: usize, span: u32, hp: Option<f32>) -> (Vec<(u32, u32)>, Vec<Try>) {
    let f0 = script.rows[row].frame;
    let mut tried: Vec<Try> = (f0.saturating_sub(span).max(1)..=f0 + span)
        .map(|fr| {
            let mut s = script.clone();
            s.rows[row].frame = fr;
            let o = run(fm, f, project.clone(), opts.clone(), &s, hp).outcome;
            Try {
                frame: fr,
                hits: o.hits.len(),
                drops: o.drops(),
                ok: false,
            }
        })
        .collect();
    let best = tried.iter().map(|t| t.hits).max().unwrap_or(0);
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for t in tried.iter_mut() {
        t.ok = best > 0 && t.drops == 0 && t.hits == best;
        if t.ok {
            match ranges.last_mut() {
                Some(r) if r.1 + 1 == t.frame => r.1 = t.frame,
                _ => ranges.push((t.frame, t.frame)),
            }
        }
    }
    (ranges, tried)
}

pub fn ranges_text(r: &[(u32, u32)], tried: &[Try]) -> String {
    if r.is_empty() {
        let n = tried.iter().map(|t| t.hits).max().unwrap_or(0);
        let d = tried.iter().filter(|t| t.hits == n).map(|t| t.drops).min().unwrap_or(0);
        return format!("no frame in the sweep lands all {n} hits without a drop (with {n} hits: {d} drop{} at least)", if d == 1 { "" } else { "s" });
    }
    format!(
        "connects at {}",
        r.iter().map(|(a, b)| if a == b { format!("f{a}") } else { format!("f{a}-f{b}") }).collect::<Vec<_>>().join(", ")
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn action_names_hold_what_the_game_binds() {
        let b = |k: &str| action_buttons(k);
        assert!(b("X").attack && !b("X").guard);
        let ra = b("RA");
        assert!(ra.guard && ra.jump && !ra.attack);
        assert!(b("Q1").quirk1 && b("q2").quirk2);
        let ca = b("CA");
        assert!(ca.guard && ca.quirk1 && !ca.attack);
        let pu = b("PU");
        assert!(pu.guard && pu.quirk2);
        let tq = b("TQ1");
        assert!(tq.up && tq.quirk1 && !tq.guard);
        assert!(b("TQ2").up && b("TQ2").quirk2);
        let m = b("Jump+Fwd");
        assert!(m.jump && m.walk > 0.0);
        assert!(b("Back").walk < 0.0 && b("DodgeFwd").dodge > 0.0 && b("Dash").dash && b("Up").up);
        for (name, _) in ACTIONS {
            assert_eq!(actions_of(action_buttons(name)), name, "{name}");
        }
        assert_eq!(actions_of(action_buttons("Up+Q1")), "TQ1");
        assert_eq!(actions_of(action_buttons("Up+X")), "X");
        assert_eq!(actions_of(action_buttons("Guard+Q1")), "CA");
        assert_eq!(actions_of(action_buttons("PU")), "PU");
        // letters still play (an old or hand-typed row)
        assert!(action_buttons("SK").guard && action_buttons("SK").quirk1);
    }

    #[test]
    fn an_old_saved_combo_loads_as_actions() {
        let old = "# Moveset Studio combo scripts: <frame> <keys> <hold frames>\ncombo old\nrunon 60\n1 J 1\n20 WJ 1\n40 SK 2\n60 SL 1\n80 PU 1\n90 U 1\n";
        let p = parse(old);
        let keys: Vec<&str> = p[0].rows.iter().map(|r| r.keys.as_str()).collect();
        // "SK" was guard + Quirk 1 = the Counter attack; the old "PU" was dodge toward + jump
        assert_eq!(keys, ["X", "X", "CA", "PU", "Jump+DodgeFwd", "Jump"]);
        assert_eq!((p[0].rows[2].frame, p[0].rows[2].hold, p[0].run_on), (40, 2, 60));
        // the same buttons, converted
        for (r, k) in p[0].rows.iter().zip(["J", "WJ", "SK", "SL", "PU", "U"]) {
            // stick up with X changes nothing (move_for), so it is dropped
            let mut old = play::buttons_of(k);
            old.up &= !old.attack;
            assert_eq!(action_buttons(&r.keys), old, "{k}");
        }
        // saved again it is the new form, and reads back unchanged (no second conversion)
        let t = text(&p);
        assert!(t.contains("# actions"));
        assert_eq!(parse(&t), p);
    }

    use super::*;

    #[test]
    fn combos_txt_round_trip() {
        let s = vec![
            Script {
                name: "jab string".into(),
                rows: vec![
                    Row { frame: 1, keys: "J".into(), hold: 1 },
                    Row {
                        frame: 20,
                        keys: "WJ".into(),
                        hold: 3,
                    },
                ],
                run_on: 60,
            },
            Script::new("other"),
        ];
        assert_eq!(parse(&text(&s)), s);
        let p = Script::parse_short("x", "J@1 K@20-22,WJ@40").unwrap();
        assert_eq!(p.rows[1], Row { frame: 20, keys: "K".into(), hold: 3 });
        assert_eq!(p.end(), 40 + 90);
        assert!(Script::parse_short("x", "J@0").is_err());
    }

    /// the Combo tab edits a row's frame in place, keystroke by keystroke: the rows stay put (row 2 stays row 2,
    /// with its own keys and hold) while the run already plays them in frame order; a commit re-sorts
    #[test]
    fn rows_stay_put_while_a_frame_is_typed() {
        let mut s = Script::parse_short("x", "J@1 K@4-6 L@40 WJ@110").unwrap();
        let keys = |s: &Script| s.rows.iter().map(|r| r.keys.clone()).collect::<Vec<_>>();
        let before = keys(&s);
        // typing 150 into row 2's frame: 1, 15, 150
        for f in [1, 15, 150] {
            s.rows[1].frame = f;
            assert_eq!(keys(&s), before, "rows moved while typing {f}");
            assert_eq!(s.rows[1], Row { frame: f, keys: "K".into(), hold: 3 });
            let order: Vec<u32> = s.inputs().iter().map(|i| i.1).collect();
            let mut sorted = order.clone();
            sorted.sort();
            assert_eq!(order, sorted, "the run's inputs aren't in frame order at {f}");
        }
        assert_eq!(s.inputs().iter().map(|i| (i.1, i.2)).collect::<Vec<_>>(), vec![(1, 1), (40, 40), (110, 110), (150, 152)]);
        // committed (Enter / focus left): back in frame order, values with their rows
        s.sort_rows();
        assert_eq!(keys(&s), ["J", "L", "WJ", "K"]);
        assert_eq!(s.rows[3], Row { frame: 150, keys: "K".into(), hold: 3 });
    }
}
