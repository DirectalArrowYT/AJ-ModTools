//! A project: the user's changes over vanilla, stored as a dbedit edit file (tools/dbedit) so it stays
//! readable and every change is checked against the vanilla value on export.
//! Export = dbedit apply (per fighter, against the fmcli cache) -> pakbuild build -> pakbuild list.
//!
//! <project>/project.json   {"name": ...}
//! <project>/edits.txt      dbedit format
//! <project>/adds.txt       new files, rows, list entries and keys (applied before edits.txt; see `Add`)
//! <project>/stage/<pl>/    the fighter's DB with adds.txt applied, what edits are made against
//! <project>/build/         files dbedit wrote (game layout), what goes in the pak
//! <project>/out/           zzz_<Name>loose_P.pak + .sig, per-fighter edit files and dbedit change lists

use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, PartialEq)]
pub enum Seg {
    Key(String),
    Idx(usize),
}

#[derive(Clone, Debug)]
pub struct Edit {
    /// relative to DB/, e.g. Character/Player/Pl02/Attack/Melee/AttackParam.json
    pub file: String,
    pub path: Vec<Seg>,
    pub old: String,
    pub new: String,
}

pub fn path_text(p: &[Seg]) -> String {
    let mut s = String::new();
    for (i, seg) in p.iter().enumerate() {
        match seg {
            Seg::Key(k) => {
                if i > 0 {
                    s.push('.');
                }
                if k.contains(['.', '[', '{', '"']) || k.trim() != k {
                    s.push('"');
                    s.push_str(k);
                    s.push('"');
                } else {
                    s.push_str(k);
                }
            }
            Seg::Idx(n) => s.push_str(&format!("[{n}]")),
        }
    }
    s
}

pub fn parse_path(t: &str) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = t.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '.' if !quoted => {
                if !cur.is_empty() {
                    out.push(Seg::Key(std::mem::take(&mut cur)));
                }
            }
            '[' if !quoted => {
                if !cur.is_empty() {
                    out.push(Seg::Key(std::mem::take(&mut cur)));
                }
                let n: String = chars.by_ref().take_while(|c| *c != ']').collect();
                out.push(Seg::Idx(n.trim().parse().unwrap_or(0)));
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(Seg::Key(cur));
    }
    out
}

fn word(v: &str) -> String {
    if v.is_empty() || v.contains(char::is_whitespace) || v.contains('"') || v == "->" {
        format!("\"{}\"", v.replace('"', "\\\""))
    } else {
        v.to_string()
    }
}

fn unword(v: &str) -> String {
    let v = v.trim();
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        v[1..v.len() - 1].replace("\\\"", "\"")
    } else {
        v.to_string()
    }
}

/// text of a JSON scalar as dbedit compares it
pub fn scalar_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Null => Some("null".into()),
        _ => None,
    }
}

pub fn get<'a>(v: &'a Value, path: &[Seg]) -> Option<&'a Value> {
    let mut v = v;
    for s in path {
        v = match s {
            Seg::Key(k) => v.get(k)?,
            Seg::Idx(i) => v.get(*i)?,
        };
    }
    Some(v)
}

fn get_mut<'a>(v: &'a mut Value, path: &[Seg]) -> Option<&'a mut Value> {
    let mut v = v;
    for s in path {
        v = match s {
            Seg::Key(k) => v.get_mut(k)?,
            Seg::Idx(i) => v.get_mut(*i)?,
        };
    }
    Some(v)
}

#[derive(Clone)]
pub struct Project {
    pub dir: PathBuf,
    pub name: String,
    pub edits: Vec<Edit>,
    pub timing: Vec<Timing>,
    /// notifies added to montages (notifies.txt), copied from an existing one
    pub notifies: Vec<NewNotify>,
    /// effect edits (effects.txt, see fxedit.rs)
    pub fx: Vec<crate::fxedit::FxEdit>,
    /// moves that play a copy of a system (effects.txt)
    pub fx_copies: Vec<crate::fxedit::FxCopy>,
    /// new files, rows, list entries and keys (adds.txt), applied before `edits`
    pub adds: Vec<Add>,
    /// edit the vanilla game rather than what the installed mods make of it (project.json `"base": "vanilla"`)
    pub vanilla: bool,
}

/// a notify retimed or removed. Times are as the asset stores them: montage seconds for montage notifies,
/// clip seconds for clip notifies (those go into a copy of the clip that only this montage plays)
#[derive(Clone, Debug, PartialEq)]
pub struct Timing {
    /// /Game/... montage package path
    pub montage: String,
    /// "" for a montage notify, else the /Game/... clip package path
    pub clip: String,
    /// index in the asset's Notifies array
    pub idx: usize,
    pub name: String,
    pub old: (f32, f32),
    pub new: (f32, f32),
    pub removed: bool,
}

impl Timing {
    pub fn is(&self, montage: &str, clip: &str, idx: usize) -> bool {
        self.montage == montage && self.clip == clip && self.idx == idx
    }
}

/// timing.txt: `@ <montage>` then `[clip <clip>] <idx> <NotifyName> <t> <dur> -> (<t> <dur> | removed)`
pub fn timing_text(v: &[Timing]) -> String {
    let mut v: Vec<&Timing> = v.iter().collect();
    v.sort_by(|a, b| a.montage.cmp(&b.montage).then(a.clip.cmp(&b.clip)).then(a.idx.cmp(&b.idx)));
    let mut out = String::new();
    let mut cur = "";
    for t in v {
        if t.montage != cur {
            out.push_str(&format!("@ {}\n", t.montage));
            cur = &t.montage;
        }
        if !t.clip.is_empty() {
            out.push_str(&format!("clip {} ", t.clip));
        }
        let new = if t.removed { "removed".to_string() } else { format!("{} {}", t.new.0, t.new.1) };
        out.push_str(&format!("{} {} {} {} -> {new}\n", t.idx, t.name, t.old.0, t.old.1));
    }
    out
}

pub fn parse_timing(s: &str) -> Vec<Timing> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for l in s.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if let Some(m) = l.strip_prefix("@ ") {
            cur = m.trim().to_string();
            continue;
        }
        let mut w: Vec<&str> = l.split_whitespace().collect();
        let mut clip = String::new();
        if w.len() > 2 && w[0] == "clip" {
            clip = w[1].to_string();
            w.drain(..2);
        }
        let removed = w.len() == 6 && w[5] == "removed";
        if !(removed || w.len() == 7) || w[4] != "->" {
            continue;
        }
        let n = |i: usize| w[i].parse::<f32>().unwrap_or(0.0);
        if let Ok(idx) = w[0].parse() {
            let old = (n(2), n(3));
            let new = if removed { old } else { (n(5), n(6)) };
            out.push(Timing { montage: cur.clone(), clip, idx, name: w[1].into(), old, new, removed });
        }
    }
    out
}

/// a notify added to a montage: a copy of notify `donor_idx` of the anim asset `donor` (a montage or a clip, any
/// fighter's), at montage time `t` for `dur` seconds, with `params` set on its properties. `props` is the donor's
/// properties as the app reads them (fmcli json), kept for display.
#[derive(Clone, Debug, PartialEq)]
pub struct NewNotify {
    pub montage: String,
    pub donor: String,
    pub donor_idx: usize,
    pub name: String,
    pub t: f32,
    pub dur: f32,
    pub props: Value,
    /// (property path as path_text writes it, e.g. `CancelParam[0].Command`, value)
    pub params: Vec<(String, String)>,
}

impl NewNotify {
    /// the donor's properties with `params` applied (fmcli json form: enums as `Type::Value`, objects as ObjectPath)
    pub fn shown_props(&self) -> Value {
        let mut v = self.props.clone();
        for (k, val) in &self.params {
            let path = parse_path(k);
            // a new list entry (index one past the end) takes its type from the last one
            let mut like = path.clone();
            for (i, s) in path.iter().enumerate() {
                if let Seg::Idx(n) = s {
                    let len = get(&v, &path[..i]).and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
                    if *n == len && len > 0 {
                        like[i] = Seg::Idx(len - 1);
                    }
                }
            }
            let old = get(&v, &path).or_else(|| get(&v, &like)).cloned();
            let new = match &old {
                Some(Value::Object(o)) if o.contains_key("ObjectPath") => {
                    let name = val.rsplit('/').next().unwrap_or(val);
                    let class = o.get("ObjectName").and_then(|x| x.as_str()).and_then(|x| x.split('\'').next()).unwrap_or("Object");
                    serde_json::json!({ "ObjectName": format!("{class}'{name}'"), "ObjectPath": format!("{val}.0") })
                }
                Some(Value::Number(_)) => val.parse::<f64>().map(|x| serde_json::json!(x)).unwrap_or(Value::String(val.clone())),
                Some(Value::Bool(_)) => Value::Bool(matches!(val.to_lowercase().as_str(), "true" | "1")),
                Some(Value::String(s)) if s.contains("::") && !val.contains("::") => {
                    Value::String(format!("{}::{val}", s.split("::").next().unwrap_or("")))
                }
                _ => Value::String(val.clone()),
            };
            set_path(&mut v, &path, new);
        }
        v
    }
}

/// set `path` in `v`, appending a copy of the last entry when an index is one past a list's end
fn set_path(v: &mut Value, path: &[Seg], new: Value) {
    let Some((first, rest)) = path.split_first() else {
        *v = new;
        return;
    };
    let child = match first {
        Seg::Key(k) => {
            if !v.is_object() {
                *v = Value::Object(Default::default());
            }
            v.as_object_mut().unwrap().entry(k.clone()).or_insert(Value::Null)
        }
        Seg::Idx(i) => {
            let Some(a) = v.as_array_mut() else { return };
            if *i == a.len() {
                let last = a.last().cloned().unwrap_or(Value::Null);
                a.push(last);
            }
            let Some(c) = a.get_mut(*i) else { return };
            c
        }
    };
    set_path(child, rest, new);
}

/// notifies.txt: `<montage>\t<donor>\t<donor idx>\t<name>\t<t>\t<dur>\t<donor props json>[\t<path>=<value>]...`
pub fn notifies_text(v: &[NewNotify]) -> String {
    let mut out = String::new();
    for n in v {
        out.push_str(&format!("{}\t{}\t{}\t{}\t{}\t{}\t{}", n.montage, n.donor, n.donor_idx, n.name, n.t, n.dur, serde_json::to_string(&n.props).unwrap_or("null".into())));
        for (k, val) in &n.params {
            out.push_str(&format!("\t{k}={val}"));
        }
        out.push('\n');
    }
    out
}

pub fn parse_notifies(s: &str) -> Vec<NewNotify> {
    let mut out = Vec::new();
    for l in s.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')) {
        let w: Vec<&str> = l.split('\t').collect();
        if w.len() < 7 {
            continue;
        }
        let (Ok(donor_idx), Ok(t), Ok(dur)) = (w[2].parse(), w[4].parse(), w[5].parse()) else { continue };
        out.push(NewNotify {
            montage: w[0].into(),
            donor: w[1].into(),
            donor_idx,
            name: w[3].into(),
            t,
            dur,
            props: serde_json::from_str(w[6]).unwrap_or(Value::Null),
            params: w[7..].iter().filter_map(|p| p.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        });
    }
    out
}

impl Project {
    pub fn open_or_new(dir: &Path) -> Result<Project> {
        let pj = std::fs::read_to_string(dir.join("project.json")).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok());
        let vanilla = pj.as_ref().is_some_and(|v| v["base"] == "vanilla");
        let name = pj
            .and_then(|v| v["name"].as_str().map(String::from))
            .unwrap_or_else(|| dir.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| "MyMoveset".into()));
        let mut p = Project { dir: dir.to_path_buf(), name, edits: Vec::new(), timing: Vec::new(), notifies: Vec::new(), adds: Vec::new(), vanilla, fx: Vec::new(), fx_copies: Vec::new() };
        if let Ok(t) = std::fs::read_to_string(dir.join("edits.txt")) {
            p.edits = parse_edits(&t);
        }
        if let Ok(t) = std::fs::read_to_string(dir.join("timing.txt")) {
            p.timing = parse_timing(&t);
        }
        if let Ok(t) = std::fs::read_to_string(dir.join("notifies.txt")) {
            p.notifies = parse_notifies(&t);
        }
        if let Ok(t) = std::fs::read_to_string(dir.join("effects.txt")) {
            p.fx = crate::fxedit::parse_all(&t);
            p.fx_copies = crate::fxedit::parse_copies(&t);
        }
        if let Ok(t) = std::fs::read_to_string(dir.join("adds.txt")) {
            p.adds = parse_adds(&t);
        }
        Ok(p)
    }

    pub fn save(&self) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        std::fs::write(self.dir.join("project.json"), serde_json::to_string_pretty(&serde_json::json!({ "name": self.name, "base": if self.vanilla { "vanilla" } else { "mods" } }))?)?;
        std::fs::write(self.dir.join("edits.txt"), edits_text(&self.edits, None))?;
        std::fs::write(self.dir.join("timing.txt"), timing_text(&self.timing))?;
        if !self.notifies.is_empty() || self.dir.join("notifies.txt").exists() {
            std::fs::write(self.dir.join("notifies.txt"), notifies_text(&self.notifies))?;
        }
        if !self.fx.is_empty() || !self.fx_copies.is_empty() || self.dir.join("effects.txt").exists() {
            std::fs::write(self.dir.join("effects.txt"), crate::fxedit::text(&self.fx, &self.fx_copies))?;
        }
        if !self.adds.is_empty() || self.dir.join("adds.txt").exists() {
            std::fs::write(self.dir.join("adds.txt"), adds_text(&self.adds))?;
        }
        Ok(())
    }

    /// record a notify's new timing or removal; dropped again when it is back at vanilla
    pub fn set_timing(&mut self, e: Timing) {
        let i = self.timing.iter().position(|t| t.is(&e.montage, &e.clip, e.idx));
        let vanilla = !e.removed && (e.new.0 - e.old.0).abs() < 1e-6 && (e.new.1 - e.old.1).abs() < 1e-6;
        match (i, vanilla) {
            (Some(i), true) => {
                self.timing.remove(i);
            }
            (Some(i), false) => self.timing[i] = e,
            (None, false) => self.timing.push(e),
            (None, true) => {}
        }
    }

    pub fn change_count(&self) -> usize {
        self.edits.len() + self.timing.len() + self.notifies.len() + self.adds.len() + self.fx.len() + self.fx_copies.len() + self.lua_files(None).len() + self.montage_ops().len()
    }

    /// montages.txt (new montages from a clip, anim table rows), see zen::MontageOp
    pub fn montage_ops(&self) -> Vec<crate::zen::MontageOp> {
        std::fs::read_to_string(self.dir.join("montages.txt")).map(|t| crate::zen::parse_montage_ops(&t)).unwrap_or_default()
    }

    pub fn put_montage_op(&self, op: crate::zen::MontageOp) -> Result<()> {
        let mut ops = self.montage_ops();
        crate::zen::put_montage_op(&mut ops, op);
        self.write_montage_ops(&ops)
    }

    fn write_montage_ops(&self, ops: &[crate::zen::MontageOp]) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let f = self.dir.join("montages.txt");
        if ops.is_empty() {
            let _ = std::fs::remove_file(f);
            return Ok(());
        }
        std::fs::write(f, crate::zen::montage_ops_text(ops))?;
        Ok(())
    }

    /// the montage's trim (seconds of the untrimmed montage), see zen::MontageOp::Trim
    pub fn trim_of(&self, montage: &str) -> Option<(f32, f32)> {
        self.montage_ops().into_iter().find_map(|o| match o {
            crate::zen::MontageOp::Trim { montage: m, from, to } if m == montage => Some((from as f32, to as f32)),
            _ => None,
        })
    }

    /// trim the montage to untrimmed seconds from..to, or play it whole again (None)
    pub fn set_trim(&self, montage: &str, trim: Option<(f32, f32)>) -> Result<()> {
        let mut ops = self.montage_ops();
        ops.retain(|o| !matches!(o, crate::zen::MontageOp::Trim { montage: m, .. } if m == montage));
        if let Some((from, to)) = trim {
            // rounded so montages.txt reads well; 0.1 ms is far below a frame
            let r = |x: f32| (x as f64 * 1e4).round() / 1e4;
            ops.push(crate::zen::MontageOp::Trim { montage: montage.into(), from: r(from), to: r(to) });
        }
        self.write_montage_ops(&ops)
    }

    /// the project's Lua: `<project>/lua/HeroGame/Content/Script/...`, read before the game's and the mods' copies
    /// by the move list and the sim, and packed into the loose pak on export
    pub fn lua_dir(&self) -> PathBuf {
        self.dir.join("lua")
    }

    /// the project's Lua files (all, or one fighter's: those under Script/Character/Player/<pl>/)
    pub fn lua_files(&self, pl: Option<&str>) -> Vec<PathBuf> {
        if self.dir.as_os_str().is_empty() {
            return Vec::new();
        }
        let mine = pl.map(|pl| format!("/Script/Character/Player/{pl}/"));
        crate::import::find_files(&self.lua_dir(), ".lua").filter(|f| mine.as_ref().is_none_or(|m| f.to_string_lossy().replace('\\', "/").contains(m.as_str()))).collect()
    }

    /// record `a` and check it applies on the fighter's DB (`db`: the cached tree, before adds); undone on error
    pub fn try_add(&mut self, a: Add, db: &Path) -> Result<()> {
        let pl = fighter_of(a.target()).context("only fighter DB files (Character/Player/PlNN/...) for now")?.to_string();
        if self.adds.contains(&a) {
            bail!("already in adds.txt: {}", a.describe());
        }
        self.adds.push(a.clone());
        if let Err(e) = staged_db(Some(self), &pl, db) {
            self.adds.pop();
            let _ = staged_db(Some(self), &pl, db);
            return Err(e);
        }
        if let Add::Drop { file, path } = &a {
            // edits on what is gone go with it; edits on later entries of the same list move up one
            self.edits.retain(|e| !(&e.file == file && e.path.starts_with(path)));
            self.shift_entries(file, path, false);
        }
        Ok(())
    }

    /// after list entry `path` of `file` is dropped (`back` false) or restored (true), renumber the edits
    /// on the entries after it
    fn shift_entries(&mut self, file: &str, path: &[Seg], back: bool) {
        let Some(Seg::Idx(n)) = path.last() else { return };
        let k = path.len() - 1;
        for e in self.edits.iter_mut().filter(|e| e.file == file && e.path.len() > k && e.path[..k] == path[..k]) {
            if let Seg::Idx(i) = &mut e.path[k] {
                if back && *i >= *n {
                    *i += 1;
                } else if !back && *i > *n {
                    *i -= 1;
                }
            }
        }
    }

    /// A new projectile `new` for move `attack`: a copy of projectile file `src` (in the fighter's Projectile/),
    /// plus a copy of the move's `弾` entry that fires `src`, pointed at `new`. Returns the new entry's path.
    pub fn clone_projectile(&mut self, db: &Path, pl: &str, attack: &str, src: &str, new: &str) -> Result<String> {
        if new.is_empty() || !new.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            bail!("projectile name: letters, digits and _ only");
        }
        let prj = |n: &str| format!("Character/Player/{pl}/Projectile/{n}.json");
        let aap = format!("Character/Player/{pl}/Attack/{attack}/ActionAttackParam.json");
        self.try_add(Add::File { src: prj(src), new: prj(new) }, db)?;
        let st = staged_db(Some(self), pl, db)?;
        let v = crate::data::read_db(&db_dir(&st).join(&aap));
        let Some(entry) = find_shot(&v, src, &mut Vec::new()) else {
            self.adds.pop();
            let _ = staged_db(Some(self), pl, db);
            bail!("{aap}: no 弾 entry fires {src}");
        };
        let list = &entry[..entry.len() - 1];
        let n = get(&v, list).and_then(|l| l.as_array()).map(|l| l.len()).unwrap_or(0);
        if let Err(e) = self.try_add(Add::Item { file: aap.clone(), path: entry.clone(), set: vec![("弾名".into(), new.into())] }, db) {
            self.adds.pop();
            let _ = staged_db(Some(self), pl, db);
            return Err(e);
        }
        let mut np = list.to_vec();
        np.push(Seg::Idx(n));
        Ok(path_text(&np))
    }

    /// drop add `i` and the edits made on what only it created (a new file's edits, a new row's)
    pub fn remove_add(&mut self, i: usize) -> Option<Add> {
        if i >= self.adds.len() {
            return None;
        }
        let a = self.adds.remove(i);
        match &a {
            Add::File { new, .. } => self.edits.retain(|e| &e.file != new),
            Add::Row { file, new, .. } => self.edits.retain(|e| !(&e.file == file && e.path.first() == Some(&Seg::Key(new.clone())))),
            Add::Key { file, path, .. } => self.edits.retain(|e| !(&e.file == file && e.path.starts_with(path))),
            Add::Item { .. } => {}
            Add::Drop { file, path } => {
                let (file, path) = (file.clone(), path.clone());
                self.shift_entries(&file, &path, true);
            }
        }
        Some(a)
    }

    /// record value `new` at file/path whose vanilla value is `vanilla`
    pub fn set(&mut self, file: &str, path: &[Seg], vanilla: &str, new: &str) {
        let i = self.edits.iter().position(|e| e.file == file && e.path == path);
        match (i, new == vanilla) {
            (Some(i), true) => {
                self.edits.remove(i);
            }
            (Some(i), false) => self.edits[i].new = new.to_string(),
            (None, false) => self.edits.push(Edit { file: file.into(), path: path.to_vec(), old: vanilla.into(), new: new.into() }),
            (None, true) => {}
        }
    }

    pub fn edit_for(&self, file: &str, path: &[Seg]) -> Option<&Edit> {
        self.edits.iter().find(|e| e.file == file && e.path == path)
    }

    /// vanilla json -> json with this project's edits on `file`
    pub fn apply(&self, file: &str, vanilla: &Value) -> Value {
        let mut v = vanilla.clone();
        for e in self.edits.iter().filter(|e| e.file == file) {
            if let Some(slot) = get_mut(&mut v, &e.path) {
                *slot = match slot {
                    Value::String(_) => Value::String(e.new.clone()),
                    _ => serde_json::from_str(&e.new).unwrap_or(Value::String(e.new.clone())),
                };
            }
        }
        v
    }
}

/// A structural change dbedit can't make (it only changes values that exist). Stored in adds.txt, one per line,
/// tab-separated, and applied in order to a copy of the fighter's DB (`staged_db`) before edits.txt:
///
/// ```text
/// file  <DB file>  <new DB file>      a new file, a copy of the first (export adds it to DB/dblist.txt)
/// row   <DB file>  <row>  <new row>   a copy of a top-level row under a new name
/// item  <DB file>  <path to a list entry, ending in [N]>  [<key>=<value>...]
///                                     a copy of that entry at the end of its list, with those keys of it set
/// key   <DB file>  <path>  <value>    a key the file lacks (objects on the way are created)
/// drop  <DB file>  [<path>]           remove a row, list entry or key; with no path, the whole file (export
///                                     drops its DB/dblist.txt line so the game stops loading it)
/// ```
/// Edits on what an add creates are normal edits: their old value is the copied one.
#[derive(Clone, Debug, PartialEq)]
pub enum Add {
    File { src: String, new: String },
    Row { file: String, row: String, new: String },
    Item { file: String, path: Vec<Seg>, set: Vec<(String, String)> },
    Key { file: String, path: Vec<Seg>, value: String },
    Drop { file: String, path: Vec<Seg> },
}

impl Add {
    /// the DB file this add writes
    pub fn target(&self) -> &str {
        match self {
            Add::File { new, .. } => new,
            Add::Row { file, .. } | Add::Item { file, .. } | Add::Key { file, .. } | Add::Drop { file, .. } => file,
        }
    }

    pub fn text(&self) -> String {
        match self {
            Add::File { src, new } => format!("file\t{src}\t{new}"),
            Add::Row { file, row, new } => format!("row\t{file}\t{row}\t{new}"),
            Add::Item { file, path, set } => {
                let mut t = format!("item\t{file}\t{}", path_text(path));
                for (k, v) in set {
                    t.push_str(&format!("\t{k}={v}"));
                }
                t
            }
            Add::Key { file, path, value } => format!("key\t{file}\t{}\t{value}", path_text(path)),
            Add::Drop { file, path } if path.is_empty() => format!("drop\t{file}"),
            Add::Drop { file, path } => format!("drop\t{file}\t{}", path_text(path)),
        }
    }

    /// in plain words, for the Changes list
    pub fn describe(&self) -> String {
        let short = |f: &str| f.rsplit('/').next().unwrap_or(f).to_string();
        match self {
            Add::File { src, new } => format!("new file {} (copy of {})", short(new), short(src)),
            Add::Row { file, row, new } => format!("{}: new row {new} (copy of {row})", short(file)),
            Add::Item { file, path, set } => format!(
                "{}: new entry at the end of {} (copy of [{}]){}",
                short(file),
                path_text(&path[..path.len().saturating_sub(1)]),
                match path.last() { Some(Seg::Idx(n)) => *n, _ => 0 },
                set.iter().map(|(k, v)| format!(", {k} = {v}")).collect::<String>()
            ),
            Add::Key { file, path, value } => format!("{}: new key {} = {value}", short(file), path_text(path)),
            Add::Drop { file, path } if path.is_empty() => format!("removed file {}", short(file)),
            Add::Drop { file, path } => format!("{}: removed {}", short(file), path_text(path)),
        }
    }
}

pub fn adds_text(adds: &[Add]) -> String {
    let mut s = String::from("# Moveset Studio adds (tab-separated; see Add in src/project.rs): applied before edits.txt\n");
    for a in adds {
        s.push_str(&a.text());
        s.push('\n');
    }
    s
}

pub fn parse_adds(t: &str) -> Vec<Add> {
    let mut out = Vec::new();
    for l in t.lines() {
        if l.trim_start().starts_with('#') || l.trim().is_empty() {
            continue;
        }
        let w: Vec<&str> = l.split('\t').collect();
        let a = match (w[0].trim(), w.len()) {
            ("file", 3) => Add::File { src: w[1].into(), new: w[2].into() },
            ("row", 4) => Add::Row { file: w[1].into(), row: w[2].into(), new: w[3].into() },
            ("item", n) if n >= 3 => Add::Item {
                file: w[1].into(),
                path: parse_path(w[2]),
                set: w[3..].iter().filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            },
            ("key", 4) => Add::Key { file: w[1].into(), path: parse_path(w[2]), value: w[3].into() },
            ("drop", 2) => Add::Drop { file: w[1].into(), path: Vec::new() },
            ("drop", 3) => Add::Drop { file: w[1].into(), path: parse_path(w[2]) },
            _ => continue,
        };
        out.push(a);
    }
    out
}

/// a DB json file's text layout (BOM, CRLF, indent, final newline), so a rewrite matches dbedit's
struct Layout {
    bom: bool,
    crlf: bool,
    indent: Vec<u8>,
    final_nl: bool,
}

fn read_layout(path: &Path) -> Result<(Value, Layout)> {
    let raw = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let bom = raw.starts_with(b"\xef\xbb\xbf");
    let text = String::from_utf8_lossy(if bom { &raw[3..] } else { &raw }).into_owned();
    let indent = text
        .split('\n')
        .skip(1)
        .find_map(|l| {
            let ws: String = l.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            (!ws.is_empty() && l.len() > ws.len()).then_some(ws)
        })
        .map(|ws| if ws.starts_with('\t') { b"\t".to_vec() } else { vec![b' '; ws.len()] })
        .unwrap_or_else(|| b"  ".to_vec());
    let v: Value = serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
    Ok((v, Layout { bom, crlf: text.contains("\r\n"), indent, final_nl: text.ends_with('\n') }))
}

fn write_layout(path: &Path, v: &Value, l: &Layout) -> Result<()> {
    use serde::Serialize;
    let mut buf = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, serde_json::ser::PrettyFormatter::with_indent(&l.indent));
    v.serialize(&mut ser)?;
    let mut s = String::from_utf8(buf)?;
    if l.final_nl {
        s.push('\n');
    }
    if l.crlf {
        s = s.replace('\n', "\r\n");
    }
    let mut out = if l.bom { b"\xef\xbb\xbf".to_vec() } else { Vec::new() };
    out.extend(s.into_bytes());
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(path, out)?;
    Ok(())
}

/// apply one add inside `db` (the folder holding Character/...)
pub fn apply_add(db: &Path, a: &Add) -> Result<()> {
    match a {
        Add::File { src, new } => {
            let (s, d) = (db.join(src), db.join(new));
            if !s.is_file() {
                bail!("{src} not found");
            }
            if d.exists() {
                bail!("{new} already exists");
            }
            if let Some(p) = d.parent() {
                std::fs::create_dir_all(p)?;
            }
            std::fs::copy(&s, &d)?;
        }
        Add::Row { file, row, new } => {
            let p = db.join(file);
            let (mut v, l) = read_layout(&p)?;
            let o = v.as_object_mut().with_context(|| format!("{file} is not an object"))?;
            let r = o.get(row).cloned().with_context(|| format!("{file}: no row {row}"))?;
            if o.contains_key(new) {
                bail!("{file}: row {new} already exists");
            }
            o.insert(new.clone(), r);
            write_layout(&p, &v, &l)?;
        }
        Add::Item { file, path, set } => {
            let p = db.join(file);
            let (mut v, l) = read_layout(&p)?;
            let (Some(Seg::Idx(n)), parent) = (path.last(), &path[..path.len().saturating_sub(1)]) else {
                bail!("{file}: {} is not a list entry (end it in [N])", path_text(path));
            };
            let list = get_mut(&mut v, parent).and_then(|x| x.as_array_mut()).with_context(|| format!("{file}: no list {}", path_text(parent)))?;
            let mut e = list.get(*n).cloned().with_context(|| format!("{file}: {} not found", path_text(path)))?;
            for (k, v) in set {
                let slot = e.get_mut(k).with_context(|| format!("{file}: {} has no {k}", path_text(path)))?;
                *slot = Value::String(v.clone());
            }
            list.push(e);
            write_layout(&p, &v, &l)?;
        }
        Add::Key { file, path, value } => {
            let p = db.join(file);
            let (mut v, l) = read_layout(&p)?;
            if get(&v, path).is_some() {
                bail!("{file}: {} already exists (use --set)", path_text(path));
            }
            let mut cur = &mut v;
            for (i, s) in path.iter().enumerate() {
                let last = i + 1 == path.len();
                cur = match s {
                    Seg::Key(k) => {
                        let o = cur.as_object_mut().with_context(|| format!("{file}: {} is not an object", path_text(&path[..i])))?;
                        o.entry(k.clone()).or_insert_with(|| if last { Value::Null } else { Value::Object(Default::default()) })
                    }
                    Seg::Idx(n) => cur.get_mut(*n).with_context(|| format!("{file}: {} not found", path_text(&path[..=i])))?,
                };
            }
            *cur = Value::String(value.clone());
            write_layout(&p, &v, &l)?;
        }
        Add::Drop { file, path } if path.is_empty() => {
            let p = db.join(file);
            if !p.is_file() {
                bail!("{file} not found");
            }
            std::fs::remove_file(&p)?;
        }
        Add::Drop { file, path } => {
            let p = db.join(file);
            let (mut v, l) = read_layout(&p)?;
            let parent = &path[..path.len() - 1];
            let up = get_mut(&mut v, parent).with_context(|| format!("{file}: {} not found", path_text(parent)))?;
            let gone = match (path.last().unwrap(), up) {
                (Seg::Key(k), Value::Object(o)) => o.shift_remove(k).is_some(),
                (Seg::Idx(n), Value::Array(a)) if *n < a.len() => {
                    a.remove(*n);
                    true
                }
                _ => false,
            };
            if !gone {
                bail!("{file}: {} not found", path_text(path));
            }
            write_layout(&p, &v, &l)?;
        }
    }
    Ok(())
}

/// what still points at `a` (a Drop) once it is gone: hitboxes/DB values naming the dropped row or file (in the
/// fighter's staged DB `db`, with the project's edits) and the fighter's Lua (`lua`: the fighter's cached lua/ dir)
pub fn drop_refs(p: &Project, db: &Path, lua: &Path, a: &Add) -> Vec<String> {
    let Add::Drop { file, path } = a else { return Vec::new() };
    // the name others would use: a top-level row's key, or a file's stem (projectile 弾名)
    let name = match path.as_slice() {
        [] => Path::new(file).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        [Seg::Key(k)] => k.clone(),
        _ => return Vec::new(),
    };
    let mut out = Vec::new();
    let Some(pl) = fighter_of(file) else { return out };
    let root = db_dir(db);
    for f in crate::import::find_files(&root.join(format!("Character/Player/{pl}")), ".json") {
        let rel = f.strip_prefix(&root).unwrap_or(&f).to_string_lossy().replace('\\', "/");
        if rel == *file {
            continue;
        }
        let v = p.apply(&rel, &crate::data::read_db(&f));
        let mut at = Vec::new();
        find_str(&v, &name, &mut Vec::new(), &mut at);
        if !at.is_empty() {
            let short = rel.rsplit('/').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("/");
            let first: Vec<String> = at.iter().take(2).map(|q| path_text(q)).collect();
            let more = if at.len() > 2 { format!(" and {} more", at.len() - 2) } else { String::new() };
            out.push(format!("{short} {}{more} still name{} {name}", first.join(", "), if at.len() == 1 { "s" } else { "" }));
        }
    }
    for f in crate::import::find_files(lua, ".lua") {
        let t = String::from_utf8_lossy(&std::fs::read(&f).unwrap_or_default()).into_owned();
        let n = t.lines().filter(|l| l.contains(&format!("\"{name}\"")) || l.contains(&format!("'{name}'"))).count();
        if n > 0 {
            out.push(format!("{} names {name} ({n} line{})", f.file_name().unwrap_or_default().to_string_lossy(), if n == 1 { "" } else { "s" }));
        }
    }
    out
}

fn find_str(v: &Value, name: &str, at: &mut Vec<Seg>, out: &mut Vec<Vec<Seg>>) {
    match v {
        Value::String(s) if s == name => out.push(at.clone()),
        Value::Object(o) => {
            for (k, x) in o {
                at.push(Seg::Key(k.clone()));
                find_str(x, name, at, out);
                at.pop();
            }
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                at.push(Seg::Idx(i));
                find_str(x, name, at, out);
                at.pop();
            }
        }
        _ => {}
    }
}

/// `path` with its row and list indices generalised (`*`), so the same place in other rows/entries matches
fn shape(path: &[Seg]) -> String {
    path.iter()
        .enumerate()
        .map(|(i, s)| match s {
            Seg::Key(_) if i == 0 => "*".to_string(),
            Seg::Key(k) => k.clone(),
            Seg::Idx(_) => "[*]".to_string(),
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Keys the object at `path` in `file` could have: every leaf found under the same place (any row, any entry) in
/// files of the same name across the cached fighters' DBs, minus the ones `have` (the object) already has.
/// Returns (path relative to the object, an example value), for `Add::Key`.
pub fn known_keys(cache: &Path, file: &str, path: &[Seg], have: &Value) -> Vec<(Vec<Seg>, String)> {
    use std::collections::BTreeMap;
    use std::sync::{Mutex, OnceLock};
    static MEMO: OnceLock<Mutex<std::collections::HashMap<(String, String), BTreeMap<String, (Vec<Seg>, String)>>>> = OnceLock::new();
    let base = file.rsplit('/').next().unwrap_or(file).to_string();
    let want = shape(path);
    let mut memo = MEMO.get_or_init(Default::default).lock().unwrap();
    let found = memo.entry((base.clone(), want.clone())).or_insert_with(|| {
        let mut found: BTreeMap<String, (Vec<Seg>, String)> = BTreeMap::new();
        fn leaves(v: &Value, at: &mut Vec<Seg>, out: &mut Vec<(Vec<Seg>, String)>) {
            match v {
                Value::Object(o) => {
                    for (k, x) in o {
                        if k.starts_with("[コメント]") {
                            continue;
                        }
                        at.push(Seg::Key(k.clone()));
                        leaves(x, at, out);
                        at.pop();
                    }
                }
                Value::Array(a) => {
                    for (i, x) in a.iter().enumerate() {
                        at.push(Seg::Idx(i));
                        leaves(x, at, out);
                        at.pop();
                    }
                }
                _ => out.push((at.clone(), scalar_text(v).unwrap_or_default())),
            }
        }
        for d in std::fs::read_dir(cache).into_iter().flatten().flatten() {
            let db = d.path().join("db");
            if !d.file_name().to_string_lossy().starts_with("Pl") || !db.is_dir() {
                continue;
            }
            for f in crate::import::find_files(&db, &base).filter(|f| f.file_name().is_some_and(|n| n.to_string_lossy() == base)) {
                let mut all = Vec::new();
                leaves(&crate::data::read_db(&f), &mut Vec::new(), &mut all);
                for (lp, val) in all {
                    // lp must sit under a place shaped like `path`: its first path.len() segs match
                    if lp.len() <= path.len() || shape(&lp[..path.len()]) != want {
                        continue;
                    }
                    let rel = &lp[path.len()..];
                    // keep relative paths keyed, not indexed (a new key, not a new entry)
                    if rel.iter().any(|s| matches!(s, Seg::Idx(_))) {
                        continue;
                    }
                    found.entry(path_text(rel)).or_insert((rel.to_vec(), val));
                }
            }
        }
        found
    });
    found.values().filter(|(rel, _)| get(have, rel).is_none() && !(rel.len() > 1 && get(have, &rel[..1]).is_some_and(|x| !x.is_object()))).cloned().collect()
}

/// path of the first `弾` list entry whose `弾名` is `name`
fn find_shot(v: &Value, name: &str, at: &mut Vec<Seg>) -> Option<Vec<Seg>> {
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                at.push(Seg::Key(k.clone()));
                if k == "弾" {
                    for (i, e) in x.as_array().into_iter().flatten().enumerate() {
                        if e["弾名"].as_str() == Some(name) {
                            let mut p = at.clone();
                            p.push(Seg::Idx(i));
                            return Some(p);
                        }
                    }
                } else if let Some(p) = find_shot(x, name, at) {
                    return Some(p);
                }
                at.pop();
            }
            None
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                at.push(Seg::Idx(i));
                if let Some(p) = find_shot(x, name, at) {
                    return Some(p);
                }
                at.pop();
            }
            None
        }
        _ => None,
    }
}

/// the `HeroGame/Content/DB` folder inside a fighter's cached `db` tree
pub fn db_dir(db: &Path) -> PathBuf {
    db.join(crate::import::C).join("DB")
}

/// The fighter's DB tree to read and edit against: `db` itself, or `<project>/stage/<pl>/` (a copy with the
/// project's adds applied) when the project has adds for this fighter. Rebuilt on every call (a few hundred KB).
pub fn staged_db(p: Option<&Project>, pl: &str, db: &Path) -> Result<PathBuf> {
    let Some(p) = p else { return Ok(db.to_path_buf()) };
    let adds: Vec<&Add> = p.adds.iter().filter(|a| fighter_of(a.target()) == Some(pl)).collect();
    let st = p.dir.join("stage").join(pl);
    let _ = std::fs::remove_dir_all(&st);
    if adds.is_empty() {
        return Ok(db.to_path_buf());
    }
    copy_tree(db, &st)?;
    let d = db_dir(&st);
    for a in adds {
        apply_add(&d, a).with_context(|| format!("adds.txt: {}", a.text().replace('\t', " ")))?;
    }
    Ok(st)
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let (s, d) = (e.path(), to.join(e.file_name()));
        if s.is_dir() {
            copy_tree(&s, &d)?;
        } else {
            std::fs::copy(&s, &d)?;
        }
    }
    Ok(())
}

/// edits grouped by fighter and file; `only` keeps one fighter's
pub fn edits_text(edits: &[Edit], only: Option<&str>) -> String {
    let mut by: BTreeMap<(String, String), Vec<&Edit>> = BTreeMap::new();
    for e in edits {
        let pl = fighter_of(&e.file).unwrap_or("Other").to_string();
        if only.map(|o| o != pl).unwrap_or(false) {
            continue;
        }
        by.entry((pl, e.file.clone())).or_default().push(e);
    }
    let mut s = String::from("# Moveset Studio project edits (dbedit format, see tools/dbedit)\n");
    let mut last_pl = String::new();
    for ((pl, file), es) in by {
        if pl != last_pl {
            s.push_str(&format!("\n== {pl}\n"));
            last_pl = pl;
        }
        s.push_str(&format!("@ {file}\n"));
        for e in es {
            s.push_str(&format!("{}  {} -> {}\n", path_text(&e.path), word(&e.old), word(&e.new)));
        }
    }
    s
}

/// reads back what edits_text wrote (the path is everything before the last two words around "->")
pub fn parse_edits(t: &str) -> Vec<Edit> {
    let mut out = Vec::new();
    let mut file = String::new();
    for line in t.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') || l.starts_with("==") || l.starts_with('*') {
            continue;
        }
        if let Some(f) = l.strip_prefix('@') {
            file = f.trim().to_string();
            continue;
        }
        let Some((left, new)) = l.rsplit_once(" -> ") else { continue };
        let left = left.trim_end();
        // old value: last word (maybe quoted)
        let (path, old) = if left.ends_with('"') {
            match left[..left.len() - 1].rfind('"') {
                Some(q) => (&left[..q], &left[q..]),
                None => continue,
            }
        } else {
            match left.rfind(char::is_whitespace) {
                Some(q) => (&left[..q], &left[q + 1..]),
                None => continue,
            }
        };
        out.push(Edit { file: file.clone(), path: parse_path(path.trim()), old: unword(old), new: unword(new) });
    }
    out
}

pub fn fighter_of(file: &str) -> Option<&str> {
    let rest = file.strip_prefix("Character/Player/")?;
    rest.split('/').next()
}

/// AJ-ModTools/tools: MS_TOOLS, next to the executable's repo, or where this was built from
pub fn tools_dir() -> Option<PathBuf> {
    let ok = |p: &Path| p.join("dbedit/dbedit.py").is_file();
    if let Some(p) = std::env::var_os("MS_TOOLS").map(PathBuf::from) {
        if ok(&p) {
            return Some(p);
        }
    }
    let mut cands = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        cands.extend(exe.ancestors().map(|a| a.join("tools")));
    }
    cands.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    cands.into_iter().find(|p| ok(p))
}

/// Python for dbedit/pakbuild. UTF-8 mode: the DB paths are Japanese, and Windows Python otherwise prints (and
/// opens files) in the ANSI code page, which can't encode them.
fn python() -> Command {
    let mut c = Command::new(if cfg!(windows) { "python" } else { "python3" });
    c.env("PYTHONUTF8", "1").env("PYTHONIOENCODING", "utf-8");
    c
}

fn run(cmd: &mut Command) -> Result<String> {
    let out = cmd.output().with_context(|| format!("run {cmd:?}"))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        bail!("{}", text.trim());
    }
    Ok(text)
}

/// DB edits: dbedit per fighter, then pakbuild (loose pak). Timing edits: an IoStore container (zen.rs).
/// Returns the out folder and a report.
pub fn export(p: &Project, fm: &crate::import::Fmcli, log: &dyn Fn(String)) -> Result<(PathBuf, String)> {
    if p.change_count() == 0 {
        bail!("no changes to export");
    }
    let tools = tools_dir();
    p.save()?;
    let outd = p.dir.join("out");
    std::fs::create_dir_all(&outd)?;
    let name: String = p.name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let name = if name.is_empty() { "MyMoveset".into() } else { name };
    let mut report = String::new();
    // earlier exports (with or without a _N priority)
    let prefix = crate::modpaks::export_prefix(&p.name);
    for f in std::fs::read_dir(&outd)?.flatten() {
        let n = f.file_name().to_string_lossy().into_owned();
        if n.starts_with(&prefix) && (n.ends_with("_P.pak") || n.ends_with("_P.sig")) {
            let _ = std::fs::remove_file(f.path());
        }
    }
    let luas = p.lua_files(None);
    if !p.edits.is_empty() || !p.adds.is_empty() || !luas.is_empty() {
        let tools = tools.as_deref().context("AJ-ModTools tools folder not found (set MS_TOOLS)")?;
        let build = p.dir.join("build");
        let _ = std::fs::remove_dir_all(&build);
        std::fs::create_dir_all(&build)?;
        let lua_rels: Vec<String> = luas.iter().filter_map(|f| f.strip_prefix(p.lua_dir()).ok()).map(|r| r.to_string_lossy().replace('\\', "/")).collect();
        let lua_pl = |r: &String| r.split("/Script/Character/Player/").nth(1).and_then(|t| t.split('/').next()).map(String::from);
        let lua_fighters: Vec<String> = lua_rels.iter().filter_map(lua_pl).collect();
        let mut fighters: Vec<&str> = p
            .edits
            .iter()
            .filter_map(|e| fighter_of(&e.file))
            .chain(p.adds.iter().filter_map(|a| fighter_of(a.target())))
            .chain(lua_fighters.iter().map(|s| s.as_str()))
            .collect();
        fighters.sort();
        fighters.dedup();
        if p.edits.iter().any(|e| fighter_of(&e.file).is_none()) || p.adds.iter().any(|a| fighter_of(a.target()).is_none()) {
            bail!("only fighter DB files (Character/Player/PlNN/...) can be exported for now");
        }
        // with mods as the base, values come from the modded cache and the pak must load after those mods
        let mut above = 0;
        let mut mod_names = Vec::new();
        for pl in &fighters {
            let (root, mods) = crate::modpaks::fighter_root(fm, pl, !p.vanilla, &prefix, log);
            for m in &mods {
                above = above.max(m.order());
                mod_names.push(m.name.clone());
            }
            let _ = &root;
            let db = staged_db(Some(p), pl, &crate::modpaks::fighter_db(fm, pl, !p.vanilla, &prefix, log))?;
            if p.edits.iter().any(|e| fighter_of(&e.file) == Some(*pl)) {
                log(format!("dbedit {pl}"));
                let ef = outd.join(format!("edits_{pl}.txt"));
                std::fs::write(&ef, edits_text(&p.edits, Some(pl)))?;
                let out = run(python()
                    .arg(tools.join("dbedit/dbedit.py"))
                    .arg("apply")
                    .arg(&ef)
                    .arg("--db")
                    .arg(&db)
                    .arg("--out")
                    .arg(&build)
                    .arg("--changes")
                    .arg(outd.join(format!("changes_{pl}.txt"))))
                .with_context(|| format!("dbedit {pl}"))?;
                report.push_str(&out);
            }
            // files an add wrote that no edit touched go in as the stage has them
            for a in p.adds.iter().filter(|a| fighter_of(a.target()) == Some(*pl)) {
                let to = db_dir(&build).join(a.target());
                if !db_dir(&db).join(a.target()).exists() {
                    // removed (a dropped file): nothing to pack, its dblist line goes below
                    report.push_str(&format!("+ {}\n", a.describe()));
                    continue;
                }
                if !to.exists() {
                    std::fs::create_dir_all(to.parent().unwrap())?;
                    std::fs::copy(db_dir(&db).join(a.target()), &to)?;
                }
                report.push_str(&format!("+ {}\n", a.describe()));
            }
        }
        // the project's Lua, at its game path
        for (f, r) in luas.iter().zip(&lua_rels) {
            let to = build.join(r);
            std::fs::create_dir_all(to.parent().unwrap())?;
            std::fs::copy(f, &to)?;
            report.push_str(&format!("+ Lua {}\n", r.rsplit('/').next().unwrap_or(r)));
        }
        let pak = if mod_names.is_empty() {
            outd.join(format!("{prefix}_P.pak"))
        } else {
            mod_names.sort();
            mod_names.dedup();
            report.push_str(&format!(
                "\nBased on the installed mods: {}. The pak is numbered to load after them.\n",
                mod_names.join(", ")
            ));
            outd.join(format!("{prefix}_{}_P.pak", crate::modpaks::patch_number_above(above)))
        };
        log("pakbuild".into());
        let mut cmd = python();
        cmd.arg(tools.join("pakbuild/pakbuild.py")).arg("build").arg(&build).arg(&pak);
        // new DB files need a DB/dblist.txt line; the game reads one dblist.txt (the highest-priority pak's), so
        // the pak carries that one with the new lines merged in
        let dropped: Vec<&str> = p.adds.iter().filter_map(|a| match a {
            Add::Drop { file, path } if path.is_empty() => Some(file.as_str()),
            _ => None,
        }).collect();
        // DB files the dblist doesn't list: new files, and a Deluxe clone's own copy of a file it borrowed from its
        // base (ajclone only falls back when the clone's file isn't listed, so the edited copy needs its line)
        let (mut dbl, from) = crate::modpaks::dblist(fm, &prefix)?;
        let listed: std::collections::HashSet<String> =
            String::from_utf8_lossy(&std::fs::read(&dbl)?).lines().map(|l| l.trim().replace('\\', "/").to_lowercase()).collect();
        let unlisted: Vec<String> = crate::import::find_files(&db_dir(&build), ".json")
            .filter_map(|f| f.strip_prefix(db_dir(&build)).ok().map(|r| r.to_string_lossy().replace('\\', "/")))
            .filter(|r| !listed.contains(&r.to_lowercase()))
            .collect();
        let borrowed: Vec<&String> = unlisted.iter().filter(|r| !p.adds.iter().any(|a| matches!(a, Add::File { new, .. } if new == *r))).collect();
        if !borrowed.is_empty() {
            report.push_str(&format!(
                "\nDB/dblist.txt: {} file(s) the game doesn't list yet get a line (a clone's own copy of its base's file): {}\n",
                borrowed.len(),
                borrowed.iter().map(|r| r.as_str()).collect::<Vec<_>>().join(", ")
            ));
        }
        if !unlisted.is_empty() || !dropped.is_empty() {
            if !dropped.is_empty() {
                // removed files: their lines leave the dblist the pak carries, so the game no longer loads them
                let raw = std::fs::read(&dbl)?;
                let nl: &[u8] = if raw.windows(2).any(|w| w == b"\r\n") { b"\r\n" } else { b"\n" };
                let text = String::from_utf8_lossy(&raw).into_owned();
                let sep = std::str::from_utf8(nl).unwrap();
                let kept: Vec<&str> = text.split(sep).filter(|l| !dropped.iter().any(|d| l.trim().eq_ignore_ascii_case(d))).collect();
                let out = outd.join("dblist_base.txt");
                std::fs::write(&out, kept.join(sep))?;
                report.push_str(&format!("\nDB/dblist.txt: {} line(s) removed for the removed files.\n", text.split(sep).count() - kept.len()));
                dbl = out;
            }
            cmd.arg("--dblist").arg(&dbl);
            report.push_str(&match from {
                Some(m) => format!("\nDB/dblist.txt: {m}'s, with the new files added. Re-export if that mod changes its dblist.\n"),
                None => "\nDB/dblist.txt: the game's, with the new files added.\n".into(),
            });
        }
        report.push_str(&run(&mut cmd)?);
        log("checking pak".into());
        report.push_str(&run(python().arg(tools.join("pakbuild/pakbuild.py")).arg("list").arg(&pak))?);
    }
    crate::modpaks::remove_own_containers(&outd, &p.name);
    if !p.timing.is_empty() || !p.notifies.is_empty() || !p.fx.is_empty() || !p.fx_copies.is_empty() || !p.montage_ops().is_empty() {
        let mut z = crate::zen::ZenTools::find(&fm.exe, tools.as_deref())?;
        let cs = match &fm.paks {
            // a hand-made layer (vanilla paks plus a mod's, e.g. Alt AFO's): its packages are the base
            Some(layer) if fm.layer().as_deref() != Some("paks-installed") => {
                z.paks = layer.clone();
                Vec::new()
            }
            _ if p.vanilla => Vec::new(),
            _ => crate::modpaks::containers(fm, Some(&p.name), log),
        };
        // a hand-made layer's own mod containers: the container must load after the ones holding what it edits
        let floor = match &fm.paks {
            Some(layer) if fm.layer().as_deref() != Some("paks-installed") => crate::modpaks::layer_containers(fm, &z, layer, Some(&p.name), log),
            _ => Vec::new(),
        };
        let (_, r) = crate::zen::export(p, fm, &z, &fm.cache, &cs, &floor, &name, log)?;
        report.push_str(&r);
    }
    report.push_str("\nInstall: copy everything in out/ named zzz_* into the game's Paks/~mods folder.\n");
    Ok((outd, report))
}

/// English for the game's Japanese (AJ-ModTools locale/: terms.tsv glossary + lines.tsv by fingerprint),
/// the same lookup as locale/ajlocale.py
pub struct Terms {
    terms: BTreeMap<String, String>,
    lines: BTreeMap<String, String>,
}

fn norm(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    s.nfkc().collect::<String>().trim().to_string()
}

pub fn has_jp(s: &str) -> bool {
    s.chars().any(|c| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ff00}'..='\u{ffef}'))
}

fn load_tsv(p: &Path, key: impl Fn(&str) -> String) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    if let Ok(s) = std::fs::read_to_string(p) {
        for l in s.lines().filter(|l| !l.starts_with('#')) {
            if let Some((k, v)) = l.split_once('\t') {
                if !v.is_empty() {
                    m.insert(key(k), v.to_string());
                }
            }
        }
    }
    m
}

impl Terms {
    pub fn load() -> Terms {
        let dir = std::env::var_os("MS_LOCALE").map(PathBuf::from).or_else(|| tools_dir().map(|t| t.join("../locale")));
        let (terms, lines) = match dir {
            Some(d) => (load_tsv(&d.join("terms.tsv"), norm), load_tsv(&d.join("lines.tsv"), |k| k.to_string())),
            None => Default::default(),
        };
        Terms { terms, lines }
    }

    fn whole(&self, s: &str) -> Option<String> {
        let n = norm(s);
        if let Some(e) = self.terms.get(&n) {
            return Some(e.clone());
        }
        let h = sha1_smol::Sha1::from(n.as_bytes()).digest().to_string();
        self.lines.get(&h[..16]).cloned()
    }

    /// English for a Japanese text or dotted key (each segment on its own); None when nothing is known
    pub fn en(&self, s: &str) -> Option<String> {
        if !has_jp(s) {
            return None;
        }
        if let Some(e) = self.whole(s) {
            return Some(e);
        }
        let mut out = String::new();
        let mut any = false;
        let mut seg = String::new();
        let mut flush = |seg: &mut String, out: &mut String| {
            if has_jp(seg) {
                if let Some(e) = self.whole(seg) {
                    out.push_str(&e);
                    any = true;
                    seg.clear();
                    return;
                }
            }
            out.push_str(seg);
            seg.clear();
        };
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '.' || c == '[' {
                flush(&mut seg, &mut out);
                out.push(c);
                if c == '[' {
                    for d in chars.by_ref() {
                        out.push(d);
                        if d == ']' {
                            break;
                        }
                    }
                }
            } else {
                seg.push(c);
            }
        }
        flush(&mut seg, &mut out);
        any.then_some(out)
    }

    /// English if known, else the text as it is
    pub fn label(&self, s: &str) -> String {
        self.en(s).unwrap_or_else(|| s.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let e = vec![
            Edit { file: "Character/Player/Pl02/Attack/Melee/AttackParam.json".into(), path: parse_path("Melee_Ground_1.コリジョン[0].半径"), old: "45".into(), new: "50".into() },
            Edit { file: "Character/Player/Pl02/Attack/Melee/DamageParam.json".into(), path: vec![Seg::Key("地上個性2 フィニッシュ".into()), Seg::Key("a.b".into())], old: "x y".into(), new: "".into() },
        ];
        let back = parse_edits(&edits_text(&e, None));
        assert_eq!(back.len(), 2);
        for (a, b) in e.iter().zip(&back) {
            assert_eq!(a.file, b.file);
            assert_eq!(a.path, b.path);
            assert_eq!(a.old, b.old);
            assert_eq!(a.new, b.new);
        }
        assert_eq!(e[0].path, vec![Seg::Key("Melee_Ground_1".into()), Seg::Key("コリジョン".into()), Seg::Idx(0), Seg::Key("半径".into())]);
    }
}

/// Fighter list for the picker: `locale/fighters.tsv` (Pl folder, name), every fighter the read Paks folder's mods
/// add (named after the mods; mods that only change a game fighter don't rename it), and any other `Pl*` folder
/// already in the cache, sorted by number.
pub fn fighters(fm: &crate::import::Fmcli) -> Vec<(String, String)> {
    let cache = fm.dir("");
    let dir = std::env::var_os("MS_LOCALE").map(PathBuf::from).or_else(|| tools_dir().map(|t| t.join("../locale")));
    let mut m: BTreeMap<String, String> = dir.map(|d| load_tsv(&d.join("fighters.tsv"), |k| k.to_string())).unwrap_or_default().into_iter().collect();
    for (pl, mods) in crate::import::mod_fighters(fm) {
        let e = m.entry(pl).or_default();
        if e.is_empty() {
            let mut v = mods.clone();
            v.dedup();
            *e = if v.len() > 3 { format!("{} (mod) +{}", v[..3].join(" / "), v.len() - 3) } else { format!("{} (mod)", v.join(" / ")) };
        }
    }
    if let Ok(rd) = std::fs::read_dir(&cache) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with("Pl") && n[2..].chars().all(|c| c.is_ascii_digit()) && n.len() > 2 {
                m.entry(n).or_default();
            }
        }
    }
    let mut v: Vec<_> = m.into_iter().collect();
    v.sort_by_key(|(k, _)| k[2..].parse::<u32>().unwrap_or(u32::MAX));
    v
}

/// Enum-like DB fields: key -> its known values, most used first, with how often each is used. Gathered once from every
/// cached fighter's DB (vanilla and mods). A key counts when its values are words (not numbers or booleans), there are
/// 2-80 of them, and they repeat (keys that hold names -- 名, sounds, projectile names -- don't count). List entries count for the
/// list's key (DamageKind).
pub fn db_choices(cache: &Path) -> &'static BTreeMap<String, Vec<(String, usize)>> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    static MEMO: OnceLock<BTreeMap<String, Vec<(String, usize)>>> = OnceLock::new();
    MEMO.get_or_init(|| {
        fn walk(v: &Value, key: &str, out: &mut HashMap<String, HashMap<String, usize>>) {
            match v {
                Value::Object(o) => o.iter().filter(|(k, _)| !k.starts_with("[コメント]")).for_each(|(k, x)| walk(x, k, out)),
                Value::Array(a) => a.iter().for_each(|x| walk(x, key, out)),
                Value::String(s) => {
                    let t = s.trim();
                    if t.is_empty() || t.parse::<f64>().is_ok() || t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("false") || t.len() > 60 || t.contains('/') {
                        return;
                    }
                    *out.entry(key.to_string()).or_default().entry(s.clone()).or_default() += 1;
                }
                _ => {}
            }
        }
        let mut all: HashMap<String, HashMap<String, usize>> = HashMap::new();
        for d in std::fs::read_dir(cache).into_iter().flatten().flatten() {
            let db = d.path().join("db");
            if !d.file_name().to_string_lossy().starts_with("Pl") || !db.is_dir() {
                continue;
            }
            for f in crate::import::find_files(&db, ".json") {
                walk(&crate::data::read_db(&f), "", &mut all);
            }
        }
        all.into_iter()
            .filter(|(k, vals)| {
                let total: usize = vals.values().sum();
                !k.is_empty() && !k.contains('名') && !k.contains("パラメータ") && (2..=80).contains(&vals.len()) && total >= vals.len() * 3
            })
            .map(|(k, vals)| {
                let mut v: Vec<(String, usize)> = vals.into_iter().collect();
                v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                (k, v)
            })
            .collect()
    })
}

/// what a known enum value does, where we know it (key, value, meaning)
/// what a known enum value does, where we know it (key, value, meaning): from the reaction anims the sim and the
/// measured recordings use; others have no hint rather than a guess
pub const ENUM_HINTS: &[(&str, &str, &str)] = &[
    ("DamageType", "Weak", "flinch (dm000 front weak)"),
    ("DamageType", "Strong", "knocked back (dm001); blown off if launched"),
    ("DamageType", "StrongBound", "knocks down: blown down, bounces off the ground (dm022)"),
    ("DamageType", "Straight", "blown straight back (dm020)"),
    ("DamageType", "NoAction", "no hit reaction"),
    ("DamageType", "Grab", "a grab"),
];

pub fn enum_hint(key: &str, val: &str) -> Option<&'static str> {
    ENUM_HINTS.iter().find(|(k, v, _)| *k == key && *v == val).map(|x| x.2)
}

/// Add combo step N+1 to `ActionAttack<attack>.lua`: a copy of the last `ActionAttack<attack>_<kind>_N` function,
/// called from step N when the attack button is pressed again (`if NextAttack then ... end`, the way the game's own
/// steps chain). `row` sets every `InitializeActionAttack(..)` of the new step (default: one past the file's highest,
/// in order of appearance); `anim` replaces the first string `TrackingProcess` names. Returns the text and a report.
pub fn lua_new_step(text: &str, attack: &str, kind: &str, row: Option<u32>, anim: Option<&str>) -> Result<(String, String)> {
    let crlf = text.contains("\r\n");
    let t = text.replace("\r\n", "\n");
    let prefix = format!("ActionAttack{attack}_{kind}_");
    let decl = format!("function {prefix}");
    let lines: Vec<&str> = t.split('\n').collect();
    let mut last: Option<(u32, usize)> = None;
    for (i, l) in lines.iter().enumerate() {
        let Some(rest) = l.trim_start().strip_prefix(&decl) else { continue };
        let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = n.parse::<u32>() {
            if rest[n.to_string().len()..].trim_start().starts_with('(') && last.is_none_or(|(m, _)| n > m) {
                last = Some((n, i));
            }
        }
    }
    let (n, start) = last.with_context(|| format!("no {decl}N() in the Lua: it has no {kind} steps to copy"))?;
    let mut end = (start + 1..lines.len()).find(|&i| lines[i].trim_end() == "end").with_context(|| format!("{prefix}{n}: no closing `end` at the start of a line"))?;
    let new_name = format!("{prefix}{}", n + 1);
    let mut report = Vec::new();
    // step N must watch for the next press inside its wait loop, as the game's steps do
    let mut owned: Vec<String> = lines.iter().map(|s| s.to_string()).collect();
    if !owned[start..=end].iter().any(|l| l.contains("NextAttack =")) {
        let until = (start..=end).rev().find(|&i| owned[i].trim_start().starts_with("until "));
        let sleep = until.and_then(|u| (start..u).rev().find(|&i| owned[i].contains("Sleep(")));
        match (until, sleep) {
            (Some(u), Some(sl)) => {
                if !owned[u].contains("NextAttack") {
                    owned[u] = format!("{} or NextAttack", owned[u].trim_end());
                }
                let ind: String = owned[sl].chars().take_while(|c| c.is_whitespace()).collect();
                owned.insert(sl + 1, format!("{ind}NextAttack = Attack.CheckAnimChangeCustomizeCommand(\"Push\")"));
                end += 1;
                report.push(format!("{prefix}{n}: its wait loop now checks for the next press (NextAttack), like the game's steps"));
            }
            _ => report.push(format!("{prefix}{n} has no repeat ... Sleep ... until loop to check NextAttack in: add the check by hand, or the new step never starts")),
        }
    }
    let lines: Vec<&str> = owned.iter().map(|s| s.as_str()).collect();
    // rows: the new step's InitializeActionAttack arguments
    let init = |l: &str| -> Option<(usize, usize, u32)> {
        let i = l.find("InitializeActionAttack(")? + "InitializeActionAttack(".len();
        let j = i + l[i..].find(')')?;
        Some((i, j, l[i..j].trim().parse().ok()?))
    };
    let top = lines.iter().filter_map(|l| init(l)).map(|x| x.2).max().unwrap_or(0);
    let mut next_row = top + 1;
    let mut rows = Vec::new();
    let mut anim_done = anim.is_none();
    let mut block: Vec<String> = Vec::new();
    for l in &lines[start..=end] {
        let mut l = l.replacen(&format!("{prefix}{n}("), &format!("{new_name}("), 1);
        if let Some((i, j, _)) = init(&l) {
            let r = row.unwrap_or_else(|| {
                next_row += 1;
                next_row - 1
            });
            rows.push(r);
            l = format!("{}{r}{}", &l[..i], &l[j..]);
        }
        if let (false, Some(a)) = (anim_done, anim) {
            if let Some(k) = l.find("TrackingProcess(\"") {
                let s = k + "TrackingProcess(\"".len();
                if let Some(e) = l[s..].find('"') {
                    report.push(format!("anim {} -> {a}", &l[s..s + e]));
                    l = format!("{}{a}{}", &l[..s], &l[s + e..]);
                    anim_done = true;
                }
            }
        }
        block.push(l);
    }
    if !anim_done {
        report.push(format!("--anim: {new_name} has no TrackingProcess(\"...\") to set; set its anim by hand"));
    } else if anim.is_none() {
        report.push(format!("{new_name} plays the same anim as step {n}: give --anim, or edit its TrackingProcess line"));
    }
    report.push(format!("the press is taken while step {n}'s montage has an ANS_ShiftChangeAnimation window open: --add-notify one if it has none"));
    rows.dedup();
    report.insert(0, format!("{new_name}: a copy of {prefix}{n}, called from it on the next press; DB row(s) {}", rows.iter().map(|r| r.to_string()).collect::<Vec<_>>().join(", ")));
    if rows.iter().any(|&r| r > top) {
        report.push("add the new DB row(s) with --add-row / --add-item (AttackParam, DamageParam...) if the move has none at that index".into());
    }
    let mut out: Vec<String> = lines[..end].iter().map(|s| s.to_string()).collect();
    out.push(format!("\n  if NextAttack then\n    {new_name}()\n  end"));
    out.push(lines[end].to_string());
    out.push(String::new());
    out.push(format!("-- step {} (Moveset Studio --lua-step)", n + 1));
    out.extend(block);
    out.extend(lines[end + 1..].iter().map(|s| s.to_string()));
    let mut s = out.join("\n");
    if crlf {
        s = s.replace('\n', "\r\n");
    }
    Ok((s, report.join("\n")))
}

#[cfg(test)]
mod lua_step_tests {
    #[test]
    fn new_step() {
        let src = "function ActionAttackMelee_Ground_0()\n  Attack.InitializeActionAttack(0)\n  TrackingProcess(\"E::at001\")\n  repeat\n    NextAttack = Attack.CheckAnimChangeCustomizeCommand(\"Push\")\n  until animation.IsFinished() or NextAttack\n  if NextAttack then\n    ActionAttackMelee_Ground_1()\n  end\nend\n\nfunction ActionAttackMelee_Ground_1()\n  Attack.InitializeActionAttack(1)\n  TrackingProcess(\"E::at002\")\n  repeat\n    NextAttack = Attack.CheckAnimChangeCustomizeCommand(\"Push\")\n  until animation.IsFinished() or NextAttack\nend\n\nfunction CheckReturnToNormal()\nend\n";
        let (out, rep) = super::lua_new_step(src, "Melee", "Ground", None, Some("E::at009")).unwrap();
        assert!(out.contains("function ActionAttackMelee_Ground_2()\n  Attack.InitializeActionAttack(2)\n  TrackingProcess(\"E::at009\")"), "{out}");
        let one = out.find("function ActionAttackMelee_Ground_1()").unwrap();
        let two = out.find("function ActionAttackMelee_Ground_2()").unwrap();
        assert!(out[one..two].contains("if NextAttack then\n    ActionAttackMelee_Ground_2()\n  end\nend"), "{out}");
        assert!(out.contains("function CheckReturnToNormal()"));
        assert!(rep.contains("row(s) 2"), "{rep}");
        // a step whose loop doesn't watch for the next press gets the check
        let src = "function ActionAttackMelee_Ground_3()\r\n  Attack.InitializeActionAttack(6)\r\n  repeat\r\n    Sleep(1)\r\n  until animation.IsFinished()\r\nend\r\n";
        let (out, _) = super::lua_new_step(src, "Melee", "Ground", Some(9), None).unwrap();
        assert!(out.contains("    Sleep(1)\r\n    NextAttack = Attack.CheckAnimChangeCustomizeCommand(\"Push\")\r\n  until animation.IsFinished() or NextAttack\r\n\r\n  if NextAttack then\r\n    ActionAttackMelee_Ground_4()"), "{out}");
        assert!(out.contains("function ActionAttackMelee_Ground_4()\r\n  Attack.InitializeActionAttack(9)"), "{out}");
    }
}
