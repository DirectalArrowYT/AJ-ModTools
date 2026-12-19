//! A material's compiled shaders as AJ cooks them: the shader map of the nearest material up the instance chain that
//! has one, the shader a given vertex factory and pass uses, and the uniform expression set that fills the material's
//! constant buffer.

use crate::dxbc;
use crate::import::{self, Fmcli};
use anyhow::{Context, Result};
use serde_json::Value;
use std::path::PathBuf;

pub struct MaterialChain {
    /// material path -> its export's properties, from the instance up to the master
    pub chain: Vec<(String, Value)>,
    /// index in `chain` of the material whose shader map is used
    pub map_at: usize,
    pub shader_map: Value,
}

fn load_json(fm: &Fmcli, path: &str) -> Result<Vec<Value>> {
    let j = import::effect_json(fm, path)?;
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&j)?)?;
    Ok(v.as_array().cloned().unwrap_or_default())
}

fn strip(p: &str) -> String {
    p.rsplit_once('.').map(|x| x.0).unwrap_or(p).to_string()
}

pub fn material_chain(fm: &Fmcli, path: &str) -> Result<MaterialChain> {
    let mut chain = Vec::new();
    let mut map: Option<(usize, Value)> = None;
    let mut p = strip(path);
    for _ in 0..8 {
        let ex = load_json(fm, &p).with_context(|| format!("{p}: json"))?;
        let o = ex
            .iter()
            .find(|o| o["Type"].as_str().is_some_and(|t| t.starts_with("Material")))
            .with_context(|| format!("{p}: no material export"))?;
        if map.is_none() {
            let sm = ex.iter().find_map(|x| {
                x["LoadedMaterialResources"].as_array()?.iter().find(|r| r["LoadedShaderMap"]["Code"]["ShaderEntries"].as_array().is_some_and(|a| !a.is_empty()))
            });
            if let Some(r) = sm {
                map = Some((chain.len(), r["LoadedShaderMap"].clone()));
            }
        }
        let parent = o["Properties"]["Parent"]["ObjectPath"].as_str().map(strip);
        let mut props = o["Properties"].clone();
        // a cooked material keeps its texture references in CachedExpressionData beside its properties (the
        // uniform expression set's TextureIndex points into that list): read them as if they were a property
        let refs = &o["CachedExpressionData"]["ReferencedTextures"];
        if props.get("ReferencedTextures").is_none() && refs.is_array() {
            if let Some(m) = props.as_object_mut() {
                m.insert("ReferencedTextures".into(), refs.clone());
            }
        }
        chain.push((p.clone(), props));
        match parent {
            Some(par) if !par.is_empty() => p = par,
            _ => break,
        }
    }
    let (map_at, shader_map) = map.context("no shader map up the chain")?;
    Ok(MaterialChain { chain, map_at, shader_map })
}

impl MaterialChain {
    pub fn expressions(&self) -> &Value {
        &self.shader_map["Content"]["MaterialCompilationOutput"]["UniformExpressionSet"]
    }

    /// shader resource index for a vertex factory and shader type
    pub fn resource_index(&self, vf: &str, ty: &str) -> Option<usize> {
        let m = self.shader_map["Content"]["OrderedMeshShaderMaps"].as_array()?.iter().find(|m| m["VertexFactoryTypeName"] == vf)?;
        let types = m["ShaderTypes"].as_array()?;
        let k = types.iter().position(|t| t == ty)?;
        m["Shaders"].get(k)?["ResourceIndex"].as_u64().map(|x| x as usize)
    }

    pub fn shader(&self, index: usize, oodle: Option<&std::path::Path>) -> Result<(dxbc::Shader, ResourceTable)> {
        let e = &self.shader_map["Code"]["ShaderEntries"][index];
        let code = base64(e["Code"].as_str().context("shader entry: no code")?)?;
        let size = e["UncompressedSize"].as_u64().context("UncompressedSize")? as usize;
        let raw = dxbc::unpack(&code, size, oodle)?;
        Ok((dxbc::parse(dxbc::find_dxbc(&raw)?)?, ResourceTable::read(&raw).unwrap_or_default()))
    }

    pub fn property(&self, key: &str) -> Option<&Value> {
        self.chain.iter().map(|(_, p)| &p[key]).find(|v| !v.is_null())
    }
}

/// the names CUE4Parse's Oodle library goes by: Windows, the Linux fmcli build, Epic's own Linux core
pub const OODLE_NAMES: [&str; 5] =
    ["oodle-data-shared.dll", "liboodle-data-shared.so", "oodle-data-shared.so", "liboo2corelinux64.so.9", "liboo2corelinux64.so"];

/// the Oodle library: MS_OODLE, else next to fmcli (CUE4Parse ships it), else next to Studio. Without it no
/// cooked shader decompresses and every effect material draws with the stand-in. The Linux fmcli ships
/// `liboodle-data-shared.so`, a name this lookup missed, so Linux drew stand-ins where Windows ran the
/// game's shaders.
pub fn oodle_path(fm: &Fmcli) -> Option<PathBuf> {
    if let Some(p) = crate::settings::var("MS_OODLE") {
        return Some(p.into());
    }
    let studio = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_path_buf()));
    let own = crate::settings::tool_dir();
    oodle_in(fm.exe.parent().into_iter().chain(studio.as_deref()).chain([own.as_path()]))
}

/// the first Oodle library in these folders
pub fn oodle_in<'a>(dirs: impl IntoIterator<Item = &'a std::path::Path>) -> Option<PathBuf> {
    dirs.into_iter().flat_map(|d| OODLE_NAMES.iter().map(move |n| d.join(n))).find(|p| p.is_file())
}

pub fn base64(s: &str) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => anyhow::bail!("base64: bad byte {c}"),
        } as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

/// UE's FShaderResourceTable at the head of a D3D shader's code: which uniform buffer member each register binds
#[derive(Default, Debug)]
pub struct ResourceTable {
    pub bits: u32,
    /// (uniform buffer slot, resource index in that buffer, register)
    pub srvs: Vec<(u32, u32, u32)>,
    pub samplers: Vec<(u32, u32, u32)>,
    pub uavs: Vec<(u32, u32, u32)>,
    pub layout_hashes: Vec<u32>,
    pub textures: Vec<(u32, u32, u32)>,
}

impl ResourceTable {
    fn read(b: &[u8]) -> Option<ResourceTable> {
        let mut at = 0usize;
        let mut u = || -> Option<u32> {
            let v = u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?);
            at += 4;
            Some(v)
        };
        let bits = u()?;
        let mut arrays = Vec::new();
        for _ in 0..5 {
            let n = u()? as usize;
            if n > 4096 {
                return None;
            }
            arrays.push((0..n).map(|_| u()).collect::<Option<Vec<u32>>>()?);
        }
        let e = |v: &Vec<u32>| v.iter().map(|&d| (d >> 24 & 0xFF, d >> 8 & 0xFFFF, d & 0xFF)).collect();
        Some(ResourceTable {
            bits,
            srvs: e(&arrays[0]),
            samplers: e(&arrays[1]),
            uavs: e(&arrays[2]),
            layout_hashes: arrays[3].clone(),
            textures: e(&arrays[4]),
        })
    }
}

#[cfg(test)]
mod oodle_tests {
    #[test]
    fn finds_the_linux_fmcli_oodle_name() {
        let d = std::env::temp_dir().join(format!("ms-oodle-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(super::oodle_in([d.as_path()]), None);
        // the Linux fmcli build ships this name (the old lookup missed it: every material drew the stand-in)
        std::fs::write(d.join("liboodle-data-shared.so"), b"").unwrap();
        assert_eq!(super::oodle_in([d.as_path()]), Some(d.join("liboodle-data-shared.so")));
        // the Windows name wins when both are there
        std::fs::write(d.join("oodle-data-shared.dll"), b"").unwrap();
        assert_eq!(super::oodle_in([d.as_path()]), Some(d.join("oodle-data-shared.dll")));
        let _ = std::fs::remove_dir_all(&d);
    }
}
