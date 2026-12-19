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
    let Some(p) = paks.and_then(crate::import::hero_game) else { return m };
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
    let p = crate::import::hero_game(paks?)?;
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
        .map(|p| match crate::import::hero_game(&p) {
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
                return Ok(with_listless(fm, v, paks, fallback));
            }
        }
    }
    let lr = locres(fm)?;
    // clones.txt beside the read Paks folder (the Paks field / MS_LAYER) first, then beside the game's
    let mut clones = clone_names(paks);
    for (k, v) in clone_names(crate::modpaks::mods_dir(fm).as_deref()) {
        clones.insert(k, v);
    }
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
    // fighters an installed mod adds with no command list of its own (Deluxe clones in development,
    // e.g. PlNNN), named from clones.txt when it lists them
    let mut v = v;
    for (pl, name) in fallback {
        // project::fighters labels them "<mods> (mod)", or "<3 mods> (mod) +N" past three
        if name.contains("(mod)") && !v.iter().any(|(p, _)| p == pl) {
            let n = plnum(pl).and_then(|n| clones.get(&n)).map(|c| format!("{c} (mod)")).unwrap_or_else(|| name.clone());
            v.push((pl.clone(), n));
        }
    }
    v.sort_by_key(|(p, _)| plnum(p).unwrap_or(u32::MAX));
    std::fs::create_dir_all(cache.parent().unwrap())?;
    std::fs::write(&cache, v.iter().map(|(a, b)| format!("{a}\t{b}\n")).collect::<String>())?;
    Ok(with_listless(fm, v, paks, fallback))
}

/// `v` plus the fighters with no command list of their own (Deluxe clones, mods.tsv fighters): from clones.txt
/// beside the layer (MS_LAYER) and the game's Paks, and `fallback` (project::fighters), by number
fn with_listless(fm: &Fmcli, mut v: Vec<(String, String)>, paks: Option<&Path>, fallback: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let mut clones = clone_names(paks);
    for (n, name) in clone_names(crate::modpaks::mods_dir(fm).as_deref()) {
        clones.insert(n, name);
    }
    let extra: Vec<(String, String)> = clones
        .into_iter()
        .map(|(n, name)| (pl_name(n), name))
        .chain(fallback.iter().map(|(a, b)| (a.clone(), b.clone())))
        .collect();
    for (pl, name) in extra {
        if !name.is_empty() && !v.iter().any(|(p, _)| *p == pl) {
            v.push((pl, name));
        }
    }
    v.sort_by_key(|(p, _)| plnum(p).unwrap_or(u32::MAX));
    v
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
        "ExMelee" => ("Counter attack", Some("Counter"), 1),
        "LongPressMelee" => ("Held attack", None, 2),
        "Unique1" => ("Quirk 1", Some("Unique1"), 10),
        "UniqueCharge1" => ("Quirk 1 (charged)", None, 11),
        "Unique2" => ("Quirk 2", Some("Unique2"), 12),
        "UniqueCharge2" => ("Quirk 2 (charged)", None, 13),
        "ExUnique1" => ("Quirk 3", Some("Unique3"), 14),
        "ExUnique2" => ("Quirk 4", Some("Unique4"), 15),
        "GuardCancel" => ("Guard cancel", None, 20),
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

/// AJ's own Paks folder: MS_PAKS, else the game folder's (MS_GAME, Settings > Setup), else the HeroGame above the
/// Paks field / MS_LAYER. Studio no longer reads fmcli's games.json: it hands fmcli the folder, key and version.
pub fn paks_dir(_fmcli: &Path) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("MS_PAKS") {
        return Some(p.into());
    }
    let hero = |g: &Path| -> Option<PathBuf> {
        if g.ends_with("Paks") && g.is_dir() {
            return Some(g.to_path_buf());
        }
        let h = if g.ends_with("HeroGame") { g.to_path_buf() } else if g.join("HeroGame").is_dir() { g.join("HeroGame") } else { crate::import::hero_game(g)? };
        Some(h.join("Content").join("Paks"))
    };
    let game = crate::settings::var("MS_GAME").map(PathBuf::from).filter(|p| !p.as_os_str().is_empty());
    let layer = crate::settings::var("MS_LAYER").map(PathBuf::from).filter(|p| !p.as_os_str().is_empty());
    game.as_deref().and_then(hero).or_else(|| layer.as_deref().and_then(crate::import::hero_game).map(|h| h.join("Content").join("Paks")))
}

/// the engine version fmcli reads AJ with
pub const AJ_VERSION: &str = "GAME_UE5_4";

/// AJ's read settings for fmcli, from Studio's own settings (no games.json): dir, aes, version
pub fn aj_config(fmcli: &Path) -> Option<Value> {
    let mut v = serde_json::json!({ "version": AJ_VERSION });
    if let Some(d) = paks_dir(fmcli) {
        v["dir"] = d.to_string_lossy().into_owned().into();
    }
    if let Some(k) = crate::settings::aes() {
        v["aes"] = k.into();
    }
    Some(v)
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

/// the anim plays on the air side: its Lua function says so (`..._Air_N` / `..._Ground_N`), else its key's name.
/// The function wins: a split's new part borrows a free key whose name may say the other side
pub fn is_air(key: &str, func: &str) -> bool {
    let segs: Vec<&str> = func.split('_').collect();
    if segs.contains(&"Air") {
        return true;
    }
    if segs.contains(&"Ground") {
        return false;
    }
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
    // a step's own parts by name, then the split parts as the Lua plays them (anims are in the Lua's order)
    let named = |i: usize| if anims[i].chain { "" } else { anims[i].key.as_str() };
    order.sort_by(|&a, &b| (anims[a].chain, named(a), a).cmp(&(anims[b].chain, named(b), b)));
    let mut keys: Vec<(bool, Option<i32>, String)> = Vec::new();
    let mut members: Vec<Vec<usize>> = Vec::new();
    for i in order {
        let a = &anims[i];
        let k = (is_air(&a.key, &a.func), a.combo, if a.combo.is_some() { String::new() } else { func_words(&a.func) });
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
                    // a variant label only when its plain key plays in the same group (Split may borrow a
                    // "_Charge" row for an ordinary part)
                    let variant = |suf: &str| k.strip_suffix(suf).is_some_and(|b| m.iter().any(|&o| anims[o].key == b));
                    let p = if variant("_Awaking") {
                        "awakened".to_string()
                    } else if variant("_Charge") {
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

/// the three cancel conditions, as the exe's ECancelPattern has them (calib/HIT_RULES.md "Cancels"): the montage
/// window and the Lua Set{Default,Hit,NotBlocked}AttackCancel calls write the same three masks
pub const ALWAYS: &str = "always";
/// HitCancel: once the attack made contact, hit or blocked
pub const ON_CONTACT: &str = "on hit or block";
/// NotBlockedCancel: contact that no guard took (a guard break counts as guarded)
pub const ON_CLEAN_HIT: &str = "on hit, not blocked";

/// (ECancelPattern value, its `when` words), in the enum's order
pub const PATTERNS: [(&str, &str); 3] = [("DefaultCancel", ALWAYS), ("HitCancel", ON_CONTACT), ("NotBlockedCancel", ON_CLEAN_HIT)];

pub fn pattern_when(p: &str) -> &'static str {
    PATTERNS.iter().find(|x| x.0 == p.rsplit("::").next().unwrap_or(p)).map(|x| x.1).unwrap_or("")
}

pub fn when_pattern(w: &str) -> &'static str {
    PATTERNS.iter().find(|x| x.1 == w).map(|x| x.0).unwrap_or("HitCancel")
}

/// the CF bit an ECommandId (or a Lua CF_ name, as cancel_move maps it) opens (exe 0x14574d010); 0: the game maps it
/// to no bit, so a cancel naming it opens nothing (GuardCancel, JustGuard, DashCancel, FastFall, Hover, Recover ...)
pub fn cf_bit(cmd: &str) -> u32 {
    let c = cmd.rsplit("::").next().unwrap_or(cmd);
    let c = c.strip_prefix("CF_").unwrap_or(c);
    match c {
        "Jump" => 0x1,
        "Dash" => 0x2,
        "Guard" => 0x4,
        "Dodge" => 0x8,
        "Melee" => 0x10,
        "ExMelee" => 0x20,
        "Unguardable" => 0x40,
        "Unique1" => 0x80,
        "Unique2" => 0x100,
        "ExUnique1" => 0x200,
        "ExUnique2" => 0x400,
        "UniqueCharge1" => 0x800,
        "UniqueCharge2" => 0x1000,
        "PlusUltra1" => 0x2000,
        "PlusUltra2" => 0x4000,
        "SuperPlusUltra" => 0x8000,
        "ExtremeAction" => 0x10000,
        "Awaking" => 0x20000,
        "DamageEscape" => 0x40000,
        "LongPressMelee" => 0x80000,
        "DashMelee" => 0x100000,
        "CoopPlusUltra1" | "CoopPlusUltra2" => 0x200000,
        "TagCombo" => 0x800000,
        e if e.strip_prefix("EnemyAction").is_some_and(|n| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")) => 0x400000,
        _ => 0,
    }
}

/// the checklist's fixed rows, before the fighter's attacks
pub const MOVEMENT: [&str; 4] = ["Dash", "Jump", "Guard", "Dodge"];

/// one cancel a window allows: the move it goes into (DB attack folder, or Dash/Jump/...) and when
#[derive(Clone, Debug, PartialEq)]
pub struct CancelTo {
    pub into: String,
    pub when: &'static str,
    /// the window's ECancelAwakingPattern when it isn't Always ("Awaking", "FullAwaking", "BothAwaking"): the
    /// window opens only in that awakening state
    pub awaking: String,
}

impl CancelTo {
    /// the game maps its command to no CF bit: it opens nothing
    pub fn noop(&self) -> bool {
        cf_bit(&self.into) == 0
    }
}

/// a window's ECancelAwakingPattern, "" for Always (the default)
pub fn awaking_of(props: &Value) -> String {
    let a = props.get("AwakingPattern").and_then(|x| x.as_str()).unwrap_or("").rsplit("::").next().unwrap_or("").to_string();
    if a == "Always" { String::new() } else { a }
}

/// `ANS_AttackCancelFlag` properties -> what it cancels into
pub fn cancel_targets(props: &Value) -> Vec<CancelTo> {
    let awaking = awaking_of(props);
    let mut v = Vec::new();
    for c in props.get("CancelParam").and_then(|x| x.as_array()).into_iter().flatten() {
        let s = |k: &str| c[k].as_str().unwrap_or("").rsplit("::").next().unwrap_or("").to_string();
        let (cmd, custom) = (s("Command"), s("UseCustomAttackCommand"));
        let into = if !custom.is_empty() && custom != "None" { custom } else { cmd };
        if into.is_empty() || into == "None" {
            continue;
        }
        v.push(CancelTo { into, when: pattern_when(&s("CancelPattern")), awaking: awaking.clone() });
    }
    v
}

/// one CancelParam entry as Studio writes it: (UseCustomAttackCommand, Command, CancelPattern), short enum names
pub type Entry = (String, String, String);

/// a window's CancelParam entries, short enum names
pub fn cancel_entries(props: &Value) -> Vec<Entry> {
    props
        .get("CancelParam")
        .and_then(|x| x.as_array())
        .into_iter()
        .flatten()
        .map(|c| {
            let s = |k: &str| c[k].as_str().unwrap_or("").rsplit("::").next().unwrap_or("").to_string();
            let custom = s("UseCustomAttackCommand");
            (if custom.is_empty() { "None".into() } else { custom }, s("Command"), s("CancelPattern"))
        })
        .collect()
}

/// the notify params that turn the donor's CancelParam list (`donor` props) into `want`: per entry only the fields
/// that differ from what's there (an appended entry starts as a copy of the one before it), then the donor's extra
/// entries dropped from the end (`CancelParam[N]=` project::DROP)
pub fn cancel_params(donor: &Value, want: &[Entry]) -> Vec<(String, String)> {
    let have = cancel_entries(donor);
    let mut out = Vec::new();
    for (i, w) in want.iter().enumerate() {
        let base = have.get(i).or_else(|| if i > 0 { want.get(i - 1) } else { have.last() });
        let same = |f: usize| base.is_some_and(|b| [&b.0, &b.1, &b.2][f] == [&w.0, &w.1, &w.2][f]);
        for (f, k) in ["UseCustomAttackCommand", "Command", "CancelPattern"].iter().enumerate() {
            if !same(f) {
                out.push((format!("CancelParam[{i}].{k}"), [&w.0, &w.1, &w.2][f].clone()));
            }
        }
    }
    for k in (want.len()..have.len()).rev() {
        out.push((format!("CancelParam[{k}]"), crate::project::DROP.to_string()));
    }
    out
}

/// what an entry goes into: its custom attack command when set, else its command
pub fn entry_into(e: &Entry) -> &str {
    if !e.0.is_empty() && e.0 != "None" { &e.0 } else { &e.1 }
}

/// one row of the "Cancels into" checklist
#[derive(Clone, Debug, PartialEq)]
pub struct CancelRow {
    pub into: String,
    /// the windows (by the caller's index) that open it, with when and the window's awakening limit
    pub by: Vec<(usize, &'static str, String)>,
    /// the game maps the command to no CF bit: a window naming it opens nothing
    pub noop: bool,
}

/// the checklist for one move part: Dash / Jump / Guard / Dodge, the fighter's attacks (DB folders, move-list
/// order) that have a CF bit, then any other command the part's windows name (no-ops flagged)
pub fn cancel_rows(attack_folders: &[String], windows: &[(usize, &Value)]) -> Vec<CancelRow> {
    let mut atk: Vec<&String> = attack_folders.iter().filter(|a| cf_bit(a) != 0).collect();
    atk.sort_by_key(|a| folder_label(a).2);
    let mut rows: Vec<CancelRow> = MOVEMENT.iter().map(|m| m.to_string()).chain(atk.into_iter().cloned()).map(|into| CancelRow { into, by: Vec::new(), noop: false }).collect();
    for (i, props) in windows {
        for c in cancel_targets(props) {
            let r = match rows.iter().position(|r| r.into == c.into) {
                Some(r) => r,
                None => {
                    rows.push(CancelRow { noop: c.noop(), into: c.into.clone(), by: Vec::new() });
                    rows.len() - 1
                }
            };
            rows[r].by.push((*i, c.when, c.awaking.clone()));
        }
    }
    rows
}

/// the default window for a part's first cancel: its recovery, from the end of its last hit window to its
/// AN_AnimEnd (else the part's end); the whole part up to there when it has no hit window. (start, length), s
pub fn default_cancel_window(hits: &[(f32, f32)], anim_end: Option<f32>, len: f32) -> (f32, f32) {
    let end = anim_end.filter(|e| *e > 0.0).unwrap_or(len).min(len);
    let start = hits.iter().map(|(t, d)| t + d).fold(0.0f32, f32::max);
    if start + 1.0 / 60.0 > end {
        (start.min(len), (len - start).max(1.0 / 60.0))
    } else {
        (start, end - start)
    }
}

/// readable form of a window's entries for the Changes list: "Dash (on hit or block), Unique1 (always)"
pub fn cancels_text(props: &Value) -> String {
    let aw = awaking_of(props);
    let v: Vec<String> = cancel_targets(props)
        .iter()
        .map(|c| format!("{} ({}{})", c.into, c.when, if c.noop() { ", opens nothing" } else { "" }))
        .collect();
    format!("{}{}", v.join(", "), if aw.is_empty() { String::new() } else { format!(" [only {aw}]") })
}

/// "Quirk 2 · Concussion Grenade", "Dash"
pub fn into_label(into: &str, moves: &BTreeMap<String, CmdMove>) -> String {
    match into {
        "Dash" | "Jump" | "Guard" | "Step" | "Dodge" => into.to_string(),
        _ => attack_title(into, moves).0,
    }
}

/// short form for the move list: "Quirk 2", "Dash"
pub fn into_short(into: &str) -> String {
    match into {
        "Dash" | "Jump" | "Guard" | "Step" | "Dodge" => into.to_string(),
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

/// montages (by name) with a hit window (ANS_AttackMelee), for opening a multi-part step on the part that hits
pub fn montage_hits(fm: &Fmcli, pl: &str, force: bool) -> Result<std::collections::BTreeSet<String>> {
    let d = fm.export(pl, "json", &format!("{C}/Character/Player/{pl}/Animation/AM_*"), "am_all", force)?;
    let mut m = std::collections::BTreeSet::new();
    for p in import::find_files(&d, ".json") {
        let Ok(v) = read_first_json(&p) else { continue };
        if hits_in(&v) {
            m.insert(p.file_stem().unwrap_or_default().to_string_lossy().into_owned());
        }
    }
    Ok(m)
}

/// one montage's fmcli JSON has a hit window
pub fn hits_in(v: &Value) -> bool {
    v.as_array().into_iter().flatten().any(|o| o["Type"].as_str().is_some_and(|t| t.starts_with("ANS_AttackMelee")))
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

#[cfg(test)]
mod cancel_tests {
    use super::*;
    use serde_json::json;

    fn win(entries: &[(&str, &str)]) -> Value {
        json!({ "CancelParam": entries.iter().map(|(c, p)| json!({ "UseCustomAttackCommand": "EUseAttackId::None", "Command": format!("ECommandId::{c}"), "CancelPattern": format!("ECancelPattern::{p}") })).collect::<Vec<_>>() })
    }

    #[test]
    fn patterns_and_bits_follow_the_exe() {
        assert_eq!(pattern_when("ECancelPattern::HitCancel"), ON_CONTACT);
        assert_eq!(pattern_when("NotBlockedCancel"), ON_CLEAN_HIT);
        assert_eq!(pattern_when("DefaultCancel"), ALWAYS);
        // no block-only pattern exists
        assert_eq!(pattern_when("GuardCancel"), "");
        assert_eq!(when_pattern(ON_CLEAN_HIT), "NotBlockedCancel");
        assert_eq!(cf_bit("ECommandId::Dash"), 2);
        assert_eq!(cf_bit("CF_Unique1"), 0x80);
        assert_eq!(cf_bit("EnemyAction9"), 0x400000);
        for noop in ["GuardCancel", "JustGuard", "DashCancel", "FastFall", "Recover", "EnemyAction10", "None"] {
            assert_eq!(cf_bit(noop), 0, "{noop}");
        }
        let mut w = win(&[("GuardCancel", "HitCancel"), ("Dash", "DefaultCancel")]);
        w["AwakingPattern"] = json!("ECancelAwakingPattern::BothAwaking");
        let t = cancel_targets(&w);
        assert!(t[0].noop() && !t[1].noop());
        assert_eq!(t[1].awaking, "BothAwaking");
        assert_eq!(cancels_text(&w), "GuardCancel (on hit or block, opens nothing), Dash (always) [only BothAwaking]");
    }

    #[test]
    fn checklist_rows_for_a_part() {
        let folders: Vec<String> = ["Unique2", "Melee", "GuardCancel", "ExMelee", "Unique1"].iter().map(|s| s.to_string()).collect();
        let (a, b) = (win(&[("Dash", "HitCancel"), ("Unique1", "NotBlockedCancel")]), win(&[("GuardCancel", "HitCancel")]));
        let rows = cancel_rows(&folders, &[(3, &a), (7, &b)]);
        let names: Vec<&str> = rows.iter().map(|r| r.into.as_str()).collect();
        // movement, then attacks by move-list order (GuardCancel the folder has no bit), then the window's extras
        assert_eq!(names, ["Dash", "Jump", "Guard", "Dodge", "Melee", "ExMelee", "Unique1", "Unique2", "GuardCancel"]);
        assert_eq!(rows[0].by, vec![(3, ON_CONTACT, String::new())]);
        assert_eq!(rows[6].by, vec![(3, ON_CLEAN_HIT, String::new())]);
        assert!(rows[8].noop && rows[8].by == vec![(7, ON_CONTACT, String::new())]);
        assert!(rows[1].by.is_empty());
    }

    #[test]
    fn params_tick_untick_and_condition() {
        let donor = win(&[("Unique1", "HitCancel"), ("Unique2", "HitCancel")]);
        let e = |c: &str, p: &str| ("None".to_string(), c.to_string(), p.to_string());
        // tick Dash on hit: one appended entry, only the fields that differ from the copy it starts as
        let want = vec![e("Unique1", "HitCancel"), e("Unique2", "HitCancel"), e("Dash", "HitCancel")];
        assert_eq!(cancel_params(&donor, &want), vec![("CancelParam[2].Command".to_string(), "Dash".to_string())]);
        // untick Unique1: entries shift down, the last one drops
        let want = vec![e("Unique2", "HitCancel")];
        assert_eq!(cancel_params(&donor, &want), vec![("CancelParam[0].Command".into(), "Unique2".into()), ("CancelParam[1]".into(), crate::project::DROP.into())]);
        // condition
        let want = vec![e("Unique1", "NotBlockedCancel"), e("Unique2", "HitCancel")];
        assert_eq!(cancel_params(&donor, &want), vec![("CancelParam[0].CancelPattern".to_string(), "NotBlockedCancel".to_string())]);
        // the params applied to the donor give the wanted list back (the drop op round trip)
        for want in [
            vec![e("Unique2", "HitCancel")],
            vec![e("Dash", "DefaultCancel"), e("Unique1", "HitCancel"), e("Jump", "NotBlockedCancel"), e("Melee", "HitCancel")],
            vec![e("Unique1", "HitCancel")],
        ] {
            let nn = crate::project::NewNotify {
                montage: String::new(),
                donor: String::new(),
                donor_idx: 0,
                name: "ANS_AttackCancelFlag".into(),
                t: 0.0,
                dur: 0.1,
                props: donor.clone(),
                params: cancel_params(&donor, &want),
            };
            assert_eq!(cancel_entries(&nn.shown_props()), want);
            let back = crate::project::parse_notifies(&crate::project::notifies_text(std::slice::from_ref(&nn)));
            assert_eq!(back[0], nn);
        }
    }

    #[test]
    fn default_window_is_the_recovery() {
        let (t, d) = default_cancel_window(&[(0.1, 0.05), (0.2, 0.1)], Some(0.6), 0.8);
        assert!((t - 0.3).abs() < 1e-6 && (d - 0.3).abs() < 1e-6);
        assert_eq!(default_cancel_window(&[], None, 0.5), (0.0, 0.5));
        // a hit window past the end marker: from there to the part's end
        let (t, d) = default_cancel_window(&[(0.7, 0.1)], Some(0.6), 1.0);
        assert!((t - 0.8).abs() < 1e-6 && (d - 0.2).abs() < 1e-6);
    }
}

#[cfg(test)]
mod split_part_tests {
    use super::*;

    /// a split's new part borrows a free key whose name says air (or a special); it plays in a ground function,
    /// so it is a part of that ground hit, not an air hit of its own
    #[test]
    fn borrowed_key_files_by_lua_function() {
        let a = |func: &str, key: &str, step| crate::data::MoveAnim { func: func.into(), key: key.into(), step: Some(step), combo: Some(step), chain: false };
        let anims = vec![
            a("ActionAttackMelee_Ground_0", "at001_Attack1_1", 0),
            a("ActionAttackMelee_Ground_1", "at002_Attack1_2", 1),
            a("ActionAttackMelee_Ground_2", "at003_Attack1_3", 2),
            a("ActionAttackMelee_Ground_2", "sa034_AttackUnique4Air_2", 2),
            a("ActionAttackMelee_Air_0", "at011_Attack1Air_1", 0),
        ];
        let g = groups("Melee", &anims);
        let jab3 = g.iter().find(|g| g.label == "Jab 3").expect("jab 3");
        assert_eq!(jab3.parts.len(), 2);
        assert!(!jab3.air);
        assert_eq!(g.iter().filter(|g| g.air).count(), 1);
        // no function side: the key decides
        assert!(is_air("sa034_AttackUnique4Air_2", "Coroutine_Helper"));
        assert!(!is_air("sa034_AttackUnique4Air_2", "ActionAttackMelee_Ground_2"));
    }

    #[test]
    fn borrowed_charge_key_gets_a_letter() {
        let a = |key: &str| crate::data::MoveAnim { func: "ActionAttackMelee_Ground_0".into(), key: key.into(), step: Some(0), combo: Some(0), chain: false };
        let labels = |anims: &[crate::data::MoveAnim]| groups("Melee", anims)[0].parts.iter().map(|p| p.1.clone()).collect::<Vec<_>>();
        // a split part on a borrowed "_Charge" row is an ordinary part
        assert_eq!(labels(&[a("at001_Attack1_1"), a("sa042_AttackUnique3_2_Charge")]), ["a", "b"]);
        // a real variant: its plain key plays in the same group
        assert_eq!(labels(&[a("sa042_AttackUnique3_2"), a("sa042_AttackUnique3_2_Charge")]), ["a", "charge"]);
    }
}
