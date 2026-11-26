//! Byte-pattern (signature) scanner for the exe's code.
//!
//! A pattern is hex bytes with `??` (or `?`) for "any byte", for example `48 8B 05 ?? ?? ?? ?? 48 8B 0C C8`.
//! Put wildcards over anything that changes between builds: rip-relative displacements, call targets,
//! stack offsets. Keep the opcodes and register bytes.

use std::collections::HashMap;

use crate::mem::{base, rd, sections};

pub struct Pattern {
    bytes: Vec<Option<u8>>,
}

impl Pattern {
    pub fn parse(s: &str) -> Result<Pattern, String> {
        let bytes = s
            .split_whitespace()
            .map(|t| match t {
                "?" | "??" => Ok(None),
                _ => u8::from_str_radix(t, 16).map(Some).map_err(|_| format!("bad pattern byte '{t}'")),
            })
            .collect::<Result<Vec<_>, _>>()?;
        if bytes.first().copied().flatten().is_none() {
            return Err("a pattern must start with a fixed byte".into());
        }
        Ok(Pattern { bytes })
    }

    fn matches(&self, hay: &[u8]) -> bool {
        hay.len() >= self.bytes.len() && self.bytes.iter().zip(hay).all(|(p, b)| p.is_none_or(|p| p == *b))
    }
}

/// Every match of `pat` in `[start, start + len)`, up to `max` results.
///
/// # Safety
/// The whole range must be readable.
pub unsafe fn find_in(start: usize, len: usize, pat: &Pattern, max: usize) -> Vec<usize> {
    let hay = std::slice::from_raw_parts(start as *const u8, len);
    let first = pat.bytes[0].unwrap_or(0);
    let n = pat.bytes.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i + n <= hay.len() {
        match hay[i..hay.len() - n + 1].iter().position(|&b| b == first) {
            None => break,
            Some(k) => {
                i += k;
                if pat.matches(&hay[i..i + n]) {
                    out.push(start + i);
                    if out.len() >= max {
                        break;
                    }
                }
                i += 1;
            }
        }
    }
    out
}

/// Every match of `sig` in the exe's executable sections.
pub fn find_code(sig: &str, max: usize) -> Result<Vec<usize>, String> {
    let pat = Pattern::parse(sig)?;
    let mut out = Vec::new();
    unsafe {
        for s in sections(base()).iter().filter(|s| s.executable) {
            out.extend(find_in(s.start, s.size, &pat, max - out.len()));
            if out.len() >= max {
                break;
            }
        }
    }
    Ok(out)
}

/// Target of a rip-relative operand: `insn + len + disp32`, with the disp32 at `insn + disp_at`.
/// For `48 8B 05 xx xx xx xx` (mov rax, [rip+x]) use `disp_at = 3, len = 7`.
/// For `E8 xx xx xx xx` (call) use `disp_at = 1, len = 5`.
///
/// # Safety
/// `insn` must point at readable code.
pub unsafe fn rip_target(insn: usize, disp_at: usize, len: usize) -> usize {
    (insn as isize + len as isize + rd::<i32>(insn + disp_at) as isize) as usize
}

/// Scan for `sig`, resolve the rip-relative operand of every hit, and return the target most hits agree on.
///
/// Many engine globals are read from hundreds of places with the same instruction sequence, so a short
/// pattern can hit a lot. Voting keeps a few unrelated hits from winning. It fails if fewer than
/// `min_share` (0.0 - 1.0) of the hits agree.
pub fn resolve_voted(sig: &str, disp_at: usize, len: usize, min_share: f32) -> Result<usize, String> {
    let hits = find_code(sig, 4096)?;
    if hits.is_empty() {
        return Err("pattern not found".into());
    }
    let mut votes: HashMap<usize, usize> = HashMap::new();
    for &h in &hits {
        *votes.entry(unsafe { rip_target(h, disp_at, len) }).or_default() += 1;
    }
    let (best, n) = votes.into_iter().max_by_key(|&(_, n)| n).unwrap_or((0, 0));
    if (n as f32) < hits.len() as f32 * min_share {
        return Err(format!("{} hits but only {n} agree", hits.len()));
    }
    Ok(best)
}

/// Scan for `sig` and require exactly one hit. Use this for function prologues.
pub fn find_unique(sig: &str) -> Result<usize, String> {
    match find_code(sig, 2)?.as_slice() {
        [one] => Ok(*one),
        [] => Err("pattern not found".into()),
        _ => Err("pattern is not unique".into()),
    }
}
