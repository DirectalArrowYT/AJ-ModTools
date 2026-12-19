//! Is a port's rig covered by the shared-skeleton bone registry? Read only: it never writes
//! `HeroGame/DeluxeEdition/deluxe_skeleton.txt` (the Shared mod API owner appends to it); it reports, and prints the rows to
//! request.
//!
//! The registry (deluxe_skeleton.txt): header `key = value` lines (vanilla_count, registry_version, ..) and rows
//! `index name parent owner tx ty tz | qx qy qz qw | sx sy sz status` (status live | test | retired). Rows are append-only;
//! a retired bone keeps its index. Names are `DX<owner>_<part>`, ASCII [A-Za-z0-9_], at most 48 characters, not ending in
//! `_<digits>`, unique ignoring case; the owner is the clone's number (or the vanilla character's), 0 for shared. Registry
//! bones are cosmetic only: no hitbox, socket, camera or collision may use one.
//! Vanilla names are the first `vanilla_count` bones of the game's Pl00 skeleton asset; with the registry pak mounted that
//! asset already carries the registry rows after them, so its bone count must be vanilla_count or vanilla_count + rows.

use glam::{Mat4, Quat, Vec3};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub index: usize,
    pub name: String,
    pub parent: String,
    pub owner: u32,
    pub status: String,
}

#[derive(Clone, Debug, Default)]
pub struct Registry {
    pub vanilla_count: usize,
    pub version: String,
    pub rows: Vec<Row>,
}

pub fn parse_registry(t: &str) -> Registry {
    let mut r = Registry::default();
    for l in t.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if let Some((k, v)) = l.split_once('=') {
            match k.trim() {
                "vanilla_count" => r.vanilla_count = v.trim().parse().unwrap_or(0),
                "registry_version" => r.version = v.trim().to_string(),
                _ => {}
            }
            continue;
        }
        let w: Vec<&str> = l.split_whitespace().collect();
        if let (Some(i), true) = (w.first().and_then(|x| x.parse::<usize>().ok()), w.len() >= 5) {
            r.rows.push(Row { index: i, name: w[1].into(), parent: w[2].into(), owner: w[3].parse().unwrap_or(0), status: w.last().unwrap().to_string() });
        }
    }
    r
}

/// the rule a bone name must meet
pub fn name_problem(name: &str, owner: u32) -> Option<String> {
    let prefix = format!("DX{owner}_");
    if !name.starts_with(&prefix) || name.len() == prefix.len() {
        return Some(format!("must be {prefix}<part>"));
    }
    if name.len() > 48 {
        return Some(format!("{} characters, at most 48", name.len()));
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Some("only A-Z a-z 0-9 _".into());
    }
    let tail = name.rsplit('_').next().unwrap_or("");
    if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
        return Some("must not end in _<digits>".into());
    }
    None
}

/// the checks on the registry itself: names, owners, dense indices from vanilla_count, parents that exist and come first
pub fn lint(reg: &Registry, vanilla: &BTreeSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen: BTreeMap<String, usize> = vanilla.iter().map(|n| (n.to_lowercase(), 0)).collect();
    let mut index_of: HashMap<String, usize> = HashMap::new();
    for (k, r) in reg.rows.iter().enumerate() {
        if r.index != reg.vanilla_count + k {
            out.push(format!("row {}: index {} is not {} (indices are dense from vanilla_count)", r.name, r.index, reg.vanilla_count + k));
        }
        if let Some(p) = name_problem(&r.name, r.owner) {
            out.push(format!("row {} (index {}): name {p}", r.name, r.index));
        }
        if seen.insert(r.name.to_lowercase(), r.index).is_some() {
            out.push(format!("row {}: the name is used twice (ignoring case) or is a vanilla bone", r.name));
        }
        let ok = vanilla.contains(&r.parent) || index_of.get(&r.parent.to_lowercase()).is_some_and(|&i| i < r.index);
        if !ok {
            out.push(format!("row {}: parent {} is neither a vanilla bone nor an earlier registry bone", r.name, r.parent));
        }
        if !matches!(r.status.as_str(), "live" | "test" | "retired") {
            out.push(format!("row {}: status {} is not live, test or retired", r.name, r.status));
        }
        index_of.insert(r.name.to_lowercase(), r.index);
    }
    out
}

/// the bone names of the game's skeleton asset (`ReferenceSkeleton.FinalRefBoneInfo`) from its json text; scans for the
/// array so the 170 MB file is not parsed whole
pub fn skeleton_names(json: &str) -> Option<Vec<String>> {
    let at = json.find("\"FinalRefBoneInfo\"")?;
    let open = at + json[at..].find('[')?;
    let mut depth = 0;
    let mut end = None;
    for (i, c) in json[open..].char_indices() {
        match c {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(open + i + 1);
                    break;
                }
            }
            _ => {}
        }
    }
    let v: Vec<serde_json::Value> = serde_json::from_str(&json[open..end?]).ok()?;
    Some(v.iter().filter_map(|b| b["Name"].as_str().map(String::from)).collect())
}

/// vanilla bone names out of the skeleton's bones, or why they can't be told
pub fn vanilla_of(skeleton: &[String], reg: &Registry) -> Result<BTreeSet<String>, String> {
    let (v, n) = (reg.vanilla_count, skeleton.len());
    if v == 0 {
        return Err("the registry has no vanilla_count".into());
    }
    if n != v && n != v + reg.rows.len() {
        return Err(format!("the game's skeleton has {n} bones; expected {v} (vanilla) or {} (vanilla + the registry's {} rows): not guessing which are vanilla", v + reg.rows.len(), reg.rows.len()));
    }
    Ok(skeleton[..v].iter().cloned().collect())
}

/// a bone of the port rig
#[derive(Clone, Debug)]
pub struct PortBone {
    pub name: String,
    pub parent: Option<usize>,
    pub pos: Vec3,
    pub rot: Quat,
    pub scale: Vec3,
}

/// what the port's own files use a bone for: (bone, by what)
pub type Uses = Vec<(String, String)>;

#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub lines: Vec<String>,
    /// the rows to send to the registry owner: name, parent, owner, rest pose
    pub requests: Vec<String>,
    pub errors: usize,
    pub warnings: usize,
}

/// a part name from a port bone's name: invalid characters become `_`, a trailing `_<digits>` becomes `_n<digits>`
pub fn suggest_name(owner: u32, bone: &str, taken: &BTreeSet<String>) -> String {
    let mut part: String = bone.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    let tail = part.rsplit('_').next().unwrap_or("").to_string();
    if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
        let cut = part.len() - tail.len();
        part = format!("{}n{tail}", &part[..cut]);
    }
    let pre = format!("DX{owner}_");
    let mut name: String = format!("{pre}{part}").chars().take(48).collect();
    let mut k = b'a';
    while taken.contains(&name.to_lowercase()) {
        name = format!("{}_{}", name.chars().take(46).collect::<String>(), k as char);
        k += 1;
    }
    name
}

fn local(b: &PortBone) -> Mat4 {
    Mat4::from_scale_rotation_translation(b.scale, b.rot, b.pos)
}

fn rest_text(m: Mat4) -> String {
    let (s, r, t) = m.to_scale_rotation_translation();
    format!("{:.5} {:.5} {:.5} | {:.6} {:.6} {:.6} {:.6} | {:.5} {:.5} {:.5}", t.x, t.y, t.z, r.x, r.y, r.z, r.w, s.x, s.y, s.z)
}

/// check the port's bones: `used` are the bones its sockets, hitboxes and cameras use, `keyed` the bones its clips key
pub fn check(reg: &Registry, vanilla: &BTreeSet<String>, bones: &[PortBone], owner: u32, used: &Uses, keyed: &[(String, String)]) -> Report {
    let mut rep = Report::default();
    let by_lc: HashMap<String, &Row> = reg.rows.iter().map(|r| (r.name.to_lowercase(), r)).collect();
    let vanilla_lc: BTreeSet<String> = vanilla.iter().map(|n| n.to_lowercase()).collect();
    let mut taken: BTreeSet<String> = vanilla_lc.iter().cloned().chain(by_lc.keys().cloned()).collect();
    let known = |n: &str| vanilla_lc.contains(&n.to_lowercase()) || by_lc.contains_key(&n.to_lowercase());
    let (mut nv, mut nr, mut nu) = (0, 0, 0);
    // port bones that need a request: unknown names; each takes the nearest known ancestor as parent
    let mut new_names: HashMap<usize, String> = HashMap::new();
    for (i, b) in bones.iter().enumerate() {
        if vanilla_lc.contains(&b.name.to_lowercase()) {
            nv += 1;
        } else if let Some(r) = by_lc.get(&b.name.to_lowercase()) {
            nr += 1;
            if r.status == "retired" {
                rep.lines.push(format!("warning: {} is a retired registry bone (index {}): it still occupies its index but should not be used", b.name, r.index));
                rep.warnings += 1;
            }
        } else {
            nu += 1;
            let name = suggest_name(owner, &b.name, &taken);
            taken.insert(name.to_lowercase());
            new_names.insert(i, name);
        }
    }
    for (i, name) in &new_names {
        let b = &bones[*i];
        // the nearest ancestor the skeleton has, with the rest pose composed down to it
        let (mut m, mut p) = (local(b), b.parent);
        let parent = loop {
            match p.and_then(|k| bones.get(k)) {
                Some(a) if known(&a.name) => break by_lc.get(&a.name.to_lowercase()).map(|r| r.name.clone()).or_else(|| vanilla.iter().find(|v| v.eq_ignore_ascii_case(&a.name)).cloned()).unwrap_or(a.name.clone()),
                Some(a) => {
                    // an ancestor that is itself new: its requested name would be the parent, but the registry owner assigns
                    // names in batches, so go up to what exists
                    m = local(a) * m;
                    p = a.parent;
                }
                None => break "root".to_string(),
            }
        };
        if let Some(why) = name_problem(name, owner) {
            rep.lines.push(format!("error: suggested name {name}: {why}"));
            rep.errors += 1;
        }
        rep.requests.push(format!("{name}\t{parent}\t{owner}\t{}\t# port bone {}", rest_text(m), b.name));
    }
    rep.requests.sort();
    // registry bones are cosmetic only
    for (bone, by) in used {
        if let Some(r) = by_lc.get(&bone.to_lowercase()) {
            rep.lines.push(format!("error: {} is a {} registry bone (index {}) used by {by}: registry bones are cosmetic only, route it to a vanilla bone", bone, r.status, r.index));
            rep.errors += 1;
        } else if bones.iter().enumerate().any(|(i, b)| b.name.eq_ignore_ascii_case(bone) && new_names.contains_key(&i)) {
            rep.lines.push(format!("error: {bone} is not in the skeleton (it would be a new registry bone) but {by} uses it: use a vanilla bone"));
            rep.errors += 1;
        }
    }
    for (bone, clip) in keyed {
        if let Some(r) = by_lc.get(&bone.to_lowercase()) {
            if r.status == "retired" {
                rep.lines.push(format!("warning: {clip} keys the retired bone {bone} (index {})", r.index));
                rep.warnings += 1;
            }
            if r.owner != owner && r.owner != 0 {
                rep.lines.push(format!("warning: {clip} keys {bone}, owned by {}, but the port is {owner}", r.owner));
                rep.warnings += 1;
            }
        }
    }
    rep.lines.insert(0, format!("{} bone(s): {nv} vanilla, {nr} registered, {nu} not in the skeleton", bones.len()));
    rep
}

#[cfg(test)]
mod tests {
    use super::*;

    const REG: &str = "# header\nvanilla_count = 3\nregistry_version = 7\n\n3  DX0_test_A  head  0  0 10 0 | 0 0 0 1 | 1 1 1  test\n4  DX9_hair_B  head  9  0 -2 0 | 0 0 0 1 | 1 1 1  live\n5  DX9_old  DX9_hair_B  9  0 0 0 | 0 0 0 1 | 1 1 1  retired\n";

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn registry_parse_and_skeleton_count() {
        let r = parse_registry(REG);
        assert_eq!((r.vanilla_count, r.version.as_str(), r.rows.len()), (3, "7", 3));
        assert_eq!(r.rows[1], Row { index: 4, name: "DX9_hair_B".into(), parent: "head".into(), owner: 9, status: "live".into() });
        let sk = names(&["root", "hips", "head", "DX0_test_A", "DX9_hair_B", "DX9_old"]);
        assert_eq!(vanilla_of(&sk, &r).unwrap().len(), 3);
        assert_eq!(vanilla_of(&sk[..3], &r).unwrap().len(), 3);
        assert!(vanilla_of(&sk[..4], &r).unwrap_err().contains("not guessing"));
        assert_eq!(skeleton_names(r#"{"a":1,"FinalRefBoneInfo": [{"Name":"root","ParentIndex":-1},{"Name":"hips","ParentIndex":0}], "b":[2]}"#), Some(names(&["root", "hips"])));
    }

    #[test]
    fn names_follow_the_rules() {
        assert_eq!(name_problem("DX9_hair_B", 9), None);
        assert!(name_problem("DX9_hair_1", 9).unwrap().contains("_<digits>"));
        assert!(name_problem("DX8_hair", 9).is_some());
        assert!(name_problem(&format!("DX9_{}", "a".repeat(50)), 9).unwrap().contains("48"));
        assert!(name_problem("DX9_ha-ir", 9).unwrap().contains("only"));
        let taken: BTreeSet<String> = ["dx9_hair_n1".to_string()].into();
        assert_eq!(suggest_name(9, "Hair_1", &BTreeSet::new()), "DX9_Hair_n1");
        assert_eq!(suggest_name(9, "Hair_1", &taken), "DX9_Hair_n1_a");
        assert_eq!(suggest_name(9, "tail.L", &BTreeSet::new()), "DX9_tail_L");
        let r = parse_registry(REG);
        let van: BTreeSet<String> = ["root", "hips", "head"].iter().map(|s| s.to_string()).collect();
        assert!(lint(&r, &van).is_empty(), "{:?}", lint(&r, &van));
        let bad = parse_registry("vanilla_count = 3\n3 DX0_a nope 0 0 0 0 | 0 0 0 1 | 1 1 1 live\n5 DX0_A head 0 0 0 0 | 0 0 0 1 | 1 1 1 odd\n");
        let l = lint(&bad, &van).join("\n");
        assert!(l.contains("neither a vanilla") && l.contains("index 5 is not 4") && l.contains("used twice") && l.contains("status odd"), "{l}");
    }

    fn pb(n: &str, parent: Option<usize>, y: f32) -> PortBone {
        PortBone { name: n.into(), parent, pos: Vec3::new(0.0, y, 0.0), rot: Quat::IDENTITY, scale: Vec3::ONE }
    }

    #[test]
    fn port_rig_coverage_and_requests() {
        let reg = parse_registry(REG);
        let van: BTreeSet<String> = ["root", "hips", "head"].iter().map(|s| s.to_string()).collect();
        // head (vanilla) -> DX9_hair_B (registered) ; head -> ponytail_1 (new) -> ponytail_2 (new) ; old registry bone
        let bones = vec![pb("root", None, 0.0), pb("head", Some(0), 1.0), pb("DX9_hair_B", Some(1), -2.0), pb("ponytail_1", Some(1), 3.0), pb("ponytail_2", Some(3), 4.0), pb("DX9_old", Some(2), 0.0)];
        let r = check(&reg, &van, &bones, 9, &vec![("DX9_hair_B".into(), "a hitbox".into())], &[("DX9_old".into(), "clip Pl9_x".into()), ("DX0_test_A".into(), "clip Pl9_y".into())]);
        assert_eq!(r.lines[0], "6 bone(s): 2 vanilla, 2 registered, 2 not in the skeleton");
        assert_eq!(r.requests.len(), 2, "{:?}", r.requests);
        assert!(r.requests[0].starts_with("DX9_ponytail_n1\thead\t9\t0.00000 3.00000 0.00000"), "{}", r.requests[0]);
        // ponytail_2's nearest known ancestor is head: the rest pose is composed (3 + 4 up)
        assert!(r.requests[1].starts_with("DX9_ponytail_n2\thead\t9\t0.00000 7.00000 0.00000"), "{}", r.requests[1]);
        let t = r.lines.join("\n");
        assert!(t.contains("error: DX9_hair_B is a live registry bone") && t.contains("retired registry bone") && t.contains("keys the retired bone"), "{t}");
        assert_eq!((r.errors, r.warnings), (1, 2), "{t}");
    }
}
