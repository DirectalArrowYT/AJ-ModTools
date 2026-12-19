//! `--sim-check`: replay the AJBot calibration recordings (calib/obs, DESIGN.md 9d phase 2) in the sim with
//! the dummy and print the error per mechanic. The rules table was fitted on most of these recordings
//! (in-sample); the ones labelled " ho" are skipped by fit.py and reported apart as the out-of-sample error.

use crate::dummy::{self, DummyOpts, Stance};
use crate::project::Project;
use crate::sim::{Opts, Press, FWD};
use anyhow::{bail, Result};
use serde_json::Value;
use std::path::PathBuf;

thread_local! {
    /// parity(): run the check without printing
    static QUIET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

macro_rules! say {
    ($($t:tt)*) => {
        if !QUIET.with(|q| q.get()) {
            println!($($t)*);
        }
    };
}

const OBS: &str = include_str!("../../calib/obs/Pl02.json");

fn f(v: &Value) -> f32 {
    v.as_f64().unwrap_or(0.0) as f32
}

/// the scenario a recording ran (calib/scenarios.py): move, dummy, button presses, hold
fn scenario(label: &str) -> Option<(&'static str, DummyOpts, Press, u32)> {
    let every6 = |n: u32| Press::At((0..n).step_by(6).map(|i| i + 1).collect());
    let d = |stance, tech| DummyOpts { stance, tech, wall: None, walls: Vec::new() };
    Some(match label.split_whitespace().next()? {
        "reach" => ("Melee", d(Stance::Stand, false), Press::At(vec![1]), 2),
        "chain" => ("Melee", d(Stance::Stand, false), every6(240), 2),
        "chain_guard" => ("Melee", d(Stance::Guard, false), every6(240), 2),
        "ub_guard" => ("Unguardable", d(Stance::Guard, false), Press::At(vec![1]), 3),
        "q1" => ("Unique1", d(Stance::Stand, false), Press::At(vec![1]), 2),
        "q2" => ("Unique2", d(Stance::Stand, false), Press::At(vec![1]), 2),
        "air" if label.ends_with(" 0") => ("Melee", d(Stance::Air, false), Press::At(vec![1]), 2),
        "tech" => ("Melee", d(Stance::Stand, true), every6(200), 2),
        // phase 4: "adv <move> <cm> hit|block": one press; the dummy mashes jump once hit (or after blocking)
        "adv" => {
            let w: Vec<&str> = label.split_whitespace().collect();
            let attack = match *w.get(1)? {
                "jab" => "Melee",
                "q1" => "Unique1",
                "q2" => "Unique2",
                "ub" => "Unguardable",
                _ => return None,
            };
            let block = w.get(3) == Some(&"block");
            (attack, if block { d(Stance::Guard, false) } else { d(Stance::Stand, true) }, Press::At(vec![1]), 3)
        }
        _ => return None,
    })
}

/// cm along the recording's line (from the attacker's start) to the stage wall behind the dummy, from the
/// measured stage bounds (fighter centers stay inside them). A wall the line meets at under ~12 degrees
/// doesn't count: the fighters slide along it (a recording that starts against a side wall runs parallel to it)
fn wall_along(obs: &Value, o: &Value) -> Option<f32> {
    let b: Vec<f32> = obs["bounds"].as_array()?.iter().map(f).collect();
    let (ox, oy) = (f(&o["origin"][0]), f(&o["origin"][1]));
    let (ux, uy) = (f(&o["dir"][0]), f(&o["dir"][1]));
    if b.len() != 4 || (ux == 0.0 && uy == 0.0) {
        return None;
    }
    let mut t = f32::MAX;
    if ux > 0.2 { t = t.min((b[1] - ox) / ux); }
    if ux < -0.2 { t = t.min((b[0] - ox) / ux); }
    if uy > 0.2 { t = t.min((b[3] - oy) / uy); }
    if uy < -0.2 { t = t.min((b[2] - oy) / uy); }
    (t < f32::MAX).then_some(t)
}

/// the measured stage bounds as the four wall planes in the sim's frame (the attacker's start at the origin, FWD
/// along the recording's line, -X its side): a fighter centre stays where n . pos <= d
fn walls(obs: &Value, o: &Value) -> Vec<(glam::Vec3, f32)> {
    let b: Vec<f32> = obs["bounds"].as_array().map(|a| a.iter().map(f).collect()).unwrap_or_default();
    let (ox, oy) = (f(&o["origin"][0]), f(&o["origin"][1]));
    let (ux, uy) = (f(&o["dir"][0]), f(&o["dir"][1]));
    if b.len() != 4 || (ux == 0.0 && uy == 0.0) {
        return Vec::new();
    }
    // world x - ox = y ux + x uy, world y - oy = y uy - x ux (sim x, y)
    let v = |x: f32, y: f32| glam::Vec3::new(x, y, 0.0);
    vec![(v(uy, ux), b[1] - ox), (v(-uy, -ux), ox - b[0]), (v(-ux, uy), b[3] - oy), (v(ux, -uy), oy - b[2])]
}

/// length of the run of `key` flags starting within two frames of `i`
fn run_len(fr: &[Value], i: usize, key: &str) -> u32 {
    for s in i.saturating_sub(2)..(i + 3).min(fr.len()) {
        if fr[s][key].as_i64().unwrap_or(0) != 0 {
            let mut n = 0;
            while s + n < fr.len() && fr[s + n][key].as_i64().unwrap_or(0) != 0 {
                n += 1;
            }
            return n as u32;
        }
    }
    0
}

#[derive(Default)]
struct Acc {
    e_frame: Err, e_dmg: Err, e_hsd: Err, e_hsa: Err, e_dpos: Err, e_dz: Err, e_apos: Err, e_rend: Err,
    react_ok: u32, react_n: u32, missing: usize, extra: usize, whiff_ok: u32, whiff_n: u32,
    e_pspawn: Err, e_ppos: Err, e_plife: Err, p_missing: usize, p_extra: usize,
    e_afree: Err, e_dfree: Err, e_adv: Err, adv_n: u32,
}

impl Acc {
    fn show(&self) {
        if self.react_n == 0 && self.whiff_n == 0 {
            say!("  no recordings");
            return;
        }
        say!("  hit frame          {}", self.e_frame.show("f"));
        say!("  hits missed {}, extra {}; whiffs reproduced {}/{}", self.missing, self.extra, self.whiff_ok, self.whiff_n);
        say!("  damage             {}", self.e_dmg.show(""));
        say!("  hit stop (dummy)   {}", self.e_hsd.show("f"));
        say!("  hit stop (attacker){}", self.e_hsa.show("f"));
        say!("  reaction act       {}/{} match", self.react_ok, self.react_n);
        say!("  reaction length    {}", self.e_rend.show("f"));
        say!("  dummy along        {}", self.e_dpos.show(" cm"));
        say!("  dummy height       {}", self.e_dz.show(" cm"));
        say!("  attacker along     {}", self.e_apos.show(" cm"));
        say!("  projectile spawn   {}", self.e_pspawn.show("f"));
        say!("  projectile place   {}  (from the attacker, at spawn)", self.e_ppos.show(" cm"));
        say!("  projectile life    {}", self.e_plife.show("f"));
        say!("  projectiles missed {}, extra {}", self.p_missing, self.p_extra);
        say!("  attacker free      {}", self.e_afree.show("f"));
        say!("  dummy free         {}", self.e_dfree.show("f"));
        say!("  advantage          {}  ({} runs)", self.e_adv.show("f"), self.adv_n);
    }
}

#[derive(Default)]
struct Err {
    v: Vec<f32>,
}

impl Err {
    fn add(&mut self, e: f32) {
        self.v.push(e.abs());
    }
    fn show(&self, unit: &str) -> String {
        if self.v.is_empty() {
            return "no samples".into();
        }
        let mean = self.v.iter().sum::<f32>() / self.v.len() as f32;
        let max = self.v.iter().cloned().fold(0.0, f32::max);
        let exact = self.v.iter().filter(|e| **e < 0.5).count();
        format!("mean {mean:.2}{unit}, max {max:.2}{unit}, {exact}/{} within 0.5 (n {})", self.v.len(), self.v.len())
    }
}

pub fn run(pl: &str) -> Result<()> {
    check(pl).map(|_| ())
}

/// how far to trust the training stage for `pl`, in one line: the sim against the AJBot recordings of that fighter
/// (held-out numbers first), or why there are none. Runs every recording (seconds): call off the UI thread
pub fn parity(pl: &str) -> String {
    QUIET.with(|q| q.set(true));
    let r = check(pl);
    QUIET.with(|q| q.set(false));
    let measured = serde_json::from_str::<Value>(OBS).ok().and_then(|o| o["fighter"].as_str().map(String::from)).unwrap_or_default();
    match r {
        Err(_) if pl != measured => format!(
            "parity {pl}: no AJBot recordings of {pl} yet: hit stop, damage and scaling use {measured}'s measured rules; \
             reactions run the game's damage Lua (checked against {measured}'s: `--react-check {measured}`); tracking \
             is unmeasured"
        ),
        Err(e) => format!("parity {pl}: the check failed: {e:#}"),
        Ok((n, acc)) => {
            let m = |e: &Err| if e.v.is_empty() { "-".to_string() } else { format!("{:.1}", e.v.iter().sum::<f32>() / e.v.len() as f32) };
            let both = |f: &dyn Fn(&Acc) -> String| format!("{} / {}", f(&acc[1]), f(&acc[0]));
            format!(
                "parity {pl} vs {n} AJBot recordings (held out / fitted, mean error): hit frame {} f · reactions {} · \
                 dummy position {} cm · attacker position {} cm · advantage {} f · projectile spawn {} f. \
                 Not covered yet: walk, dash, jump, guard, projectile flight",
                both(&|a| m(&a.e_frame)),
                both(&|a| format!("{}/{}", a.react_ok, a.react_n)),
                both(&|a| m(&a.e_dpos)),
                both(&|a| m(&a.e_apos)),
                both(&|a| m(&a.e_adv)),
                both(&|a| m(&a.e_pspawn)),
            )
        }
    }
}

fn check(pl: &str) -> Result<(usize, [Acc; 2])> {
    let obs: Value = serde_json::from_str(OBS)?;
    if obs["fighter"].as_str() != Some(pl) {
        bail!("calib/obs has recordings of {} only", obs["fighter"].as_str().unwrap_or("?"));
    }
    // the recordings' dummy, not the training stage's default
    let _victim = dummy::VictimGuard::set(dummy::recorded_dummy());
    let rules = dummy::rules();
    let hp = dummy::hp(dummy::recorded_dummy()).unwrap_or(250.0);
    // the recordings ran on the unmodded game
    let vanilla = Project { dir: PathBuf::new(), name: String::new(), edits: Vec::new(), timing: Vec::new(), notifies: Vec::new(), adds: Vec::new(), vanilla: true, fx: Vec::new(), fx_copies: Vec::new(), aura: Vec::new(), cam: Vec::new() };
    let (fm, fi) = crate::cli::fighter(pl, Some(&vanilla))?;
    let quiet = |_: String| {};
    let mut acc = [Acc::default(), Acc::default()];
    let mut notes: Vec<String> = Vec::new();
    say!("sim-check {pl}: {} recordings from {}", obs["obs"].as_array().map(|a| a.len()).unwrap_or(0), obs["build"].as_str().unwrap_or("?"));
    // the jump's input lag: frames from the press to JumpBegin, from Idle ('lag' runs). The advantage runs
    // read each fighter's first free frame as its first JumpBegin less this lag
    let first_jump = |fr: &[Value], key: &str, from: usize| (from..fr.len()).find(|&i| fr[i][key].as_str().is_some_and(|a| a.starts_with("Jump")));
    let mut lags: Vec<usize> = obs["obs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| o["label"].as_str().is_some_and(|l| l.starts_with("lag ")))
        .filter_map(|o| first_jump(o["frames"].as_array()?, "aa", 0))
        .collect();
    lags.sort();
    let lag = lags.get(lags.len() / 2).copied();
    if !lags.is_empty() {
        say!("  jump input lag {lags:?} frames (press to JumpBegin, from Idle): using {}", lag.unwrap_or(0));
    }
    for o in obs["obs"].as_array().into_iter().flatten() {
        let label = o["label"].as_str().unwrap_or("");
        if label.starts_with("lag ") {
            continue;
        }
        let Some((attack, d, press, hold)) = scenario(label) else {
            say!("  {label:16} not replayed (the sim's air dummy jumps on frame 1 only)");
            continue;
        };
        let fr = o["frames"].as_array().cloned().unwrap_or_default();
        let ho = label.ends_with(" ho");
        let mut d = d;
        d.wall = wall_along(&obs, o);
        d.walls = walls(&obs, o);
        let Acc { e_frame, e_dmg, e_hsd, e_hsa, e_dpos, e_dz, e_apos, e_rend, react_ok, react_n, missing, extra, whiff_ok, whiff_n, e_pspawn, e_ppos, e_plife, p_missing, p_extra, e_afree, e_dfree, e_adv, adv_n } = &mut acc[ho as usize];
        let ai = crate::cli::attack_index(&fi, attack)?;
        let opts = Opts { press, hold, target_dist: f(&o["gap0"]), max_frames: fr.len() as u32 + 5, dummy: Some(d.clone()), ..Opts::default() };
        let r = crate::run_sim(&fm, &fi, &vanilla, ai, opts, &quiet)?;
        for n in r.notes.iter().chain(r.errors.iter()) {
            if !notes.contains(n) {
                notes.push(n.clone());
            }
        }
        let ohits = o["hits"].as_array().cloned().unwrap_or_default();
        if ohits.is_empty() {
            *whiff_n += 1;
            if r.hits.is_empty() {
                *whiff_ok += 1;
            }
        }
        let mut line = Vec::new();
        for (k, oh) in ohits.iter().enumerate() {
            let i = oh["f"].as_u64().unwrap_or(0) as usize;
            let Some(sh) = r.hits.get(k) else {
                *missing += 1;
                continue;
            };
            // obs frame 0 is the first press: sim frame 1
            let of = i as f32 + 1.0;
            e_frame.add(sh.frame as f32 - of);
            e_dmg.add(sh.dmg - f(&oh["dhp"]) * hp);
            e_hsd.add(sh.hs_dmg as f32 - run_len(&fr, i, "dhs") as f32);
            e_hsa.add(sh.hs_atk as f32 - run_len(&fr, i + 1, "ahs") as f32);
            let oact = (i..fr.len()).map(|s| fr[s]["da"].as_str().unwrap_or("")).find(|a| *a != "Damage").unwrap_or("");
            *react_n += 1;
            if sh.react.as_deref() == Some(oact) {
                *react_ok += 1;
            }
            line.push(format!("f{}{:+}", sh.frame, sh.frame as i32 - of as i32));
        }
        *extra += r.hits.len().saturating_sub(ohits.len());
        // positions, frame by frame where both exist
        let (mut dsum, mut dn) = (0.0, 0);
        let (mut asum, mut an) = (0.0, 0);
        for sf in &r.frames {
            let i = sf.n as usize - 1;
            let Some(of) = fr.get(i) else { break };
            if let Some(dd) = &sf.dummy {
                let e = dd.pos.dot(FWD) - f(&of["d"][0]);
                e_dpos.add(e);
                e_dz.add(dd.pos.z - f(&of["d"][2]));
                dsum += e.abs();
                dn += 1;
            }
            if sf.anim.is_some() {
                let e = sf.pos.dot(FWD) - f(&of["a"][0]);
                e_apos.add(e);
                asum += e.abs();
                an += 1;
            }
        }
        // projectiles (recordings with a 'prj' list: phase 3), matched by spawn order: spawn frame, place at
        // spawn (along, side, height distance), frames alive (the recording's track may run past its end)
        let mut ptxt = String::new();
        if let Some(otr) = o["prj"].as_array() {
            let mut sp: Vec<(u32, u32, glam::Vec3, u32, glam::Vec3)> = Vec::new();
            for sf in &r.frames {
                for p in &sf.prj {
                    match sp.iter_mut().find(|x| x.0 == p.id) {
                        Some(x) => x.3 = sf.n,
                        None => sp.push((p.id, sf.n, p.pos, sf.n, sf.pos)),
                    }
                }
            }
            for (k, t) in otr.iter().enumerate() {
                let pts = t["pts"].as_array().cloned().unwrap_or_default();
                let Some(p0) = pts.first() else { continue };
                let Some(s) = sp.get(k) else {
                    *p_missing += 1;
                    continue;
                };
                let of0 = f(&p0[0]) + 1.0;
                e_pspawn.add(s.1 as f32 - of0);
                // reduce.py's lateral is to the right of the line (UE's +Y), the sim's -X
                let side = -FWD.cross(glam::Vec3::Z);
                // the recording's heights are from the attacker's root (capsule center, origin z above the
                // floor); the sim's are from the floor
                let o3 = FWD * f(&p0[1]) + side * f(&p0[2]) + glam::Vec3::Z * (f(&p0[3]) + f(&o["origin"][2]));
                // the place from the attacker (the attacker's own along error is its own line above)
                let oa = &fr[(of0 as usize - 1).min(fr.len() - 1)]["a"];
                let oa3 = FWD * f(&oa[0]) + side * f(&oa[1]) + glam::Vec3::Z * f(&oa[2]);
                let e = ((s.2 - s.4) - (o3 - oa3)).length();
                e_ppos.add(e);
                let olen = pts.len() as f32;
                // a track still alive at the recording's end is a lower bound only
                let cut = f(&pts[pts.len() - 1][0]) as usize + 1 >= fr.len();
                if !cut {
                    e_plife.add((s.3 - s.1 + 1) as f32 - olen);
                }
                let d = (s.2 - s.4) - (o3 - oa3);
                ptxt.push_str(&format!(" P{}: f{}{:+} ({:+.0},{:+.0},{:+.0})cm {}f/{}f", k + 1, s.1, s.1 as i32 - of0 as i32, d.dot(FWD), d.dot(side), d.z, s.3 - s.1 + 1, olen));
            }
            *p_extra += sp.len().saturating_sub(otr.len());
        }
        // the last hit's reaction length, when the recording saw it end
        if let (Some(sh), Some(oh)) = (r.hits.last(), ohits.last()) {
            let i = oh["f"].as_u64().unwrap_or(0) as usize;
            let oend = (i + 1..fr.len()).find(|&s| fr[s]["da"].as_str() == Some("Idle") || (fr[s]["da"].as_str() == Some("Guard") && fr[s - 1]["da"].as_str() != Some("Guard")));
            let send = r.frames.iter().filter(|x| x.n > sh.frame).find(|x| x.dummy.as_ref().is_some_and(|d| d.act == "Idle" || d.act == "Guard")).map(|x| x.n as usize - 1);
            if let (Some(a), Some(b)) = (oend, send) {
                e_rend.add(b as f32 - a as f32);
            }
        }
        // phase 4: frame data against the game's first free frames (the jump probes)
        let mut fdtxt = String::new();
        if label.starts_with("adv ") {
            let fd = r.frame_data();
            let last = ohits.last().and_then(|h| h["f"].as_u64()).unwrap_or(0) as usize;
            // obs frame i is sim frame i + 1; the probe's JumpBegin is `lag` frames after the free frame
            let free = |i: Option<usize>| match (i, lag) {
                (Some(i), Some(l)) => Some((i + 1).saturating_sub(l) as u32),
                _ => None,
            };
            let ga = free(first_jump(&fr, "aa", 0));
            let gd = free(first_jump(&fr, "da", last + 1));
            if let (Some(g), Some(sv)) = (ga, fd.atk_free) {
                e_afree.add(sv as f32 - g as f32);
            }
            if let (Some(g), Some(sv)) = (gd, fd.dmy_free) {
                e_dfree.add(sv as f32 - g as f32);
            }
            let gadv = match (ga, gd) {
                (Some(a), Some(b)) => Some(b as i32 - a as i32),
                _ => None,
            };
            if let (Some(g), Some(sv)) = (gadv, fd.adv) {
                e_adv.add((sv - g) as f32);
                *adv_n += 1;
            }
            let o = |v: Option<u32>| v.map(|x| format!("f{x}")).unwrap_or("-".into());
            let oi = |v: Option<i32>| v.map(|x| format!("{x:+}")).unwrap_or("unmeasured".into());
            fdtxt = format!(
                "\n    frame data: {}\n    free frames: attacker sim {} game {}, dummy sim {} game {}; advantage sim {} game {}",
                fd.line(),
                o(fd.atk_free),
                o(ga),
                o(fd.dmy_free),
                o(gd),
                oi(fd.adv),
                oi(gadv)
            );
        }
        say!(
            "  {label:18} hits {}/{}  {}  dummy pos err {:.1} cm, attacker {:.1} cm mean{}{}{fdtxt}",
            r.hits.len(),
            ohits.len(),
            line.join(" "),
            if dn > 0 { dsum / dn as f32 } else { 0.0 },
            if an > 0 { asum / an as f32 } else { 0.0 },
            d.wall.map(|w| format!("  (wall at {w:.0} cm)")).unwrap_or_default(),
            if ptxt.is_empty() { String::new() } else { format!("\n    projectiles{ptxt}") }
        );
    }
    for (a, name) in acc.iter().zip(["in-sample (the rules were fitted on these)", "held out (labels ending ' ho': not used by the fit)"]) {
        say!("error per mechanic, {name}:");
        a.show();
    }
    say!("unmeasured:");
    for u in rules["unmeasured"].as_array().into_iter().flatten() {
        say!("  reactions to {}", u.as_str().unwrap_or(""));
    }
    for u in rules["unidentified"].as_array().into_iter().flatten() {
        say!("  a hit in {} (hit {}, {:.2} dmg) matches no DamageParam row of the move", u["label"].as_str().unwrap_or(""), f(&u["k"]) + 1.0, f(&u["dmg"]));
    }
    say!("  hurt capsule height ({} cm, our model); the push split between the two fighters", dummy::CAP_H);
    say!("  reactions of every fighter but {pl}; reactions past a recording's next hit (cut)");
    say!("  the dummy's anim per reaction (the game picks it natively; ours is by name)");
    for n in notes {
        say!("note: {n}");
    }
    let n = obs["obs"].as_array().map(|a| a.len()).unwrap_or(0);
    Ok((n, acc))
}
