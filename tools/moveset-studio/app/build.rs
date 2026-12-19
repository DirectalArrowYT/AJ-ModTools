//! Embeds uatool (tools/moveset-studio/uatool, self-contained single file) into Studio when MS_EMBED_UATOOL names
//! one: tools/release-studio.sh builds it per platform and sets this. A plain `cargo build` embeds nothing (no
//! dotnet needed); Studio then finds uatool as before (the UATOOL setting, tools/bin, Setup's Download, PATH).
//! See src/embedded.rs.
use sha2::{Digest, Sha256};
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=MS_EMBED_UATOOL");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("uatool.bin");
    let data = match std::env::var_os("MS_EMBED_UATOOL").filter(|v| !v.is_empty()) {
        None => Vec::new(),
        Some(p) => {
            let p = PathBuf::from(p);
            println!("cargo:rerun-if-changed={}", p.display());
            let data = std::fs::read(&p).unwrap_or_else(|e| panic!("MS_EMBED_UATOOL {}: {e}", p.display()));
            // the right platform's executable: a Windows Studio carries a PE (MZ), any other an ELF
            let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
            let want: &[u8] = if windows { b"MZ" } else { b"\x7fELF" };
            assert!(data.starts_with(want), "MS_EMBED_UATOOL {} is not a {} executable", p.display(), if windows { "Windows" } else { "Linux" });
            data
        }
    };
    let hex: String = if data.is_empty() { String::new() } else { Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect() };
    // only rewrite when it changed, so cargo doesn't rebuild the crate every time
    if std::fs::read(&out).ok().as_deref() != Some(&data[..]) {
        std::fs::write(&out, &data).unwrap();
    }
    println!("cargo:rustc-env=MS_UATOOL_SHA256={hex}");
}
