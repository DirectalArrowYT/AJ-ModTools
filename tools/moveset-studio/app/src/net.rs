//! Downloads for Settings > Setup and Settings > Updates: one small HTTP client (ureq, no token, no cookies), the
//! sha256 check and the archive unpacking. Nothing else in Studio talks to the network.
use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// the biggest download accepted (a Studio release or a helper tool)
const MAX_BYTES: u64 = 512 << 20;

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(60))
        .user_agent(concat!("moveset-studio/", env!("CARGO_PKG_VERSION")))
        .build()
}

fn get(url: &str, accept: &str) -> Result<ureq::Response> {
    if !url.starts_with("https://") {
        bail!("refusing a non-https URL: {url}");
    }
    match agent().get(url).set("Accept", accept).call() {
        Ok(r) => Ok(r),
        Err(ureq::Error::Status(404, _)) => bail!("not found (404): {url}"),
        Err(ureq::Error::Status(403, r)) if r.header("x-ratelimit-remaining") == Some("0") => {
            bail!("GitHub's rate limit for checks without a login is used up; try again in an hour")
        }
        Err(ureq::Error::Status(code, r)) => bail!("{url}: HTTP {code} {}", r.status_text()),
        Err(ureq::Error::Transport(t)) => {
            let host = url.trim_start_matches("https://").split('/').next().unwrap_or(url);
            bail!("can't reach {host}: are you offline? ({t})")
        }
    }
}

/// a JSON document (the GitHub API)
pub fn get_json(url: &str) -> Result<serde_json::Value> {
    let r = get(url, "application/vnd.github+json")?;
    let mut s = String::new();
    r.into_reader().take(16 << 20).read_to_string(&mut s).with_context(|| format!("read {url}"))?;
    serde_json::from_str(&s).with_context(|| format!("{url}: not JSON"))
}

/// a file's bytes (follows GitHub's redirect to its download host)
pub fn get_bytes(url: &str) -> Result<Vec<u8>> {
    let r = get(url, "application/octet-stream")?;
    let mut v = Vec::new();
    r.into_reader().take(MAX_BYTES + 1).read_to_end(&mut v).with_context(|| format!("download {url}"))?;
    if v.len() as u64 > MAX_BYTES {
        bail!("{url}: bigger than {} MB, refused", MAX_BYTES >> 20);
    }
    Ok(v)
}

pub fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// a 64-digit hex sha256
pub fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn check_sha256(data: &[u8], want: &str, what: &str) -> Result<()> {
    let got = sha256_hex(data);
    if !got.eq_ignore_ascii_case(want.trim()) {
        bail!("{what}: checksum mismatch (expected {}, got {got}); the download was thrown away", want.trim());
    }
    Ok(())
}

fn is_tar_gz(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".tar.gz") || n.ends_with(".tgz")
}

fn is_tar_xz(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".tar.xz") || n.ends_with(".txz")
}

/// a .tar.gz / .tar.xz as a tar reader
fn tar_of<'a>(name: &str, data: &'a [u8]) -> Result<tar::Archive<Box<dyn Read + 'a>>> {
    let r: Box<dyn Read + 'a> = if is_tar_xz(name) {
        let mut out = Vec::new();
        lzma_rs::xz_decompress(&mut std::io::BufReader::new(data), &mut out).map_err(|e| anyhow::anyhow!("{name}: not an xz file ({e:?})"))?;
        Box::new(std::io::Cursor::new(out))
    } else {
        Box::new(flate2::read::GzDecoder::new(data))
    };
    Ok(tar::Archive::new(r))
}

fn is_zip(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".zip")
}

/// one file of a .zip / .tar.gz by its base name (the first match at any depth)
pub fn read_member(archive_name: &str, data: &[u8], member: &str) -> Result<Vec<u8>> {
    let base = |p: &str| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string();
    if is_zip(archive_name) {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(data)).context("not a zip")?;
        for i in 0..z.len() {
            let mut f = z.by_index(i)?;
            if f.is_file() && base(f.name()) == member {
                let mut v = Vec::new();
                f.read_to_end(&mut v)?;
                return Ok(v);
            }
        }
    } else if is_tar_gz(archive_name) || is_tar_xz(archive_name) {
        let mut t = tar_of(archive_name, data)?;
        for e in t.entries().context("not a tar archive")? {
            let mut e = e?;
            if e.header().entry_type().is_file() && base(&e.path()?.to_string_lossy()) == member {
                let mut v = Vec::new();
                e.read_to_end(&mut v)?;
                return Ok(v);
            }
        }
    } else {
        bail!("{archive_name}: not a .zip, .tar.gz or .tar.xz");
    }
    bail!("{archive_name} has no {member}")
}

/// a downloaded helper into `dest` (emptied first): unpacked when it is a .zip / .tar.gz / .tar.xz, else written
/// as `exe_name`
pub fn unpack_into(name: &str, data: &[u8], dest: &Path, exe_name: &str) -> Result<()> {
    if dest.exists() {
        std::fs::remove_dir_all(dest).with_context(|| format!("clear {}", dest.display()))?;
    }
    std::fs::create_dir_all(dest)?;
    if is_zip(name) {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(data)).context("not a zip")?;
        for i in 0..z.len() {
            let mut f = z.by_index(i)?;
            // enclosed_name: no absolute paths or `..` out of dest
            let Some(rel) = f.enclosed_name() else { continue };
            let out = dest.join(rel);
            if f.is_dir() {
                std::fs::create_dir_all(&out)?;
                continue;
            }
            if let Some(p) = out.parent() {
                std::fs::create_dir_all(p)?;
            }
            let mut v = Vec::new();
            f.read_to_end(&mut v)?;
            std::fs::write(&out, v)?;
            #[cfg(unix)]
            if let Some(m) = f.unix_mode() {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&out, std::fs::Permissions::from_mode(m & 0o777))?;
            }
        }
    } else if is_tar_gz(name) || is_tar_xz(name) {
        let mut t = tar_of(name, data)?;
        for e in t.entries().context("not a tar archive")? {
            // unpack_in skips entries that would land outside dest
            e?.unpack_in(dest)?;
        }
    } else {
        std::fs::write(dest.join(exe_name), data)?;
        make_executable(&dest.join(exe_name))?;
    }
    Ok(())
}

/// the first file called `name` under `dir` (depth-first, a few levels)
pub fn find_file(dir: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    let p = dir.join(name);
    if p.is_file() {
        return Some(p);
    }
    if depth == 0 {
        return None;
    }
    let mut subs: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    subs.sort();
    subs.iter().find_map(|d| find_file(d, name, depth - 1))
}

pub fn make_executable(_p: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perm = std::fs::metadata(_p)?.permissions();
        perm.set_mode(perm.mode() | 0o755);
        std::fs::set_permissions(_p, perm)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_of_abc() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(check_sha256(b"abc", "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD", "x").is_ok());
        assert!(check_sha256(b"abd", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", "x").is_err());
        assert!(is_sha256(&sha256_hex(b"")) && !is_sha256("TODO"));
    }

    #[test]
    fn reads_a_member_of_both_archive_kinds() {
        let mut zbuf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut zbuf);
            z.start_file("moveset-studio.exe", zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, b"win exe").unwrap();
            z.finish().unwrap();
        }
        assert_eq!(read_member("a.zip", zbuf.get_ref(), "moveset-studio.exe").unwrap(), b"win exe");
        assert!(read_member("a.zip", zbuf.get_ref(), "moveset-studio").is_err());

        let mut tbuf = Vec::new();
        {
            let gz = flate2::write::GzEncoder::new(&mut tbuf, flate2::Compression::fast());
            let mut t = tar::Builder::new(gz);
            let mut h = tar::Header::new_gnu();
            h.set_size(9);
            h.set_mode(0o755);
            h.set_cksum();
            t.append_data(&mut h, "moveset-studio", &b"linux exe"[..]).unwrap();
            t.into_inner().unwrap().finish().unwrap();
        }
        assert_eq!(read_member("a.tar.gz", &tbuf, "moveset-studio").unwrap(), b"linux exe");
        // the same tar, xz-compressed (retoc's Linux release)
        let mut raw = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&tbuf[..]), &mut raw).unwrap();
        let mut xz = Vec::new();
        lzma_rs::xz_compress(&mut &raw[..], &mut xz).unwrap();
        assert_eq!(read_member("retoc.tar.xz", &xz, "moveset-studio").unwrap(), b"linux exe");
        assert!(read_member("a.7z", &tbuf, "moveset-studio").is_err());
    }
}
