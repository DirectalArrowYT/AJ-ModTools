//! Headless commands, so scripts and agents can do the whole job without the window:
//! list moves -> show a move's values and notifies -> set values / retime notifies -> export.
//! Every change goes into the same project files the app uses (edits.txt, timing.txt).

use crate::import::{self, Fmcli};
use crate::project::{self, Project, Seg};
use crate::{data, load_fighter, load_move, Fighter};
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
moveset-studio --time <project> <PlNN> <Attack> <anim> <notify#> <start> <end>
                                                  retime a montage notify; times in seconds, or fN for game frame N
                                                  (one-based, 60 fps after ANS_AnimSpeed, as the timeline shows)
moveset-studio --revert <project> all|<file> <path>|time <montage> <notify#>
moveset-studio --changes <project>                list the project's edits
moveset-studio --export <project>                 build out/zzz_<Name>loose_P.pak and/or out/zzz_<Name>_P.utoc
moveset-studio --check <PlNN> [<Attack>]          smoke test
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
        "--revert" if a.len() >= 2 => revert(a[0], &a[1..]),
        "--changes" if a.len() == 1 => changes(a[0]),
        "--export" => export(a.first().copied().unwrap_or(".")),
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
    println!("notifies (# = index for --time; clip notifies are in the anim clip and can't be retimed yet):");
    for n in &m.notifies {
        let id = n.idx.map(|i| format!("#{i:<3}")).unwrap_or_else(|| "clip".into());
        let frames = if n.dur > 0.0 {
            format!("f{:.1}-f{:.1}", mo.frame(n.t), mo.frame(n.t + n.dur))
        } else {
            format!("f{:.1}", mo.frame(n.t))
        };
        let edited = if n.idx.is_some() && ((n.t - n.v_t).abs() > 1e-6 || (n.dur - n.v_dur).abs() > 1e-6) {
            format!("   (vanilla {:.4}+{:.4}s)", n.v_t, n.v_dur)
        } else {
            String::new()
        };
        let src = if n.clip.is_empty() { String::new() } else { format!("  [{}]", n.clip) };
        println!(
            "  {id} {:<28} {:.4}s +{:.4}s  {frames}{src}  {}{edited}",
            n.name,
            n.t,
            n.dur,
            data::short_props(&n.props)
        );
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

fn apply_timing(p: &Project, m: &mut crate::Move) {
    let path = m.montage.path.clone();
    for list in [&mut m.notifies, &mut m.montage.notifies] {
        for n in list.iter_mut().filter(|n| n.idx.is_some()) {
            if let Some(e) = p.timing.iter().find(|e| e.montage == path && Some(e.idx) == n.idx && e.name == n.name) {
                n.t = e.new.0;
                n.dur = e.new.1;
            }
        }
    }
    m.montage.refresh_speeds();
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

fn time(proj: &str, pl: &str, attack: &str, anim: &str, idx: &str, start: &str, end: &str) -> Result<()> {
    let mut p = Project::open_or_new(Path::new(proj))?;
    let (fm, f) = fighter(pl)?;
    let ai = attack_index(&f, attack)?;
    let ni: usize = anim.parse().context("<anim> is the index --list prints")?;
    let m = load_move(&fm, &f, ai, ni, &log)?;
    let idx: usize = idx.trim_start_matches('#').parse().context("<notify#> is the # --show prints")?;
    let n = m.notifies.iter().find(|n| n.idx == Some(idx)).with_context(|| format!("no montage notify #{idx}"))?;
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
    let len = m.montage.length;
    if !(0.0..=len + 1e-4).contains(&t0) || t1 > len + 1e-4 {
        bail!("times must be inside the montage (0 to {len:.4}s)");
    }
    let dur = if n.v_dur > 0.0 {
        if t1 <= t0 {
            bail!("end must be after start");
        }
        t1 - t0
    } else {
        0.0
    };
    p.set_timing(&m.montage.path, idx, &n.name, (n.v_t, n.v_dur), (t0, dur));
    p.save()?;
    println!(
        "{} #{idx} {}: {:.4}+{:.4}s -> {t0:.4}+{dur:.4}s (f{:.1}-f{:.1})",
        import::slug(&m.montage.path),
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
        ["time", montage, idx] => {
            let idx: usize = idx.trim_start_matches('#').parse()?;
            p.timing.retain(|t| !(t.montage.ends_with(montage) && t.idx == idx));
        }
        [file, path] => {
            let segs = project::parse_path(path);
            p.edits.retain(|e| !(e.file == *file && e.path == segs));
        }
        _ => bail!("--revert <project> all | <file> <path> | time <montage> <notify#>"),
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
