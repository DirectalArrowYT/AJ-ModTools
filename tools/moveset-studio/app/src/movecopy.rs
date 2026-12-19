//! A whole move copied from one fighter (or slot) into another fighter's slot: its Lua (renamed to the slot, its anim
//! ids moved onto the slot's anim keys), its DB files (AttackParam, DamageParam, ActionAttackParam,
//! CustomizeAttackParam, the projectiles it fires) and anim table rows pointing the keys at the source's montages.
//! Every fighter's montages use the same skeleton (SK_pl00_001_Skeleton, checked over the cached fighters), so the
//! source's animations play on the new fighter; its proportions may differ.

use crate::project::Add;
use crate::zen::MontageOp;
use crate::Fighter;
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// what copying a move writes: the slot's new Lua, DB files to put (DB-relative path, contents), anim table rows,
/// and a report
pub struct Plan {
    pub lua: String,
    pub files: Vec<(String, Value)>,
    pub rows: Vec<MontageOp>,
    pub report: Vec<String>,
}

/// the Lua the game runs for `attack` of `f` (its own, a mod's, a Deluxe clone's base's)
pub fn move_lua(f: &Fighter, attack: &str) -> Option<PathBuf> {
    let rel = |who: &str| format!("{}/Script/Character/Player/{who}/Battle/Action/Attack/ActionAttack{attack}.lua", crate::import::C);
    let whos: Vec<&str> = std::iter::once(f.pl.as_str()).chain(f.clone_base.as_deref()).collect();
    f.script_roots.iter().flat_map(|r| whos.iter().map(move |w| r.join(rel(w)))).find(|c| c.is_file())
}

/// the anim id prefix a fighter's Lua uses ("EPl02BakugoAnimationId::"), from any of its attack scripts
fn fighter_prefix(f: &Fighter) -> Option<String> {
    f.attacks.iter().filter_map(|a| move_lua(f, &a.name)).find_map(|p| std::fs::read_to_string(p).ok().and_then(|t| crate::steps::anim_prefix(&t)))
}

/// `src` (an anim id prefix) + identifier occurrences in `text`, in order, once each
pub(crate) fn ids(text: &str, prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(p) = text[i..].find(prefix) {
        let s = i + p + prefix.len();
        let k: String = text[s..].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        if !k.is_empty() && !out.contains(&k) {
            out.push(k);
        }
        i = s;
    }
    out
}

/// keys of a JSON object renamed by `f` (the top level only)
fn rename_keys(v: &Value, f: impl Fn(&str) -> String) -> Value {
    match v {
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (f(k), x.clone())).collect()),
        x => x.clone(),
    }
}

pub fn plan(src: &Fighter, sa: usize, dst: &Fighter, da: usize) -> Result<Plan> {
    let (s, d) = (&src.attacks[sa], &dst.attacks[da]);
    let (sn, dn) = (s.name.as_str(), d.name.as_str());
    if src.pl == dst.pl && sn == dn {
        bail!("that is the same move");
    }
    let mut report = Vec::new();
    let lua_path = move_lua(src, sn).with_context(|| format!("{}: no ActionAttack{sn}.lua found", src.pl))?;
    let mut lua = std::fs::read_to_string(&lua_path).with_context(|| format!("read {}", lua_path.display()))?;
    let crlf = lua.contains("\r\n");
    // functions it calls that the source fighter's other scripts define and the destination's scripts don't (every
    // script of a fighter loads into one Lua state; the slot's own file is replaced): copied in after the move's own,
    // before anims are mapped
    let lua_name = lua_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let theirs = other_scripts(src, &lua_name);
    let mine: std::collections::HashSet<String> = other_scripts(dst, &format!("ActionAttack{dn}.lua")).iter().flat_map(|(_, t)| defined(t)).collect();
    {
        let have: std::collections::HashSet<String> = mine.iter().cloned().chain(defined(&lua)).collect();
        let hs = helpers(&lua, &theirs, &have);
        if !hs.is_empty() {
            lua = lua.replace("\r\n", "\n");
            for (f, file, d) in &hs {
                lua.push_str(&format!("\n\n-- {f}: copied from {}'s {file} (Moveset Studio)\n{d}\n", src.pl));
            }
            report.push(format!("copied in function(s) only {}'s other scripts define: {}", src.pl, hs.iter().map(|h| format!("{} ({})", h.0, h.1)).collect::<Vec<_>>().join(", ")));
        }
    }
    // anim ids: the source's keys onto the slot's own keys, then keys no move names
    let sp = crate::steps::anim_prefix(&lua).or_else(|| fighter_prefix(src)).context("the source Lua names no anim (no E..AnimationId::)")?;
    let dp = move_lua(dst, dn).and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| crate::steps::anim_prefix(&t)).or_else(|| fighter_prefix(dst)).context("no anim id prefix for the destination fighter")?;
    let skeys = ids(&lua, &sp);
    let mut pool: Vec<String> = d.anims.iter().map(|m| m.key.clone()).filter(|k| dst.table.contains_key(k)).collect();
    pool.dedup();
    for k in crate::free_anim_keys(dst) {
        if !pool.contains(&k) {
            pool.push(k);
        }
    }
    if skeys.len() > pool.len() {
        bail!("{sn} plays {} anims; {}'s {dn} has {} anim keys of its own plus free ones: not enough", skeys.len(), dst.pl, pool.len());
    }
    let mut map: Vec<(String, String)> = Vec::new();
    let mut rows = Vec::new();
    let table = format!("/Game/Character/Common/AnimTable/DA_AnimTable_{}", dst.pl);
    for (k, to) in skeys.iter().zip(&pool) {
        match src.table.get(k) {
            Some(m) => rows.push(MontageOp::Row { table: table.clone(), key: to.clone(), montage: m.clone() }),
            None => report.push(format!("{k}: {} has no montage for it (it plays nothing there either)", src.pl)),
        }
        map.push((format!("{sp}{k}"), format!("{dp}{to}")));
    }
    // longest first, so at001_x doesn't eat at001_x_2
    map.sort_by_key(|(a, _)| std::cmp::Reverse(a.len()));
    let mut tmp = lua.clone();
    for (i, (a, _)) in map.iter().enumerate() {
        tmp = tmp.replace(a.as_str(), &format!("\u{1}{i}\u{1}"));
    }
    for (i, (_, b)) in map.iter().enumerate() {
        tmp = tmp.replace(&format!("\u{1}{i}\u{1}"), b);
    }
    lua = tmp.replace(&sp, &dp);
    report.push(format!("anims: {}", map.iter().rev().map(|(a, b)| format!("{} -> {}", a.trim_start_matches(&sp), b.trim_start_matches(&dp))).collect::<Vec<_>>().join(", ")));
    // the move's own names
    if sn != dn {
        // and the DB paths it reads ("Unique2.地上[1]..", rows "Unique2_Ground_1"), now under the slot's name
        lua = lua
            .replace(&format!("ActionAttack{sn}"), &format!("ActionAttack{dn}"))
            .replace(&format!("EAttackId::{sn}\""), &format!("EAttackId::{dn}\""))
            .replace(&format!("\"{sn}."), &format!("\"{dn}."))
            .replace(&format!("\"{sn}_"), &format!("\"{dn}_"))
            .replace(&format!("\"{sn}\""), &format!("\"{dn}\""));
        let left = lua.matches(&format!("\"{sn}")).count();
        if left > 0 {
            report.push(format!("the Lua still names \"{sn}...\" {left} time(s) (DB rows by name, or cancels into {sn}): check them"));
        }
    }
    // what's still missing (a definition that couldn't be cut out)
    let own: Vec<String> = defined(&lua);
    let missing: Vec<String> = theirs
        .iter()
        .flat_map(|(file, t)| defined(t).into_iter().map(move |f| (f, file)))
        .filter(|(f, _)| !own.contains(f) && !mine.contains(f) && calls(&lua, f))
        .map(|(f, file)| format!("{f} ({file})"))
        .collect();
    if !missing.is_empty() {
        report.push(format!("calls functions only {}'s other scripts define (copy them in by hand): {}", src.pl, missing.join(", ")));
    }
    if crlf && !lua.contains("\r\n") {
        lua = lua.replace('\n', "\r\n");
    }
    // DB files: the move's four, keys renamed to the slot; its projectiles beside the fighter's
    let mut files = Vec::new();
    let dbr = format!("Character/Player/{}/Attack/{dn}", dst.pl);
    let ren = |k: &str| if sn != dn && (k == sn || k.starts_with(&format!("{sn}_"))) { format!("{dn}{}", &k[sn.len()..]) } else { k.to_string() };
    files.push((format!("{dbr}/AttackParam.json"), rename_keys(&s.attack_param, ren)));
    files.push((format!("{dbr}/DamageParam.json"), s.damage_param.clone()));
    let mut aap = rename_keys(&s.action_param, ren);
    let mut cap = rename_keys(&s.customize, ren);
    for (n, _, v) in &s.projectiles {
        if src.pl == dst.pl {
            // the same fighter's projectile files: shared
            continue;
        }
        let mut new = n.clone();
        if dst_has_prj(dst, n) {
            new = format!("{n}_{}", src.pl);
            for x in [&mut aap, &mut cap] {
                *x = serde_json::from_str(&serde_json::to_string(x)?.replace(&format!("\"{n}\""), &format!("\"{new}\""))).unwrap_or(x.clone());
            }
            report.push(format!("projectile {n}: {} has one by that name, so it comes in as {new}", dst.pl));
        }
        files.push((format!("Character/Player/{}/Projectile/{new}.json", dst.pl), v.clone()));
    }
    if !s.action_param.is_null() {
        files.push((format!("{dbr}/ActionAttackParam.json"), aap));
    }
    if !s.customize.is_null() {
        files.push((format!("{dbr}/CustomizeAttackParam.json"), cap));
    }
    report.insert(0, format!("{} {sn} copied into {}'s {dn}: Lua, {} DB file(s), {} anim row(s)", src.pl, dst.pl, files.len(), rows.len()));
    Ok(Plan { lua, files, rows, report })
}

fn dst_has_prj(dst: &Fighter, n: &str) -> bool {
    dst.attacks.iter().any(|a| a.projectiles.iter().any(|p| p.0 == n))
}

/// the functions a Lua file defines
/// `name`'s definition in `text`: `function name(` .. its `end`, or the game's `name = ( function () .. end )`
pub(crate) fn def_text(text: &str, name: &str) -> Option<String> {
    let t = text.replace("\r\n", "\n");
    let lines: Vec<&str> = t.split('\n').collect();
    if let Some((a, b)) = crate::stepcopy::block(&lines, name) {
        return Some(lines[a..=b].join("\n"));
    }
    let a = lines.iter().position(|l| l.split_once('=').is_some_and(|(x, y)| x.trim().trim_start_matches("local ").trim() == name && y.trim_start().starts_with("( function")))?;
    let ind: String = lines[a].chars().take_while(|c| c.is_whitespace()).collect();
    let b = (a + 1..lines.len()).find(|&i| lines[i].strip_prefix(ind.as_str()).is_some_and(|r| r.starts_with("end")))?;
    Some(lines[a..=b].join("\n"))
}

/// `code` calls `f` (`f(` not part of a longer name, outside `--` comments)
pub(crate) fn calls(code: &str, f: &str) -> bool {
    let pat = format!("{f}(");
    code.lines().any(|l| {
        let l = l.split("--").next().unwrap_or("");
        l.match_indices(&pat).any(|(i, _)| !l[..i].chars().last().is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == ':') && !l[..i].trim_end().ends_with("function"))
    })
}

/// the definitions `code` needs from `sources` (file name, text): functions it calls that `have` lacks, then what
/// those call in turn: (function, file, definition)
pub(crate) fn helpers(code: &str, sources: &[(String, String)], have: &std::collections::HashSet<String>) -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    let mut need = code.to_string();
    loop {
        let mut added = false;
        for (file, t) in sources {
            for f in defined(t) {
                if have.contains(&f) || out.iter().any(|o| o.0 == f) || !calls(&need, &f) {
                    continue;
                }
                if let Some(d) = def_text(t, &f) {
                    need.push('\n');
                    need.push_str(&d);
                    out.push((f, file.clone(), d));
                    added = true;
                }
            }
        }
        if !added {
            return out;
        }
    }
}

/// a fighter's Lua files (name, text) besides `skip` (a file name): the functions its scripts define
pub fn other_scripts(f: &Fighter, skip: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for root in &f.script_roots {
        for p in crate::import::find_files(root, ".lua").filter(|p| p.to_string_lossy().replace('\\', "/").contains(&format!("/Player/{}/", f.pl))) {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if name == skip || out.iter().any(|o| o.0 == name) {
                continue;
            }
            out.push((name, std::fs::read_to_string(&p).unwrap_or_default()));
        }
    }
    out
}

pub(crate) fn defined(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let t = l.trim_start();
            let t = t.strip_prefix("local ").unwrap_or(t);
            let r = t.strip_prefix("function ")?;
            Some(r.split('(').next()?.trim().to_string())
        })
        .chain(text.lines().filter_map(|l| {
            // Name = ( function () ... (the game's style for coroutines)
            let (a, b) = l.split_once('=')?;
            b.trim_start().starts_with("( function").then(|| a.trim().trim_start_matches("local ").to_string())
        }))
        .collect()
}

/// write the plan into the project: the slot's Lua, the DB files (under imports/, put by adds), the anim rows
pub fn apply(p: &mut crate::project::Project, dst: &Fighter, dn: &str, plan: &Plan) -> Result<Vec<Add>> {
    let lua_rel = format!("{}/Script/Character/Player/{}/Battle/Action/Attack/ActionAttack{dn}.lua", crate::import::C, dst.pl);
    let lp = p.lua_dir().join(&lua_rel);
    std::fs::create_dir_all(lp.parent().unwrap())?;
    std::fs::write(&lp, &plan.lua)?;
    let mut adds = Vec::new();
    for (rel, v) in &plan.files {
        let src = format!("imports/{rel}");
        let f = p.dir.join(&src);
        std::fs::create_dir_all(f.parent().unwrap())?;
        std::fs::write(&f, serde_json::to_string_pretty(v)?)?;
        adds.push(Add::Put { src, new: rel.clone() });
    }
    for r in &plan.rows {
        p.put_montage_op(r.clone())?;
    }
    // edits made on the files it replaces would land on paths the copy may not have
    p.edits.retain(|e| !plan.files.iter().any(|(rel, _)| *rel == e.file));
    Ok(adds)
}
