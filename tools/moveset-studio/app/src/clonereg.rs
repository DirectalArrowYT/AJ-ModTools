//! Is a Deluxe clone registered? `HeroGame/DeluxeEdition/clones.txt` has one line per clone: `<id> <base fighter number>
//! <Name> <flags...>` (`#` starts a comment). A clone missing from it has no base to fall back on (its DB files and Lua
//! come only from its own pak) and the app finds no base for it. This reads the file, says what it holds for the clone,
//! and suggests the line to add, with the flags copied from a clone with the same base (else the last one). It never
//! writes the file: that sits in the game's folder.

use std::path::{Path, PathBuf};

/// what clones.txt says about clone `id`
#[derive(Debug, PartialEq)]
pub enum Reg {
    /// the line, the base fighter number and the words after the name
    Found { line: String, base: u32, flags: Vec<String> },
    /// no line for the id; the file's lines are still the template for a suggestion
    Missing,
}

fn body(l: &str) -> Vec<&str> {
    l.split('#').next().unwrap_or("").split_whitespace().collect()
}

pub fn find(text: &str, id: u32) -> Reg {
    for l in text.lines() {
        let w = body(l);
        if w.first().and_then(|x| x.parse::<u32>().ok()) == Some(id) {
            return Reg::Found {
                line: l.trim().to_string(),
                base: w.get(1).and_then(|x| x.parse().ok()).unwrap_or(0),
                flags: w.iter().skip(3).map(|s| s.to_string()).collect(),
            };
        }
    }
    Reg::Missing
}

/// the line to add for clone `id` on `base`: `<id> <base> <name> <flags of a clone with that base, else the last clone's>`
pub fn suggest(text: &str, id: u32, base: u32, name: &str) -> String {
    let lines: Vec<Vec<&str>> = text.lines().map(body).filter(|w| w.len() >= 3 && w[0].parse::<u32>().is_ok()).collect();
    let flags: Vec<&str> = lines
        .iter()
        .rev()
        .find(|w| w[1].parse::<u32>().ok() == Some(base))
        .or(lines.last())
        .map(|w| w[3..].to_vec())
        .unwrap_or_default();
    let mut s = format!("{id} {base} {name}");
    for f in flags {
        s.push(' ');
        s.push_str(f);
    }
    s
}

/// a file of HeroGame/DeluxeEdition beside the layer (MS_LAYER) first, then the game's Paks
pub(crate) fn deluxe_file(fm: &crate::import::Fmcli, name: &str) -> Option<PathBuf> {
    [crate::modpaks::mods_dir(fm), crate::roster::paks_dir(&fm.exe)].into_iter().flatten().find_map(|p| {
        let d: PathBuf = match crate::import::hero_game(&p) {
            Some(h) => h.join("DeluxeEdition"),
            None => p.join("HeroGame/DeluxeEdition"),
        };
        d.join(name).is_file().then(|| d.join(name))
    })
}

/// the report of `--clone-check <PlNNN> [<base PlNN> <Name>]`
pub fn check(fm: &crate::import::Fmcli, pl: &str, base: Option<&str>, name: Option<&str>) -> anyhow::Result<String> {
    let id: u32 = pl.strip_prefix("Pl").and_then(|n| n.parse().ok()).ok_or_else(|| anyhow::anyhow!("{pl}: give the clone as PlNNN"))?;
    let Some(path) = deluxe_file(fm, "clones.txt") else {
        return Ok(format!("no HeroGame/DeluxeEdition/clones.txt beside the layer or the game's Paks: {pl} can't be registered here\n"));
    };
    let text = std::fs::read_to_string(&path)?;
    Ok(report(&text, &path, pl, id, base, name))
}

pub fn report(text: &str, path: &Path, pl: &str, id: u32, base: Option<&str>, name: Option<&str>) -> String {
    match find(text, id) {
        Reg::Found { line, base, flags } => format!(
            "{pl} is registered in {}:\n  {line}\n  base Pl{base:02}{}\nexport adds DB/dblist.txt lines for the clone's own copies of DB files itself.\n",
            path.display(),
            if flags.is_empty() { String::new() } else { format!(", flags: {}", flags.join(" ")) }
        ),
        Reg::Missing => {
            let b = base.and_then(|b| b.strip_prefix("Pl")).and_then(|n| n.parse::<u32>().ok());
            match (b, name) {
                (Some(b), Some(n)) => format!("{pl} is not in {}.\nAdd this line (the flags are copied from another clone; check them):\n  {}\n", path.display(), suggest(text, id, b, n)),
                _ => format!("{pl} is not in {}.\nGive its base and name to get the line to add: --clone-check {pl} <PlBase> <Name>\n", path.display()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "# clones\n160 24 AlphaClone a b # first\n161 02 BetaClone c\n\n162 24 GammaClone a b # third\n";

    #[test]
    fn finds_registered_clone() {
        assert_eq!(find(T, 161), Reg::Found { line: "161 02 BetaClone c".into(), base: 2, flags: vec!["c".into()] });
        assert_eq!(find(T, 163), Reg::Missing);
        assert_eq!(find("", 160), Reg::Missing);
    }

    #[test]
    fn suggestion_copies_flags_of_the_same_base() {
        assert_eq!(suggest(T, 170, 24, "Delta"), "170 24 Delta a b");
        assert_eq!(suggest(T, 170, 2, "Delta"), "170 2 Delta c");
        // a base nobody has: the last clone's flags
        assert_eq!(suggest(T, 170, 9, "Delta"), "170 9 Delta a b");
        assert_eq!(suggest("", 170, 9, "Delta"), "170 9 Delta");
        let r = report(T, Path::new("clones.txt"), "Pl170", 170, Some("Pl24"), Some("Delta"));
        assert!(r.contains("170 24 Delta a b"), "{r}");
        assert!(report(T, Path::new("clones.txt"), "Pl170", 170, None, None).contains("--clone-check"));
    }
}
