//! Combo steps from the app: a new `<Attack>_Ground_N+1` / `_Air_N+1` step (project::lua_new_step) plus the DB
//! entries it needs, as the CLI's --lua-step and --add-item / --add-row do by hand.

use crate::project::{self, Add, Seg};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::collections::BTreeMap;

/// the last `ActionAttack<attack>_<kind>_N` step of the Lua: (N, its InitializeActionAttack row)
pub fn last_step(text: &str, attack: &str, kind: &str) -> Option<(u32, Option<u32>)> {
    let decl = format!("function ActionAttack{attack}_{kind}_");
    let mut best: Option<(u32, Option<u32>)> = None;
    let mut cur: Option<u32> = None;
    for l in text.lines() {
        let t = l.trim_start();
        if let Some(rest) = t.strip_prefix(&decl) {
            let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            cur = n.parse().ok();
            if let Some(n) = cur {
                if best.is_none_or(|(m, _)| n > m) {
                    best = Some((n, None));
                }
            }
            continue;
        }
        if t.starts_with("function ") {
            cur = None;
        }
        if let (Some(n), Some(i)) = (cur, t.find("InitializeActionAttack(")) {
            let s = &t[i + "InitializeActionAttack(".len()..];
            let r: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let (Some(b), Ok(r)) = (best.as_mut(), r.parse::<u32>()) {
                if b.0 == n && b.1.is_none() {
                    b.1 = Some(r);
                }
            }
        }
    }
    best
}

/// Lua lines that name a dx key (a Studio-made anim-table row) where only the play calls and TrackingProcess are
/// known to take one (DX_ENTRIES_PLAN.md, Deluxe's Q1, a static read: the tracking lead-in is unproven live). (line, why)
pub fn dx_lint(text: &str) -> Vec<(usize, String)> {
    const PLAY: [&str; 4] = ["PlayAnimation(", "PlayAnimationWithSpecifyBlendInTime(", "PlayAnimationSimpleBySlot(", "PlaySimpleSlotAnimation("];
    let mut out = Vec::new();
    for (i, l) in text.lines().enumerate() {
        let c = l.split("--").next().unwrap_or("");
        let Some(p) = c.find("::dx") else { continue };
        if !c[p + 2..].split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_')).next().is_some_and(|k| crate::dx_num(k).is_some()) {
            continue;
        }
        if victim_call(c) {
            // a laptop log: the grabbed fighter plays the victim anim through EBattleAnimId, and the EnumRedirect of a
            // dx key "to invalid EBattleAnimId" plays nothing
            out.push((i + 1, VICTIM_WHY.into()));
        } else if c.contains("TrackingProcess(") {
            // Deluxe's Q1 (static, exe 25569308): TrackingProcess only nil-checks TrackingAnimId and plays it through
            // Attack.PlayAnimation, so a dx lead-in key works there; its montage needs the vanilla lead-in's whole
            // notify track, which crate::dx_lead_issues checks
            continue;
        } else if !PLAY.iter().any(|f| c.contains(f)) {
            out.push((i + 1, "a dx key outside the play calls (PlayAnimation and kin): not known to work".into()));
        }
    }
    out
}

pub const VICTIM_WHY: &str = "a dx key as a victim / grab anim: the opponent plays it through EBattleAnimId, where a dx key is invalid and plays nothing; keep the vanilla dm* key and repoint its row to the new montage (Replace)";

/// a Lua line (comment cut) that hands an anim to the grabbed fighter: SetGrabData, SetNoAdjustGrabData,
/// AppendGrabDataByCharacter and kin, or an EBattleAnimId:: id
pub fn victim_call(code: &str) -> bool {
    code.contains("EBattleAnimId::") || code.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).any(|w| w.contains("Grab") && w.contains("Data"))
}

/// a victim part: its anim plays on the opponent (dm* keys: dm200_DmgPlusUltra2Confirm, dm309_..._Pl09)
pub fn victim_key(key: &str) -> bool {
    let k = key.rsplit("::").next().unwrap_or(key);
    k.strip_prefix("dm").is_some_and(|d| d.len() > 3 && d[..3].bytes().all(|b| b.is_ascii_digit()))
}

/// the anim id prefix the Lua's TrackingProcess calls use ("EPl02BakugoAnimationId::")
pub fn anim_prefix(text: &str) -> Option<String> {
    // TrackingProcess first; a script with none (all PlayAnimation) still names the enum in its quoted ids
    for call in ["TrackingProcess(\"", "PlayAnimation(\"", "PlayAnimationWithSpecifyBlendInTime(\""] {
        if let Some(i) = text.find(call) {
            let rest = &text[i + call.len()..];
            if let Some(j) = rest.find("::").filter(|&j| !rest[..j].contains('"')) {
                return Some(rest[..j + 2].to_string());
            }
        }
    }
    None
}

/// ActionAttackParam's step list for `kind` (地上 ground, 空中 air): (its path, its length)
pub fn step_list(action_param: &Value, kind: &str) -> Option<(Vec<Seg>, usize)> {
    let jp = if kind == "Air" { "空中" } else { "地上" };
    action_param.as_object()?.iter().find_map(|(k, v)| v.get(jp).and_then(|l| l.as_array()).map(|a| (vec![Seg::Key(k.clone()), Seg::Key(jp.into())], a.len())))
}

/// a new step N+1 of `kind` after the last one: the new Lua text, the DB adds it needs, and a report. `anim` is the
/// anim table key it plays (None: the same as the last step)
pub fn new_step(lua: &str, attack: &str, db_rel: &str, action_param: &Value, attack_param: &Value, kind: &str, anim: Option<&str>) -> Result<(String, Vec<Add>, String)> {
    let (n, row_n) = last_step(lua, attack, kind).with_context(|| format!("{attack} has no {kind} steps to copy"))?;
    let (list, len) = step_list(action_param, kind).with_context(|| format!("{attack}'s ActionAttackParam has no {} list", if kind == "Air" { "air (空中)" } else { "ground (地上)" }))?;
    let row = len as u32;
    let anim_id = match anim {
        Some(k) => Some(format!("{}{k}", anim_prefix(lua).unwrap_or_default())),
        None => None,
    };
    let (mut text, report) = project::lua_new_step(lua, attack, kind, Some(row), anim_id.as_deref())?;
    // the copied step played on in the montage before it (no TrackingProcess of its own): the new one starts its anim
    // right after InitializeActionAttack, as step 1 of a combo does
    let mut placed = false;
    if let Some(id) = anim_id.as_deref().filter(|_| report.contains("has no TrackingProcess")) {
        let head = format!("function ActionAttack{attack}_{kind}_{}(", n + 1);
        let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
        if let Some(s) = text.find(&head) {
            if let Some(i) = text[s..].find("InitializeActionAttack(").map(|i| s + i) {
                if let Some(e) = text[i..].find('\n').map(|e| i + e + 1) {
                    text.insert_str(e, &format!("  TrackingProcess(\"{id}\"){nl}"));
                    placed = true;
                }
            }
        }
    }
    let report: Vec<&str> = report.lines().filter(|l| !l.contains("--add-row") && !(placed && l.contains("has no TrackingProcess"))).collect();
    let mut adds = Vec::new();
    let mut notes = vec![report.join("\n")];
    if placed {
        notes.push(format!("step {} had no anim of its own (it played on in the montage before it): the new step plays {} with TrackingProcess", n, anim.unwrap_or("")));
    }
    match row_n {
        Some(r) if (r as usize) < len => {
            let mut p = list.clone();
            p.push(Seg::Idx(r as usize));
            adds.push(Add::Item { file: format!("{db_rel}/ActionAttackParam.json"), path: p, set: Vec::new() });
            notes.push(format!("ActionAttackParam: step entry {row} (a copy of entry {r}: tracking, turning, inertia)"));
            let (from, to) = (format!("{attack}_{kind}_{}", r + 1), format!("{attack}_{kind}_{}", row + 1));
            if attack_param.get(&from).is_some() && attack_param.get(&to).is_none() {
                adds.push(Add::Row { file: format!("{db_rel}/AttackParam.json"), row: from.clone(), new: to.clone() });
                notes.push(format!("AttackParam: hitboxes {to} (a copy of {from}; same damage rows)"));
            } else if attack_param.get(&from).is_none() {
                notes.push(format!("AttackParam: step {n} has no hitboxes ({from}), so neither has the new one"));
            }
        }
        _ => bail!("step {n} of {attack}'s {kind} steps has no InitializeActionAttack(N) in a list entry the DB has"),
    }
    Ok((text, adds, notes.join("\n")))
}

/// the last `kind` step no longer reached: the call to it from the step before (`if ... then ActionAttack.._N() end`)
/// comes out; the function stays (unused), as do its DB entries. Returns the text and which step it was
pub fn cut_last_step(lua: &str, attack: &str, kind: &str) -> Result<(String, u32)> {
    let (last, _) = last_step(lua, attack, kind).with_context(|| format!("{attack} has no {kind} steps"))?;
    // the last step something still calls (one cut before stays in the file, unreached)
    let called = |n: u32| {
        let call = format!("ActionAttack{attack}_{kind}_{n}()");
        lua.lines().any(|l| {
            let l = l.trim();
            l.contains(&call) && !l.starts_with("function ") && !l.starts_with("--")
        })
    };
    let Some(n) = (1..=last).rev().find(|&n| called(n)) else {
        bail!("{attack}'s {kind} combo is down to its first step (the move itself)");
    };
    let call = format!("ActionAttack{attack}_{kind}_{n}()");
    let decl = format!("function {call}");
    let crlf = lua.contains("\r\n");
    let t = lua.replace("\r\n", "\n");
    let mut lines: Vec<String> = t.split('\n').map(String::from).collect();
    let mut cut = 0;
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i].trim().to_string();
        if l.contains(&call) && !l.starts_with(&decl) && !l.starts_with("--") {
            let opens = i > 0 && lines[i - 1].trim().starts_with("if ") && lines[i - 1].trim().ends_with("then");
            let closes = lines.get(i + 1).is_some_and(|x| x.trim() == "end");
            if opens && closes && l == call {
                lines.drain(i - 1..=i + 1);
                i -= 1;
            } else {
                let ind: String = lines[i].chars().take_while(|c| c.is_whitespace()).collect();
                lines[i] = format!("{ind}-- {} (cut by Moveset Studio)", lines[i].trim());
                i += 1;
            }
            cut += 1;
            continue;
        }
        i += 1;
    }
    if cut == 0 {
        bail!("nothing calls {call}");
    }
    let mut s = lines.join("\n");
    if crlf {
        s = s.replace('\n', "\r\n");
    }
    Ok((s, n))
}
/// combo step `func` (`ActionAttack<attack>_<kind>_N`) no longer played: whatever called it (the step before, or the
/// Coroutine entry for step 0) calls the step it went on to instead, or nothing when it was the last. The step's
/// function and DB entries stay, unused; the step after starts with its own InitializeActionAttack. Returns the text
/// and a report
pub fn remove_step(lua: &str, func: &str) -> Result<(String, String)> {
    let call = format!("{func}()");
    let decl = format!("function {call}");
    let prefix = func.trim_end_matches(|c: char| c.is_ascii_digit());
    if prefix == func || !prefix.starts_with("ActionAttack") {
        bail!("{func} is not a numbered combo step");
    }
    let live = |l: &str| !l.starts_with("--") && !l.starts_with("function ");
    let crlf = lua.contains("\r\n");
    let t = lua.replace("\r\n", "\n");
    let mut lines: Vec<String> = t.split('\n').map(String::from).collect();
    // the step it goes on to: the first live call of another step of the same kind inside its function
    let start = lines.iter().position(|l| l.trim_start().starts_with(&decl)).with_context(|| format!("no {decl} in the Lua"))?;
    let mut next: Option<String> = None;
    for l in &lines[start + 1..] {
        let tr = l.trim();
        if tr.starts_with("function ") {
            break;
        }
        if !live(tr) {
            continue;
        }
        let code = tr.split("--").next().unwrap_or("");
        if let Some(i) = code.find(prefix) {
            let rest = &code[i + prefix.len()..];
            let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !n.is_empty() && rest[n.len()..].starts_with("()") && format!("{prefix}{n}") != func {
                next = Some(format!("{prefix}{n}"));
                break;
            }
        }
    }
    let mut done = 0;
    let mut i = 0;
    while i < lines.len() {
        let tr = lines[i].trim().to_string();
        let code = tr.split("--").next().unwrap_or("");
        if !(code.contains(&call) && live(&tr)) {
            i += 1;
            continue;
        }
        let ind: String = lines[i].chars().take_while(|c| c.is_whitespace()).collect();
        done += 1;
        match &next {
            Some(n) => {
                lines[i] = format!("{ind}{} -- was {call} (step removed by Moveset Studio)", tr.replace(&call, &format!("{n}()")));
                i += 1;
            }
            None => {
                let opens = i > 0 && lines[i - 1].trim().starts_with("if ") && lines[i - 1].trim().ends_with("then");
                let closes = lines.get(i + 1).is_some_and(|x| x.trim() == "end");
                if opens && closes && tr == call {
                    lines.drain(i - 1..=i + 1);
                    i -= 1;
                } else {
                    lines[i] = format!("{ind}-- {tr} (step removed by Moveset Studio)");
                    i += 1;
                }
            }
        }
    }
    if done == 0 {
        bail!("nothing calls {call} (already removed? revert it in Changes)");
    }
    let mut s = lines.join("\n");
    if crlf {
        s = s.replace('\n', "\r\n");
    }
    let rep = match next {
        Some(n) => format!("{func} removed: its caller goes on to {n} instead"),
        None => format!("{func} removed: it was the last step, the step before now ends the combo"),
    };
    Ok((s, rep))
}
// the call's quoted string arguments and nil/other args, split on top-level commas
fn args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut depth, mut q, mut cur) = (0i32, false, String::new());
    for c in s.chars() {
        match c {
            '"' => { q = !q; cur.push(c); }
            '(' if !q => { depth += 1; cur.push(c); }
            ')' if !q => { depth -= 1; cur.push(c); }
            ',' if !q && depth == 0 => { out.push(std::mem::take(&mut cur)); }
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

/// every TrackingProcess call, in order: (function, hit part's anim key, lead-in's anim key or None for nil)
pub fn tracking_calls(lua: &str) -> Vec<(String, String, Option<String>)> {
    let short = |a: &str| a.trim().trim_matches('"').rsplit("::").next().unwrap_or("").to_string();
    let mut out = Vec::new();
    let mut func = String::new();
    for l in lua.lines() {
        let tr = l.trim_start();
        if let Some(r) = tr.strip_prefix("function ") {
            func = r.split('(').next().unwrap_or("").trim().to_string();
            continue;
        }
        let c = tr.split("--").next().unwrap_or("");
        let Some(p) = c.find("TrackingProcess(") else { continue };
        let open = p + "TrackingProcess(".len();
        let Some(close) = c.rfind(')') else { continue };
        let a = args(&c[open..close]);
        if let Some(h) = a.first().filter(|x| x.trim().starts_with('"')) {
            out.push((func.clone(), short(h), a.get(1).filter(|x| x.trim().starts_with('"')).map(|x| short(x))));
        }
    }
    out
}

/// the lead-in part of `func`'s step whose hit part is `key`: TrackingProcess(key, <lead-in>, ..)'s second argument
/// (the anim key after `::`), None when the step has none (or it was dropped: nil)
pub fn lead_in(lua: &str, func: &str, key: &str) -> Option<String> {
    let t = lua.replace("\r\n", "\n");
    let lines: Vec<&str> = t.split('\n').collect();
    let decl = format!("function {func}()");
    let start = lines.iter().position(|l| l.trim_start().starts_with(&decl))?;
    let end = (start + 1..lines.len()).find(|&i| lines[i].trim_start().starts_with("function ") || lines[i].starts_with("end")).unwrap_or(lines.len());
    let short = |a: &str| a.trim().trim_matches('"').rsplit("::").next().unwrap_or("").to_string();
    for l in &lines[start..end] {
        let tr = l.trim_start();
        if tr.starts_with("--") {
            continue;
        }
        let Some(p) = tr.find("TrackingProcess(") else { continue };
        let open = p + "TrackingProcess(".len();
        let Some(close) = tr.rfind(')') else { continue };
        let a = args(&tr[open..close]);
        if a.first().is_some_and(|x| short(x) == key.rsplit("::").next().unwrap_or(key)) {
            return a.get(1).filter(|x| x.trim().starts_with('"')).map(|x| short(x));
        }
    }
    None
}


/// a part of a multi-part step dropped: in `func` (e.g. ActionAttackMelee_Ground_0) the anim `drop` (its key, the
/// part after `::`) stops playing. A lead-in part is TrackingProcess's TrackingAnimId (played while the attacker
/// closes in): it becomes nil, which the common TrackingProcess handles by playing the AnimId straight away.
/// WaitingTurn on it turns on the kept part instead, and a plain PlayAnimation of it is commented out.
/// Returns the text and notes. The part holding the step's hit (TrackingProcess's AnimId) can't be dropped.
pub fn drop_part(lua: &str, func: &str, drop: &str) -> Result<(String, Vec<String>)> {
    let crlf = lua.contains("\r\n");
    let t = lua.replace("\r\n", "\n");
    let mut lines: Vec<String> = t.split('\n').map(String::from).collect();
    let decl = format!("function {func}()");
    let start = lines.iter().position(|l| l.trim_start().starts_with(&decl)).with_context(|| format!("no function {func} in the Lua"))?;
    let end = (start + 1..lines.len()).find(|&i| lines[i].trim_start().starts_with("function ") || lines[i].starts_with("end")).unwrap_or(lines.len());
    let is_drop = |arg: &str| {
        let a = arg.trim().trim_matches('"');
        a == drop || a.rsplit("::").next() == Some(drop)
    };
    let mut notes = Vec::new();
    let mut keep: Option<String> = None;
    let mut done = 0;
    for i in start..end {
        let l = lines[i].clone();
        let tr = l.trim_start();
        if tr.starts_with("--") {
            continue;
        }
        let Some(p) = tr.find("TrackingProcess(") else { continue };
        let open = p + "TrackingProcess(".len();
        let Some(close) = tr.rfind(')') else { continue };
        let mut a = args(&tr[open..close]);
        if a.first().is_some_and(|x| is_drop(x)) {
            bail!("{drop} is the part holding {func}'s hit (TrackingProcess's AnimId): drop the other part, or cut the step");
        }
        if a.get(1).is_some_and(|x| is_drop(x)) {
            keep = a.first().map(|x| x.trim().to_string());
            a[1] = " nil".into();
            let ind: String = l.chars().take_while(|c| c.is_whitespace()).collect();
            lines[i] = format!("{ind}{}{}){} -- {drop} dropped by Moveset Studio", &tr[..open], a.join(","), &tr[close + 1..]);
            done += 1;
            notes.push(format!("{func}: the lead-in {drop} no longer plays; the step starts on its next part (the rush-in it carried is gone too)"));
        }
    }
    let keep = keep.with_context(|| format!("{drop} is not a lead-in part of {func} (TrackingProcess's second anim)"))?;
    for i in start..end {
        let l = lines[i].clone();
        let tr = l.trim_start();
        if tr.starts_with("--") || l.contains("dropped by Moveset Studio") {
            continue;
        }
        let ind: String = l.chars().take_while(|c| c.is_whitespace()).collect();
        if let Some(p) = tr.find("WaitingTurn(") {
            let open = p + "WaitingTurn(".len();
            if let Some(close) = tr.rfind(')') {
                let mut a = args(&tr[open..close]);
                if a.first().is_some_and(|x| is_drop(x)) {
                    a[0] = keep.clone();
                    lines[i] = format!("{ind}{}{}){} -- was {drop} (Moveset Studio)", &tr[..open], a.join(","), &tr[close + 1..]);
                    done += 1;
                }
            }
        } else if tr.contains("PlayAnimation(") && tr.contains(drop) {
            lines[i] = format!("{ind}-- {tr} (dropped by Moveset Studio)");
            done += 1;
        } else if tr.contains(drop) {
            notes.push(format!("{func} still names {drop} on: {tr}"));
        }
    }
    let _ = done;
    let mut s = lines.join("\n");
    if crlf {
        s = s.replace('\n', "\r\n");
    }
    Ok((s, notes))
}

/// marker on every line split_after writes
pub const SPLIT_MARK: &str = "split by Moveset Studio";

/// a part split in two, the new half playing right after it in the same step. The game's own shape for two anims in
/// one step (a fighter's ExMelee Air_1): the step's wait loop runs `until animation.IsFinished()`, then
/// `Attack.PlayAnimation(next)`, all inside an outer loop. In `func` the loop that waits on part `after` (its key, the
/// part after `::`) is wrapped that way and `new` (a key, played as `prefix..new`) goes in right after `after`; a
/// part added by an earlier split can be split again. The loop's other exits (`or NextAttack`...) still end the step
/// at once. Returns the text and a note.
pub fn split_after(lua: &str, func: &str, after: &str, new: &str, prefix: &str) -> Result<(String, String)> {
    let crlf = lua.contains("\r\n");
    let t = lua.replace("\r\n", "\n");
    let mut lines: Vec<String> = t.split('\n').map(String::from).collect();
    let decl = format!("function {func}()");
    let start = lines.iter().position(|l| l.trim_start().starts_with(&decl)).with_context(|| format!("no function {func} in the Lua"))?;
    let end = (start + 1..lines.len()).find(|&i| lines[i].trim_start().starts_with("function ") || lines[i].starts_with("end")).unwrap_or(lines.len());
    let code = |l: &str| l.split("--").next().unwrap_or("").trim().to_string();
    let names = |l: &str, k: &str| code(l).contains(&format!("AnimationId::{k}\"")) || code(l).contains(&format!("AnimId::{k}\""));
    if (start..end).any(|i| names(&lines[i], new)) {
        bail!("{func} already plays {new}");
    }
    let ind_of = |l: &str| l.chars().take_while(|c| c.is_whitespace()).collect::<String>();
    let tail0 = (start..end).find(|&i| lines[i].contains(SPLIT_MARK) && code(&lines[i]).starts_with("MS_Part = MS_Part + 1"));
    if let Some(t0) = tail0 {
        // an earlier split's chain: [t0, t1] holds its plays and its outer until
        let t1 = (t0..end).find(|&i| lines[i].contains(SPLIT_MARK) && code(&lines[i]).starts_with("until ")).context("the split's outer loop end is missing")?;
        let mut keys: Vec<String> = (t0..t1).filter(|&i| code(&lines[i]).contains("Attack.PlayAnimation(")).filter_map(|i| key_in(&code(&lines[i]))).collect();
        let pos = if (start..t0).any(|i| names(&lines[i], after) && !lines[i].contains(SPLIT_MARK)) {
            0
        } else {
            keys.iter().position(|k| k == after).map(|p| p + 1).with_context(|| format!("{func} doesn't play {after}"))?
        };
        keys.insert(pos, new.to_string());
        let u = code(&lines[t1]);
        let rest = u.split_once(" or (").map(|x| x.1.trim_end_matches(')').to_string()).unwrap_or_default();
        let ind = ind_of(&lines[t0]);
        let steps_in = stepping(&lines[t0..=t1]);
        let base = entry_step(&lines, t0);
        let in_step = part_steps(&lines[t0..=t1], base);
        lines.drain(t0..=t1);
        for (j, l) in chain_tail(&keys, prefix, &rest, &ind, &steps_in, &in_step, base).into_iter().enumerate() {
            lines.insert(t0 + j, l);
        }
    } else {
        let play = (start..end).find(|&i| names(&lines[i], after)).with_context(|| format!("{func} doesn't play {after}"))?;
        // the first loop after the line that plays it, and its until
        let rep = (play + 1..end)
            .find(|&i| code(&lines[i]) == "repeat")
            .with_context(|| format!("{func} has no loop after it plays {after}: it doesn't wait on the part, so nothing can follow it"))?;
        let mut depth = 0;
        let mut until = None;
        for i in rep..end {
            let c = code(&lines[i]);
            if c == "repeat" || c.starts_with("repeat ") {
                depth += 1;
            }
            if c.starts_with("until ") {
                depth -= 1;
                if depth == 0 {
                    until = Some(i);
                    break;
                }
            }
        }
        let until = until.context("the loop after it has no until")?;
        let cond = code(&lines[until]).trim_start_matches("until ").trim().to_string();
        let parts: Vec<&str> = cond.split(" or ").map(str::trim).collect();
        if !parts.contains(&"animation.IsFinished()") {
            bail!("{func}'s loop ends on `{cond}`, not when the anim finishes (it moves on at a section change), so a part after {after} would never play");
        }
        let rest = parts.iter().filter(|p| **p != "animation.IsFinished()").cloned().collect::<Vec<_>>().join(" or ");
        let ind = ind_of(&lines[rep]);
        for (j, l) in chain_tail(&[new.to_string()], prefix, &rest, &ind, &[], &Default::default(), None).into_iter().enumerate() {
            lines.insert(until + 1 + j, l);
        }
        let m = format!("-- {SPLIT_MARK}");
        lines.insert(rep, format!("{ind}repeat {m}"));
        lines.insert(rep, format!("{ind}local MS_Part = 0 {m}"));
    }
    let mut out = lines.join("\n");
    if crlf {
        out = out.replace('\n', "\r\n");
    }
    Ok((out, format!("{func}: {new} plays right after {after}, in the same step")))
}

/// undo split_after for the part `key` added: its play leaves the chain; the last one out takes the chain's loop away
/// too, leaving the Lua as it was before the first split. Returns the text and a note
pub fn unsplit(lua: &str, key: &str) -> Result<(String, String)> {
    let crlf = lua.contains("\r\n");
    let t = lua.replace("\r\n", "\n");
    let mut lines: Vec<String> = t.split('\n').map(String::from).collect();
    let code = |l: &str| l.split("--").next().unwrap_or("").trim().to_string();
    let marked = |l: &str, start: &str| l.contains(SPLIT_MARK) && code(l).starts_with(start);
    let plays = |l: &str| l.contains(SPLIT_MARK) && code(l).contains("Attack.PlayAnimation(");
    let hit = lines.iter().position(|l| plays(l) && key_in(&code(l)).as_deref() == Some(key)).with_context(|| format!("the Lua has no split part {key}"))?;
    let t0 = (0..hit).rev().find(|&i| marked(&lines[i], "MS_Part = MS_Part + 1")).context("the split's chain start is missing")?;
    let t1 = (hit..lines.len()).find(|&i| marked(&lines[i], "until ")).context("the split's outer loop end is missing")?;
    let h = code(&lines[hit]);
    let prefix = h.split_once("PlayAnimation(\"").and_then(|x| x.1.split_once(key)).map(|x| x.0.to_string()).unwrap_or_default();
    let mut keys: Vec<String> = (t0..t1).filter(|&i| plays(&lines[i])).filter_map(|i| key_in(&code(&lines[i]))).collect();
    keys.retain(|k| k != key);
    let u = code(&lines[t1]);
    let rest = u.split_once(" or (").map(|x| x.1.trim_end_matches(')').to_string()).unwrap_or_default();
    let ind: String = lines[t0].chars().take_while(|c| c.is_whitespace()).collect();
    let steps_in = stepping(&lines[t0..=t1]);
    let base = entry_step(&lines, t0);
    let in_step = part_steps(&lines[t0..=t1], base);
    lines.drain(t0..=t1);
    let note = if keys.is_empty() {
        // the outer loop split_after put around the part's wait loop, and its counter
        let r = (0..t0).rev().find(|&i| lines[i].contains(SPLIT_MARK) && code(&lines[i]) == "repeat").context("the split's outer repeat is missing")?;
        lines.remove(r);
        let l = (0..r).rev().find(|&i| marked(&lines[i], "local MS_Part")).context("the split's MS_Part counter is missing")?;
        lines.remove(l);
        format!("{key} no longer plays; the step's loop is as it was before the split")
    } else {
        for (j, l) in chain_tail(&keys, &prefix, &rest, &ind, &steps_in, &in_step, base).into_iter().enumerate() {
            lines.insert(t0 + j, l);
        }
        format!("{key} no longer plays; the step still chains {}", keys.join(", "))
    };
    let mut out = lines.join("\n");
    if crlf {
        out = out.replace('\n', "\r\n");
    }
    Ok((out, note))
}

/// what a ticked part's chain line carries after its play: the game's step-in, with no anim of its own to start, so
/// the fighter closes on the target (the step's tracking values) while the part just played goes on
const STEP_IN: &str = "; TrackingProcess()";

/// the chained parts of these lines that step in
fn stepping(lines: &[String]) -> Vec<String> {
    lines.iter().filter(|l| l.contains(SPLIT_MARK) && l.contains(STEP_IN)).filter_map(|l| key_in(l.split("--").next().unwrap_or(""))).collect()
}

/// the chain line split_after wrote for part `key`
fn chain_line(l: &str, key: &str) -> bool {
    let c = l.split("--").next().unwrap_or("");
    l.contains(SPLIT_MARK) && c.contains("Attack.PlayAnimation(") && key_in(c).as_deref() == Some(key)
}

/// whether the split part `key` steps in; None when the Lua doesn't chain it (it isn't a part Split added)
pub fn step_in_of(lua: &str, key: &str) -> Option<bool> {
    lua.lines().find(|l| chain_line(l, key)).map(|l| l.contains(STEP_IN))
}

/// tick or untick "Step in" on the split part `key`
pub fn set_step_in(lua: &str, key: &str, on: bool) -> Result<String> {
    let old = step_in_of(lua, key).with_context(|| format!("the Lua has no split part {key}"))?;
    let mut out = String::with_capacity(lua.len() + STEP_IN.len());
    for l in lua.split_inclusive('\n') {
        if old != on && chain_line(l, key) {
            if on {
                out.push_str(&l.replacen("\") end", &format!("\"){STEP_IN} end"), 1));
            } else {
                out.push_str(&l.replacen(STEP_IN, "", 1));
            }
        } else {
            out.push_str(l);
        }
    }
    Ok(out)
}

/// drag part `key` to just before (or `after`) part `onto` in the step's chain of split parts, the others keeping
/// their order (and every part its "Step in")
pub fn move_part(lua: &str, key: &str, onto: &str, after: bool) -> Result<(String, String)> {
    let crlf = lua.contains("\r\n");
    let t = lua.replace("\r\n", "\n");
    let mut lines: Vec<String> = t.split('\n').map(String::from).collect();
    let code = |l: &str| l.split("--").next().unwrap_or("").trim().to_string();
    let hit = lines.iter().position(|l| chain_line(l, key)).with_context(|| format!("{key} isn't a part Split added: the step's own first parts stay where they are"))?;
    let t0 = (0..hit).rev().find(|&i| lines[i].contains(SPLIT_MARK) && code(&lines[i]).starts_with("MS_Part = MS_Part + 1")).context("the split's chain start is missing")?;
    let t1 = (hit..lines.len()).find(|&i| lines[i].contains(SPLIT_MARK) && code(&lines[i]).starts_with("until ")).context("the split's outer loop end is missing")?;
    let mut keys: Vec<String> = (t0..t1).filter(|&i| code(&lines[i]).contains("Attack.PlayAnimation(")).filter_map(|i| key_in(&code(&lines[i]))).collect();
    let from = keys.iter().position(|k| k == key).context("the part is not in its chain")?;
    let moved = keys.remove(from);
    let to = keys.iter().position(|k| k == onto).with_context(|| format!("{onto} isn't a part Split added to the same step: {key} can't move there"))?;
    keys.insert(to + after as usize, moved);
    let h = code(&lines[hit]);
    let prefix = h.split_once("PlayAnimation(\"").and_then(|x| x.1.split_once(key)).map(|x| x.0.to_string()).unwrap_or_default();
    let u = code(&lines[t1]);
    let rest = u.split_once(" or (").map(|x| x.1.trim_end_matches(')').to_string()).unwrap_or_default();
    let ind: String = lines[t0].chars().take_while(|c| c.is_whitespace()).collect();
    let steps_in = stepping(&lines[t0..=t1]);
    let base = entry_step(&lines, t0);
    let in_step = part_steps(&lines[t0..=t1], base);
    lines.drain(t0..=t1);
    for (j, l) in chain_tail(&keys, &prefix, &rest, &ind, &steps_in, &in_step, base).into_iter().enumerate() {
        lines.insert(t0 + j, l);
    }
    let mut out = lines.join("\n");
    if crlf {
        out = out.replace('\n', "\r\n");
    }
    Ok((out, format!("the step now plays {}", keys.join(", "))))
}

/// the anim key a line's quoted `..AnimationId::key` names
fn key_in(l: &str) -> Option<String> {
    let p = l.find("AnimationId::").map(|p| p + 13).or_else(|| l.find("AnimId::").map(|p| p + 8))?;
    Some(l[p..].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect())
}

const INIT: &str = "InitializeActionAttack(";
const COPY_A: &str = "DB step ";
const COPY_B: &str = " is a copy of step ";

/// the combo step a Make Unique copy stands in for (a copy of a copy: the first one's source); `step` itself otherwise
pub fn copied_from(lua: &str, step: i32) -> i32 {
    let mut s = step;
    for _ in 0..64 {
        let head = format!("-- {COPY_A}{s}{COPY_B}");
        let Some(of) = lua.lines().find_map(|l| l.strip_prefix(&head)?.split(' ').next()?.parse::<i32>().ok()).filter(|&of| of < s) else { break };
        s = of;
    }
    s
}

/// the N of a line's `InitializeActionAttack(N)`
fn init_of(l: &str) -> Option<u32> {
    let c = l.split("--").next().unwrap_or("");
    let s = &c[c.find(INIT)? + INIT.len()..];
    s.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok()
}

/// the step the function is in when line `at` is reached: the last InitializeActionAttack before it that Split's
/// chain didn't write
fn entry_step(lines: &[String], at: usize) -> Option<u32> {
    lines[..at].iter().rev().take_while(|l| !l.trim_start().starts_with("function ")).filter(|l| !l.contains(SPLIT_MARK)).find_map(|l| init_of(l))
}

/// the step each chained part of these lines plays in: the chain starts in `base` and a line can change it
fn part_steps(lines: &[String], base: Option<u32>) -> BTreeMap<String, u32> {
    let mut cur = base;
    let mut out = BTreeMap::new();
    for l in lines.iter().filter(|l| l.contains(SPLIT_MARK) && l.contains("Attack.PlayAnimation(")) {
        cur = init_of(l).or(cur);
        if let (Some(k), Some(n)) = (key_in(l.split("--").next().unwrap_or("")), cur) {
            out.insert(k, n);
        }
    }
    out
}

/// give the part `key` (played by `func`) a DB step of its own, a copy of step `from` which it shares now: a split
/// part starts it on its own chain line; a part the function plays itself has the function's InitializeActionAttack
/// renumbered (split parts after it stay on the old step). Returns the Lua, the DB adds, the new step and notes
#[allow(clippy::too_many_arguments)]
pub fn make_unique(lua: &str, attack: &str, db_rel: &str, action_param: &Value, attack_param: &Value, func: &str, key: &str, air: bool, from: u32) -> Result<(String, Vec<Add>, u32, Vec<String>)> {
    let kind = if air { "Air" } else { "Ground" };
    let (list, len) = step_list(action_param, kind).with_context(|| format!("{attack}'s ActionAttackParam has no {kind} step list"))?;
    if from as usize >= len {
        bail!("{attack}'s ActionAttackParam has no step {from}");
    }
    let new = len as u32;
    let (hb_from, hb_to) = (format!("{attack}_{kind}_{}", from + 1), format!("{attack}_{kind}_{}", new + 1));
    if attack_param.get(&hb_to).is_some() {
        bail!("AttackParam already has a row {hb_to} that no step uses: remove it first, or the new step would take its hitboxes");
    }
    let crlf = lua.contains("\r\n");
    let t = lua.replace("\r\n", "\n");
    let mut lines: Vec<String> = t.split('\n').map(String::from).collect();
    let decl = format!("function {func}()");
    let start = lines.iter().position(|l| l.trim_start().starts_with(&decl)).with_context(|| format!("no function {func} in the Lua"))?;
    let end = (start + 1..lines.len()).find(|&i| lines[i].trim_start().starts_with("function ") || lines[i].starts_with("end")).unwrap_or(lines.len());
    let t0 = (start..end).find(|&i| lines[i].contains(SPLIT_MARK) && lines[i].trim_start().starts_with("MS_Part = MS_Part + 1"));
    let chain = match t0 {
        Some(t0) => Some((t0, (t0..end).find(|&i| lines[i].contains(SPLIT_MARK) && lines[i].trim_start().starts_with("until ")).context("the split's outer loop end is missing")?)),
        None => None,
    };
    let base = chain.and_then(|c| entry_step(&lines, c.0));
    let mut in_step = chain.map(|(a, b)| part_steps(&lines[a..=b], base)).unwrap_or_default();
    let chained = lines[start..end].iter().any(|l| chain_line(l, key));
    let mut new_base = base;
    if chained {
        in_step.insert(key.to_string(), new);
    } else {
        let quoted = format!("::{key}\"");
        let play = (start..end).find(|&i| !lines[i].contains(SPLIT_MARK) && lines[i].split("--").next().unwrap_or("").contains(&quoted));
        let at = play
            .and_then(|p| (start..=p).rev().find(|&i| !lines[i].contains(SPLIT_MARK) && init_of(&lines[i]).is_some()))
            .or_else(|| (start..end).find(|&i| !lines[i].contains(SPLIT_MARK) && init_of(&lines[i]).is_some()))
            .with_context(|| format!("{func} has no InitializeActionAttack of its own (it goes on in the step before)"))?;
        let old = init_of(&lines[at]).unwrap_or_default();
        if old != from {
            bail!("{func} starts step {old}, not step {from}: this part's step comes from somewhere else in the Lua");
        }
        lines[at] = lines[at].replacen(&format!("{INIT}{old})"), &format!("{INIT}{new})"), 1);
        if chain.is_some_and(|c| entry_step(&lines, c.0) == Some(new)) {
            new_base = Some(new);
        }
    }
    if let Some((a, b)) = chain {
        let code = |l: &str| l.split("--").next().unwrap_or("").trim().to_string();
        let plays: Vec<String> = (a..b).filter(|&i| code(&lines[i]).contains("Attack.PlayAnimation(")).map(|i| code(&lines[i])).collect();
        let keys: Vec<String> = plays.iter().filter_map(|l| key_in(l)).collect();
        let first = keys.first().context("the split's chain plays nothing")?;
        let prefix = plays[0].split_once("PlayAnimation(\"").and_then(|x| x.1.split_once(first.as_str())).map(|x| x.0.to_string()).unwrap_or_default();
        let rest = code(&lines[b]).split_once(" or (").map(|x| x.1.trim_end_matches(')').to_string()).unwrap_or_default();
        let ind: String = lines[a].chars().take_while(|c| c.is_whitespace()).collect();
        let steps_in = stepping(&lines[a..=b]);
        lines.drain(a..=b);
        for (j, l) in chain_tail(&keys, &prefix, &rest, &ind, &steps_in, &in_step, new_base).into_iter().enumerate() {
            lines.insert(a + j, l);
        }
    }
    // the move list still counts it in the combo step it came from (copied_from)
    let last = if lines.last().is_some_and(|l| l.is_empty()) { lines.len() - 1 } else { lines.len() };
    lines.insert(last, format!("-- {COPY_A}{new}{COPY_B}{from} (Moveset Studio)"));
    let mut out = lines.join("\n");
    if crlf {
        out = out.replace('\n', "\r\n");
    }
    let mut p = list.clone();
    p.push(Seg::Idx(from as usize));
    // the comment names the copy, which also tells two copies of one entry apart in adds.txt
    let was = crate::project::get(action_param, &p).and_then(|e| e.get("[コメント]")).and_then(|c| c.as_str()).unwrap_or("");
    let set = vec![("[コメント]".to_string(), format!("{was} (own step {new} of {key})").trim().to_string())];
    let mut adds = vec![Add::Item { file: format!("{db_rel}/ActionAttackParam.json"), path: p, set }];
    let mut notes = vec![format!("{key} now has step {new} to itself (a copy of step {from}: tracking, turning, inertia...)")];
    if attack_param.get(&hb_from).is_some() {
        adds.push(Add::Row { file: format!("{db_rel}/AttackParam.json"), row: hb_from.clone(), new: hb_to.clone() });
        notes.push(format!("hitboxes: AttackParam {hb_to}, a copy of {hb_from}. Damage rows are still the same ones, so damage edits affect both"));
    }
    Ok((out, adds, new, notes))
}

/// the end of split_after's outer loop: count the anims the inner loop waited on, play the next chained part, loop
/// until all have played (or the loop's own other exit fires)
/// Each line that changes the DB step (from `base`, or the line before) starts it first.
fn chain_tail(keys: &[String], prefix: &str, rest: &str, ind: &str, steps_in: &[String], in_step: &BTreeMap<String, u32>, base: Option<u32>) -> Vec<String> {
    let mut cur = base;
    let m = format!("-- {SPLIT_MARK}");
    let not_rest = if rest.is_empty() { String::new() } else { format!(" and not ({rest})") };
    let mut v = vec![format!("{ind}MS_Part = MS_Part + 1 {m}")];
    for (i, k) in keys.iter().enumerate() {
        let step = if steps_in.contains(k) { STEP_IN } else { "" };
        let want = in_step.get(k).copied().or(base);
        let init = match want.filter(|_| want != cur) {
            Some(n) => format!("Attack.{INIT}{n}); "),
            None => String::new(),
        };
        cur = want;
        v.push(format!("{ind}if MS_Part == {}{not_rest} then {init}Attack.PlayAnimation(\"{prefix}{k}\"){step} end {m}", i + 1));
    }
    let or_rest = if rest.is_empty() { String::new() } else { format!(" or ({rest})") };
    v.push(format!("{ind}until MS_Part > {}{or_rest} {m}", keys.len()));
    v
}

#[cfg(test)]
mod step_in_tests {
    use super::*;

    #[test]
    fn a_part_gets_a_step_of_its_own() {
        let id = "EXAnimationId::";
        let src = format!("function ActionAttackMelee_Ground_1()\n  Attack.InitializeActionAttack(1)\n  TrackingProcess(\"{id}at002\")\n  repeat\n    Sleep(1)\n    NextAttack = Attack.CheckAnimChangeCustomizeCommand(\"Push\")\n  until animation.IsFinished() or NextAttack\nend\n");
        let a = split_after(&src, "ActionAttackMelee_Ground_1", "at002", "at900", id).unwrap().0;
        let b = split_after(&a, "ActionAttackMelee_Ground_1", "at900", "at901", id).unwrap().0;
        let b = set_step_in(&b, "at900", true).unwrap();
        let aap = serde_json::json!({"Melee": {"地上": [{}, {}]}});
        let ap = serde_json::json!({"Melee_Ground_2": {}});
        let unique = |lua: &str, key: &str| make_unique(lua, "Melee", "X/Melee", &aap, &ap, "ActionAttackMelee_Ground_1", key, false, 1).unwrap();

        // a split part: it starts the new step, the part after it goes back
        let (c, adds, n, _) = unique(&b, "at900");
        assert_eq!((n, adds.len()), (2, 2));
        assert!(c.contains("then Attack.InitializeActionAttack(2); Attack.PlayAnimation(\"EXAnimationId::at900\"); TrackingProcess() end"));
        assert!(c.contains("then Attack.InitializeActionAttack(1); Attack.PlayAnimation(\"EXAnimationId::at901\") end"));
        // each part keeps its step through a reorder, and loses the lines once it is gone
        let m = move_part(&c, "at901", "at900", false).unwrap().0;
        assert!(m.contains("then Attack.PlayAnimation(\"EXAnimationId::at901\") end"));
        assert!(m.contains("then Attack.InitializeActionAttack(2); Attack.PlayAnimation(\"EXAnimationId::at900\"); TrackingProcess() end"));
        let u = unsplit(&c, "at900").unwrap().0;
        assert!(!u.contains("InitializeActionAttack(2)") && !u.contains("then Attack.InitializeActionAttack"));

        // the step's own first part: the function starts the new step, the split parts stay on the old one
        let (d, _, _, _) = unique(&b, "at002");
        assert!(d.contains("  Attack.InitializeActionAttack(2)\n"));
        assert!(d.contains("then Attack.InitializeActionAttack(1); Attack.PlayAnimation(\"EXAnimationId::at900\"); TrackingProcess() end"));
        assert!(d.contains("then Attack.PlayAnimation(\"EXAnimationId::at901\") end"));
        // the move list keeps every part in the combo step it was in
        assert_eq!((copied_from(&c, 2), copied_from(&d, 2), copied_from(&b, 1)), (1, 1, 1));
    }

    #[test]
    fn tick_survives_split_and_unsplit() {
        let base = "function A()\n  TrackingProcess(\"EXAnimationId::at001\")\n  repeat\n    Sleep(1)\n  until animation.IsFinished() or NextAttack\nend\n";
        let (one, _) = split_after(base, "A", "at001", "at900", "EXAnimationId::").unwrap();
        assert_eq!(step_in_of(&one, "at900"), Some(false));
        assert_eq!(step_in_of(&one, "at001"), None);
        let on = set_step_in(&one, "at900", true).unwrap();
        assert!(on.contains("Attack.PlayAnimation(\"EXAnimationId::at900\"); TrackingProcess() end -- split"), "{on}");
        assert_eq!(set_step_in(&on, "at900", false).unwrap(), one);
        let (two, _) = split_after(&on, "A", "at900", "at901", "EXAnimationId::").unwrap();
        assert_eq!((step_in_of(&two, "at900"), step_in_of(&two, "at901")), (Some(true), Some(false)));
        let (back, _) = unsplit(&two, "at901").unwrap();
        assert_eq!(back, on);
        assert!(tracking_calls(&on).len() == 1, "a step-in isn't a new tracked anim");
    }

    #[test]
    fn drag_reorders_the_chain() {
        let base = "function A()\r\n  TrackingProcess(\"EXAnimationId::at001\")\r\n  repeat\r\n    Sleep(1)\r\n  until animation.IsFinished() or NextAttack\r\nend\r\n";
        let (a, _) = split_after(base, "A", "at001", "at900", "EXAnimationId::").unwrap();
        let (b, _) = split_after(&a, "A", "at900", "at901", "EXAnimationId::").unwrap();
        let b = set_step_in(&b, "at900", true).unwrap();
        let (c, note) = move_part(&b, "at901", "at900", false).unwrap();
        assert_eq!(note, "the step now plays at901, at900");
        assert_eq!((step_in_of(&c, "at900"), step_in_of(&c, "at901")), (Some(true), Some(false)));
        assert_eq!(move_part(&c, "at901", "at900", true).unwrap().0, b);
        assert!(move_part(&b, "at001", "at900", false).is_err());
        assert!(move_part(&b, "at900", "at001", false).is_err());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cut() {
        let src = "function ActionAttackMelee_Ground_0()\n  if NextAttack then\n    ActionAttackMelee_Ground_1()\n  end\nend\nfunction ActionAttackMelee_Ground_1()\n  Attack.InitializeActionAttack(1)\nend\n";
        let (out, n) = super::cut_last_step(src, "Melee", "Ground").unwrap();
        assert_eq!(n, 1);
        assert_eq!(out, "function ActionAttackMelee_Ground_0()\nend\nfunction ActionAttackMelee_Ground_1()\n  Attack.InitializeActionAttack(1)\nend\n");
    }

    #[test]
    fn last() {
        let src = "function ActionAttackMelee_Ground_0()\n  Attack.InitializeActionAttack(0)\nend\nfunction ActionAttackMelee_Ground_1()\n  -- x\n  Attack.InitializeActionAttack(4)\n  TrackingProcess(\"EPl02BakugoAnimationId::at002\")\nend\nfunction Other()\n  Attack.InitializeActionAttack(9)\nend\n";
        assert_eq!(super::last_step(src, "Melee", "Ground"), Some((1, Some(4))));
        assert_eq!(super::anim_prefix(src).as_deref(), Some("EPl02BakugoAnimationId::"));
        // no TrackingProcess: the play calls still name the enum
        assert_eq!(super::anim_prefix("Attack.PlayAnimation(\"EPl02BakugoAnimationId::at002\")").as_deref(), Some("EPl02BakugoAnimationId::"));
        let lint = super::dx_lint("  Attack.PlayAnimation(\"E::dx000_Melee2\")\n  TrackingProcess(\"E::dx001_Melee3\")\n  Foo(\"E::dx002_X2\") -- ok\n  -- Bar(\"E::dx003_X2\")\n  Baz(\"E::dxy_X\")\n");
        // TrackingProcess takes a dx key (Deluxe Q1, static): only the unknown call is flagged
        assert_eq!(lint.iter().map(|l| l.0).collect::<Vec<_>>(), vec![3]);
        assert!(crate::dx_num("E::dx012_Melee2") == Some(12) && crate::dx_num("dx12_A").is_none() && crate::dx_num("at000_Attack1_0").is_none());
    }
    #[test]
    fn dx_key_in_a_grab_or_victim_call_is_flagged() {
        let lua = "  state.SetGrabData(\"root\", \"EPl02BakugoAnimationId::dx004_PlusUltra22\", \"EGrabbedEndType::DownFaceUp\")\n  state.SetNoAdjustGrabData(\"EBattleAnimId::dx005_X2\", \"EBattleAnimId::dm061_DmgCapturedAir\", \"EGrabbedEndType::Throw\")\n  Attack.AppendGrabDataByCharacter(\"Pl09\", \"E::dx006_Y2\")\n  state.SetGrabData(\"root\", \"EPl02BakugoAnimationId::dm200_DmgPlusUltra2Confirm\", \"EGrabbedEndType::DownFaceUp\")\n  Attack.PlayAnimation(\"E::dx007_Z2\") -- SetGrabData(\"E::dx008_Z2\")\n";
        let v = super::dx_lint(lua);
        assert_eq!(v.iter().map(|l| l.0).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert!(v.iter().all(|l| l.1 == super::VICTIM_WHY));
        assert!(super::victim_key("EPl02BakugoAnimationId::dm200_DmgPlusUltra2Confirm") && super::victim_key("dm309_DmgPlusUltra2Confirm_Pl09"));
        assert!(!super::victim_key("dx004_PlusUltra22") && !super::victim_key("at020_ExAttack1_0") && !super::victim_key("dmg"));
    }

    #[test]
    fn tracking_calls_list_func_hit_lead() {
        let lua = "function A()\n  TrackingProcess(\"E::at001\", \"E::dx003_Melee2\", 1) -- x\nend\nfunction B()\n  -- TrackingProcess(\"E::no\", nil)\n  TrackingProcess(\"E::at009\", nil, 2)\nend\n";
        let v = super::tracking_calls(lua);
        assert_eq!(v, vec![("A".into(), "at001".into(), Some("dx003_Melee2".into())), ("B".into(), "at009".into(), None)]);
        assert!(super::dx_lint(lua).is_empty());
        // a dx key in PlayActionAnimation (any call but the four play calls and TrackingProcess) is flagged
        let pa = super::dx_lint("  Attack.PlayActionAnimation(\"E::dx004_Melee2\")\n  Attack.PlayAnimationWithSpecifyBlendInTime(\"E::dx004_Melee2\", 0.1)\n");
        assert_eq!(pa.len(), 1);
        assert_eq!(pa[0].0, 1);
        assert!(pa[0].1.contains("outside the play calls"));
    }

    #[test]
    fn lead_in_of_step() {
        let lua = "function ActionAttackMelee_Ground_0()\r\n  TrackingProcess(\"EPl02BakugoAnimationId::at001_Attack1_1\", \"EPl02BakugoAnimationId::at000_Attack1_0\", nil, 0.1)\r\nend\r\n";
        assert_eq!(super::lead_in(lua, "ActionAttackMelee_Ground_0", "at001_Attack1_1").as_deref(), Some("at000_Attack1_0"));
        assert_eq!(super::lead_in(lua, "ActionAttackMelee_Ground_0", "at000_Attack1_0"), None);
        let dropped = lua.replace("\"EPl02BakugoAnimationId::at000_Attack1_0\"", "nil");
        assert_eq!(super::lead_in(&dropped, "ActionAttackMelee_Ground_0", "at001_Attack1_1"), None);
    }

    #[test]
    fn remove_any_step() {
        let src = "function Coroutine_ActionAttackMelee_Ground()\n  ActionAttackMelee_Ground_0()\nend\nfunction ActionAttackMelee_Ground_0()\n  Attack.InitializeActionAttack(0)\n  if NextAttack then\n    ActionAttackMelee_Ground_1()\n  end\nend\nfunction ActionAttackMelee_Ground_1()\n  Attack.InitializeActionAttack(1)\n  ActionAttackMelee_Ground_2()\nend\nfunction ActionAttackMelee_Ground_2()\n  Attack.InitializeActionAttack(2)\nend\n";
        let (out, _) = super::remove_step(src, "ActionAttackMelee_Ground_0").unwrap();
        assert!(out.contains("function Coroutine_ActionAttackMelee_Ground()\n  ActionAttackMelee_Ground_1() -- was"), "{out}");
        let (out, _) = super::remove_step(src, "ActionAttackMelee_Ground_1").unwrap();
        assert!(out.contains("  if NextAttack then\n    ActionAttackMelee_Ground_2() -- was"), "{out}");
        let (out, _) = super::remove_step(src, "ActionAttackMelee_Ground_2").unwrap();
        assert!(out.contains("  -- ActionAttackMelee_Ground_2() (step removed"), "{out}");
        assert!(super::remove_step(&out, "ActionAttackMelee_Ground_2").is_err());
        // two in a row: 0 then 1 -> the entry goes on to 2
        let (a, _) = super::remove_step(src, "ActionAttackMelee_Ground_0").unwrap();
        assert!(super::remove_step(&a, "ActionAttackMelee_Ground_0").is_err());
        let (b, _) = super::remove_step(&a, "ActionAttackMelee_Ground_1").unwrap();
        assert!(b.contains("function Coroutine_ActionAttackMelee_Ground()\n  ActionAttackMelee_Ground_2() -- was"), "{b}");
    }

    #[test]
    fn drop_lead_in() {
        let src = "function ActionAttackMelee_Ground_0()\n  WaitingTurn(\"E::at000_Attack1_0\")\n  TrackingProcess(\"E::at001_Attack1_1\", \"E::at000_Attack1_0\", nil, Attack.GetMinimumTrackingTime())\nend\n";
        let (out, _) = super::drop_part(src, "ActionAttackMelee_Ground_0", "at000_Attack1_0").unwrap();
        assert!(out.contains("WaitingTurn(\"E::at001_Attack1_1\")"), "{out}");
        assert!(out.contains("TrackingProcess(\"E::at001_Attack1_1\", nil, nil, Attack.GetMinimumTrackingTime())"), "{out}");
        assert!(super::drop_part(src, "ActionAttackMelee_Ground_0", "at001_Attack1_1").is_err());
    }
    #[test]
    fn split_after_chains_parts() {
        let lua = "function ActionAttackMelee_Ground_0()\n  Attack.InitializeActionAttack(0)\n  TrackingProcess(\"EPl02BakugoAnimationId::at001_Attack1_1\", \"EPl02BakugoAnimationId::at000_Attack1_0\", nil, 0.1)\n  repeat\n    Sleep(1)\n    NextAttack = Attack.CheckAnimChangeCustomizeCommand(\"Push\")\n  until animation.IsFinished() or NextAttack\n  if NextAttack then\n    ActionAttackMelee_Ground_1()\n  end\nend\n";
        let p = "EPl02BakugoAnimationId::";
        let (o, _) = super::split_after(lua, "ActionAttackMelee_Ground_0", "at001_Attack1_1", "at900", p).unwrap();
        assert!(o.contains("  local MS_Part = 0 -- split"));
        assert!(o.contains("if MS_Part == 1 and not (NextAttack) then Attack.PlayAnimation(\"EPl02BakugoAnimationId::at900\") end"));
        assert!(o.contains("until MS_Part > 1 or (NextAttack)"));
        // the order the parser sees: at001, then at900
        assert!(o.find("at001_Attack1_1").unwrap() < o.find("at900").unwrap());
        // the new part split again, then the first part again (new goes between)
        let (o2, _) = super::split_after(&o, "ActionAttackMelee_Ground_0", "at900", "at901", p).unwrap();
        let (o3, _) = super::split_after(&o2, "ActionAttackMelee_Ground_0", "at001_Attack1_1", "at902", p).unwrap();
        assert!(o3.contains("MS_Part == 1 and not (NextAttack) then Attack.PlayAnimation(\"EPl02BakugoAnimationId::at902\")"));
        assert!(o3.contains("MS_Part == 3 and not (NextAttack) then Attack.PlayAnimation(\"EPl02BakugoAnimationId::at901\")"));
        assert!(o3.contains("until MS_Part > 3 or (NextAttack)"));
        assert_eq!(o3.matches("local MS_Part").count(), 1);
        // a section-change loop can't chain
        let sect = lua.replace("until animation.IsFinished() or NextAttack", "until Attack.GetChangeSection()");
        assert!(super::split_after(&sect, "ActionAttackMelee_Ground_0", "at001_Attack1_1", "at900", p).is_err());
        // unsplit: the last split out first gives the text before it; all out gives the original
        assert_eq!(super::unsplit(&o3, "at902").unwrap().0, o2);
        assert_eq!(super::unsplit(&o2, "at901").unwrap().0, o);
        assert_eq!(super::unsplit(&o, "at900").unwrap().0, lua);
        let crlf = lua.replace('\n', "\r\n");
        let (oc, _) = super::split_after(&crlf, "ActionAttackMelee_Ground_0", "at001_Attack1_1", "at900", p).unwrap();
        assert_eq!(super::unsplit(&oc, "at900").unwrap().0, crlf);
        // out of order: the middle one leaves, the others keep their order
        let (o4, _) = super::unsplit(&o3, "at900").unwrap();
        assert!(o4.contains("MS_Part == 1 and not (NextAttack) then Attack.PlayAnimation(\"EPl02BakugoAnimationId::at902\")"), "{o4}");
        assert!(o4.contains("MS_Part == 2 and not (NextAttack) then Attack.PlayAnimation(\"EPl02BakugoAnimationId::at901\")"), "{o4}");
        assert!(o4.contains("until MS_Part > 2 or (NextAttack)"));
        assert!(super::unsplit(lua, "at900").is_err());
    }

}
