//! UEFormat readers (.uemodel / .ueanim), as written by FModel/CUE4Parse (fmcli `export --mesh ueformat`).
//! Everything stays in UE space: centimetres, Z up, bone-local transforms. Layout notes: tools/anim/uefmt.py.

use anyhow::{bail, Context, Result};
use glam::{Quat, Vec3};
use std::path::Path;

struct R<'a> {
    b: &'a [u8],
    o: usize,
}

impl<'a> R<'a> {
    fn new(b: &'a [u8]) -> Self {
        R { b, o: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.o + n > self.b.len() {
            bail!("unexpected end of data at {}", self.o);
        }
        let v = &self.b[self.o..self.o + n];
        self.o += n;
        Ok(v)
    }
    fn i(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn f(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn fs(&mut self) -> Result<String> {
        let n = self.i()? as usize;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    fn v3(&mut self) -> Result<Vec3> {
        Ok(Vec3::new(self.f()?, self.f()?, self.f()?))
    }
    fn q(&mut self) -> Result<Quat> {
        Ok(Quat::from_xyzw(self.f()?, self.f()?, self.f()?, self.f()?))
    }
    /// (name, payload) chunk
    fn chunk(&mut self) -> Result<(String, R<'a>)> {
        let n = self.fs()?;
        let len = self.i()? as usize;
        Ok((n, R::new(self.take(len)?)))
    }
}

fn body(bytes: &[u8]) -> Result<(String, Vec<u8>)> {
    let mut r = R::new(bytes);
    if r.take(8)? != b"UEFORMAT" {
        bail!("not a UEFormat file");
    }
    let ident = r.fs()?;
    let ver = r.u8()?;
    let _name = r.fs()?;
    if ver >= 10 {
        let _objpath = r.fs()?;
    }
    if r.u8()? != 0 {
        bail!("compressed UEFormat files are not supported yet: export uncompressed");
    }
    Ok((ident, r.b[r.o..].to_vec()))
}

#[derive(Clone, Debug)]
pub struct Bone {
    pub name: String,
    pub parent: i32,
    pub pos: Vec3,
    pub rot: Quat,
    pub scale: Vec3,
}

#[derive(Clone, Debug)]
pub struct Socket {
    pub name: String,
    pub bone: String,
    pub pos: Vec3,
    pub rot: Quat,
}

#[derive(Clone, Debug)]
pub struct Section {
    pub material: String,
    /// material asset path ("" when the slot is empty)
    pub path: String,
    pub first_index: u32,
    pub tris: u32,
}

#[derive(Default)]
pub struct Model {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    /// UV channel 0 (UE convention: v down, same as wgpu)
    pub uvs: Vec<[f32; 2]>,
    /// the first vertex colour set (RGBA bytes), empty when the mesh has none
    pub colors: Vec<[u8; 4]>,
    pub indices: Vec<u32>,
    pub sections: Vec<Section>,
    /// per vertex: up to 4 (bone, weight)
    pub weights: Vec<[(u16, f32); 4]>,
    pub bones: Vec<Bone>,
    pub sockets: Vec<Socket>,
}

fn read_skeleton(mut p: R, m: &mut Model) -> Result<()> {
    for _ in 0..p.i()? {
        let (name, mut c) = p.chunk()?;
        match name.as_str() {
            "BONES" => {
                for _ in 0..c.i()? {
                    m.bones.push(Bone { name: c.fs()?, parent: c.i()?, pos: c.v3()?, rot: c.q()?, scale: c.v3()? });
                }
            }
            "SOCKETS" => {
                for _ in 0..c.i()? {
                    let s = Socket { name: c.fs()?, bone: c.fs()?, pos: c.v3()?, rot: c.q()? };
                    let _scale = c.v3()?;
                    m.sockets.push(s);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub fn read_model(path: &Path) -> Result<Model> {
    let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let (ident, data) = body(&bytes)?;
    if ident != "UEMODEL" {
        bail!("{}: {ident}, not UEMODEL", path.display());
    }
    let mut m = Model::default();
    let mut r = R::new(&data);
    let mut raw_weights: Vec<(u16, u32, f32)> = Vec::new();
    for _ in 0..r.i()? {
        let (name, mut p) = r.chunk()?;
        match name.as_str() {
            "LODS" => {
                let lods = p.i()?;
                if lods < 1 {
                    continue;
                }
                let _lod_name = p.fs()?; // only LOD0
                for _ in 0..p.i()? {
                    let (cn, mut c) = p.chunk()?;
                    let n = c.i()? as usize;
                    match cn.as_str() {
                        "VERTICES" => {
                            for _ in 0..n {
                                m.positions.push(c.v3()?);
                            }
                        }
                        "NORMALS" => {
                            for _ in 0..n {
                                let _w = c.f()?;
                                m.normals.push(c.v3()?);
                            }
                        }
                        "TEXCOORDS" if n > 0 => {
                            // n channels, each: name ("UV0"), count, count vec2; keep the first
                            let _channel = c.fs()?;
                            for _ in 0..c.i()? {
                                m.uvs.push([c.f()?, c.f()?]);
                            }
                        }
                        "VERTEXCOLORS" if n > 0 => {
                            // n sets, each: name ("COL0"), count, count RGBA bytes (FColor::Serialize); keep the first
                            let _set = c.fs()?;
                            for _ in 0..c.i()? {
                                let b = c.take(4)?;
                                m.colors.push([b[0], b[1], b[2], b[3]]);
                            }
                        }
                        "INDICES" => {
                            for _ in 0..n {
                                m.indices.push(c.i()? as u32);
                            }
                        }
                        "MATERIALS" => {
                            for _ in 0..n {
                                let material = c.fs()?;
                                let path = c.fs()?;
                                m.sections.push(Section { material, path, first_index: c.i()? as u32, tris: c.i()? as u32 });
                            }
                        }
                        "WEIGHTS" => {
                            for _ in 0..n {
                                raw_weights.push((c.u16()?, c.i()? as u32, c.f()?));
                            }
                        }
                        _ => {}
                    }
                }
            }
            "SKELETON" => read_skeleton(p, &mut m)?,
            _ => {}
        }
    }
    m.weights = vec![[(0u16, 0f32); 4]; m.positions.len()];
    for (bone, v, w) in raw_weights {
        if let Some(slots) = m.weights.get_mut(v as usize) {
            // keep the 4 largest
            let min = (0..4).min_by(|&a, &b| slots[a].1.total_cmp(&slots[b].1)).unwrap();
            if w > slots[min].1 {
                slots[min] = (bone, w);
            }
        }
    }
    for s in m.weights.iter_mut() {
        let t: f32 = s.iter().map(|x| x.1).sum();
        if t > 0.0 {
            for x in s.iter_mut() {
                x.1 /= t;
            }
        } else {
            s[0] = (0, 1.0);
        }
    }
    if m.uvs.len() != m.positions.len() {
        m.uvs = vec![[0.0; 2]; m.positions.len()];
    }
    if m.normals.len() != m.positions.len() {
        m.normals = vec![Vec3::Z; m.positions.len()];
    }
    Ok(m)
}

#[derive(Clone, Debug, Default)]
pub struct Track {
    pub name: String,
    pub pos: Vec<(i32, Vec3)>,
    pub rot: Vec<(i32, Quat)>,
    pub scl: Vec<(i32, Vec3)>,
}

#[derive(Clone, Debug, Default)]
pub struct Anim {
    pub frames: i32,
    pub fps: f32,
    pub tracks: Vec<Track>,
}

pub fn read_anim(path: &Path) -> Result<Anim> {
    let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let (ident, data) = body(&bytes)?;
    if ident != "UEANIM" {
        bail!("{}: {ident}, not UEANIM", path.display());
    }
    let mut a = Anim { fps: 30.0, ..Default::default() };
    let mut r = R::new(&data);
    for _ in 0..r.i()? {
        let (name, mut p) = r.chunk()?;
        match name.as_str() {
            "METADATA" => {
                a.frames = p.i()?;
                a.fps = p.f()?;
            }
            "TRACKS" => {
                for _ in 0..p.i()? {
                    let mut t = Track { name: p.fs()?, ..Default::default() };
                    for _ in 0..p.i()? {
                        t.pos.push((p.i()?, p.v3()?));
                    }
                    for _ in 0..p.i()? {
                        t.rot.push((p.i()?, p.q()?));
                    }
                    for _ in 0..p.i()? {
                        t.scl.push((p.i()?, p.v3()?));
                    }
                    a.tracks.push(t);
                }
            }
            _ => {}
        }
    }
    Ok(a)
}

fn bracket<T: Copy>(keys: &[(i32, T)], f: f32) -> Option<(T, T, f32)> {
    if keys.is_empty() {
        return None;
    }
    let i = keys.partition_point(|k| (k.0 as f32) <= f);
    if i == 0 {
        return Some((keys[0].1, keys[0].1, 0.0));
    }
    if i >= keys.len() {
        let l = keys[keys.len() - 1].1;
        return Some((l, l, 0.0));
    }
    let (a, b) = (keys[i - 1], keys[i]);
    let t = (f - a.0 as f32) / ((b.0 - a.0).max(1) as f32);
    Some((a.1, b.1, t))
}

impl Track {
    pub fn sample_pos(&self, f: f32) -> Option<Vec3> {
        bracket(&self.pos, f).map(|(a, b, t)| a.lerp(b, t))
    }
    pub fn sample_rot(&self, f: f32) -> Option<Quat> {
        bracket(&self.rot, f).map(|(a, b, t)| a.normalize().slerp(b.normalize(), t))
    }
    pub fn sample_scl(&self, f: f32) -> Option<Vec3> {
        bracket(&self.scl, f).map(|(a, b, t)| a.lerp(b, t))
    }
}
