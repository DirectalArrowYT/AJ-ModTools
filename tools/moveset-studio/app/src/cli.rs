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
moveset-studio --list <PlNN>                      attacks and the anims each plays (index, anim key, DB step)
moveset-studio --show <PlNN> <Attack> <anim> [<project>]
                                                  a move's notifies (with index) and its hitbox/damage values
                                                  as `<file> <path> = <value>`; with <project>, its edits applied
moveset-studio --set <project> <file> <path> <value>
                                                  change one DB value (file and path as --show prints them)
moveset-studio --time <project> <PlNN> <Attack> <anim> <id> <start> <end>
                                                  retime a notify; <id> as --show prints it (#N montage notify,
                                                  <clip>:N clip notify); times in seconds, or fN for game frame N
                                                  (one-based, 60 fps after ANS_AnimSpeed, as the timeline shows)
moveset-studio --remove <project> <PlNN> <Attack> <anim> <id>
moveset-studio --restore <project> <PlNN> <Attack> <anim> <id>
                                                  drop a notify from this move, or bring it back
moveset-studio --revert <project> all|<file> <path>|time <montage> <id>
moveset-studio --changes <project>                list the project's edits
moveset-studio --export <project>                 build out/zzz_<Name>loose_P.pak and/or out/zzz_<Name>_P.utoc
moveset-studio --check <PlNN> [<Attack>]          smoke test
moveset-studio --fx <game path> [--paks <dir>] [--disasm] [--sim <frames>]
                                                  an effect system: emitters (CPU/GPU), renderers, materials, scripts;
                                                  decodes every VectorVM script. --paks reads another Paks folder
                                                  (e.g. vanilla plus a mod's paks); --sim runs it at 60 fps and
                                                  prints particle counts and the first particle per emitter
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
        "--list" => list(a.first().copied().unwrap_or("Pl02")),
        "--show" if a.len() >= 3 => show(a[0], a[1], a[2], a.get(3).copied()),
        "--set" if a.len() == 4 => set(a[0], a[1], a[2], a[3]),
        "--time" if a.len() == 7 => time(a[0], a[1], a[2], a[3], a[4], a[5], a[6]),
        "--remove" if a.len() == 5 => remove(a[0], a[1], a[2], a[3], a[4], true),
        "--restore" if a.len() == 5 => remove(a[0], a[1], a[2], a[3], a[4], false),
        "--revert" if a.len() >= 2 => revert(a[0], &a[1..]),
        "--changes" if a.len() == 1 => changes(a[0]),
        "--export" => export(a.first().copied().unwrap_or(".")),
        "--fx" if !a.is_empty() => fx(&a),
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

fn fighter(pl: &str) -> Result<(Fmcli, Fighter)> {
    let fm = Fmcli::from_env();
    let f = load_fighter(&fm, pl, false, &log)?;
    Ok((fm, f))
}

fn attack_index(f: &Fighter, name: &str) -> Result<usize> {
    f.attacks
        .iter()
        .position(|a| a.name.eq_ignore_ascii_case(name))
        .with_context(|| format!("no attack {name}; --list {} shows them", f.pl))
}

fn list(pl: &str) -> Result<()> {
    let (_, f) = fighter(pl)?;
    for a in &f.attacks {
        println!("{}  (DB {})", a.name, a.db_rel);
        for (i, m) in a.anims.iter().enumerate() {
            let montage = f.table.get(&m.key).map(|p| import::slug(p)).unwrap_or_else(|| "(not in anim table)".into());
            println!("  {i}  {}  step {}  {}  [{}]", m.key, m.step.map(|s| s.to_string()).unwrap_or("-".into()), montage, m.func);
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
    let (fm, f) = fighter(pl)?;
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
        let edited = if n.removed {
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
            .filter(|n| n.seg == Some(si) && !n.removed && crate::simple_lane(&n.name).is_some_and(|l| l.0 >= 4))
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
    if key.is_empty() {
        println!("no AttackParam step for this anim");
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
    Ok(())
}

/// "#N" for a montage notify, "<clip>:N" for a clip notify
fn notify_id(n: &data::Notify) -> String {
    let i = n.idx.unwrap_or(0);
    if n.clip.is_empty() {
        format!("#{i}")
    } else {
        format!("{}:{i}", n.clip)
    }
}

fn find_notify(m: &Move, id: &str) -> Result<usize> {
    let want = if id.contains(':') || id.starts_with('#') { id.to_string() } else { format!("#{id}") };
    m.notifies.iter().position(|n| notify_id(n) == want).with_context(|| format!("no notify {want} (ids as --show prints them)"))
}

fn open_move(proj: &str, pl: &str, attack: &str, anim: &str) -> Result<(Project, Move)> {
    let p = Project::open_or_new(Path::new(proj))?;
    let (fm, f) = fighter(pl)?;
    let ai = attack_index(&f, attack)?;
    let ni: usize = anim.parse().context("<anim> is the index --list prints")?;
    let mut m = load_move(&fm, &f, ai, ni, &log)?;
    apply_timing(&p, &mut m);
    Ok((p, m))
}

fn remove(proj: &str, pl: &str, attack: &str, anim: &str, id: &str, removed: bool) -> Result<()> {
    let (mut p, m) = open_move(proj, pl, attack, anim)?;
    let i = find_notify(&m, id)?;
    let mut e = timing_for(&m, i, None).context("notify has no index")?;
    e.removed = removed;
    let what = format!("{} {} {}", import::slug(&m.montage.path), notify_id(&m.notifies[i]), e.name);
    p.set_timing(e);
    p.save()?;
    println!("{what}: {}", if removed { "removed" } else { "restored" });
    Ok(())
}

/// vanilla DB json for `file` (relative to DB/, as --show prints it) from the fmcli cache
fn vanilla_db(fm: &Fmcli, file: &str) -> Result<Value> {
    let pl = project::fighter_of(file).context("only fighter DB files (Character/Player/PlNN/...) for now")?;
    let db = fm.dir(pl).join("db");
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
    let v = vanilla_db(&fm, file)?;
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
    if n.removed {
        bail!("{id} is removed in this project; --restore it first");
    }
    let tm = |s: &str| -> Result<f32> {
        Ok(match s.strip_prefix('f') {
            Some(fr) => m.montage.time_of_frame(fr.parse().with_context(|| format!("bad frame {s}"))?),
            None => s.parse().with_context(|| format!("bad time {s}"))?,
        })
    };
    let (mut t0, mut t1) = (tm(start)?, tm(end)?);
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
        _ => bail!("--revert <project> all | <file> <path> | time <montage> <id>"),
    }
    p.save()?;
    println!("removed {} change(s), {} left", before - p.change_count(), p.change_count());
    Ok(())
}

fn changes(proj: &str) -> Result<()> {
    let p = Project::open_or_new(Path::new(proj))?;
    print!("{}", project::edits_text(&p.edits, None));
    print!("{}", project::timing_text(&p.timing));
    println!("{} change(s)", p.change_count());
    Ok(())
}

fn export(proj: &str) -> Result<()> {
    let p = Project::open_or_new(Path::new(proj))?;
    let (out, report) = project::export(&p, &Fmcli::from_env(), &log)?;
    println!("{report}\nwrote {}", out.display());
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
