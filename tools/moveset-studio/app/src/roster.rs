//! The selectable roster and readable move names, read from the game (mods included, since fmcli sees ~mods).
//! Roster = fighters with a command list (`GUI/Common/DataTable/CommandList/DT_CommandListPlNN`), which is what the
//! character select and the in-game command list use. Names: English locres (`Character_Name` / `Command_Name`).

use crate::import::{self, Fmcli, C};
use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// game-wide cache folder (not per fighter)
const GAME: &str = "_game";

/// English strings: (namespace, key) -> text
pub struct Locres(BTreeMap<(String, String), String>);

impl Locres {
    pub fn get(&self, ns: &str, key: &str) -> Option<&str> {
        self.0.get(&(ns.to_string(), key.to_string())).map(|s| s.as_str())
    }
}

/// UE locres v2/v3 (string array + namespaces). Older versions are not used by AJ.
pub fn parse_locres(b: &[u8]) -> Result<Locres> {
    struct R<'a> {
        b: &'a [u8],
        p: usize,
    }
    impl R<'_> {
        fn take(&mut self, n: usize) -> Result<&[u8]> {
            let s = self.b.get(self.p..self.p + n).context("locres: truncated")?;
            self.p += n;
            Ok(s)
        }
        fn u32(&mut self) -> Result<u32> {
            Ok(u32::from_le_bytes(self.take(4)?.try_into()?))
        }
        fn fs(&mut self) -> Result<String> {
            let n = self.u32()? as i32;
            let s = if n < 0 {
                let u: Vec<u16> = self.take(-n as usize * 2)?.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                String::from_utf16_lossy(&u)
            } else {
                self.take(n as usize)?.iter().map(|&c| c as char).collect()
            };
            Ok(s.trim_end_matches('\0').to_string())
        }
    }
    let mut r = R { b, p: 16 };
    let ver = r.take(1)?[0];
    anyhow::ensure!(ver >= 2, "locres version {ver} not supported");
    let off = u64::from_le_bytes(r.take(8)?.try_into()?) as usize;
    if ver >= 2 {
        r.u32()?;
    }
    let ns_at = r.p;
    r.p = off;
    let n = r.u32()?;
    let mut strs = Vec::with_capacity(n as usize);
    for _ in 0..n {
        strs.push(r.fs()?);
        r.u32()?;
    }
    r.p = ns_at;
    let mut m = BTreeMap::new();
    for _ in 0..r.u32()? {
        r.u32()?;
        let ns = r.fs()?;
        for _ in 0..r.u32()? {
            r.u32()?;
            let k = r.fs()?;
            r.u32()?;
            let i = r.u32()? as usize;
            if let Some(s) = strs.get(i) {
                m.insert((ns.clone(), k), s.clone());
            }
        }
    }
    Ok(Locres(m))
}

pub fn locres(fm: &Fmcli) -> Result<Locres> {
    let d = fm.export(GAME, "raw", &format!("{C}/Localization/Game/en-US/Game.locres"), "locres", false)?;
    let p = import::find_files(&d, ".locres").next().context("Game.locres missing")?;
    parse_locres(&std::fs::read(p)?)
}

/// fmcli writes every copy of a mod-overridden asset to the same file without truncating: take the first value
pub fn read_first_json(p: &Path) -> Result<Value> {
    let s = std::fs::read_to_string(p)?;
    let mut it = serde_json::Deserializer::from_str(&s).into_iter::<Value>();
    Ok(it.next().context("empty json")??)
}

/// "Pl2" / "Pl02" / "Pl002" -> 2
fn plnum(pl: &str) -> Option<u32> {
    pl.strip_prefix("Pl")?.parse().ok()
}

/// the fighter's own folder name for a number (Pl02, Pl160)
fn pl_name(n: u32) -> String {
    format!("Pl{n:02}")
}

/// Deluxe clones.txt next to the game's HeroGame/Paks: id -> name from its comment
fn clone_names(paks: Option<&Path>) -> BTreeMap<u32, String> {
    let mut m = BTreeMap::new();
    let Some(p) = paks.and_then(|p| p.ancestors().find(|a| a.ends_with("HeroGame"))) else { return m };
    if let Ok(s) = std::fs::read_to_string(p.join("DeluxeEdition/clones.txt")) {
        for l in s.lines().filter(|l| !l.trim_start().starts_with('#')) {
            let (body, comment) = l.split_once('#').unwrap_or((l, ""));
            let mut w = body.split_whitespace();
            if let Some(id) = w.next().and_then(|x| x.parse().ok()) {
                let name = comment.split('(').next().unwrap_or("").trim();
                let name = if name.is_empty() { w.nth(1).unwrap_or("").to_string() } else { name.to_string() };
                m.insert(id, name);
            }
        }
    }
    m
}

/// a Deluxe clone's base fighter from clones.txt (`166 24 TechMirio` -> Pl24)
pub fn clone_base(paks: Option<&Path>, pl: &str) -> Option<String> {
    let id: u32 = pl.strip_prefix("Pl")?.parse().ok()?;
    let p = paks?.ancestors().find(|a| a.ends_with("HeroGame"))?;
    let s = std::fs::read_to_string(p.join("DeluxeEdition/clones.txt")).ok()?;
    s.lines().filter(|l| !l.trim_start().starts_with('#')).find_map(|l| {
        let mut w = l.split('#').next()?.split_whitespace();
        (w.next()?.parse::<u32>().ok()? == id).then(|| w.next()?.parse::<u32>().ok().map(pl_name))?
    })
}

/// the Deluxe clone base of `pl` from clones.txt, looked up beside the layer (MS_LAYER) first, then the game's Paks
pub fn clone_base_of(fm: &Fmcli, pl: &str) -> Option<String> {
    clone_base(crate::modpaks::mods_dir(fm).as_deref(), pl).or_else(|| clone_base(paks_dir(&fm.exe).as_deref(), pl))
}

/// when `pl` has no attack DB/Lua of its own and no clones.txt was found beside the layer or the game's Paks: the line
/// saying clone fallback is off (a layer without HeroGame/DeluxeEdition/clones.txt silently loses it otherwise)
pub fn clone_fallback_off(fm: &Fmcli, pl: &str, what: &str) -> Option<String> {
    let dirs: Vec<PathBuf> = [crate::modpaks::mods_dir(fm), paks_dir(&fm.exe)]
        .into_iter()
        .flatten()
        .map(|p| match p.ancestors().find(|a| a.ends_with("HeroGame")) {
            Some(h) => h.join("DeluxeEdition"),
            None => p.join("HeroGame/DeluxeEdition"),
        })
        .collect();
    if dirs.iter().any(|d| d.join("clones.txt").is_file()) {
        return None;
    }
    let mut at: Vec<String> = dirs.iter().map(|d| format!("{}/", d.display())).collect();
    at.dedup();
    let at = if at.is_empty() { "(no layer or game Paks folder)".to_string() } else { at.join(" or ") };
    Some(format!("{pl} has no {what} of its own and no clones.txt was found at {at}: clone fallback is off"))
}

/// Selectable fighters, `(PlNN, name)`, cached in <cache>/_game/roster.tsv. `fallback` names fill the gaps.
pub fn roster(fm: &Fmcli, paks: Option<&Path>, fallback: &BTreeMap<String, String>, force: bool) -> Result<Vec<(String, String)>> {
    let cache = fm.dir(GAME).join("roster.tsv");
    if !force {
        if let Ok(s) = std::fs::read_to_string(&cache) {
            let v: Vec<_> = s.lines().filter_map(|l| l.split_once('\t')).map(|(a, b)| (a.to_string(), b.to_string())).collect();
            if !v.is_empty() {
                return Ok(v);
            }
        }
    }
    let lr = locres(fm)?;
    let clones = clone_names(paks);
    let mut nums: Vec<u32> = fm
        .ls(&format!("{C}/GUI/Common/DataTable/CommandList/DT_CommandListPl*.uasset"))?
        .iter()
        .filter_map(|p| p.rsplit('/').next()?.strip_prefix("DT_CommandList")?.strip_suffix(".uasset").map(String::from))
        .filter_map(|s| plnum(&s))
        .collect();
    nums.sort();
    nums.dedup();
    let v: Vec<(String, String)> = nums
        .into_iter()
        .map(|n| {
            let pl = pl_name(n);
            let name = lr
                .get("Character_Name", &format!("Pl{n:03}_jp"))
                .map(String::from)
                .or_else(|| clones.get(&n).cloned())
                .or_else(|| fallback.get(&pl).cloned())
                .unwrap_or_default();
            (pl, name)
        })
        // no name anywhere = a placeholder slot (Pl15: blank HUD name), not selectable
        .filter(|(_, n)| !n.is_empty())
        .collect();
    std::fs::create_dir_all(cache.parent().unwrap())?;
    std::fs::write(&cache, v.iter().map(|(a, b)| format!("{a}\t{b}\n")).collect::<String>())?;
    Ok(v)
}

/// a command-list row: the move's in-game name and its input
#[derive(Clone, Debug, Default)]
pub struct CmdMove {
    pub name: String,
    pub input: String,
}

/// command-list rows (TargetCombo, Counter, Unguardable, Unique1..4, Ultra, Rush, Change) with English text,
/// cached in <cache>/<pl>/movenames.tsv
pub fn move_names(fm: &Fmcli, pl: &str) -> Result<BTreeMap<String, CmdMove>> {
    let cache = fm.dir(pl).join("movenames.tsv");
    let mut m = BTreeMap::new();
    if let Ok(s) = std::fs::read_to_string(&cache) {
        for l in s.lines() {
            let mut w = l.split('\t');
            if let (Some(r), Some(n), Some(i)) = (w.next(), w.next(), w.next()) {
                m.insert(r.to_string(), CmdMove { name: n.into(), input: i.into() });
            }
        }
        return Ok(m);
    }
    let n = plnum(pl).context("not a Pl id")?;
    let list = format!("{C}/GUI/Common/DataTable/CommandList/DT_CommandList{}.uasset", pl_name(n));
    // a Deluxe clone ships no command list of its own: the game shows its base's, so use those names
    if let Some(b) = clone_base_of(fm, pl).filter(|b| b != pl) {
        if fm.ls(&list).map(|v| v.is_empty()).unwrap_or(true) {
            let m = move_names(fm, &b)?;
            std::fs::create_dir_all(fm.dir(pl))?;
            std::fs::write(&cache, m.iter().map(|(r, c)| format!("{r}\t{}\t{}\n", c.name, c.input)).collect::<String>())?;
            return Ok(m);
        }
    }
    let d: PathBuf = fm.export(pl, "json", &list, "cmdlist", false)?;
    if let Some(p) = import::find_files(&d, ".json").next() {
        let lr = locres(fm)?;
        let v = read_first_json(&p)?;
        let rows = v.as_array().and_then(|a| a.first()).map(|o| &o["Rows"]).cloned().unwrap_or(Value::Null);
        if let Some(rows) = rows.as_object() {
            for (row, r) in rows {
                let key = r["MoveName"].as_str().unwrap_or("");
                let name = lr.get("Command_Name", key).unwrap_or(key).to_string();
                let input = r["CommandText"]
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(|c| c["Text"].as_str())
                    .map(|k| input_text(lr.get("Command_List", k).unwrap_or("")))
                    .unwrap_or_default();
                m.insert(row.clone(), CmdMove { name, input });
            }
        }
    }
    std::fs::write(&cache, m.iter().map(|(r, c)| format!("{r}\t{}\t{}\n", c.name, c.input)).collect::<String>())?;
    Ok(m)
}

/// "{MoveUp,}+{Unique1,} (Holdable)" -> "Up + Quirk 1 (Holdable)"
pub fn input_text(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let Some(j) = rest[i..].find('}') else { break };
        let tok = rest[i + 1..i + j].trim_end_matches(',');
        out.push_str(match tok {
            "Melee" => "Attack",
            "Unique1" => "Quirk 1",
            "Unique2" => "Quirk 2",
            "Guard" => "Guard",
            "MoveUp" => "Up",
            "MoveDown" => "Down",
            "Jump" => "Jump",
            "PlusUltra" => "Plus Ultra",
            t => t,
        });
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    let s = out.replace('+', " + ").replace("  ", " ");
    s.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// DB attack folder -> (plain label, command-list row, sort order)
pub fn folder_label(folder: &str) -> (String, Option<&'static str>, u32) {
    let (l, row, o): (&str, Option<&'static str>, u32) = match folder {
        "Melee" => ("Jab combo", Some("TargetCombo"), 0),
        "ExMelee" => ("Up attack", None, 1),
        "LongPressMelee" => ("Held attack", None, 2),
        "Unique1" => ("Quirk 1", Some("Unique1"), 10),
        "UniqueCharge1" => ("Quirk 1 (charged)", None, 11),
        "Unique2" => ("Quirk 2", Some("Unique2"), 12),
        "UniqueCharge2" => ("Quirk 2 (charged)", None, 13),
        "ExUnique1" => ("Quirk 3", Some("Unique3"), 14),
        "ExUnique2" => ("Quirk 4", Some("Unique4"), 15),
        "GuardCancel" => ("Counter attack", Some("Counter"), 20),
        "Unguardable" => ("Unblockable", Some("Unguardable"), 21),
        "PlusUltra1" => ("Plus Ultra", Some("Ultra"), 30),
        "PlusUltra2" => ("Plus Ultra 2", None, 31),
        "SuperPlusUltra" => ("Super Plus Ultra", None, 32),
        "ExSuperPlusUltra" => ("Super Plus Ultra (alt)", None, 33),
        "BlowDownPlusUltra1" => ("Plus Ultra from knockdown", None, 34),
        "Awaking" => ("Rising (awakening)", Some("Rush"), 40),
        "ExtremeAction" => ("Extreme action", None, 41),
        "DamageEscape" => ("Escape from hitstun", None, 50),
        "TagCombo" => ("Tag combo", None, 51),
        "TagComboConfirm" => ("Tag combo finisher", None, 52),
        "SidekickAttack" => ("Sidekick assist", None, 60),
        "RescueSidekickAttack" => ("Sidekick rescue", None, 61),
        "SidekickPlusUltra1" => ("Sidekick Plus Ultra", None, 62),
        "SidekickSuperPlusUltra" => ("Sidekick Super Plus Ultra", None, 63),
        "ParkourAttack" => ("Parkour attack", None, 70),
        "CharaCommon" => ("Common (shared actions)", None, 90),
        _ => ("", None, 80),
    };
    if l.is_empty() {
        let mut s = String::new();
        for (i, c) in folder.chars().enumerate() {
            if i > 0 && (c.is_ascii_uppercase() || (c.is_ascii_digit() && !s.ends_with(|p: char| p.is_ascii_digit()))) {
                s.push(' ');
            }
            s.push(c);
        }
        return (s, None, o);
    }
    (l.to_string(), row, o)
}

/// AJ's Paks folder: MS_PAKS, else fmcli's games.json ("aj" -> "dir"), next to the fmcli binary
pub fn paks_dir(fmcli: &Path) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("MS_PAKS") {
        return Some(p.into());
    }
    aj_config(fmcli)?["dir"].as_str().map(PathBuf::from)
}

/// fmcli's games.json entry for AJ (next to the fmcli binary, or found on PATH)
pub fn aj_config(fmcli: &Path) -> Option<Value> {
    let exe = std::fs::canonicalize(fmcli).ok().or_else(|| {
        std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(fmcli)).find(|p| p.is_file())
    })?;
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(exe.with_file_name("games.json")).ok()?).ok()?;
    Some(v["aj"].take())
}

/// one row of the move list: a hit of a move (Jab 2, Air hit 1...) and the anims that make it up
#[derive(Clone, Debug)]
pub struct Group {
    pub label: String,
    /// (anim index in Attack::anims, part label)
    pub parts: Vec<(usize, String)>,
    pub air: bool,
}

/// "Quirk 3 · Armor Piercing Shot" (+ input) for an attack folder
pub fn attack_title(folder: &str, moves: &BTreeMap<String, CmdMove>) -> (String, String) {
    let (label, row, _) = folder_label(folder);
    match row.and_then(|r| moves.get(r)) {
        Some(c) if !c.name.is_empty() && !c.name.eq_ignore_ascii_case(&label) => (format!("{label} · {}", c.name), c.input.clone()),
        Some(c) => (label, c.input.clone()),
        None => (label, String::new()),
    }
}

fn is_air(key: &str) -> bool {
    key.contains("Air")
}

/// Lua function -> plain words: Loop_Ground -> Loop, Derivative3_1 -> Follow-up 3.1
fn func_words(f: &str) -> String {
    let f = f.trim_start_matches("Coroutine_");
    let f = f.trim_end_matches("_GroundAir").trim_end_matches("_Ground").trim_end_matches("_Air");
    if let Some(n) = f.strip_prefix("Derivative") {
        return format!("Follow-up {}", n.replace('_', "."));
    }
    if f.starts_with("ActionAttack") {
        return "Start".into();
    }
    let mut s = String::new();
    for (i, c) in f.chars().enumerate() {
        if i > 0 && c.is_ascii_uppercase() {
            s.push(' ');
        }
        s.push(if i > 0 { c.to_ascii_lowercase() } else { c });
    }
    s.replace('_', " ")
}

/// Groups an attack's anims into hits: the same step on the same ground/air side is one hit (its anims are
/// lead-ins, variants and follow-through of one another); anims with no step are grouped by Lua function.
pub fn groups(folder: &str, anims: &[crate::data::MoveAnim]) -> Vec<Group> {
    let mut order: Vec<usize> = (0..anims.len()).collect();
    order.sort_by(|&a, &b| anims[a].key.cmp(&anims[b].key));
    let mut keys: Vec<(bool, Option<i32>, String)> = Vec::new();
    let mut members: Vec<Vec<usize>> = Vec::new();
    for i in order {
        let a = &anims[i];
        let k = (is_air(&a.key), a.step, if a.step.is_some() { String::new() } else { func_words(&a.func) });
        match keys.iter().position(|x| *x == k) {
            Some(j) => members[j].push(i),
            None => {
                keys.push(k);
                members.push(vec![i]);
            }
        }
    }
    let mut idx: Vec<usize> = (0..keys.len()).collect();
    idx.sort_by(|&a, &b| {
        let (ka, kb) = (&keys[a], &keys[b]);
        // lead-in ("Start") first, then the hits by step, then the rest
        let rank = |k: &(bool, Option<i32>, String)| if k.1.is_some() { 1 } else if k.2 == "Start" { 0 } else { 2 };
        (ka.0, rank(ka), ka.1, &ka.2).cmp(&(kb.0, rank(kb), kb.1, &kb.2))
    });
    let jab = folder == "Melee";
    let mut out = Vec::new();
    for air in [false, true] {
        let stepped: Vec<usize> = idx.iter().copied().filter(|&j| keys[j].0 == air && keys[j].1.is_some()).collect();
        let n = stepped.len();
        for j in idx.iter().copied().filter(|&j| keys[j].0 == air) {
            let label = match stepped.iter().position(|&x| x == j) {
                Some(h) => match (jab, air, n) {
                    (true, false, _) => format!("Jab {}", h + 1),
                    (true, true, _) => format!("Air jab {}", h + 1),
                    (false, false, 1) => "Ground".into(),
                    (false, true, 1) => "Air".into(),
                    (false, false, _) => format!("Hit {}", h + 1),
                    (false, true, _) => format!("Air hit {}", h + 1),
                },
                None => format!("{}{}", if air { "Air · " } else { "" }, keys[j].2),
            };
            let m = &members[j];
            let parts = m
                .iter()
                .enumerate()
                .map(|(pi, &ai)| {
                    let k = &anims[ai].key;
                    let p = if k.ends_with("_Awaking") {
                        "awakened".to_string()
                    } else if k.ends_with("_Charge") {
                        "charge".to_string()
                    } else {
                        ((b'a' + pi as u8) as char).to_string()
                    };
                    (ai, p)
                })
                .collect();
            out.push(Group { label, parts, air });
        }
    }
    out
}

/// readable title of one anim: "Jab combo · Target Combo — Jab 2 (b)"
pub fn anim_title(folder: &str, moves: &BTreeMap<String, CmdMove>, anims: &[crate::data::MoveAnim], anim: usize) -> String {
    let (t, _) = attack_title(folder, moves);
    for g in groups(folder, anims) {
        if let Some((_, p)) = g.parts.iter().find(|(a, _)| *a == anim) {
            let part = if g.parts.len() > 1 { format!(" ({p})") } else { String::new() };
            return format!("{t} — {}{part}", g.label);
        }
    }
    t
}

/// one cancel a window allows: the move it goes into (DB attack folder, or Dash/Jump/...) and when
#[derive(Clone, Debug, PartialEq)]
pub struct CancelTo {
    pub into: String,
    pub when: &'static str,
}

/// `ANS_AttackCancelFlag` properties -> what it cancels into
pub fn cancel_targets(props: &Value) -> Vec<CancelTo> {
    let mut v = Vec::new();
    for c in props.get("CancelParam").and_then(|x| x.as_array()).into_iter().flatten() {
        let s = |k: &str| c[k].as_str().unwrap_or("").rsplit("::").next().unwrap_or("").to_string();
        let (cmd, custom) = (s("Command"), s("UseCustomAttackCommand"));
        let into = if !custom.is_empty() && custom != "None" { custom } else { cmd };
        if into.is_empty() || into == "None" {
            continue;
        }
        let when = match s("CancelPattern").as_str() {
            "HitCancel" => "on hit",
            "NotBlockedCancel" => "on hit, not blocked",
            "GuardCancel" | "BlockedCancel" => "on block",
            "DefaultCancel" => "any time",
            _ => "",
        };
        v.push(CancelTo { into, when });
    }
    v
}

/// "Quirk 2 · Concussion Grenade", "Dash"
pub fn into_label(into: &str, moves: &BTreeMap<String, CmdMove>) -> String {
    match into {
        "Dash" | "Jump" | "Guard" | "Step" => into.to_string(),
        _ => attack_title(into, moves).0,
    }
}

/// short form for the move list: "Quirk 2", "Dash"
pub fn into_short(into: &str) -> String {
    match into {
        "Dash" | "Jump" | "Guard" | "Step" => into.to_string(),
        _ => folder_label(into).0,
    }
}

/// every montage of the fighter (one fmcli run) -> montage name -> its cancels
pub fn montage_cancels(fm: &Fmcli, pl: &str, force: bool) -> Result<BTreeMap<String, Vec<CancelTo>>> {
    let d = fm.export(pl, "json", &format!("{C}/Character/Player/{pl}/Animation/AM_*"), "am_all", force)?;
    let mut m = BTreeMap::new();
    for p in import::find_files(&d, ".json") {
        let Ok(v) = read_first_json(&p) else { continue };
        let name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        m.insert(name, cancels_in(&v));
    }
    Ok(m)
}

/// one montage's fmcli JSON -> what its cancel notifies lead to
pub fn cancels_in(v: &Value) -> Vec<CancelTo> {
    let mut all: Vec<CancelTo> = Vec::new();
    for o in v.as_array().into_iter().flatten() {
        if o["Type"].as_str().map(|t| t.contains("Cancel")).unwrap_or(false) {
            for c in cancel_targets(&o["Properties"]) {
                if !all.contains(&c) {
                    all.push(c);
                }
            }
        }
    }
    all
}

/// why an anim the Lua names has no montage in the fighter's anim table
pub fn missing_anim(key: &str) -> &'static str {
    if key.starts_with("dm") {
        // e.g. dm309_DmgPlusUltra2Confirm_Pl09, given to AppendGrabDataByCharacter: the grabbed fighter plays it
        "the opponent's reaction (played by the fighter this move grabs)"
    } else {
        "not in this fighter's anim table (the game resolves it natively; no preview)"
    }
}
