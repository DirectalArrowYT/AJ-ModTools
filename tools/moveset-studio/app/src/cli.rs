//! Headless commands, so scripts and agents can do the whole job without the window:
//! list moves -> show a move's values and notifies -> set values / retime notifies -> export.
//! Every change goes into the same project files the app uses (edits.txt, timing.txt).

use crate::import::{self, Fmcli};
use crate::project::{self, Project, Seg};
use crate::{apply_timing, data, load_fighter, load_move, timing_for, Fighter, Move};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const USAGE: &str = "\
moveset-studio                                    open the app
moveset-studio --roster [--force]                 the selectable fighters (game command lists, Deluxe clones)
moveset-studio --list <PlNN> [<project>]          attacks and the anims each plays (index, anim key, DB step);
                                                  with <project>, its adds and Lua (<project>/lua/) applied
moveset-studio --lua <project> <PlNN> <Attack>    copy the move's ActionAttack<Attack>.lua (the copy the game runs:
                                                  mods, a Deluxe clone's base) into <project>/lua/ to edit by hand;
                                                  --list/--sim/--show with the project read it, --export packs it
moveset-studio --lua-step <project> <PlNN> <Attack> ground|air [--row N] [--anim <AnimId>]
moveset-studio --new-montage <project> <new AM name or /Game path> <from montage /Game path> [<clip>] [--len <seconds>]
moveset-studio --anim-row <project> <PlNN or anim table /Game path> <key> <montage>
                                                  a new combo step: copies the last <Attack>_Ground_N/_Air_N function
                                                  as N+1, chains it from N on the next press (NextAttack), and sets
                                                  its InitializeActionAttack row (--row, default one past the file's
                                                  highest) and TrackingProcess anim (--anim, e.g. EPl20...::at004_x)
moveset-studio --show <PlNN> <Attack> <anim> [<project>]
                                                  a move's notifies (with index) and its hitbox/damage values
                                                  as `<file> <path> = <value>`; with <project>, its edits applied
moveset-studio --set <project> <file> <path> <value>
                                                  change one DB value (file and path as --show prints them)
moveset-studio --time <project> <PlNN> <Attack> <anim> <id> <start> <end>
                                                  retime a notify; <id> as --show prints it (#N montage notify,
                                                  <clip>:N clip notify); times in seconds, or fN for game frame N
                                                  (one-based, 60 fps after ANS_AnimSpeed, as the timeline shows)
moveset-studio --trim <project> <PlNN> <Attack> <anim> <from> <to> | off
                                                  cut the move's animation down to <from>..<to> (times as --time,
                                                  on the untrimmed move; - for its start / end); notifies outside
                                                  don't play, the rest shift with it; off plays it whole again.
                                                  --show/--time/--add-notify then use the trimmed move's times
moveset-studio --remove <project> <PlNN> <Attack> <anim> <id>
moveset-studio --restore <project> <PlNN> <Attack> <anim> <id>
                                                  drop a notify from this move, or bring it back
moveset-studio --add-notify <project> <PlNN> <Attack> <anim> <from> <start> <end> [<param>=<value>...]
                                                  a new montage notify, a copy of <from>: an id of this move as
                                                  --show prints it (#N, <clip>:N, +N), a class name
                                                  (ANS_AttackCancelFlag, AN_PlayEffect_Niagara, AN_PlaySound...;
                                                  the copy comes from a cached fighter's move) or <asset>:N.
                                                  Times as --time (end ignored for instant notifies); params as
                                                  --notify-classes prints them, e.g. CancelParam[0].Command=Dash
                                                  CancelParam[0].CancelPattern=HitCancel, NiagaraTemplate=/Game/..,
                                                  SocketName=R_hand, LocationOffset.X=-30, SoundName=..; an index
                                                  one past the end adds an entry (CancelParam[1].Command=Jump)
moveset-studio --notify-set <project> <PlNN> <Attack> <anim> +N <param> <value>
                                                  change a parameter of an added notify (+N as --show prints it);
                                                  --time / --remove work on +N too
moveset-studio --notify-classes [<filter>]        notify classes that can be added, with an example's params
moveset-studio --parity <PlNN>                    the Play tab's parity line: sim vs that fighter's recordings
moveset-studio --choices [<key>]                  enum-like DB keys (DamageType...) and the values the cached DBs use
moveset-studio --add-file <project> <file> <new file>
moveset-studio --add-row <project> <file> <row> <new row>
moveset-studio --add-item <project> <file> <path to a list entry, ending in [N]> [<key>=<value>...]
moveset-studio --add-key <project> <file> <path> <value>
                                                  new DB file / row / list entry (copies) or a missing key;
                                                  then --set their values like any other (adds.txt)
moveset-studio --keys <project> <file> <path>     keys the object at <path> lacks that the same place has in
                                                  other rows / fighters (with an example value), for --add-key
moveset-studio --remove-row <project> <file> <row>
moveset-studio --remove-item <project> <file> <path to a list entry, ending in [N]>
moveset-studio --remove-key <project> <file> <path>
moveset-studio --remove-file <project> <file>     remove a DB row / list entry (a hitbox: <step>.コリジョン[N]) /
                                                  key / whole file (export drops its dblist line); warns about
                                                  hitboxes, DB values and Lua that still name it; --revert add N
moveset-studio --clone-prj <project> <PlNN> <Attack> <Prj name> <new name>
                                                  a new projectile file copied from one the move fires, plus a
                                                  copy of its 弾 entry firing the new one (dblist line on export)
moveset-studio --revert <project> all|<file> <path>|time <montage> <id>|add <N>
moveset-studio --changes <project>                list the project's edits
moveset-studio --base <project> mods|vanilla      edit on top of the installed mods (default) or the vanilla game
moveset-studio --export <project>                 build out/zzz_<Name>loose_P.pak and/or out/zzz_<Name>_P.utoc
moveset-studio --sim <PlNN> <Attack> [--frames N] [--air] [--no-press | --press f1,f2..] [--hold N]
                [--hit] [--block] [--rising] [--dist cm] [--dummy stand|air|guard] [--tech] [--project <dir>]
                                                  training stage: run the move's Lua on a 60 fps clock and print
                                                  each frame (montage, montage frame, rate, DB step and row, hit
                                                  window, open windows, events), the hit frames per step, and
                                                  every native the script called tagged db/model/approx/stub.
                                                  --dummy puts the calibrated dummy at --dist (phase 2): real
                                                  hit tests, hit stop, damage, measured reactions
moveset-studio --sim-check [<PlNN>]               replay the AJBot calibration recordings (calib/obs) in the sim
                                                  and print the error per mechanic
moveset-studio --check <PlNN> [<Attack>]          smoke test
moveset-studio --fx-show <system>                 what can be edited in an effect (MS_LAYER for a mod's paks)
moveset-studio --fx-set <project> <system> mesh <emitter> <renderer#> <entry#> = sx sy sz
               --fx-set <project> <system> color <curve> = hue sat val r g b
               --fx-set <project> <system> literal <script> <float#> = v
               --fx-set <project> <system> mi <material instance> <param> = v [v v v]
                                                  record an effect edit (a value back at base drops it)
moveset-studio --fx-copy <project> <system> <montage> [<clip>]
                                                  that move plays its own copy of the system (prints the copy's
                                                  path; --fx-set it to edit only that move's effect). <clip>: the
                                                  clip that holds the notify, for a clip notify; run it for each
                                                  notify of the move that plays it (they share one copy)
moveset-studio --fx <game path> [--paks <dir>] [--disasm] [--sim <frames>]
                                                  an effect system: emitters (CPU/GPU), renderers, materials, scripts;
                                                  decodes every VectorVM script. --paks reads another Paks folder
                                                  (e.g. vanilla plus a mod's paks); --sim runs it at 60 fps and
                                                  prints particle counts and the first particle per emitter
moveset-studio --bones <PlNN> <Attack> <anim> [<filter>]
                                                  debug: detected helper bones and how each bone is keyed
";

/// Some(exit code) when args are a headless command
pub fn run(args: &[String]) -> Option<i32> {
    let cmd = args.get(1)?.as_str();
    let a: Vec<&str> = args.iter().skip(2).map(|s| s.as_str()).collect();
    let r = match cmd {
        "--help" | "-h" => {
            print!("{USAGE}");
            Ok(())
        }
        "--roster" => roster(a.first() == Some(&"--force")),
        "--bones" if a.len() >= 3 => bones(a[0], a[1], a[2], a.get(3).copied().unwrap_or("")),
        "--list" => list(a.first().copied().unwrap_or("Pl02"), a.get(1).copied()),
        "--lua" if a.len() == 3 => lua_copy(a[0], a[1], a[2]).map(|(f, new)| println!("{} {}", if new { "copied to" } else { "already in the project:" }, f.display())),
        "--lua-step" if a.len() >= 4 => lua_step(a[0], a[1], a[2], a[3], &a[4..]),
        "--new-montage" if a.len() >= 3 => new_montage(a[0], a[1], a[2], &a[3..]),
        "--anim-row" if a.len() == 4 => anim_row(a[0], a[1], a[2], a[3]),
        "--show" if a.len() >= 3 => show(a[0], a[1], a[2], a.get(3).copied()),
        "--set" if a.len() == 4 => set(a[0], a[1], a[2], a[3]),
        "--time" if a.len() == 7 => time(a[0], a[1], a[2], a[3], a[4], a[5], a[6]),
        "--trim" if a.len() >= 5 => trim(a[0], a[1], a[2], a[3], &a[4..]),
        "--remove" if a.len() == 5 => remove(a[0], a[1], a[2], a[3], a[4], true),
        "--restore" if a.len() == 5 => remove(a[0], a[1], a[2], a[3], a[4], false),
        "--revert" if a.len() >= 2 => revert(a[0], &a[1..]),
        "--changes" if a.len() == 1 => changes(a[0]),
        "--add-notify" if a.len() >= 7 => add_notify(a[0], a[1], a[2], a[3], a[4], a[5], a[6], &a[7..]),
        "--notify-set" if a.len() == 7 => notify_set(a[0], a[1], a[2], a[3], a[4], a[5], a[6]),
        "--notify-classes" => notify_classes(a.first().copied().unwrap_or("")),
        "--choices" => choices(a.first().copied().unwrap_or("")),
        "--add-file" if a.len() == 3 => add(a[0], project::Add::File { src: db_rel(a[1]), new: db_rel(a[2]) }),
        "--add-row" if a.len() == 4 => add(a[0], project::Add::Row { file: db_rel(a[1]), row: a[2].into(), new: a[3].into() }),
        "--add-item" if a.len() >= 3 => add(
            a[0],
            project::Add::Item {
                file: db_rel(a[1]),
                path: project::parse_path(a[2]),
                set: a[3..].iter().filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            },
        ),
        "--add-key" if a.len() == 4 => add(a[0], project::Add::Key { file: db_rel(a[1]), path: project::parse_path(a[2]), value: a[3].into() }),
        "--keys" if a.len() == 3 => keys(a[0], a[1], a[2]),
        "--remove-row" if a.len() == 3 => drop(a[0], db_rel(a[1]), vec![Seg::Key(a[2].into())]),
        "--remove-item" if a.len() == 3 => {
            let path = project::parse_path(a[2]);
            if matches!(path.last(), Some(Seg::Idx(_))) { drop(a[0], db_rel(a[1]), path) } else { Err(anyhow::anyhow!("{}: end the path in [N]", a[2])) }
        }
        "--remove-key" if a.len() == 3 => drop(a[0], db_rel(a[1]), project::parse_path(a[2])),
        "--remove-file" if a.len() == 2 => drop(a[0], db_rel(a[1]), Vec::new()),
        "--clone-prj" if a.len() == 5 => clone_prj(a[0], a[1], a[2], a[3], a[4]),
        "--base" if a.len() == 2 && (a[1] == "mods" || a[1] == "vanilla") => base(a[0], a[1]),
        "--export" => export(a.first().copied().unwrap_or(".")),
        "--fx" if !a.is_empty() => fx(&a),
        "--fx-set" if a.len() >= 5 => fx_set(&a),
        "--fx-copy" if a.len() >= 3 => fx_copy(&a),
        "--fx-show" if !a.is_empty() => fx_show(a[0]),
        "--shader" if !a.is_empty() => shader(&a),
        "--sim" if a.len() >= 2 => sim(a[0], a[1], &a[2..]),
        "--sim-check" => crate::simcheck::run(a.first().copied().unwrap_or("Pl02")),
        "--parity" => {
            println!("{}", crate::simcheck::parity(a.first().copied().unwrap_or("Pl02")));
            Ok(())
        }
        "--check" => crate::check(a.first().copied().unwrap_or("Pl02"), a.get(1).copied()),
        c if c.starts_with("--") => {
            eprint!("{USAGE}");
            return Some(2);
        }
        _ => return None,
    };
    Some(match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e:#}");
            1
        }
    })
}

fn log(s: String) {
    eprintln!("{s}");
}

/// `base`: the project whose base setting (installed mods or vanilla) applies; without one, mods are laid over
pub(crate) fn fighter(pl: &str, base: Option<&Project>) -> Result<(Fmcli, Fighter)> {
    let fm = Fmcli::from_env();
    let f = load_fighter(&fm, pl, false, base, &log)?;
    if !f.mods.is_empty() {
        eprintln!("{pl}: modded by {} (values include them)", f.mods.join(", "));
    }
    Ok((fm, f))
}

pub(crate) fn attack_index(f: &Fighter, name: &str) -> Result<usize> {
    f.attacks
        .iter()
        .position(|a| a.name.eq_ignore_ascii_case(name))
        .with_context(|| format!("no attack {name}; --list {} shows them", f.pl))
}

/// `--sim` options -> sim::Opts and the project dir
pub fn sim_opts(rest: &[&str]) -> Result<(crate::sim::Opts, Option<String>)> {
    use crate::sim::{Opts, Press};
    let mut o = Opts::default();
    let mut proj = None;
    let mut it = rest.iter();
    while let Some(&k) = it.next() {
        let mut val = || it.next().copied().with_context(|| format!("{k} needs a value"));
        match k {
            "--frames" => o.max_frames = val()?.parse()?,
            "--air" => o.ground = false,
            "--no-press" => o.press = Press::None,
            "--press" => o.press = Press::At(val()?.split(',').map(|f| f.trim_start_matches('f').parse()).collect::<Result<_, _>>()?),
            "--hold" => o.hold = val()?.parse()?,
            "--hit" => o.hit = true,
            "--block" => o.blocked = true,
            "--rising" => o.rising = true,
            "--dist" => o.target_dist = val()?.parse()?,
            "--dummy" => {
                use crate::dummy::{DummyOpts, Stance};
                let stance = match val()? {
                    "stand" => Stance::Stand,
                    "air" => Stance::Air,
                    "guard" => Stance::Guard,
                    "crouch" => bail!("the game has no crouch (no crouch anims or state): stand, air or guard"),
                    v => bail!("--dummy {v}: stand, air or guard"),
                };
                o.dummy = Some(DummyOpts { stance, tech: o.dummy.as_ref().is_some_and(|d| d.tech), wall: o.dummy.as_ref().and_then(|d| d.wall) });
            }
            "--tech" => o.dummy.get_or_insert_with(Default::default).tech = true,
            "--wall" => o.dummy.get_or_insert_with(Default::default).wall = Some(val()?.parse()?),
            "--project" => proj = Some(val()?.to_string()),
            _ => bail!("unknown --sim option {k}"),
        }
    }
    Ok((o, proj))
}

fn sim(pl: &str, attack: &str, rest: &[&str]) -> Result<()> {
    let (opts, proj) = sim_opts(rest)?;
    let p = proj.as_deref().map(|d| Project::open_or_new(Path::new(d))).transpose()?;
    let (fm, f) = fighter(pl, p.as_ref())?;
    let ai = attack_index(&f, attack)?;
    let empty = Project { dir: PathBuf::new(), name: String::new(), edits: Vec::new(), timing: Vec::new(), notifies: Vec::new(), adds: Vec::new(), vanilla: false, fx: Vec::new(), fx_copies: Vec::new() };
    let r = crate::run_sim(&fm, &f, p.as_ref().unwrap_or(&empty), ai, opts, &log)?;
    print!("{}", r.text(pl));
    for l in &r.log {
        eprintln!("lua: {l}");
    }
    Ok(())
}

/// which skeleton bones a move's first clip keys, and how far each strays from the bind pose (debugging posing)
fn bones(pl: &str, attack: &str, anim: &str, filter: &str) -> Result<()> {
    let (fm, f) = fighter(pl, None)?;
    let ai = attack_index(&f, attack)?;
    let m = load_move(&fm, &f, ai, anim.parse()?, &log)?;
    let c = m.clips.iter().find(|c| c.anim.is_some()).context("no clip with keys")?;
    let (a, map) = c.anim.as_ref().unwrap();
    println!("clip {}  {} frames @ {} fps, {} tracks", c.seg.clip_path, a.frames, a.fps, a.tracks.len());
    for h in &f.skel.helpers {
        println!("helper {} <- joint {} ({:?}, axis {:.2?})", f.skel.names[h.bone], f.skel.names[h.joint], h.rule, h.axis);
    }
    let fl = filter.to_lowercase();
    for (i, n) in f.skel.names.iter().enumerate() {
        if !fl.is_empty() && !n.to_lowercase().contains(&fl) {
            continue;
        }
        let parent = f.skel.parents[i];
        let pn = if parent >= 0 { f.skel.names[parent as usize].as_str() } else { "-" };
        let (bs, br, bp) = f.skel.bind_local[i].to_scale_rotation_translation();
        let s = match map[i].map(|k| &a.tracks[k]) {
            None => "not keyed".to_string(),
            Some(t) => {
                let mut rmax = 0f32;
                let mut pmax = 0f32;
                for fr in 0..a.frames.max(1) {
                    if let Some(r) = t.sample_rot(fr as f32) {
                        rmax = rmax.max(r.angle_between(br).to_degrees());
                    }
                    if let Some(p) = t.sample_pos(fr as f32) {
                        pmax = pmax.max(p.distance(bp));
                    }
                }
                format!("keyed rot {}  pos {}  scl {}  max {rmax:.1} deg / {pmax:.2} cm from bind", t.rot.len(), t.pos.len(), t.scl.len())
            }
        };
        let _ = bs;
        println!("{i:4} {n:28} <- {pn:24} {s}");
    }
    Ok(())
}

fn roster(force: bool) -> Result<()> {
    let fm = Fmcli::from_env();
    let fallback = project::fighters(&fm).into_iter().collect();
    for (pl, n) in crate::roster::roster(&fm, crate::roster::paks_dir(&fm.exe).as_deref(), &fallback, force)? {
        println!("{pl}\t{n}");
    }
    Ok(())
}

fn list(pl: &str, proj: Option<&str>) -> Result<()> {
    let p = proj.map(|d| Project::open_or_new(Path::new(d))).transpose()?;
    let (_, f) = fighter(pl, p.as_ref())?;
    for a in &f.attacks {
        let (title, input) = crate::roster::attack_title(&a.name, &f.moves);
        let input = if input.is_empty() { String::new() } else { format!("  input {input}") };
        println!("{}  [{title}]{input}  (DB {})", a.name, a.db_rel);
        for g in crate::roster::groups(&a.name, &a.anims) {
            println!("  {}", g.label);
            for (i, p) in &g.parts {
                let m = &a.anims[*i];
                let montage = f.table.get(&m.key).map(|p| import::slug(p)).unwrap_or_else(|| format!("({})", crate::roster::missing_anim(&m.key)));
                let p = if g.parts.len() > 1 { format!("({p}) ") } else { String::new() };
                println!("    {i}  {p}{}  step {}  {}  [{}]", m.key, m.step.map(|s| s.to_string()).unwrap_or("-".into()), montage, m.func);
            }
        }
    }
    Ok(())
}

/// every scalar under `v` as (path, value)
fn flatten(v: &Value, path: &mut Vec<Seg>, out: &mut Vec<(Vec<Seg>, String)>) {
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                path.push(Seg::Key(k.clone()));
                flatten(x, path, out);
                path.pop();
            }
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                path.push(Seg::Idx(i));
                flatten(x, path, out);
                path.pop();
            }
        }
        _ => out.push((path.clone(), project::scalar_text(v).unwrap_or_default())),
    }
}

fn print_values(file: &str, vanilla: &Value, root: Vec<Seg>, p: Option<&Project>) {
    let Some(sub) = project::get(vanilla, &root) else { return };
    let mut rows = Vec::new();
    flatten(sub, &mut root.clone(), &mut rows);
    for (path, v) in rows {
        let edit = p.and_then(|p| p.edit_for(file, &path));
        match edit {
            Some(e) => println!("  {file} {} = {}   (vanilla {v})", project::path_text(&path), e.new),
            None => println!("  {file} {} = {v}", project::path_text(&path)),
        }
    }
}

fn show(pl: &str, attack: &str, anim: &str, proj: Option<&str>) -> Result<()> {
    let p = proj.map(|d| Project::open_or_new(Path::new(d))).transpose()?;
    let (fm, f) = fighter(pl, p.as_ref())?;
    let ai = attack_index(&f, attack)?;
    let a = &f.attacks[ai];
    let ni: usize = anim.parse().context("<anim> is the index --list prints")?;
    let ma = a.anims.get(ni).with_context(|| format!("{} has {} anims", a.name, a.anims.len()))?;
    let mut m = load_move(&fm, &f, ai, ni, &log)?;
    if let Some(p) = &p {
        apply_timing(p, &mut m);
    }
    let mo = &m.montage;
    println!("{} anim {ni}: {}  montage {}", a.name, ma.key, mo.path);
    println!("length {:.4}s, {:.0} game frames", mo.length, mo.frame(mo.length) - 1.0);
    if let Some((from, to)) = mo.trim {
        println!(
            "trimmed: plays {from:.4}s to {to:.4}s of the {:.4}s montage (times below are the trimmed move's; --trim ... off undoes)",
            mo.untrimmed_length()
        );
    }
    for (name, t, next) in &mo.sections {
        println!("section {name} at {t:.4}s (f{:.1}) -> {next}", mo.frame(*t));
    }
    println!("notifies (id for --time/--remove: #N montage notify, <clip>:N clip notify):");
    for n in &m.notifies {
        let id = format!("{:<5}", notify_id(n));
        let frames = if n.dur > 0.0 {
            format!("f{:.1}-f{:.1}", mo.frame(n.t), mo.frame(n.t + n.dur))
        } else {
            format!("f{:.1}", mo.frame(n.t))
        };
        let edited = if n.cut {
            "   CUT (outside the trim)".to_string()
        } else if n.removed {
            "   REMOVED".to_string()
        } else if (n.t - n.v_t).abs() > 1e-6 || (n.dur - n.v_dur).abs() > 1e-6 {
            format!("   (vanilla {:.4}+{:.4}s)", n.v_t, n.v_dur)
        } else {
            String::new()
        };
        let src = String::new();
        println!(
            "  {id} {:<28} {:.4}s +{:.4}s  {frames}{src}  {}{edited}",
            n.name,
            n.t,
            n.dur,
            data::short_props(&n.props)
        );
    }
    for (si, sg) in m.montage.segments.iter().enumerate() {
        let fx: Vec<&str> = m
            .notifies
            .iter()
            .filter(|n| n.seg == Some(si) && !n.removed && crate::notify_lane(n).is_some_and(|l| l.0 >= 4))
            .map(|n| n.name.as_str())
            .collect();
        if !fx.is_empty() {
            println!(
                "note: clip {} carries {} effect/sound/face notifies of its own; they fire in this montage too \
                 (--remove drops one for this move only)",
                sg.clip_name(),
                fx.len()
            );
        }
    }
    let ap_file = format!("{}/AttackParam.json", a.db_rel);
    let dp_file = format!("{}/DamageParam.json", a.db_rel);
    let (key, hb) = match ma.step {
        Some(s) => a.hitboxes(s, ma.key.to_lowercase().contains("air")),
        None => Default::default(),
    };
    let print_prj = || {
        for (name, file, v) in &a.projectiles {
            println!("projectile {name} (fired by this move):");
            print_values(file, v, Vec::new(), p.as_ref());
        }
    };
    if key.is_empty() {
        println!("no AttackParam step for this anim");
        print_prj();
        return Ok(());
    }
    println!("hitboxes: AttackParam {key}");
    print_values(&ap_file, &a.attack_param, vec![Seg::Key(key.clone())], p.as_ref());
    let mut rows: Vec<String> = Vec::new();
    for (i, h) in hb.iter().enumerate() {
        let path = vec![Seg::Key(key.clone()), Seg::Key("コリジョン".into()), Seg::Idx(i), Seg::Key("ダメージ設定".into())];
        let row = p.as_ref().and_then(|p| p.edit_for(&ap_file, &path)).map(|e| e.new.clone()).unwrap_or_else(|| h.damage_row.clone());
        if !rows.contains(&row) {
            rows.push(row);
        }
    }
    for row in rows {
        println!("damage row {row}:");
        print_values(&dp_file, &a.damage_param, vec![Seg::Key(row)], p.as_ref());
    }
    print_prj();
    Ok(())
}

/// "#N" for a montage notify, "<clip>:N" for a clip notify
fn notify_id(n: &data::Notify) -> String {
    if let Some(k) = n.added {
        return format!("+{}", k + 1);
    }
    let i = n.idx.unwrap_or(0);
    if n.clip.is_empty() {
        format!("#{i}")
    } else {
        format!("{}:{i}", n.clip)
    }
}

fn find_notify(m: &Move, id: &str) -> Result<usize> {
    let want = if id.contains(':') || id.starts_with('#') || id.starts_with('+') { id.to_string() } else { format!("#{id}") };
    m.notifies.iter().position(|n| notify_id(n) == want).with_context(|| format!("no notify {want} (ids as --show prints them)"))
}

fn open_move(proj: &str, pl: &str, attack: &str, anim: &str) -> Result<(Project, Move)> {
    let p = Project::open_or_new(Path::new(proj))?;
    let (fm, f) = fighter(pl, Some(&p))?;
    let ai = attack_index(&f, attack)?;
    let ni: usize = anim.parse().context("<anim> is the index --list prints")?;
    let mut m = load_move(&fm, &f, ai, ni, &log)?;
    apply_timing(&p, &mut m);
    Ok((p, m))
}

/// --trim: the move plays only <from>..<to> of its montage (times on the untrimmed move), or all of it again (off)
fn trim(proj: &str, pl: &str, attack: &str, anim: &str, range: &[&str]) -> Result<()> {
    let p = Project::open_or_new(Path::new(proj))?;
    let (fm, f) = fighter(pl, Some(&p))?;
    let ai = attack_index(&f, attack)?;
    let ni: usize = anim.parse().context("<anim> is the index --list prints")?;
    let mut m = load_move(&fm, &f, ai, ni, &log)?;
    crate::apply_timing_trim(&p, &mut m, false);
    let mo = &m.montage;
    let short = import::slug(&mo.path);
    if range == ["off"] {
        p.set_trim(&mo.path, None)?;
        println!("{short}: plays whole again ({:.4}s, {:.0} frames)", mo.length, mo.frame(mo.length) - 1.0);
        return Ok(());
    }
    let [from, to] = range else { bail!("--trim <project> <PlNN> <Attack> <anim> <from> <to> | off") };
    let tm = |s: &str, dflt: f32| -> Result<f32> { if s == "-" { Ok(dflt) } else { parse_time(&m, s) } };
    let (t0, t1) = (tm(from, 0.0)?, tm(to, mo.length)?);
    if t0 < -1e-4 || t1 > mo.length + 1e-4 || t1 - t0 < 1.0 / 60.0 {
        bail!("trim inside the montage (0 to {:.4}s, f1 to f{:.0}), end after start", mo.length, mo.frame(mo.length));
    }
    let (t0, t1) = (t0.max(0.0), t1.min(mo.length));
    p.set_trim(&mo.path, Some((t0, t1)))?;
    let was = format!("{short}: plays {t0:.4}s to {t1:.4}s (f{:.1} to f{:.1}) of {:.4}s", mo.frame(t0), mo.frame(t1), mo.length);
    crate::apply_timing(&p, &mut m);
    let cut: Vec<String> = m.notifies.iter().filter(|n| n.cut).map(|n| format!("{} {}", notify_id(n), n.name)).collect();
    println!("{was}; now {:.4}s, {:.0} frames", m.montage.length, m.montage.frame(m.montage.length) - 1.0);
    if !cut.is_empty() {
        println!("outside the trim, so they don't play: {}", cut.join(", "));
    }
    Ok(())
}

fn remove(proj: &str, pl: &str, attack: &str, anim: &str, id: &str, removed: bool) -> Result<()> {
    let (mut p, m) = open_move(proj, pl, attack, anim)?;
    let i = find_notify(&m, id)?;
    if let Some(k) = m.notifies[i].added {
        if !removed {
            bail!("{id} is an added notify: --add-notify it again");
        }
        let n = p.notifies.remove(k);
        p.save()?;
        println!("{} {id} {}: added notify removed", import::slug(&m.montage.path), n.name);
        return Ok(());
    }
    let mut e = timing_for(&m, i, None).context("notify has no index")?;
    e.removed = removed;
    let what = format!("{} {} {}", import::slug(&m.montage.path), notify_id(&m.notifies[i]), e.name);
    p.set_timing(e);
    p.save()?;
    println!("{what}: {}", if removed { "removed" } else { "restored" });
    Ok(())
}

/// the DB json `file` (relative to DB/, as --show prints it) that edits are made against: vanilla from the fmcli
/// cache, or with the installed mods laid over it unless the project's base is vanilla
fn vanilla_db(fm: &Fmcli, file: &str, p: &Project) -> Result<Value> {
    let pl = project::fighter_of(file).context("only fighter DB files (Character/Player/PlNN/...) for now")?;
    let db = crate::modpaks::fighter_db(fm, pl, !p.vanilla, &crate::modpaks::export_prefix(&p.name), &log);
    let db = project::staged_db(Some(p), pl, &db)?;
    let name = Path::new(file).file_name().and_then(|f| f.to_str()).unwrap_or(file);
    let hit: Option<PathBuf> = import::find_files(&db, name).find(|p| p.to_string_lossy().replace('\\', "/").ends_with(&format!("DB/{file}")));
    let hit = hit.with_context(|| format!("{file} not in the cache; run --list {pl} first"))?;
    let v = data::read_db(&hit);
    if v.is_null() {
        bail!("could not read {}", hit.display());
    }
    Ok(v)
}

fn set(proj: &str, file: &str, path: &str, value: &str) -> Result<()> {
    let mut p = Project::open_or_new(Path::new(proj))?;
    let fm = Fmcli::from_env();
    let v = vanilla_db(&fm, file, &p)?;
    let segs = project::parse_path(path);
    let cur = project::get(&v, &segs).with_context(|| format!("{path} not found in {file} (dbedit only changes existing values)"))?;
    let old = project::scalar_text(cur).with_context(|| format!("{path} is not a single value"))?;
    if (cur.is_number() || old.parse::<f64>().is_ok()) && value.parse::<f64>().is_err() {
        bail!("{path} is a number, got {value}");
    }
    p.set(file, &segs, &old, value);
    p.save()?;
    println!("{file} {} : {old} -> {value}{}", project::path_text(&segs), if old == value { " (back to vanilla, edit removed)" } else { "" });
    Ok(())
}

fn time(proj: &str, pl: &str, attack: &str, anim: &str, id: &str, start: &str, end: &str) -> Result<()> {
    let (mut p, m) = open_move(proj, pl, attack, anim)?;
    let i = find_notify(&m, id)?;
    let n = &m.notifies[i];
    if n.cut {
        bail!("{id} is outside this move's trim; change the trim (--trim) to reach it");
    }
    if n.removed {
        bail!("{id} is removed in this project; --restore it first");
    }
    let tm = |s: &str| -> Result<f32> {
        Ok(match s.strip_prefix('f') {
            Some(fr) => m.montage.time_of_frame(fr.parse().with_context(|| format!("bad frame {s}"))?),
            None => s.parse().with_context(|| format!("bad time {s}"))?,
        })
    };
    let (mut t0, mut t1) = (tm(start)?, if end == "-" { tm(start)? } else { tm(end)? });
    // keep vanilla values exact when a frame lands on them
    for t in [&mut t0, &mut t1] {
        for v in [n.v_t, n.v_t + n.v_dur] {
            if (*t - v).abs() < 1e-5 {
                *t = v;
            }
        }
    }
    let (lo, hi) = match n.seg.and_then(|s| m.montage.segments.get(s)) {
        Some(s) => (s.start_pos, s.start_pos + s.len()),
        None => (0.0, m.montage.length),
    };
    if t0 < lo - 1e-4 || t0 > hi + 1e-4 || t1 > hi + 1e-4 {
        bail!("times must be inside {} ({lo:.4} to {hi:.4}s)", if n.clip.is_empty() { "the montage" } else { "the clip's segment" });
    }
    let dur = if n.v_dur > 0.0 {
        if t1 <= t0 {
            bail!("end must be after start");
        }
        t1 - t0
    } else {
        0.0
    };
    if let Some(k) = n.added {
        p.notifies[k].t = t0 + m.montage.trim_from();
        p.notifies[k].dur = dur;
        p.save()?;
        println!("{} {} {}: -> {t0:.4}+{dur:.4}s (f{:.1}-f{:.1})", import::slug(&m.montage.path), notify_id(n), n.name, m.montage.frame(t0), m.montage.frame(t0 + dur));
        return Ok(());
    }
    let e = timing_for(&m, i, Some((t0, dur))).context("notify has no index")?;
    p.set_timing(e);
    p.save()?;
    println!(
        "{} {} {}: {:.4}+{:.4}s -> {t0:.4}+{dur:.4}s (f{:.1}-f{:.1})",
        import::slug(&m.montage.path),
        notify_id(n),
        n.name,
        n.v_t,
        n.v_dur,
        m.montage.frame(t0),
        m.montage.frame(t0 + dur)
    );
    Ok(())
}

fn revert(proj: &str, what: &[&str]) -> Result<()> {
    let mut p = Project::open_or_new(Path::new(proj))?;
    let before = p.change_count();
    match what {
        ["all"] => {
            p.edits.clear();
            p.timing.clear();
            p.notifies.clear();
            p.adds.clear();
        }
        ["add", n] => {
            let a = p.remove_add(n.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).unwrap_or(usize::MAX)).context("no such add (see --changes)")?;
            println!("removed: {}", a.describe());
        }
        ["time", montage, id] => {
            let (clip, idx) = id.split_once(':').unwrap_or(("", id));
            let idx: usize = idx.trim_start_matches('#').parse().context("<id> is #N or <clip>:N")?;
            p.timing.retain(|t| {
                let clip_ok = if clip.is_empty() { t.clip.is_empty() } else { t.clip.rsplit('/').next() == Some(clip) };
                !(t.montage.ends_with(montage) && clip_ok && t.idx == idx)
            });
        }
        [file, path] => {
            let segs = project::parse_path(path);
            p.edits.retain(|e| !(e.file == *file && e.path == segs));
        }
        _ => bail!("--revert <project> all | <file> <path> | time <montage> <id> | add <N>"),
    }
    p.save()?;
    println!("removed {} change(s), {} left", before - p.change_count(), p.change_count());
    Ok(())
}

fn changes(proj: &str) -> Result<()> {
    let p = Project::open_or_new(Path::new(proj))?;
    for (i, a) in p.adds.iter().enumerate() {
        println!("add {}: {}", i + 1, a.describe());
    }
    print!("{}", project::edits_text(&p.edits, None));
    print!("{}", project::timing_text(&p.timing));
    for n in &p.notifies {
        println!("{}", crate::notify_line(n));
    }
    for c in &p.fx_copies {
        println!("{}", c.line());
    }
    for e in &p.fx {
        println!("{}", e.line());
    }
    println!("{} change(s)", p.change_count());
    Ok(())
}

fn parse_time(m: &Move, s: &str) -> Result<f32> {
    Ok(match s.strip_prefix('f') {
        Some(fr) => m.montage.time_of_frame(fr.parse().with_context(|| format!("bad frame {s}"))?),
        None => s.parse().with_context(|| format!("bad time {s}"))?,
    })
}

#[allow(clippy::too_many_arguments)]
fn add_notify(proj: &str, pl: &str, attack: &str, anim: &str, from: &str, start: &str, end: &str, params: &[&str]) -> Result<()> {
    let (mut p, m) = open_move(proj, pl, attack, anim)?;
    let fm = Fmcli::from_env();
    let t0 = parse_time(&m, start)?;
    let t1 = if end == "-" { t0 } else { parse_time(&m, end)? };
    let mut nn = crate::donor_for(&m, &fm.cache, pl, from)?;
    if t0 < -1e-4 || t0 > m.montage.length + 1e-4 {
        bail!("start must be inside the montage (0 to {:.4}s)", m.montage.length);
    }
    nn.t = t0.max(0.0);
    if nn.dur > 0.0 {
        if t1 <= t0 {
            bail!("{} is a window: end must be after start", nn.name);
        }
        nn.dur = (t1 - t0).min(m.montage.length - nn.t);
    }
    // stored in untrimmed montage seconds
    nn.t += m.montage.trim_from();
    for kv in params {
        let (k, v) = kv.split_once('=').with_context(|| format!("{kv}: <param>=<value>"))?;
        crate::check_param(&nn, k)?;
        nn.params.push((k.to_string(), v.to_string()));
    }
    crate::sound_rename(&mut nn);
    println!("{}", crate::notify_line(&nn));
    p.notifies.push(nn);
    p.save()?;
    println!("added as +{} (--time / --remove / --notify-set it with that id)", p.notifies.iter().filter(|n| n.montage == m.montage.path).count());
    Ok(())
}

fn notify_set(proj: &str, pl: &str, attack: &str, anim: &str, id: &str, key: &str, value: &str) -> Result<()> {
    let (mut p, m) = open_move(proj, pl, attack, anim)?;
    let i = find_notify(&m, id)?;
    let k = m.notifies[i].added.with_context(|| format!("{id} is not an added notify (--add-notify a copy of it)"))?;
    crate::check_param(&p.notifies[k], key)?;
    let n = &mut p.notifies[k];
    n.params.retain(|(kk, _)| kk != key);
    n.params.push((key.to_string(), value.to_string()));
    crate::sound_rename(n);
    println!("{}", crate::notify_line(n));
    p.save()?;
    Ok(())
}

fn choices(key: &str) -> Result<()> {
    let fm = Fmcli::from_env();
    for (k, vals) in project::db_choices(&fm.cache) {
        if !key.is_empty() && k != key {
            continue;
        }
        if key.is_empty() {
            println!("{k}: {}", vals.iter().take(8).map(|v| v.0.as_str()).collect::<Vec<_>>().join(", ") + if vals.len() > 8 { ", ..." } else { "" });
            continue;
        }
        for (v, n) in vals {
            println!("{v:<28} {n:>5}x  {}", project::enum_hint(k, v).unwrap_or(""));
        }
    }
    Ok(())
}

fn notify_classes(filter: &str) -> Result<()> {
    let fm = Fmcli::from_env();
    let cat = data::notify_catalog(&fm.cache);
    let mut by: std::collections::BTreeMap<&str, Vec<&data::Donor>> = Default::default();
    for d in &cat {
        if d.name.to_lowercase().contains(&filter.to_lowercase()) {
            by.entry(d.name.as_str()).or_default().push(d);
        }
    }
    for (name, v) in &by {
        let d = v[0];
        println!("{name}  ({}, {} variant(s); e.g. {}:{})", if d.dur > 0.0 { "window" } else { "instant" }, v.len(), d.asset, d.idx);
        for (k, val) in crate::param_leaves(&d.props) {
            println!("    {k}={val}");
        }
    }
    Ok(())
}

/// a DB path as --show prints it (a leading DB/ or HeroGame/Content/DB/ is fine)
fn db_rel(f: &str) -> String {
    let f = f.replace('\\', "/");
    let f = f.strip_prefix("HeroGame/Content/").unwrap_or(&f);
    f.strip_prefix("DB/").unwrap_or(f).to_string()
}

/// the fighter's cached DB tree (mods laid over it unless the project's base is vanilla), before the project's adds
fn fighter_db(fm: &Fmcli, p: &Project, pl: &str) -> PathBuf {
    crate::modpaks::fighter_db(fm, pl, !p.vanilla, &crate::modpaks::export_prefix(&p.name), &log)
}

fn add(proj: &str, a: project::Add) -> Result<()> {
    let mut p = Project::open_or_new(Path::new(proj))?;
    let pl = project::fighter_of(a.target()).context("only fighter DB files (Character/Player/PlNN/...) for now")?.to_string();
    let db = fighter_db(&Fmcli::from_env(), &p, &pl);
    let what = a.describe();
    let item = if let project::Add::Item { file, path, .. } = &a { Some((file.clone(), path[..path.len() - 1].to_vec())) } else { None };
    p.try_add(a, &db)?;
    p.save()?;
    println!("{what}");
    if let Some((file, list)) = item {
        let st = project::staged_db(Some(&p), &pl, &db)?;
        let v = data::read_db(&project::db_dir(&st).join(&file));
        let n = project::get(&v, &list).and_then(|l| l.as_array()).map(|l| l.len()).unwrap_or(1);
        let mut np = list;
        np.push(Seg::Idx(n - 1));
        println!("new entry: {file} {}", project::path_text(&np));
    }
    Ok(())
}

fn drop(proj: &str, file: String, path: Vec<Seg>) -> Result<()> {
    let mut p = Project::open_or_new(Path::new(proj))?;
    let pl = project::fighter_of(&file).context("only fighter DB files (Character/Player/PlNN/...) for now")?.to_string();
    let fm = Fmcli::from_env();
    let db = fighter_db(&fm, &p, &pl);
    let a = project::Add::Drop { file, path };
    let what = a.describe();
    let n = p.adds.len();
    p.try_add(a.clone(), &db)?;
    p.save()?;
    println!("{what}  (--revert {proj} add {} undoes it)", n + 1);
    let st = project::staged_db(Some(&p), &pl, &db)?;
    for w in project::drop_refs(&p, &st, &db.parent().unwrap().join("lua"), &a) {
        println!("warning: {w}");
    }
    Ok(())
}

fn keys(proj: &str, file: &str, path: &str) -> Result<()> {
    let p = Project::open_or_new(Path::new(proj))?;
    let file = db_rel(file);
    let pl = project::fighter_of(&file).context("only fighter DB files (Character/Player/PlNN/...) for now")?.to_string();
    let fm = Fmcli::from_env();
    let st = project::staged_db(Some(&p), &pl, &fighter_db(&fm, &p, &pl))?;
    let v = p.apply(&file, &data::read_db(&project::db_dir(&st).join(&file)));
    let path = project::parse_path(path);
    let have = project::get(&v, &path).with_context(|| format!("{file}: {} not found", project::path_text(&path)))?;
    let ks = project::known_keys(&fm.cache, &file, &path, have);
    if ks.is_empty() {
        println!("no known keys missing");
    }
    for (rel, ex) in ks {
        println!("{}  (e.g. {ex})", project::path_text(&rel));
    }
    Ok(())
}

fn clone_prj(proj: &str, pl: &str, attack: &str, src: &str, new: &str) -> Result<()> {
    let mut p = Project::open_or_new(Path::new(proj))?;
    let db = fighter_db(&Fmcli::from_env(), &p, pl);
    let at = p.clone_projectile(&db, pl, attack, src, new)?;
    p.save()?;
    println!("Character/Player/{pl}/Projectile/{new}.json: copy of {src}");
    println!("Character/Player/{pl}/Attack/{attack}/ActionAttackParam.json {at}: new 弾 entry firing {new}");
    Ok(())
}

fn export(proj: &str) -> Result<()> {
    let p = Project::open_or_new(Path::new(proj))?;
    let (out, report) = project::export(&p, &Fmcli::from_env(), &log)?;
    println!("{report}\nwrote {}", out.display());
    Ok(())
}

/// --shader <material> [--paks dir] [--vf FNiagaraMeshVertexFactory] [--type TBasePassPSFNoLightMapPolicy] [--index N]
fn shader(a: &[&str]) -> Result<()> {
    let mut fm = Fmcli::from_env();
    let mut wgsl_out: Option<PathBuf> = None;
    let mut material = false;
    let mut probe: Option<PathBuf> = None;
    let (mut path, mut vf, mut ty, mut index) = (None, "FNiagaraMeshVertexFactory".to_string(), "TBasePassPSFNoLightMapPolicy".to_string(), None);
    let mut it = a.iter();
    while let Some(x) = it.next() {
        match *x {
            "--paks" => fm.paks = Some(PathBuf::from(it.next().context("--paks <dir>")?)),
            "--vf" => vf = it.next().context("--vf")?.to_string(),
            "--type" => ty = it.next().context("--type")?.to_string(),
            "--index" => index = Some(it.next().context("--index")?.parse::<usize>()?),
            "--material" => material = true,
            "--probe" => probe = Some(PathBuf::from(it.next().context("--probe <dir>")?)),
            "--wgsl" => wgsl_out = Some(PathBuf::from(it.next().context("--wgsl <file>")?)),
            p => path = Some(p.trim_end_matches(".uasset").to_string()),
        }
    }
    let path = path.context("--shader <material>")?;
    if let Some(dir) = probe {
        return probe_material(&fm, &path, &dir);
    }
    if material {
        let m = crate::fxmat::load(&fm, &path)?;
        println!("{}", crate::fxmat::summary(&m));
        for (s, v) in &m.cbs {
            let f: Vec<String> = v.chunks(4).take(20).map(|c| format!("({})", c.iter().map(|u| format!("{:.3}", f32::from_bits(*u))).collect::<Vec<_>>().join(","))).collect();
            if v.iter().any(|&u| u != 0) {
                println!("cb{s}: {}", f.join(" "));
            }
        }
        for (r, t) in &m.textures {
            println!("t{r}: {} srgb {} {}", if t.path.is_empty() { "(engine stand-in)" } else { &t.path }, t.srgb, t.image.as_ref().map(|i| format!("{}x{}", i.w, i.h)).unwrap_or_default());
        }
        for (s, st) in &m.samplers {
            println!("s{s}: {st:?}");
        }
        for n in &m.notes {
            println!("note: {n}");
        }
        return Ok(());
    }
    let mc = crate::matshader::material_chain(&fm, &path)?;
    println!("chain: {}", mc.chain.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join(" -> "));
    println!("shader map from {}", mc.chain[mc.map_at].0);
    let i = match index {
        Some(i) => i,
        None => mc.resource_index(&vf, &ty).with_context(|| format!("no {ty} for {vf}"))?,
    };
    let (sh, rt) = mc.shader(i, crate::matshader::oodle_path(&fm).as_deref())?;
    println!("resource table: bits {:#x} textures {:?} samplers {:?} srvs {:?} uavs {:?} hashes {:x?}", rt.bits, rt.textures, rt.samplers, rt.srvs, rt.uavs, rt.layout_hashes);
    println!("shader {i}: kind {} sm{}.{}, {} instructions", sh.kind, sh.major, sh.minor, sh.ins.len());
    for e in &sh.inputs {
        println!("  in  {}{} v{} mask {:04b} used {:04b} sys {} type {}", e.name, e.index, e.register, e.mask, e.used, e.sysval, e.comp_type);
    }
    for e in &sh.outputs {
        println!("  out {}{} o{} mask {:04b}", e.name, e.index, e.register, e.mask);
    }
    if let Some(out) = wgsl_out {
        let t = crate::wgsl::translate(&sh)?;
        std::fs::write(&out, &t.wgsl)?;
        let module = naga::front::wgsl::parse_str(&t.wgsl).map_err(|e| anyhow::anyhow!("{}", e.emit_to_string(&t.wgsl)))?;
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .map_err(|e| anyhow::anyhow!("{}", e.emit_to_string(&t.wgsl)))?;
        println!("wgsl: {} lines, valid; cbs {:?} resources {:?} samplers {:?} inputs {:?} notes {:?}", t.wgsl.lines().count(), t.cbs, t.resources, t.samplers, t.inputs, t.notes);
        return Ok(());
    }
    print!("{}", crate::dxbc::disasm(&sh));
    Ok(())
}

fn fx(a: &[&str]) -> Result<()> {
    let mut fm = Fmcli::from_env();
    let mut path = None;
    let mut dis = false;
    let mut sim_frames = 0usize;
    let mut assets = false;
    let mut it = a.iter();
    while let Some(x) = it.next() {
        match *x {
            "--paks" => fm.paks = Some(PathBuf::from(it.next().context("--paks <dir>")?)),
            "--disasm" => dis = true,
            "--assets" => assets = true,
            "--sim" => sim_frames = it.next().context("--sim <frames>")?.parse()?,
            p => path = Some(p.trim_end_matches(".uasset").to_string()),
        }
    }
    let path = path.context("--fx <game path>")?;
    let j = import::effect_json(&fm, &path)?;
    let sys = crate::niagara::load_system(&j, &path)?;
    print!("{}", sys.summary());
    let mut bad = 0;
    let scripts = [&sys.sys_spawn, &sys.sys_update]
        .into_iter()
        .flatten()
        .map(|s| ("system".to_string(), s))
        .chain(sys.emitters.iter().flat_map(|e| [&e.spawn, &e.update].into_iter().flatten().map(move |s| (e.name.clone(), s))));
    for (who, s) in scripts {
        let ext: Vec<usize> = s.ext.iter().map(|f| f.n_in + f.n_out).collect();
        match crate::vvm::decode(&s.bytecode, &ext) {
            Ok(code) => {
                println!("decoded {who} {}: {} instructions", s.usage, code.len());
                if dis {
                    print!("{}", crate::vvm::disasm(&code));
                }
            }
            Err(e) => {
                bad += 1;
                println!("FAILED {who} {}: {e:#}", s.usage);
            }
        }
    }
    if bad > 0 {
        bail!("{bad} scripts did not decode");
    }
    if assets {
        let a = crate::fx::load_assets(&fm, &sys);
        for (m, me) in &a.meshes {
            match me {
                Some(me) => {
                    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                    for v in &me.verts {
                        for k in 0..3 {
                            lo[k] = lo[k].min(v[k]);
                            hi[k] = hi[k].max(v[k]);
                        }
                    }
                    println!("mesh {m}: {} verts, bounds {lo:.0?} .. {hi:.0?}, sections {:?}", me.verts.len(), me.sections);
                }
                None => println!("mesh {m}: failed"),
            }
        }
        for (m, t) in &a.material_tex {
            println!("material {m} -> {}", t.as_deref().unwrap_or("(none)"));
        }
        for m in &a.skipped {
            println!("skipped (distortion) {m}");
        }
        for n in &a.notes {
            println!("note: {n}");
        }
    }
    if sim_frames > 0 {
        let sys = std::sync::Arc::new(sys);
        let mut sim = crate::niagara_sim::Sim::new(sys.clone(), 1)?;
        for f in 0..sim_frames {
            sim.step(1.0 / 60.0)?;
            let counts: Vec<String> = (0..sim.emitter_count())
                .map(|i| format!("{}:{}{}", sys.emitters[i].name, sim.emitters[i].particles.n, ["", "i", "c", "C", "d"].get(sim.emitters[i].state as usize).unwrap_or(&"?")))
                .collect();
            println!("f{:>3} t={:.3} {}", f + 1, sim.time, counts.join(" "));
            for i in 0..sim.emitter_count() {
                if let Some(p) = sim.particles(i).first() {
                    println!(
                        "      {} pos {:.1},{:.1},{:.1} scale {:.2},{:.2},{:.2} col {:.2},{:.2},{:.2},{:.2} age {:.2}",
                        sys.emitters[i].name, p.pos.x, p.pos.y, p.pos.z, p.scale.x, p.scale.y, p.scale.z, p.color[0], p.color[1], p.color[2], p.color[3], p.age01
                    );
                }
            }
        }
        for w in &sim.warnings {
            println!("warning: {w}");
        }
    }
    Ok(())
}

/// render 64 pixels of a material's translated shader with random inputs and dump everything a reference
/// interpreter needs to run the same pixels: probe.json (inputs, constant buffers, GPU result) and t<N>.rgba textures
fn probe_material(fm: &Fmcli, path: &str, dir: &std::path::Path) -> Result<()> {
    use serde_json::json;
    let m = crate::fxmat::load(fm, path)?;
    std::fs::create_dir_all(dir)?;
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).map_err(|e| anyhow::anyhow!("{e}"))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut seed = std::env::var("MS_PROBE_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0x1234_5678u64);
    let mut rnd = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((seed >> 40) as f32) / (1u64 << 24) as f32
    };
    let n = 64;
    let mut inputs = vec![[[0f32; 4]; 16]; n];
    let mut sv = Vec::new();
    for (i, regs) in inputs.iter_mut().enumerate() {
        for r in m.t.inputs.keys() {
            for c in 0..4 {
                regs[*r as usize][c] = rnd();
            }
            for (reg, mask, name, _) in &m.sig {
                if reg == r && name == "PRIMITIVE_ID" {
                    for c in 0..4 {
                        if mask >> c & 1 != 0 {
                            regs[*r as usize][c] = 0.0;
                        }
                    }
                }
            }
        }
        let w = 200.0 + 800.0 * rnd();
        regs[15] = [10.0, w, 0.0, 0.0];
        sv.push([(i % 8) as f32 + 0.5, (i / 8) as f32 + 0.5, 10.0 / w, w]);
    }
    let cam = crate::render::Camera::default();
    let vp = crate::fxmat::ViewParams { raster: cam.view_proj(1.0), size: [8.0, 8.0], time: 1.0 };
    let rows = m.t.cbs.get(&crate::fxmat::VIEW_SLOT).copied().unwrap_or(0) as usize;
    let (view, _, _) = crate::fxmat::view_buffer(&vp, rows);
    let mask = 1;
    let out = crate::render::probe(&device, &queue, &m, &inputs, &view, mask).map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut cbs = serde_json::Map::new();
    for (slot, v) in &m.cbs {
        let v: Vec<u32> = match *slot {
            crate::fxmat::VIEW_SLOT => view.clone(),
            crate::fxmat::VF_SLOT => crate::fxmat::vf_buffer(v.len() / 4, mask),
            _ => v.clone(),
        };
        cbs.insert(slot.to_string(), json!(v));
    }
    let mut tex = serde_json::Map::new();
    for (reg, t) in &m.textures {
        let st = m.tex_sampler.get(reg).and_then(|s| m.samplers.get(s));
        let file = t.image.as_ref().map(|img| {
            let f = dir.join(format!("t{reg}.rgba"));
            let _ = std::fs::write(&f, &img.rgba);
            (f, img.w, img.h)
        });
        tex.insert(
            reg.to_string(),
            json!({
                "file": file.as_ref().map(|f| f.0.to_string_lossy().into_owned()),
                "w": file.as_ref().map(|f| f.1), "h": file.as_ref().map(|f| f.2),
                "srgb": t.srgb, "fill": t.fill,
                "clamp": st.map(|s| [s.clamp_u, s.clamp_v]).unwrap_or([false, false]),
                "path": t.path,
            }),
        );
    }
    let inp: serde_json::Map<String, serde_json::Value> =
        m.t.inputs.keys().map(|r| (r.to_string(), json!(inputs.iter().map(|x| x[*r as usize]).collect::<Vec<_>>()))).collect();
    let j = json!({
        "material": path, "inputs": inp, "position_reg": m.t.position_reg, "sv_position": sv,
        "cbs": cbs, "textures": tex, "gpu": out,
    });
    std::fs::write(dir.join("probe.json"), serde_json::to_string(&j)?)?;
    println!("probe: {} pixels -> {}", out.len(), dir.display());
    for o in out.iter().take(4) {
        println!("  {:?}", o);
    }
    Ok(())
}

fn load_system(fm: &Fmcli, path: &str) -> Result<(crate::niagara::System, crate::fx::FxAssets)> {
    let j = import::effect_json(fm, path)?;
    let sys = crate::niagara::load_system(&j, path)?;
    let assets = crate::fx::load_assets(fm, &sys);
    Ok((sys, assets))
}

/// --fx-set <project> <system> <kind> <ids...> = <values>
/// --fx-copy <project> <system> <montage> [<clip>]: the move plays its own copy of the system; prints the copy's path
fn fx_copy(a: &[&str]) -> Result<()> {
    let fm = Fmcli::from_env();
    let mut p = Project::open_or_new(Path::new(a[0]))?;
    let (sys, montage, clip) = (a[1], a[2], a.get(3).copied().unwrap_or(""));
    if let Some(c) = p.fx_copies.iter().find(|c| c.from == sys && c.montage == montage && c.clip == clip) {
        println!("{}", c.path);
        return Ok(());
    }
    load_system(&fm, sys).with_context(|| format!("{sys} doesn't load"))?;
    let c = crate::fxedit::new_copy(&p.fx_copies, &p.name, sys, montage, clip).context("no same-length copy path for that system")?;
    println!("{}", c.path);
    eprintln!("{} plays it instead of {sys} (from the export on); edit it with --fx-set {} {} ...", crate::import::slug(montage), a[0], c.path);
    p.fx_copies.push(c);
    p.save()?;
    eprintln!("{} change(s)", p.change_count());
    Ok(())
}

fn fx_set(a: &[&str]) -> Result<()> {
    let eq = a.iter().position(|x| *x == "=").context("missing = before the values")?;
    let line = format!("{}	= {}", a[1..eq].join("	"), a[eq + 1..].join(" "));
    let e = crate::fxedit::FxEdit::parse(&line).context("could not read the edit (see --help)")?;
    let fm = Fmcli::from_env();
    let mut p = Project::open_or_new(Path::new(a[0]))?;
    // a copy's edits are checked against its source
    let (sys, assets) = load_system(&fm, crate::fxedit::source(&p.fx_copies, &e.system))?;
    use crate::fxedit::Target;
    // the base value, and a check the target exists
    let base: Vec<f32> = match &e.target {
        Target::Mesh { emitter, renderer, entry } => sys
            .emitters
            .iter()
            .find(|x| &x.name == emitter)
            .and_then(|x| x.renderers.get(*renderer))
            .and_then(|r| r.meshes.get(*entry))
            .map(|m| m.scale.to_vec())
            .context("no such emitter/renderer/mesh entry")?,
        Target::Color { curve } => {
            crate::fxedit::color_curves(&sys).iter().find(|c| &c.1 == curve).context("no such colour curve")?;
            crate::fxedit::COLOR_IDENTITY.to_vec()
        }
        Target::Literal { script, index } => {
            let s = crate::fxedit::scripts(&sys).into_iter().find(|s| &crate::fxedit::script_id(&sys, s) == script).context("no such script")?;
            vec![crate::fxedit::literal(s, *index).context("literal index out of range")?]
        }
        Target::Mi { mi, param } => {
            let m = assets.materials.get(mi).context("the system doesn't draw with that material")?.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?;
            m.params.iter().find(|p| &p.0 == param).map(|p| p.1.clone()).context("no such parameter")?
        }
    };
    if e.value.len() != base.len() {
        bail!("{} value(s) expected, base is {:?}", base.len(), base);
    }
    println!("{}  (base {:?})", e.describe(), base);
    crate::fxedit::set(&mut p.fx, e, &base);
    p.save()?;
    println!("{} change(s)", p.change_count());
    Ok(())
}

/// --fx-show <system>: the editable values
fn fx_show(path: &str) -> Result<()> {
    let fm = Fmcli::from_env();
    let (sys, assets) = load_system(&fm, path)?;
    for e in &sys.emitters {
        println!("emitter {}", e.name);
        for (ri, r) in e.renderers.iter().enumerate() {
            for (mi, m) in r.meshes.iter().enumerate() {
                println!("  mesh {} {ri} {mi} = {} {} {}   ({})", e.name, m.scale[0], m.scale[1], m.scale[2], import::slug(&m.mesh));
            }
        }
        for s in [&e.spawn, &e.update].into_iter().flatten() {
            let n = (0..s.literals.len() / 4).filter(|k| crate::fxedit::literal(s, *k).is_some_and(crate::fxedit::plausible)).count();
            println!("  literal {} ({}): {n} floats", crate::fxedit::script_id(&sys, s), s.usage);
            let uses = crate::fxedit::literal_uses(s);
            for k in 0..s.literals.len() / 4 {
                if let Some(x) = crate::fxedit::literal(s, k).filter(|x| crate::fxedit::plausible(*x)) {
                    println!("    #{k:<3} = {x:<12}  {}", crate::fxedit::literal_label(uses.get(&k)));
                }
            }
        }
    }
    for (_, name, lut) in crate::fxedit::color_curves(&sys) {
        println!("color {name}: {} samples, first {:?}", lut.len() / 4, &lut[..4.min(lut.len())]);
    }
    for (mp, m) in &assets.materials {
        if let Ok(m) = m {
            for (n, v) in &m.params {
                println!("mi {mp} {n} = {:?}", v);
            }
        }
    }
    Ok(())
}

fn base(proj: &str, which: &str) -> Result<()> {
    let mut p = Project::open_or_new(Path::new(proj))?;
    p.vanilla = which == "vanilla";
    p.save()?;
    println!("{}: base {which}", p.name);
    if !p.edits.is_empty() {
        println!("note: the project's {} edits keep the old values they were made against; export stops on any that no longer match", p.edits.len());
    }
    Ok(())
}

/// the move's Lua as the game runs it (the fighter's own, a mod's, or a Deluxe clone's base's), copied into the
/// project under the fighter's own path. Returns the project file and whether it was copied now.
fn lua_copy(proj: &str, pl: &str, attack: &str) -> Result<(PathBuf, bool)> {
    let p = Project::open_or_new(Path::new(proj))?;
    let rel = |who: &str| format!("{}/Script/Character/Player/{who}/Battle/Action/Attack/ActionAttack{attack}.lua", import::C);
    let dst = p.lua_dir().join(rel(pl));
    if dst.is_file() {
        return Ok((dst, false));
    }
    let (_, f) = fighter(pl, Some(&p))?;
    let whos: Vec<&str> = std::iter::once(pl).chain(f.clone_base.as_deref()).collect();
    let src = f
        .script_roots
        .iter()
        .flat_map(|r| whos.iter().map(move |w| r.join(rel(w))))
        .find(|c| c.is_file())
        .with_context(|| format!("no ActionAttack{attack}.lua for {pl}; --list {pl} shows the moves"))?;
    std::fs::create_dir_all(dst.parent().unwrap())?;
    std::fs::copy(&src, &dst)?;
    Ok((dst, true))
}

fn lua_step(proj: &str, pl: &str, attack: &str, kind: &str, rest: &[&str]) -> Result<()> {
    let kind = match kind.to_ascii_lowercase().as_str() {
        "ground" => "Ground",
        "air" => "Air",
        k => bail!("{k}: ground or air"),
    };
    let (mut row, mut anim) = (None, None);
    let mut it = rest.iter();
    while let Some(&k) = it.next() {
        let v = it.next().copied().with_context(|| format!("{k} needs a value"))?;
        match k {
            "--row" => row = Some(v.parse::<u32>()?),
            "--anim" => anim = Some(v),
            _ => bail!("unknown --lua-step option {k}"),
        }
    }
    let (f, _) = lua_copy(proj, pl, attack)?;
    let raw = std::fs::read(&f)?;
    let text = String::from_utf8(raw).context("the Lua isn't UTF-8")?;
    let (out, report) = project::lua_new_step(&text, attack, kind, row, anim)?;
    std::fs::write(&f, out)?;
    println!("{report}");
    println!("in {}", f.display());
    Ok(())
}

/// /Game/.../Animation/AM_x + "at050_Foo" -> /Game/.../Animation/at/at050_Foo (the game keeps clips in a folder named
/// after their two-letter prefix)
fn clip_path(from: &str, clip: &str) -> String {
    if clip.starts_with("/Game/") {
        return clip.to_string();
    }
    let dir = from.rsplit_once('/').map(|d| d.0).unwrap_or("/Game");
    format!("{dir}/{}/{clip}", clip.get(..2).unwrap_or(""))
}

fn new_montage(proj: &str, name: &str, from: &str, rest: &[&str]) -> Result<()> {
    if !from.starts_with("/Game/") {
        bail!("{from}: give the montage to copy as a /Game/... path (--list shows them)");
    }
    let dir = from.rsplit_once('/').map(|d| d.0).unwrap_or("/Game");
    let path = if name.starts_with("/Game/") { name.to_string() } else { format!("{dir}/{name}") };
    let (mut clip, mut len) = (String::new(), None);
    let mut it = rest.iter();
    while let Some(&k) = it.next() {
        match k {
            "--len" => len = Some(it.next().with_context(|| "--len needs seconds")?.parse::<f64>()?),
            "-" => {}
            c if clip.is_empty() => clip = clip_path(from, c),
            k => bail!("unknown --new-montage option {k}"),
        }
    }
    let p = Project::open_or_new(Path::new(proj))?;
    let op = crate::zen::MontageOp::New { path: path.clone(), from: from.into(), clip: clip.clone(), len };
    p.put_montage_op(op)?;
    println!("montages.txt: new {path} (copy of {from}{})", if clip.is_empty() { String::new() } else { format!(", playing {clip}") });
    println!("point an anim table key at it with --anim-row; it is written on --export");
    Ok(())
}

fn anim_row(proj: &str, table: &str, key: &str, montage: &str) -> Result<()> {
    let table = if table.starts_with("/Game/") { table.to_string() } else { format!("/Game/Character/Common/AnimTable/DA_AnimTable_{table}") };
    let p = Project::open_or_new(Path::new(proj))?;
    let montage = if montage.starts_with("/Game/") {
        montage.to_string()
    } else {
        p.montage_ops()
            .into_iter()
            .find_map(|o| match o {
                crate::zen::MontageOp::New { path, .. } if path.rsplit('/').next() == Some(montage) => Some(path),
                _ => None,
            })
            .with_context(|| format!("{montage}: not a new montage of this project; give a /Game/... path"))?
    };
    p.put_montage_op(crate::zen::MontageOp::Row { table: table.clone(), key: key.into(), montage: montage.clone() })?;
    println!("montages.txt: {table} {key} -> {montage}");
    Ok(())
}
