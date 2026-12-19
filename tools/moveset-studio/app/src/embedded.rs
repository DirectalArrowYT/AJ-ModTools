//! uatool built into Studio. tools/release-studio.sh builds the self-contained uatool (the .NET runtime inside, so
//! no .NET install is needed) for each platform and embeds it with MS_EMBED_UATOOL (build.rs). A plain
//! `cargo build` embeds nothing and Studio finds uatool as before.
//!
//! On first use the copy is unpacked into `<cache>/uatool-<sha256 prefix>/` and checked against the sha256 recorded
//! at build time. Later runs reuse it while it still matches; a missing or changed copy is unpacked again. The
//! UATOOL setting (env or Settings) still wins over it (zen::pick_tool).
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static UATOOL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/uatool.bin"));
const UATOOL_SHA256: &str = env!("MS_UATOOL_SHA256");

/// this build carries uatool
pub fn has_uatool() -> bool {
    !UATOOL.is_empty()
}

/// Studio's cache folder (MS_CACHE, else the platform cache dir)
pub fn cache_dir() -> PathBuf {
    crate::settings::var("MS_CACHE").map(PathBuf::from).unwrap_or_else(|| dirs::cache_dir().unwrap_or_else(|| ".".into()).join("moveset-studio"))
}

/// `data` (sha256 `sha`) as `<dir>/uatool-<sha[..12]>/<exe>`: reused when the file there has that sha256, else
/// (missing, or changed on disk) written again beside it and renamed into place
pub fn unpack(data: &[u8], sha: &str, dir: &Path, exe: &str) -> Result<PathBuf> {
    let sub = dir.join(format!("uatool-{}", &sha[..12.min(sha.len())]));
    let path = sub.join(exe);
    if path.is_file() && std::fs::read(&path).is_ok_and(|b| crate::net::sha256_hex(&b) == sha) {
        return Ok(path);
    }
    std::fs::create_dir_all(&sub).with_context(|| format!("create {}", sub.display()))?;
    let tmp = sub.join(format!("{exe}.part{}", std::process::id()));
    std::fs::write(&tmp, data).with_context(|| format!("write {}", tmp.display()))?;
    crate::net::make_executable(&tmp)?;
    // Windows can't rename over an existing file
    if path.exists() {
        let _ = std::fs::remove_file(&path);
    }
    if let Err(e) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("put {} in place", path.display()));
    }
    // read back: a disk that lies, or another Studio writing at the same time
    let back = std::fs::read(&path).with_context(|| format!("read back {}", path.display()))?;
    anyhow::ensure!(crate::net::sha256_hex(&back) == sha, "{}: checksum mismatch after unpacking", path.display());
    Ok(path)
}

/// the built-in uatool, unpacked (once per run); None when this build has none
pub fn uatool() -> Option<Result<PathBuf>> {
    if !has_uatool() {
        return None;
    }
    static DONE: OnceLock<std::result::Result<PathBuf, String>> = OnceLock::new();
    let exe = if cfg!(windows) { "uatool.exe" } else { "uatool" };
    let r = DONE.get_or_init(|| unpack(UATOOL, UATOOL_SHA256, &cache_dir(), exe).map_err(|e| format!("built-in uatool: {e:#}")));
    Some(r.clone().map_err(anyhow::Error::msg))
}

/// a path that is the built-in uatool's unpacked copy
pub fn is_builtin(p: &Path) -> bool {
    has_uatool() && p.parent().and_then(|d| d.file_name()).is_some_and(|n| n.to_string_lossy() == format!("uatool-{}", &UATOOL_SHA256[..12]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ms-embed-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn unpacks_once_and_reuses_it() {
        let dir = tmpdir("reuse");
        let data = b"\x7fELF fake uatool".to_vec();
        let sha = crate::net::sha256_hex(&data);
        let p = unpack(&data, &sha, &dir, "uatool").unwrap();
        assert_eq!(p, dir.join(format!("uatool-{}", &sha[..12])).join("uatool"));
        assert_eq!(std::fs::read(&p).unwrap(), data);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o111 != 0, "executable");
        }
        // reused: a matching copy isn't rewritten
        let before = std::fs::metadata(&p).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert_eq!(unpack(&data, &sha, &dir, "uatool").unwrap(), p);
        assert_eq!(std::fs::metadata(&p).unwrap().modified().unwrap(), before);
        // nothing left beside it
        assert_eq!(std::fs::read_dir(p.parent().unwrap()).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unpacks_again_when_missing_or_changed() {
        let dir = tmpdir("again");
        let data = b"\x7fELF fake uatool v2".to_vec();
        let sha = crate::net::sha256_hex(&data);
        let p = unpack(&data, &sha, &dir, "uatool").unwrap();
        std::fs::write(&p, b"tampered").unwrap();
        assert_eq!(unpack(&data, &sha, &dir, "uatool").unwrap(), p);
        assert_eq!(std::fs::read(&p).unwrap(), data, "a changed copy is replaced");
        std::fs::remove_file(&p).unwrap();
        unpack(&data, &sha, &dir, "uatool").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), data, "a missing copy is unpacked again");
        // a new build's uatool goes in its own folder
        let data2 = b"\x7fELF other".to_vec();
        let p2 = unpack(&data2, &crate::net::sha256_hex(&data2), &dir, "uatool").unwrap();
        assert_ne!(p2.parent(), p.parent());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_plain_build_has_none() {
        // cargo test builds without MS_EMBED_UATOOL unless a release build set it
        if UATOOL.is_empty() {
            assert!(uatool().is_none() && UATOOL_SHA256.is_empty() && !is_builtin(Path::new("/x/uatool-0123456789ab/uatool")));
        } else {
            assert_eq!(crate::net::sha256_hex(UATOOL), UATOOL_SHA256);
        }
    }
}
