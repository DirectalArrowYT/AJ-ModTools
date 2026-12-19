//! One combo step copied from any move (this fighter's or another's, or this move's own) into a move as its new last
//! step: the step's Lua function (renamed, chained after the last step on the next press the way steps +/- does), its
//! ActionAttackParam entry, its AttackParam hitbox row and the DamageParam rows those hitboxes use. A step from
//! another fighter brings anim table rows pointing free keys at its montages (every fighter shares one skeleton).
use crate::data;
use crate::project::{self, get, Add, Seg};
use crate::zen::MontageOp;
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::collections::BTreeMap;

/// one side of a copy: the fighter's id, the move, the Lua the game (or the project) runs for it, the fighter's anim
/// table and (destination only) the anim keys no move names and the projectiles its moves already fire
pub struct Side<'a> {
    pub pl: &'a str,
    pub attack: &'a data::Attack,
    pub lua: &'a str,
    pub table: &'a BTreeMap<String, String>,
    pub free_keys: Vec<String>,
    pub projectiles: Vec<String>,
    /// the fighter's other Lua files (name, text): where the step's helpers are (source) or already are (destination)
    pub others: Vec<(String, String)>,
}

/// what the copy writes: the destination's new Lua, DB adds, value edits on what the adds made (file, path, old,
/// new), anim table rows, whole DB files to put in place (the projectiles the step fires, path relative to DB/), and
/// a report
pub struct Plan {
    pub lua: String,
    pub adds: Vec<Add>,
    pub files: Vec<(String, Value)>,
    pub edits: Vec<(String, Vec<Seg>, String, String)>,
    pub rows: Vec<MontageOp>,
    pub report: Vec<String>,
}

/// the step functions of `attack`'s Lua: (function, Ground / Air, N), in file order
pub fn step_funcs(lua: &str, attack: &str) -> Vec<(String, &'static str, u32)> {
    let pre = format!("ActionAttack{attack}_");
    crate::movecopy::defined(lua)
        .into_iter()
        .filter_map(|f| {
            let rest = f.strip_prefix(&pre)?;
            let (kind, n) = rest.split_once('_')?;
            let kind: &'static str = match kind {
                "Ground" => "Ground",
                "Air" => "Air",
                _ => return None,
            };
            Some((f.clone(), kind, n.parse().ok()?))
        })
        .collect()
}

/// lines start..=end of `function name(` up to its closing `end` (the last `end` before the next function)
pub(crate) fn block(lines: &[&str], name: &str) -> Option<(usize, usize)> {
    let head = format!("function {name}(");
    let start = lines.iter().position(|l| l.trim_start().strip_prefix("local ").unwrap_or(l.trim_start()).starts_with(&head))?;
    let next = (start + 1..lines.len()).find(|&i| {
        let t = lines[i].trim_start();
        t.starts_with("function ") || t.starts_with("local function ")
    });
    let end = (start + 1..next.unwrap_or(lines.len())).rev().find(|&i| lines[i].trim() == "end")?;
    Some((start, end))
}

fn vtext(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        x => x.to_string(),
    }
}

/// What turns `a` (the copied destination value) into `b` (the source's) at `path` in `file`. Values become dbedit edits,
/// which change only single values that exist. Keys `a` lacks become `key` adds, keys `b` lacks become `drop` adds, and
/// extra list entries become `item` copies of the last one. Anything those can't make goes to `skipped`.
struct Diff<'a> {
    file: &'a str,
    edits: &'a mut Vec<(String, Vec<Seg>, String, String)>,
    adds: &'a mut Vec<Add>,
    skipped: &'a mut Vec<String>,
}

impl Diff<'_> {
    fn diff(&mut self, path: Vec<Seg>, a: &Value, b: &Value) {
        if a == b {
            return;
        }
        let at = |p: &Vec<Seg>, s: Seg| {
            let mut p = p.clone();
            p.push(s);
            p
        };
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => {
                for (k, v) in x {
                    match y.get(k) {
                        Some(w) => self.diff(at(&path, Seg::Key(k.clone())), v, w),
                        None => self.adds.push(Add::Drop { file: self.file.into(), path: at(&path, Seg::Key(k.clone())) }),
                    }
                }
                for (k, w) in y.iter().filter(|(k, _)| !x.contains_key(*k)) {
                    self.put(at(&path, Seg::Key(k.clone())), w);
                }
            }
            (Value::Array(x), Value::Array(y)) if !x.is_empty() || y.is_empty() => {
                for (i, (v, w)) in x.iter().zip(y).enumerate() {
                    self.diff(at(&path, Seg::Idx(i)), v, w);
                }
                for i in (y.len()..x.len()).rev() {
                    self.adds.push(Add::Drop { file: self.file.into(), path: at(&path, Seg::Idx(i)) });
                }
                for (i, w) in y.iter().enumerate().skip(x.len()) {
                    let last = x.len() - 1;
                    self.adds.push(Add::Item { file: self.file.into(), path: at(&path, Seg::Idx(last)), set: Vec::new() });
                    self.diff(at(&path, Seg::Idx(i)), &x[last], w);
                }
            }
            (Value::Object(_) | Value::Array(_), _) | (_, Value::Object(_) | Value::Array(_)) => {
                if matches!(path.last(), Some(Seg::Key(_))) {
                    self.adds.push(Add::Drop { file: self.file.into(), path: path.clone() });
                    self.put(path, b);
                } else {
                    self.skipped.push(crate::project::path_text(&path));
                }
            }
            _ => self.edits.push((self.file.into(), path, vtext(a), vtext(b))),
        }
    }

    /// `v` written where nothing is yet
    fn put(&mut self, path: Vec<Seg>, v: &Value) {
        match v {
            Value::Object(o) if !o.is_empty() => {
                for (k, w) in o {
                    let mut p = path.clone();
                    p.push(Seg::Key(k.clone()));
                    self.put(p, w);
                }
            }
            Value::String(_) | Value::Number(_) | Value::Bool(_) => self.adds.push(Add::Key { file: self.file.into(), path, value: vtext(v) }),
            Value::Array(_) | Value::Object(_) => self.adds.push(Add::Tree { file: self.file.into(), path, json: v.to_string() }),
            _ => self.skipped.push(crate::project::path_text(&path)),
        }
    }
}

/// step `sfunc` of `src` copied in as the new last step (of the same kind) of `dst`
pub fn plan(src: &Side, sfunc: &str, dst: &Side) -> Result<Plan> {
    let (s, d) = (src.attack, dst.attack);
    let (sn, dn) = (s.name.as_str(), d.name.as_str());
    let (_, kind, sstep) = step_funcs(src.lua, sn).into_iter().find(|x| x.0 == sfunc).with_context(|| format!("{sfunc}: not a step of {sn}'s Lua"))?;
    let mut report = Vec::new();
    // the source step
    let st = src.lua.replace("\r\n", "\n");
    let sl: Vec<&str> = st.split('\n').collect();
    let (a, b) = block(&sl, sfunc).with_context(|| format!("{sfunc}: no closing `end`"))?;
    let init = |l: &str| -> Option<(usize, usize, u32)> {
        let i = l.find("InitializeActionAttack(")? + "InitializeActionAttack(".len();
        let j = i + l[i..].find(')')?;
        Some((i, j, l[i..j].trim().parse().ok()?))
    };
    let r = sl[a..=b].iter().find_map(|l| init(l)).map(|x| x.2).with_context(|| format!("{sfunc} has no InitializeActionAttack(N): it picks no DB step to copy"))?;
    // the destination: one past its step list, after its last step
    let (n, row_n) = crate::steps::last_step(dst.lua, dn, kind).with_context(|| format!("{dn} has no {kind} steps to go on from"))?;
    let (list, len) = crate::steps::step_list(&d.action_param, kind).with_context(|| format!("{dn}'s ActionAttackParam has no {kind} step list"))?;
    let (slist, _) = crate::steps::step_list(&s.action_param, kind).with_context(|| format!("{sn}'s ActionAttackParam has no {kind} step list"))?;
    let row = len as u32;
    let new_name = format!("ActionAttack{dn}_{kind}_{}", n + 1);
    // chain a new step N+1 (a copy of step N), then put the source's body in its place
    let (t1, rep) = project::lua_new_step(dst.lua, dn, kind, Some(row), None)?;
    for l in rep.lines().filter(|l| l.contains("now checks for the next press") || l.contains("add the check by hand")) {
        report.push(l.to_string());
    }
    let crlf = t1.contains("\r\n");
    let t1 = t1.replace("\r\n", "\n");
    let dl: Vec<&str> = t1.split('\n').collect();
    let (da, db) = block(&dl, &new_name).context("the new step's function wasn't written")?;
    // anim keys: kept on the same fighter, else free keys of the destination pointed at the source's montages
    let sp = crate::steps::anim_prefix(&st).context("the source step's Lua names no anim (no E..AnimationId::)")?;
    let dp = crate::steps::anim_prefix(dst.lua).unwrap_or_else(|| sp.clone());
    // functions the step calls that the destination's scripts lack: from the source move's own file or its fighter's
    // other scripts (the same fighter's are loaded already), copied in after the new step
    let mut have: std::collections::HashSet<String> = crate::movecopy::defined(dst.lua).into_iter().chain(dst.others.iter().flat_map(|(_, t)| crate::movecopy::defined(t))).collect();
    // the source's other steps aren't helpers: the copy goes on to none of them
    have.extend(step_funcs(&st, sn).into_iter().map(|x| x.0));
    let mut sources = vec![(format!("ActionAttack{sn}.lua"), st.clone())];
    sources.extend(src.others.iter().cloned());
    let hs = if src.pl == dst.pl { Vec::new() } else { crate::movecopy::helpers(&sl[a..=b].join("\n"), &sources, &have) };
    let body = sl[a..=b].iter().map(|s| s.to_string()).chain(hs.iter().map(|h| h.2.clone())).collect::<Vec<_>>().join("\n");
    let keys = crate::movecopy::ids(&body, &sp);
    let mut rows = Vec::new();
    let mut map: Vec<(String, String)> = Vec::new();
    if src.pl == dst.pl {
        map.extend(keys.iter().map(|k| (format!("{sp}{k}"), format!("{dp}{k}"))));
    } else {
        let pool: Vec<&String> = dst.free_keys.iter().filter(|k| !dst.lua.contains(&format!("::{k}\""))).collect();
        if keys.len() > pool.len() {
            bail!("the step plays {} anims and {} has {} free anim keys", keys.len(), dst.pl, pool.len());
        }
        let table = format!("/Game/Character/Common/AnimTable/DA_AnimTable_{}", dst.pl);
        for (k, to) in keys.iter().zip(pool) {
            match src.table.get(k) {
                Some(m) => rows.push(MontageOp::Row { table: table.clone(), key: to.clone(), montage: m.clone() }),
                None => report.push(format!("{k}: {} has no montage for it (it plays nothing there either)", src.pl)),
            }
            map.push((format!("{sp}{k}"), format!("{dp}{to}")));
        }
        report.push(format!("anims: {}", map.iter().map(|(a, b)| format!("{} -> {}", a.trim_start_matches(&sp), b.trim_start_matches(&dp))).collect::<Vec<_>>().join(", ")));
    }
    map.sort_by_key(|(a, _)| std::cmp::Reverse(a.len()));
    let mapped = |mut l: String| {
        for (j, (k, _)) in map.iter().enumerate() {
            l = l.replace(k.as_str(), &format!("\u{1}{j}\u{1}"));
        }
        for (j, (_, v)) in map.iter().enumerate() {
            l = l.replace(&format!("\u{1}{j}\u{1}"), v);
        }
        if sn != dn {
            l = l.replace(&format!("EAttackId::{sn}\""), &format!("EAttackId::{dn}\"")).replace(&format!("\"{sn}."), &format!("\"{dn}.")).replace(&format!("\"{sn}_"), &format!("\"{dn}_"));
        }
        l
    };
    let mut out_body: Vec<String> = Vec::new();
    let mut cut = 0;
    for (i, l) in sl[a..=b].iter().enumerate() {
        let mut l = l.to_string();
        if i == 0 {
            l = l.replacen(&format!("{sfunc}("), &format!("{new_name}("), 1);
        } else if let Some((x, y, _)) = init(&l) {
            l = format!("{}{row}{}", &l[..x], &l[y..]);
        }
        l = mapped(l);
        // where the step went on to there: it's the last step here
        let code = l.split("--").next().unwrap_or("");
        if i > 0 && code.contains(&format!("ActionAttack{sn}_")) && code.contains('(') {
            let ind: String = l.chars().take_while(|c| c.is_whitespace()).collect();
            l = format!("{ind}-- (Moveset Studio step copy: the next step there) {}", l.trim_start());
            cut += 1;
        }
        out_body.push(l);
    }
    out_body.insert(0, format!("-- {} {sn} {kind} step {sstep}, copied in (Moveset Studio)", src.pl));
    if cut > 0 {
        report.push(format!("{sfunc} went on to the next step there: {cut} call(s) commented out, it's the last step here (steps + adds one after it)"));
    }
    let mut lines: Vec<String> = dl[..da].iter().map(|s| s.to_string()).collect();
    // lua_new_step's "-- step N (...)" marker above the function goes; ours names the source
    if lines.last().is_some_and(|l| l.contains("Moveset Studio --lua-step")) {
        lines.pop();
    }
    lines.extend(out_body);
    for (f, file, d) in &hs {
        lines.push(String::new());
        lines.push(format!("-- {f}: copied from {}'s {file} (Moveset Studio step copy)", src.pl));
        lines.extend(d.split('\n').map(|l| mapped(l.to_string())));
    }
    if !hs.is_empty() {
        report.push(format!("copied in function(s) the step calls that {} lacks: {}", dst.pl, hs.iter().map(|h| format!("{} ({})", h.0, h.1)).collect::<Vec<_>>().join(", ")));
    }
    lines.extend(dl[db + 1..].iter().map(|s| s.to_string()));
    let mut lua = lines.join("\n");
    // anything still missing (a definition that couldn't be cut out)
    let ours = crate::movecopy::defined(&lua);
    let body_now = lua.split(&format!("function {new_name}(")).nth(1).unwrap_or("");
    let missing: Vec<String> = sources
        .iter()
        .flat_map(|(file, t)| crate::movecopy::defined(t).into_iter().map(move |f| (f, file)))
        .filter(|(f, _)| src.pl != dst.pl && !ours.contains(f) && !have.contains(f) && crate::movecopy::calls(body_now, f))
        .map(|(f, file)| format!("{f} ({file})"))
        .collect();
    if !missing.is_empty() {
        report.push(format!("calls function(s) {} lacks (copy them in by hand): {}", dst.pl, missing.join(", ")));
    }
    if crlf {
        lua = lua.replace('\n', "\r\n");
    }
    // DB: the step entry, its hitboxes, their damage rows
    let mut adds = Vec::new();
    let mut edits = Vec::new();
    let aap = format!("{}/ActionAttackParam.json", d.db_rel);
    let mut sp_entry = slist.clone();
    sp_entry.push(Seg::Idx(r as usize));
    let mut src_entry = get(&s.action_param, &sp_entry).with_context(|| format!("{sn}'s ActionAttackParam has no {kind} step entry {r}"))?.clone();
    // the projectiles it fires: another fighter's files come in beside the destination's (renamed `<name>_<PlNN>`
    // where it has one by that name); the same fighter's are shared
    let mut files = Vec::new();
    let mut names: Vec<String> = Vec::new();
    data::projectile_names(&src_entry, &mut names);
    if src.pl != dst.pl {
        let mut lacking = Vec::new();
        for n in &names {
            let Some((_, _, v)) = s.projectiles.iter().find(|p| &p.0 == n) else {
                lacking.push(n.clone());
                continue;
            };
            let mut new = n.clone();
            if dst.projectiles.contains(n) {
                let mut i = 1;
                new = format!("{n}_{}", src.pl);
                while dst.projectiles.contains(&new) {
                    i += 1;
                    new = format!("{n}_{}_{i}", src.pl);
                }
                src_entry = serde_json::from_str(&serde_json::to_string(&src_entry)?.replace(&format!("\"{n}\""), &format!("\"{new}\"")))?;
                report.push(format!("projectile {n}: {} has one by that name, so it comes in as {new}", dst.pl));
            }
            files.push((format!("Character/Player/{}/Projectile/{new}.json", dst.pl), v.clone()));
        }
        if !lacking.is_empty() {
            report.push(format!("the step fires {} but {}'s projectile files for it weren't read: add them by hand", lacking.join(", "), src.pl));
        }
    }
    let src_entry = &src_entry;
    let tidx = row_n.filter(|x| (*x as usize) < len).unwrap_or(0) as usize;
    let mut tp = list.clone();
    tp.push(Seg::Idx(tidx));
    let tmpl = get(&d.action_param, &tp).with_context(|| format!("{dn}'s ActionAttackParam has no {kind} step entry to copy"))?;
    adds.push(Add::Item { file: aap.clone(), path: tp, set: Vec::new() });
    let mut np = list.clone();
    np.push(Seg::Idx(len));
    let mut skipped = Vec::new();
    Diff { file: &aap, edits: &mut edits, adds: &mut adds, skipped: &mut skipped }.diff(np, tmpl, src_entry);
    let (from, to) = (format!("{sn}_{kind}_{}", r + 1), format!("{dn}_{kind}_{}", row + 1));
    let mut db_rows = 0;
    if let Some(srow) = s.attack_param.get(&from) {
        if d.attack_param.get(&to).is_some() {
            bail!("{dn}'s AttackParam already has a row {to}");
        }
        let ap = format!("{}/AttackParam.json", d.db_rel);
        let dap = d.attack_param.as_object().filter(|o| !o.is_empty()).with_context(|| format!("{dn}'s AttackParam has no row to copy"))?;
        let trow = row_n.map(|x| format!("{dn}_{kind}_{}", x + 1)).filter(|k| dap.contains_key(k)).unwrap_or_else(|| dap.keys().next().unwrap().clone());
        // damage rows: the destination's own when it is the same move, an equal one, else a copy
        let mut srow = srow.clone();
        let mut dmg: BTreeMap<String, String> = BTreeMap::new();
        if let Some(cs) = srow.get_mut("コリジョン").and_then(|c| c.as_array_mut()) {
            for c in cs {
                let Some(name) = c.get("ダメージ設定").and_then(|x| x.as_str()).filter(|x| !x.is_empty()).map(String::from) else { continue };
                if !dmg.contains_key(&name) {
                    let sv = s.damage_param.get(&name);
                    let dv = d.damage_param.get(&name);
                    let new = if s.db_rel == d.db_rel || sv.is_none() || dv == sv {
                        name.clone()
                    } else if dv.is_none() {
                        name.clone()
                    } else {
                        let mut i = 1;
                        let mut k = format!("{name}_{}", src.pl);
                        while d.damage_param.get(&k).is_some() {
                            i += 1;
                            k = format!("{name}_{}_{i}", src.pl);
                        }
                        k
                    };
                    if let (Some(sv), true) = (sv, d.damage_param.get(&new).is_none()) {
                        let dpf = format!("{}/DamageParam.json", d.db_rel);
                        let (tk, tv) = d.damage_param.as_object().and_then(|o| o.iter().next()).with_context(|| format!("{dn}'s DamageParam has no row to copy"))?;
                        adds.push(Add::Row { file: dpf.clone(), row: tk.clone(), new: new.clone() });
                        Diff { file: &dpf, edits: &mut edits, adds: &mut adds, skipped: &mut skipped }.diff(vec![Seg::Key(new.clone())], tv, sv);
                        db_rows += 1;
                    }
                    dmg.insert(name.clone(), new);
                }
                let new = dmg[&name].clone();
                c["ダメージ設定"] = Value::String(new);
            }
        }
        adds.push(Add::Row { file: ap.clone(), row: trow.clone(), new: to.clone() });
        Diff { file: &ap, edits: &mut edits, adds: &mut adds, skipped: &mut skipped }.diff(vec![Seg::Key(to.clone())], &d.attack_param[&trow], &srow);
        db_rows += 1;
        let renamed: Vec<String> = dmg.iter().filter(|(a, b)| a != b).map(|(a, b)| format!("{a} -> {b}")).collect();
        if !renamed.is_empty() {
            report.push(format!("{dn} has damage rows by those names that differ, so the copies come in renamed: {}", renamed.join(", ")));
        }
    } else {
        report.push(format!("{sn} has no hitboxes for that step ({from}), so neither has the new one"));
    }
    if !skipped.is_empty() {
        report.push(format!("not copied (the copy keeps {dn}'s value there; set it by hand): {}", skipped.join(", ")));
    }
    report.insert(
        0,
        format!("{} {sn} {kind} step {sstep} copied in as {dn} {kind} step {} (DB step entry {row}, {} DB row(s), {} projectile(s), {} anim row(s)); step {n} goes on to it on the next press", src.pl, n + 1, db_rows + 1, files.len(), rows.len()),
    );
    Ok(Plan { lua, adds, files, edits, rows, report })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn attack(name: &str, ap: Value, dp: Value, aap: Value) -> data::Attack {
        data::Attack { name: name.into(), db_rel: format!("Character/Player/Pl001/Attack/{name}"), attack_param: ap, damage_param: dp, action_param: aap, ..Default::default() }
    }

    #[test]
    fn copies_a_step_from_another_fighter() {
        let dst_lua = "function ActionAttackMelee_Ground_0()\n  Attack.InitializeActionAttack(0)\n  TrackingProcess(\"EPl001TestAnimationId::at001_A\")\n  repeat\n    Sleep(1)\n    NextAttack = Attack.CheckAnimChangeCustomizeCommand(\"Push\")\n  until animation.IsFinished() or NextAttack\nend\n";
        let src_lua = "function KickFx()\n  Deep()\n  Shared()\nend\n\nfunction ActionAttackKick_Ground_0()\n  Attack.InitializeActionAttack(0)\n  KickFx()\n  TrackingProcess(\"EPl002TestAnimationId::at005_K\", \"EPl002TestAnimationId::at004_L\")\n  repeat\n    Sleep(1)\n    NextAttack = Attack.CheckAnimChangeCustomizeCommand(\"Push\")\n  until animation.IsFinished() or NextAttack\n  if NextAttack then\n    ActionAttackKick_Ground_1()\n  end\nend\n\nfunction ActionAttackKick_Ground_1()\n  Attack.InitializeActionAttack(1)\nend\n";
        let d = attack(
            "Melee",
            json!({"Melee_Ground_1": {"コリジョン": [{"ダメージ設定": "hit", "半径": 10.0}]}}),
            json!({"hit": {"ダメージ": 5.0}}),
            json!({"Melee": {"地上": [{"追尾": 1.0}]}}),
        );
        let s = attack(
            "Kick",
            json!({"Kick_Ground_1": {"コリジョン": [{"ダメージ設定": "hit", "半径": 30.0}]}}),
            json!({"hit": {"ダメージ": 9.0}}),
            json!({"Kick": {"地上": [{"追尾": 2.5, "弾": [{"弾名": "Ball"}]}, {"追尾": 0.0}]}}),
        );
        let mut s = s;
        s.projectiles.push(("Ball".into(), "Character/Player/Pl002/Projectile/Ball.json".into(), json!({"速度": 100.0})));
        let st: BTreeMap<String, String> = [("at005_K".into(), "/Game/M/AM_K".into()), ("at004_L".into(), "/Game/M/AM_L".into())].into();
        let dt: BTreeMap<String, String> = [("at001_A".into(), "/Game/M/AM_A".into())].into();
        let others = vec![("Common.lua".to_string(), "Deep = ( function ()\n  animation.PlaySimple(\"EPl002TestAnimationId::at004_L\")\nend )\n\nfunction Shared()\nend\n".to_string())];
        let src = Side { pl: "Pl002", attack: &s, lua: src_lua, table: &st, free_keys: vec![], projectiles: vec![], others };
        let dst = Side { pl: "Pl001", attack: &d, lua: dst_lua, table: &dt, free_keys: vec!["dx000_X".into(), "dx001_Y".into()], projectiles: vec!["Ball".into()], others: vec![("Pl001Common.lua".into(), "function Shared()\nend\n".into())] };
        let p = plan(&src, "ActionAttackKick_Ground_0", &dst).unwrap();
        // chained after step 0, body from the source, row 1, keys onto free keys, its own next-step call cut
        assert!(p.lua.contains("if NextAttack then\n    ActionAttackMelee_Ground_1()\n  end"), "{}", p.lua);
        let new = p.lua.split("function ActionAttackMelee_Ground_1(").nth(1).unwrap();
        assert!(new.contains("InitializeActionAttack(1)"));
        assert!(new.contains("TrackingProcess(\"EPl001TestAnimationId::dx000_X\", \"EPl001TestAnimationId::dx001_Y\")"), "{new}");
        assert!(new.contains("-- (Moveset Studio step copy: the next step there) ActionAttackKick_Ground_1()"));
        assert_eq!(p.rows.len(), 2);
        // its helpers: KickFx from the move's file, Deep (the game's `X = ( function` style) from another script, its
        // anim on the same free key; Shared is the destination's already
        assert!(p.lua.contains("function KickFx()") && p.lua.contains("Deep = ( function ()\n  animation.PlaySimple(\"EPl001TestAnimationId::dx001_Y\")\nend )"), "{}", p.lua);
        assert_eq!(p.lua.matches("function Shared(").count(), 0);
        assert!(!crate::movecopy::calls("XKickFx()\nfunction KickFx()\n-- KickFx()", "KickFx") && crate::movecopy::calls("  if a then KickFx() end", "KickFx"));
        // DB: entry copied then set, a damage row renamed (it differs), the hitbox row pointing at it
        assert!(matches!(&p.adds[0], Add::Item { path, .. } if path.last() == Some(&Seg::Idx(0))));
        assert!(p.edits.iter().any(|e| e.0.ends_with("ActionAttackParam.json") && e.1.last() == Some(&Seg::Key("追尾".into())) && e.3 == "2.5"));
        assert!(p.adds.iter().any(|a| matches!(a, Add::Row { new, .. } if new == "hit_Pl002")));
        assert!(p.edits.iter().any(|e| e.1 == vec![Seg::Key("Melee_Ground_2".into()), Seg::Key("コリジョン".into()), Seg::Idx(0), Seg::Key("ダメージ設定".into())] && e.3 == "hit_Pl002"));
        assert!(p.edits.iter().any(|e| e.1 == vec![Seg::Key("hit_Pl002".into()), Seg::Key("ダメージ".into())] && e.3 == "9.0"));
        // the projectile it fires: Pl001 has a Ball of its own, so the copy's is renamed and the entry points at it
        assert_eq!(p.files, vec![("Character/Player/Pl001/Projectile/Ball_Pl002.json".to_string(), json!({"速度": 100.0}))]);
        let named = |v: &str| p.adds.iter().any(|a| matches!(a, Add::Tree { json, .. } if json.contains(&format!("\"{v}\"")))) || p.edits.iter().any(|e| e.3 == v);
        assert!(named("Ball_Pl002") && !named("Ball"), "{:?} {:?}", p.adds, p.edits);
        assert!(mlua::Lua::new().load(p.lua.as_str()).into_function().is_ok());
        assert_eq!(step_funcs(src_lua, "Kick").len(), 2);
    }

    #[test]
    fn shape_differences_become_adds() {
        // dst lacks a key, has one the source lacks, and has a shorter hitbox list: dbedit edits can't do any of it
        let (mut edits, mut adds, mut skipped) = (Vec::new(), Vec::new(), Vec::new());
        let a = json!({"r": {"keep": "1", "only_dst": "x", "list": [{"v": "1"}], "kinds": ["Melee"]}});
        let b = json!({"r": {"keep": "2", "list": [{"v": "1"}, {"v": "3"}], "new": {"g": {"x": "4"}}, "kinds": [], "shots": [{"n": "B"}]}});
        Diff { file: "F.json", edits: &mut edits, adds: &mut adds, skipped: &mut skipped }.diff(Vec::new(), &a["r"], &b["r"]);
        let k = |s: &str| Seg::Key(s.into());
        assert_eq!(edits, vec![("F.json".to_string(), vec![k("keep")], "1".to_string(), "2".to_string()), ("F.json".to_string(), vec![k("list"), Seg::Idx(1), k("v")], "1".to_string(), "3".to_string())]);
        assert!(adds.contains(&Add::Drop { file: "F.json".into(), path: vec![k("only_dst")] }));
        assert!(adds.contains(&Add::Item { file: "F.json".into(), path: vec![k("list"), Seg::Idx(0)], set: vec![] }));
        assert!(adds.contains(&Add::Key { file: "F.json".into(), path: vec![k("new"), k("g"), k("x")], value: "4".into() }));
        assert!(adds.contains(&Add::Drop { file: "F.json".into(), path: vec![k("kinds"), Seg::Idx(0)] }));
        assert!(adds.contains(&Add::Tree { file: "F.json".into(), path: vec![k("shots")], json: r#"[{"n":"B"}]"#.into() }));
        assert!(skipped.is_empty());
        assert_eq!(crate::project::parse_adds(&crate::project::adds_text(&adds)), adds);
        // applied in order (the real adds, on a file), then the edits: the source's value
        let dir = std::env::temp_dir().join(format!("stepcopy-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("F.json"), serde_json::to_string_pretty(&a).unwrap()).unwrap();
        for ad in &adds {
            let ad = match ad.clone() {
                Add::Drop { file, mut path } => Add::Drop { file, path: { path.insert(0, k("r")); path } },
                Add::Item { file, mut path, set } => Add::Item { file, path: { path.insert(0, k("r")); path }, set },
                Add::Key { file, mut path, value } => Add::Key { file, path: { path.insert(0, k("r")); path }, value },
                Add::Tree { file, mut path, json } => Add::Tree { file, path: { path.insert(0, k("r")); path }, json },
                x => x,
            };
            crate::project::apply_add(&dir, &dir, &ad).unwrap();
        }
        let mut v: Value = serde_json::from_str(std::fs::read_to_string(dir.join("F.json")).unwrap().trim_start_matches('\u{feff}')).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let mut v = v["r"].take();
        for (_, p, _, n) in &edits {
            let mut c = &mut v;
            for s in p {
                c = match s {
                    Seg::Key(k) => &mut c[k.as_str()],
                    Seg::Idx(i) => &mut c[*i],
                };
            }
            *c = Value::String(n.clone());
        }
        assert_eq!(v, b["r"]);
    }
}
