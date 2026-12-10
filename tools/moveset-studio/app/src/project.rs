//! A project: the user's changes over vanilla, stored as a dbedit edit file (tools/dbedit) so it stays
//! readable and every change is checked against the vanilla value on export.
//! Export = dbedit apply (per fighter, against the fmcli cache) -> pakbuild build -> pakbuild list.
//!
//! <project>/project.json   {"name": ...}
//! <project>/edits.txt      dbedit format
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

pub struct Project {
    pub dir: PathBuf,
    pub name: String,
    pub edits: Vec<Edit>,
    pub timing: Vec<Timing>,
    /// effect edits (effects.txt, see fxedit.rs)
    pub fx: Vec<crate::fxedit::FxEdit>,
    /// moves that play a copy of a system (effects.txt)
    pub fx_copies: Vec<crate::fxedit::FxCopy>,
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

impl Project {
    pub fn open_or_new(dir: &Path) -> Result<Project> {
        let name = std::fs::read_to_string(dir.join("project.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v["name"].as_str().map(String::from))
            .unwrap_or_else(|| dir.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| "MyMoveset".into()));
        let mut p = Project { dir: dir.to_path_buf(), name, edits: Vec::new(), timing: Vec::new(), fx: Vec::new(), fx_copies: Vec::new() };
        if let Ok(t) = std::fs::read_to_string(dir.join("edits.txt")) {
            p.edits = parse_edits(&t);
        }
        if let Ok(t) = std::fs::read_to_string(dir.join("timing.txt")) {
            p.timing = parse_timing(&t);
        }
        if let Ok(t) = std::fs::read_to_string(dir.join("effects.txt")) {
            p.fx = crate::fxedit::parse_all(&t);
            p.fx_copies = crate::fxedit::parse_copies(&t);
        }
        Ok(p)
    }

    pub fn save(&self) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        std::fs::write(self.dir.join("project.json"), serde_json::to_string_pretty(&serde_json::json!({ "name": self.name }))?)?;
        std::fs::write(self.dir.join("edits.txt"), edits_text(&self.edits, None))?;
        std::fs::write(self.dir.join("timing.txt"), timing_text(&self.timing))?;
        if !self.fx.is_empty() || !self.fx_copies.is_empty() || self.dir.join("effects.txt").exists() {
            std::fs::write(self.dir.join("effects.txt"), crate::fxedit::text(&self.fx, &self.fx_copies))?;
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
        self.edits.len() + self.timing.len() + self.fx.len() + self.fx_copies.len()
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
    let pak = outd.join(format!("zzz_{name}loose_P.pak"));
    if p.edits.is_empty() {
        let _ = std::fs::remove_file(&pak);
    } else {
        let tools = tools.as_deref().context("AJ-ModTools tools folder not found (set MS_TOOLS)")?;
        let build = p.dir.join("build");
        let _ = std::fs::remove_dir_all(&build);
        std::fs::create_dir_all(&build)?;
        let mut fighters: Vec<&str> = p.edits.iter().filter_map(|e| fighter_of(&e.file)).collect();
        fighters.sort();
        fighters.dedup();
        if p.edits.iter().any(|e| fighter_of(&e.file).is_none()) {
            bail!("only fighter DB files (Character/Player/PlNN/...) can be exported for now");
        }
        for pl in fighters {
            log(format!("dbedit {pl}"));
            let ef = outd.join(format!("edits_{pl}.txt"));
            std::fs::write(&ef, edits_text(&p.edits, Some(pl)))?;
            let out = run(python()
                .arg(tools.join("dbedit/dbedit.py"))
                .arg("apply")
                .arg(&ef)
                .arg("--db")
                .arg(fm.dir(pl).join("db"))
                .arg("--out")
                .arg(&build)
                .arg("--changes")
                .arg(outd.join(format!("changes_{pl}.txt"))))
            .with_context(|| format!("dbedit {pl}"))?;
            report.push_str(&out);
        }
        log("pakbuild".into());
        report.push_str(&run(python().arg(tools.join("pakbuild/pakbuild.py")).arg("build").arg(&build).arg(&pak))?);
        log("checking pak".into());
        report.push_str(&run(python().arg(tools.join("pakbuild/pakbuild.py")).arg("list").arg(&pak))?);
    }
    let utoc = outd.join(format!("zzz_{name}_P.utoc"));
    if p.timing.is_empty() && p.fx.is_empty() && p.fx_copies.is_empty() {
        for ext in ["utoc", "ucas", "pak"] {
            let _ = std::fs::remove_file(utoc.with_extension(ext));
        }
    } else {
        let mut z = crate::zen::ZenTools::find(&fm.exe, tools.as_deref())?;
        if let Some(layer) = &fm.paks {
            // a mod layer: its packages are the base (Pl170's montages and effects live in the mod)
            z.paks = layer.clone();
        }
        let (_, r) = crate::zen::export(p, fm, &z, &fm.cache, &name, log)?;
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
