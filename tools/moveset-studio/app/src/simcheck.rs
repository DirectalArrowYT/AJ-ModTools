//! `--sim-check`: replay the AJBot calibration recordings (calib/obs, DESIGN.md 9d phase 2) in the sim with
//! the dummy and print the error per mechanic. The rules table was fitted on most of these recordings
//! (in-sample); the ones labelled " ho" are skipped by fit.py and reported apart as the out-of-sample error.

use crate::dummy::{self, DummyOpts, Stance};
use crate::project::Project;
use crate::sim::{Opts, Press, FWD};
use anyhow::{bail, Result};
use serde_json::Value;
use std::path::PathBuf;

const OBS: &str = include_str!("../../calib/obs/Pl02.json");

fn f(v: &Value) -> f32 {
    v.as_f64().unwrap_or(0.0) as f32
}

/// the scenario a recording ran (calib/scenarios.py): move, dummy, button presses, hold
fn scenario(label: &str) -> Option<(&'static str, DummyOpts, Press, u32)> {
    let every6 = |n: u32| Press::At((0..n).step_by(6).map(|i| i + 1).collect());
    let d = |stance, tech| DummyOpts { stance, tech, wall: None };
    Some(match label.split_whitespace().next()? {
        "reach" => ("Melee", d(Stance::Stand, false), Press::At(vec![1]), 2),
        "chain" => ("Melee", d(Stance::Stand, false), every6(240), 2),
        "chain_guard" => ("Melee", d(Stance::Guard, false), every6(240), 2),
        "ub_guard" => ("Unguardable", d(Stance::Guard, false), Press::At(vec![1]), 3),
        "q1" => ("Unique1", d(Stance::Stand, false), Press::At(vec![1]), 2),
        "q2" => ("Unique2", d(Stance::Stand, false), Press::At(vec![1]), 2),
        "air" if label.ends_with(" 0") => ("Melee", d(Stance::Air, false), Press::At(vec![1]), 2),
        "tech" => ("Melee", d(Stance::Stand, true), every6(200), 2),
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
}

impl Acc {
    fn show(&self) {
        if self.react_n == 0 && self.whiff_n == 0 {
            println!("  no recordings");
            return;
        }
        println!("  hit frame          {}", self.e_frame.show("f"));
        println!("  hits missed {}, extra {}; whiffs reproduced {}/{}", self.missing, self.extra, self.whiff_ok, self.whiff_n);
        println!("  damage             {}", self.e_dmg.show(""));
        println!("  hit stop (dummy)   {}", self.e_hsd.show("f"));
        println!("  hit stop (attacker){}", self.e_hsa.show("f"));
        println!("  reaction act       {}/{} match", self.react_ok, self.react_n);
        println!("  reaction length    {}", self.e_rend.show("f"));
        println!("  dummy along        {}", self.e_dpos.show(" cm"));
        println!("  dummy height       {}", self.e_dz.show(" cm"));
        println!("  attacker along     {}", self.e_apos.show(" cm"));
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
    let obs: Value = serde_json::from_str(OBS)?;
    if obs["fighter"].as_str() != Some(pl) {
        bail!("calib/obs has recordings of {} only", obs["fighter"].as_str().unwrap_or("?"));
    }
    let rules = dummy::rules();
    let hp = dummy::hp(pl).unwrap_or(250.0);
    // the recordings ran on the unmodded game
    let vanilla = Project { dir: PathBuf::new(), name: String::new(), edits: Vec::new(), timing: Vec::new(), adds: Vec::new(), vanilla: true };
    let (fm, fi) = crate::cli::fighter(pl, Some(&vanilla))?;
    let quiet = |_: String| {};
    let mut acc = [Acc::default(), Acc::default()];
    let mut notes: Vec<String> = Vec::new();
    println!("sim-check {pl}: {} recordings from {}", obs["obs"].as_array().map(|a| a.len()).unwrap_or(0), obs["build"].as_str().unwrap_or("?"));
    for o in obs["obs"].as_array().into_iter().flatten() {
        let label = o["label"].as_str().unwrap_or("");
        let Some((attack, d, press, hold)) = scenario(label) else {
            println!("  {label:16} not replayed (the sim's air dummy jumps on frame 1 only)");
            continue;
        };
        let fr = o["frames"].as_array().cloned().unwrap_or_default();
        let ho = label.ends_with(" ho");
        let mut d = d;
        d.wall = wall_along(&obs, o);
        let Acc { e_frame, e_dmg, e_hsd, e_hsa, e_dpos, e_dz, e_apos, e_rend, react_ok, react_n, missing, extra, whiff_ok, whiff_n } = &mut acc[ho as usize];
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
                e_apos.add(sf.pos.dot(FWD) - f(&of["a"][0]));
            }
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
        println!(
            "  {label:18} hits {}/{}  {}  dummy pos err {:.1} cm mean{}",
            r.hits.len(),
            ohits.len(),
            line.join(" "),
            if dn > 0 { dsum / dn as f32 } else { 0.0 },
            d.wall.map(|w| format!("  (wall at {w:.0} cm)")).unwrap_or_default()
        );
    }
    for (a, name) in acc.iter().zip(["in-sample (the rules were fitted on these)", "held out (labels ending ' ho': not used by the fit)"]) {
        println!("error per mechanic, {name}:");
        a.show();
    }
    println!("unmeasured:");
    for u in rules["unmeasured"].as_array().into_iter().flatten() {
        println!("  reactions to {}", u.as_str().unwrap_or(""));
    }
    for u in rules["unidentified"].as_array().into_iter().flatten() {
        println!("  a hit in {} (hit {}, {:.2} dmg) matches no DamageParam row of the move", u["label"].as_str().unwrap_or(""), f(&u["k"]) + 1.0, f(&u["dmg"]));
    }
    println!("  hurt capsule height ({} cm, our model); the push split between the two fighters", dummy::CAP_H);
    println!("  reactions of every fighter but {pl}; reactions past a recording's next hit (cut)");
    println!("  the dummy's anim per reaction (the game picks it natively; ours is by name)");
    for n in notes {
        println!("note: {n}");
    }
    Ok(())
}
