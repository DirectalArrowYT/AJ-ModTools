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

fn parse_path(t: &str) -> Vec<Seg> {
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
}

impl Project {
    pub fn open_or_new(dir: &Path) -> Result<Project> {
        let name = std::fs::read_to_string(dir.join("project.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v["name"].as_str().map(String::from))
            .unwrap_or_else(|| dir.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| "MyMoveset".into()));
        let mut p = Project { dir: dir.to_path_buf(), name, edits: Vec::new() };
        if let Ok(t) = std::fs::read_to_string(dir.join("edits.txt")) {
            p.edits = parse_edits(&t);
        }
        Ok(p)
    }

    pub fn save(&self) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        std::fs::write(self.dir.join("project.json"), serde_json::to_string_pretty(&serde_json::json!({ "name": self.name }))?)?;
        std::fs::write(self.dir.join("edits.txt"), edits_text(&self.edits, None))?;
        Ok(())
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

fn python() -> &'static str {
    if cfg!(windows) {
        "python"
    } else {
        "python3"
    }
}

fn run(cmd: &mut Command) -> Result<String> {
    let out = cmd.output().with_context(|| format!("run {cmd:?}"))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        bail!("{}", text.trim());
    }
    Ok(text)
}

/// dbedit per fighter, then pakbuild. Returns the pak path and a report.
pub fn export(p: &Project, cache: &Path, log: &dyn Fn(String)) -> Result<(PathBuf, String)> {
    if p.edits.is_empty() {
        bail!("no changes to export");
    }
    let tools = tools_dir().context("AJ-ModTools tools folder not found (set MS_TOOLS)")?;
    p.save()?;
    let build = p.dir.join("build");
    let _ = std::fs::remove_dir_all(&build);
    std::fs::create_dir_all(&build)?;
    let outd = p.dir.join("out");
    std::fs::create_dir_all(&outd)?;
    let mut report = String::new();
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
        let out = run(Command::new(python())
            .arg(tools.join("dbedit/dbedit.py"))
            .arg("apply")
            .arg(&ef)
            .arg("--db")
            .arg(cache.join(pl).join("db"))
            .arg("--out")
            .arg(&build)
            .arg("--changes")
            .arg(outd.join(format!("changes_{pl}.txt"))))
        .with_context(|| format!("dbedit {pl}"))?;
        report.push_str(&out);
    }
    let name: String = p.name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let name = if name.is_empty() { "MyMoveset".into() } else { name };
    let pak = outd.join(format!("zzz_{name}loose_P.pak"));
    log("pakbuild".into());
    report.push_str(&run(Command::new(python()).arg(tools.join("pakbuild/pakbuild.py")).arg("build").arg(&build).arg(&pak))?);
    log("checking pak".into());
    report.push_str(&run(Command::new(python()).arg(tools.join("pakbuild/pakbuild.py")).arg("list").arg(&pak))?);
    Ok((pak, report))
}

/// English names for Japanese DB keys and values (AJ-ModTools locale/terms.tsv)
pub struct Terms(pub BTreeMap<String, String>);

impl Terms {
    pub fn load() -> Terms {
        let mut m = BTreeMap::new();
        if let Some(t) = tools_dir().map(|t| t.join("../locale/terms.tsv")) {
            if let Ok(s) = std::fs::read_to_string(t) {
                for l in s.lines() {
                    if l.starts_with('#') {
                        continue;
                    }
                    if let Some((k, v)) = l.split_once('\t') {
                        if !v.is_empty() {
                            m.insert(k.trim().to_string(), v.to_string());
                        }
                    }
                }
            }
        }
        Terms(m)
    }
    /// "English (日本語)" for Japanese text with a known term, else the text
    pub fn label(&self, s: &str) -> String {
        match self.0.get(s) {
            Some(e) => format!("{e} ({s})"),
            None => s.to_string(),
        }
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
