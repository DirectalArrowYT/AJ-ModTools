//! Pointing an anim-table key at a montage Studio didn't make: one the game has, or one an installed mod's pak carries
//! (`row <table> <key> <montage>` in montages.txt, written on export). The Changes panel's control and `--anim-row` share this.

use crate::modpaks::Container;
use crate::project::Project;
use crate::zen::MontageOp;
use anyhow::{bail, Result};
use std::collections::BTreeMap;

/// `Pl02` or a /Game path -> the anim table's package
pub fn table_path(t: &str) -> String {
    let t = t.trim();
    if t.starts_with("/Game/") { t.to_string() } else { format!("/Game/Character/Common/AnimTable/DA_AnimTable_{t}") }
}

/// every montage Studio can name: the game's, and each installed mod container's
#[derive(Clone, Debug, Default)]
pub struct Known {
    /// (/Game path, where it comes from: "game" or the mod's name), sorted
    pub list: Vec<(String, String)>,
    /// lower-case path -> source
    by_lc: BTreeMap<String, String>,
}

impl Known {
    /// `game_lines`: `fmcli ls` output for the game's montages (HeroGame/Content/...uasset)
    pub fn build(game_lines: &[String], mods: &[Container]) -> Known {
        let mut list: Vec<(String, String)> = game_lines
            .iter()
            .filter_map(|l| {
                let r = l.trim().strip_prefix("HeroGame/Content/")?.strip_suffix(".uasset")?;
                r.rsplit('/').next()?.starts_with("AM_").then(|| (format!("/Game/{r}"), "game".to_string()))
            })
            .collect();
        for c in mods {
            list.extend(c.montages().into_iter().map(|p| (p, c.name.clone())));
        }
        list.sort();
        list.dedup();
        let by_lc = list.iter().map(|(p, s)| (p.to_lowercase(), s.clone())).collect();
        Known { list, by_lc }
    }

    /// where the montage comes from, None when neither the game nor an installed mod has it
    pub fn source(&self, path: &str) -> Option<&str> {
        self.by_lc.get(&path.trim().to_lowercase()).map(|s| s.as_str())
    }

    /// up to `max` montages whose path holds every word of `filter`
    pub fn matches(&self, filter: &str, max: usize) -> Vec<&(String, String)> {
        let words: Vec<String> = filter.split_whitespace().map(|w| w.to_lowercase()).collect();
        self.list.iter().filter(|(p, _)| { let l = p.to_lowercase(); words.iter().all(|w| l.contains(w)) }).take(max).collect()
    }
}

/// write the `row` op (the same table and key again replaces it)
pub fn set_row(p: &Project, table: &str, key: &str, montage: &str) -> Result<String> {
    let (table, key, montage) = (table_path(table), key.trim(), montage.trim());
    if key.is_empty() || key.contains(char::is_whitespace) {
        bail!("the key is empty or has a space in it");
    }
    if !montage.starts_with("/Game/") {
        bail!("{montage}: give the montage as a /Game/... path");
    }
    p.put_montage_op(MontageOp::Row { table: table.clone(), key: key.into(), montage: montage.into() })?;
    Ok(format!("{table} {key} -> {montage}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines() -> Vec<String> {
        ["mounted 3 archives", "HeroGame/Content/Character/Player/Pl99/Animation/AM_at000_Test.uasset", "HeroGame/Content/Character/Player/Pl99/Animation/at/at000_Test.uasset", "HeroGame/Content/Character/Player/Pl98/Animation/AM_co001_Idle.uasset"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    #[test]
    fn known_montages_and_where_from() {
        let m = Container::for_test("SomeMod", &["/Game/Character/Player/Pl97/Animation/AM_dx005_Demo"], "s");
        let k = Known::build(&lines(), &[m]);
        assert_eq!(k.list.len(), 3, "{:?}", k.list);
        assert_eq!(k.source("/Game/Character/Player/Pl99/Animation/AM_at000_Test"), Some("game"));
        assert_eq!(k.source("/game/character/player/pl97/animation/am_dx005_demo"), Some("SomeMod"));
        assert_eq!(k.source("/Game/Character/Player/Pl97/Animation/AM_nothing"), None);
        assert_eq!(k.matches("pl98 idle", 10).len(), 1);
        assert_eq!(k.matches("am_", 2).len(), 2);
    }

    #[test]
    fn row_op_written_and_replaced() {
        let dir = std::env::temp_dir().join(format!("ms-animrow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = Project::open_or_new(&dir).unwrap();
        set_row(&p, "Pl99", "dx900", "/Game/Character/Player/Pl97/Animation/AM_dx005_Demo").unwrap();
        set_row(&p, "Pl99", "dx900", "/Game/Character/Player/Pl97/Animation/AM_dx006_Demo").unwrap();
        let ops = p.montage_ops();
        assert_eq!(ops, vec![MontageOp::Row { table: "/Game/Character/Common/AnimTable/DA_AnimTable_Pl99".into(), key: "dx900".into(), montage: "/Game/Character/Player/Pl97/Animation/AM_dx006_Demo".into() }]);
        assert!(set_row(&p, "Pl99", "", "/Game/x").is_err());
        assert!(set_row(&p, "Pl99", "k", "AM_x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
