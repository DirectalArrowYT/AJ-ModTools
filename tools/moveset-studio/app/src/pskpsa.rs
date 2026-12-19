//! ActorX .psk (mesh + skeleton) and .psa (animations) for the Blender PSK/PSA add-on, written from the models and clips
//! Studio already loads (fmcli UEFormat cache), and read back.
//!
//! Byte layout as in psk-psa-py 0.0.4 (the parser io_scene_psk_psa uses; `psk/data.py`, `psa/data.py`,
//! `shared/data.py`), which is the UE Viewer / CUE4Parse ActorX layout:
//! - chunk header (32 bytes): `char id[20]`, `i32 type_flag` (1999801), `i32 data_size`, `i32 data_count`
//! - PNTS0000 point: `f32 x, y, z` (12)
//! - VTXW0000 wedge: `u32 point_index, f32 u, f32 v, u8 material, i8 reserved, i16 pad` (16). The add-on masks the
//!   point index to 16 bits when there are <= 65536 points, so the upper half must be the real index or 0
//! - FACE0000 face: `u16 wedge[3], u8 material, u8 aux_material, i32 smoothing_groups` (12, natural alignment);
//!   FACE3200 (more than 65536 wedges): `u32 wedge[3], u8, u8, i32`, packed (18)
//! - MATT0000 material: `char name[64], i32 texture_index, poly_flags, aux_material, aux_flags, lod_bias, lod_style` (88)
//! - REFSKELT / BONENAMES bone: `char name[64], i32 flags, children_count, parent_index, quat (x, y, z, w),
//!   vec3 location, f32 length, vec3 size` (120); the root is bone 0 with parent_index 0
//! - RAWWEIGHTS: `f32 weight, i32 point_index, i32 bone_index` (12)
//! - VERTEXCOLOR: RGBA bytes per wedge; VTXNORMS: vec3 per point
//! - ANIMINFO sequence: `char name[64], char group[64], i32 bone_count, root_include, compression_style, key_quotum,
//!   f32 key_reduction, track_time, fps, i32 start_bone, frame_start_index, frame_count` (168)
//! - ANIMKEYS key: `vec3 location, quat rotation, f32 time` (32), frame-major (frame f, bone b at f * bones + b);
//!   SCALEKEYS: `vec3 scale, f32 time` (16), one per key (the add-on fork reads them)
//!
//! Space (as tools/anim/uefmt.py and FModel's ActorX export): PSK/PSA space is UE space with Y mirrored. Positions
//! are (x, -y, z); rotations are (qx, -qy, qz, qw), and the root bone's is also conjugated: (-qx, qy, -qz, qw).
//! Centimetres, as the game. The add-on reverses each face's wedge order on import; `psk_bytes` picks the stored
//! order from the mesh's own normals, so faces come out facing the way the normals do.

use crate::skel::Skeleton;
use crate::ueformat::{Anim, Model, Track};
use anyhow::{bail, Context, Result};
use glam::{Mat4, Quat, Vec3};
use std::collections::HashMap;
use std::path::Path;

pub const TYPE_FLAG: i32 = 1999801;

fn ue_pos(v: Vec3) -> Vec3 {
    Vec3::new(v.x, -v.y, v.z)
}

fn ue_rot(q: Quat, root: bool) -> Quat {
    if root {
        Quat::from_xyzw(-q.x, q.y, -q.z, q.w)
    } else {
        Quat::from_xyzw(q.x, -q.y, q.z, q.w)
    }
}

/// PSK/PSA -> UE (the mapping is its own inverse)
pub fn px_pos(v: Vec3) -> Vec3 {
    ue_pos(v)
}
pub fn px_rot(q: Quat, root: bool) -> Quat {
    ue_rot(q, root)
}

struct W(Vec<u8>);

impl W {
    fn chunk(&mut self, id: &str, size: usize, count: usize) {
        let mut n = [0u8; 20];
        n[..id.len().min(20)].copy_from_slice(&id.as_bytes()[..id.len().min(20)]);
        self.0.extend_from_slice(&n);
        self.i(TYPE_FLAG);
        self.i(size as i32);
        self.i(count as i32);
    }
    fn i(&mut self, v: i32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn v3(&mut self, v: Vec3) {
        self.f(v.x);
        self.f(v.y);
        self.f(v.z);
    }
    fn q(&mut self, q: Quat) {
        self.f(q.x);
        self.f(q.y);
        self.f(q.z);
        self.f(q.w);
    }
    fn name(&mut self, s: &str, n: usize) {
        let mut b = vec![0u8; n];
        // keep a terminating 0, and cut on a char boundary
        let mut end = s.len().min(n - 1);
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        b[..end].copy_from_slice(&s.as_bytes()[..end]);
        self.0.extend_from_slice(&b);
    }
    fn bone(&mut self, name: &str, children: i32, parent: i32, rot: Quat, pos: Vec3) {
        self.name(name, 64);
        self.i(0);
        self.i(children);
        self.i(parent);
        self.q(rot);
        self.v3(pos);
        self.f(0.0);
        self.v3(Vec3::ZERO);
    }
}

/// what a .psk holds
#[derive(Debug, Default, Clone, PartialEq)]
pub struct PskStats {
    pub points: usize,
    pub wedges: usize,
    pub faces: usize,
    pub materials: usize,
    pub bones: usize,
    pub weights: usize,
    /// faces stored in UE's index order (else its second and third corners swapped)
    pub ue_order: bool,
}

fn children_counts(parents: &[i32]) -> Vec<i32> {
    let mut c = vec![0; parents.len()];
    for (i, &p) in parents.iter().enumerate() {
        if i > 0 && p >= 0 && (p as usize) < parents.len() {
            c[p as usize] += 1;
        }
    }
    c
}

/// ActorX parent: the root (and any bone without a valid earlier parent) is 0
fn px_parent(i: usize, p: i32) -> i32 {
    if i == 0 || p < 0 || p as usize >= i {
        0
    } else {
        p
    }
}

/// the mesh's face orientation in UE index order: > 0 when (b - a) x (c - a) points along the vertex normals
fn winding(m: &Model) -> f32 {
    let mut s = 0.0;
    for t in m.indices.chunks_exact(3) {
        let (Some(a), Some(b), Some(c)) = (m.positions.get(t[0] as usize), m.positions.get(t[1] as usize), m.positions.get(t[2] as usize)) else {
            continue;
        };
        let n: Vec3 = t.iter().filter_map(|&i| m.normals.get(i as usize)).copied().sum();
        let d = (*b - *a).cross(*c - *a).dot(n);
        if d.is_finite() {
            s += d.signum();
        }
    }
    s
}

/// a section's material as ActorX exporters name it: the material asset's name (what the add-on's FModel material
/// setup looks up), else the slot name
fn material_name(s: &crate::ueformat::Section, slot: Option<&String>) -> String {
    let asset = s.path.rsplit('/').next().unwrap_or("").split('.').next().unwrap_or("");
    [asset, s.material.as_str(), slot.map(|x| x.as_str()).unwrap_or("")].into_iter().find(|n| !n.is_empty() && *n != "None").unwrap_or("None").to_string()
}

/// a .psk of the model: bind-pose mesh, its skeleton, UV0, the first vertex colour set, normals, materials (one per
/// section) and weights (the cache keeps the 4 largest per vertex, normalised)
pub fn psk_bytes(m: &Model) -> Result<(Vec<u8>, PskStats)> {
    psk_bytes_slots(m, &[])
}

/// `slots`: the mesh's material slot names (`slot_names`), used for sections the cache has no material for
pub fn psk_bytes_slots(m: &Model, slots: &[String]) -> Result<(Vec<u8>, PskStats)> {
    if m.bones.is_empty() {
        bail!("the model has no skeleton");
    }
    if m.sections.len() > 256 {
        bail!("{} material sections: a .psk holds at most 256", m.sections.len());
    }
    // points: vertices welded where position, normal and weights are the same (UE splits vertices at UV seams; Blender
    // gets one connected mesh, and hard edges stay split)
    let mut point_of = vec![0u32; m.positions.len()];
    let mut points: Vec<usize> = Vec::new();
    let mut seen: HashMap<Vec<u32>, u32> = HashMap::new();
    for (v, p) in m.positions.iter().enumerate() {
        let n = m.normals.get(v).copied().unwrap_or(Vec3::Z);
        let mut key: Vec<u32> = [p.x, p.y, p.z, n.x, n.y, n.z].iter().map(|x| x.to_bits()).collect();
        if let Some(w) = m.weights.get(v) {
            for (b, x) in w {
                if *x > 0.0 {
                    key.push(*b as u32);
                    key.push(x.to_bits());
                }
            }
        }
        let next = points.len() as u32;
        let id = *seen.entry(key).or_insert(next);
        if id == next {
            points.push(v);
        }
        point_of[v] = id;
    }
    // material per triangle (sections cover index ranges)
    let ntri = m.indices.len() / 3;
    let mut tri_mat = vec![0u8; ntri];
    for (si, s) in m.sections.iter().enumerate() {
        let t0 = s.first_index as usize / 3;
        for t in t0..(t0 + s.tris as usize).min(ntri) {
            tri_mat[t] = si as u8;
        }
    }
    // wedges: one per (vertex, material)
    let mut wedge_of: HashMap<(u32, u8), u32> = HashMap::new();
    let mut wedges: Vec<(u32, u8)> = Vec::new();
    let mut faces: Vec<([u32; 3], u8)> = Vec::with_capacity(ntri);
    let ue_order = winding(m) >= 0.0;
    for (t, idx) in m.indices.chunks_exact(3).enumerate() {
        if idx.iter().any(|&i| i as usize >= m.positions.len()) {
            bail!("triangle {t} names a vertex past the {} the mesh has", m.positions.len());
        }
        let mat = tri_mat[t];
        let mut w = [0u32; 3];
        for (k, &v) in idx.iter().enumerate() {
            let next = wedges.len() as u32;
            w[k] = *wedge_of.entry((v, mat)).or_insert(next);
            if w[k] == next {
                wedges.push((v, mat));
            }
        }
        faces.push((if ue_order { w } else { [w[0], w[2], w[1]] }, mat));
    }

    let mut o = W(Vec::new());
    o.chunk("ACTRHEAD", 0, 0);
    o.chunk("PNTS0000", 12, points.len());
    for &v in &points {
        o.v3(ue_pos(m.positions[v]));
    }
    o.chunk("VTXW0000", 16, wedges.len());
    for &(v, mat) in &wedges {
        let uv = m.uvs.get(v as usize).copied().unwrap_or([0.0; 2]);
        o.u(point_of[v as usize]);
        o.f(uv[0]);
        o.f(uv[1]);
        o.0.extend_from_slice(&[mat, 0, 0, 0]);
    }
    if wedges.len() <= 65536 {
        o.chunk("FACE0000", 12, faces.len());
        for (w, mat) in &faces {
            for &x in w {
                o.u16(x as u16);
            }
            o.0.extend_from_slice(&[*mat, 0]);
            o.i(0);
        }
    } else {
        o.chunk("FACE3200", 18, faces.len());
        for (w, mat) in &faces {
            for &x in w {
                o.u(x);
            }
            o.0.extend_from_slice(&[*mat, 0]);
            o.i(0);
        }
    }
    let mats: Vec<String> = if m.sections.is_empty() { vec!["None".into()] } else { m.sections.iter().enumerate().map(|(i, s)| material_name(s, slots.get(i))).collect() };
    o.chunk("MATT0000", 88, mats.len());
    for (i, n) in mats.iter().enumerate() {
        o.name(if n.is_empty() { "None" } else { n }, 64);
        o.i(i as i32);
        for _ in 0..5 {
            o.i(0);
        }
    }
    let parents: Vec<i32> = m.bones.iter().map(|b| b.parent).collect();
    let kids = children_counts(&parents);
    o.chunk("REFSKELT", 120, m.bones.len());
    for (i, b) in m.bones.iter().enumerate() {
        o.bone(&b.name, kids[i], px_parent(i, b.parent), ue_rot(b.rot.normalize(), i == 0), ue_pos(b.pos));
    }
    let mut weights: Vec<(f32, u32, u32)> = Vec::new();
    for (pi, &v) in points.iter().enumerate() {
        for &(b, w) in m.weights.get(v).map(|x| x.as_slice()).unwrap_or(&[]) {
            if w > 0.0 && (b as usize) < m.bones.len() {
                weights.push((w, pi as u32, b as u32));
            }
        }
    }
    o.chunk("RAWWEIGHTS", 12, weights.len());
    for &(w, p, b) in &weights {
        o.f(w);
        o.u(p);
        o.u(b);
    }
    if m.colors.len() == m.positions.len() && !m.colors.is_empty() {
        o.chunk("VERTEXCOLOR", 4, wedges.len());
        for &(v, _) in &wedges {
            o.0.extend_from_slice(&m.colors[v as usize]);
        }
    }
    if m.normals.len() == m.positions.len() {
        o.chunk("VTXNORMS", 12, points.len());
        for &v in &points {
            o.v3(ue_pos(m.normals[v]));
        }
    }
    let stats = PskStats { points: points.len(), wedges: wedges.len(), faces: faces.len(), materials: mats.len(), bones: m.bones.len(), weights: weights.len(), ue_order };
    Ok((o.0, stats))
}

pub fn write_psk(m: &Model, slots: &[String], path: &Path) -> Result<PskStats> {
    let (b, s) = psk_bytes_slots(m, slots)?;
    write(path, &b)?;
    Ok(s)
}

fn write(path: &Path, b: &[u8]) -> Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).with_context(|| format!("create {}", d.display()))?;
    }
    std::fs::write(path, b).with_context(|| format!("write {}", path.display()))
}

/// one PSA sequence: every bone keyed every frame, UE space, bone-local, in the skeleton's bone order
#[derive(Clone, Debug)]
pub struct Sequence {
    pub name: String,
    pub fps: f32,
    pub frames: usize,
    /// frame-major: (frame * bones + bone) -> (scale, rotation, translation)
    pub keys: Vec<(Vec3, Quat, Vec3)>,
}

/// the clip as Studio shows it on this skeleton (`Skeleton::pose`: constant translations from the mesh's skeleton,
/// unkeyed bones at rest), baked per frame, so the PSA plays in Blender as in the viewport, on the .psk's rest.
/// Joint helpers (`*_EX`) the clip doesn't key stay at rest instead of the motion Studio drives them with: the AJ fork
/// of the add-on drives them from their joints by the same rules (rig "Follow Joints"), and turns that off for an
/// action that keys them (`action_keys_joint_helpers`), which would leave them on the old motion after an edit
pub fn sequence(sk: &Skeleton, a: &Anim, name: &str) -> Sequence {
    let map = sk.track_map(a);
    let last_key = a.tracks.iter().flat_map(|t| t.pos.iter().map(|k| k.0).chain(t.rot.iter().map(|k| k.0)).chain(t.scl.iter().map(|k| k.0))).max().unwrap_or(0);
    let frames = (a.frames.max(last_key + 1)).max(1) as usize;
    let nb = sk.names.len();
    let driven: Vec<usize> = sk.helpers.iter().filter(|h| map[h.bone].is_none_or(|t| a.tracks[t].rot.len() <= 1)).map(|h| h.bone).collect();
    let mut keys = Vec::with_capacity(frames * nb);
    for f in 0..frames {
        let g = sk.pose(Some((a, &map)), f as f32);
        for i in 0..nb {
            let p = sk.parents[i];
            let l: Mat4 = if driven.contains(&i) {
                sk.bind_local[i]
            } else if p >= 0 && (p as usize) < i {
                g[p as usize].inverse() * g[i]
            } else {
                g[i]
            };
            let (s, r, t) = l.to_scale_rotation_translation();
            keys.push((s, r.normalize(), t));
        }
    }
    Sequence { name: name.to_string(), fps: if a.fps > 0.0 { a.fps } else { 30.0 }, frames, keys }
}

/// a .psa with these sequences on the skeleton (its bind pose goes in BONENAMES)
pub fn psa_bytes(sk: &Skeleton, seqs: &[Sequence]) -> Result<Vec<u8>> {
    let nb = sk.names.len();
    if nb == 0 {
        bail!("no skeleton");
    }
    for s in seqs {
        if s.keys.len() != s.frames * nb {
            bail!("{}: {} keys, need {} frames x {nb} bones", s.name, s.keys.len(), s.frames);
        }
    }
    let mut o = W(Vec::new());
    o.chunk("ANIMHEAD", 0, 0);
    o.chunk("BONENAMES", 120, nb);
    let kids = children_counts(&sk.parents);
    for i in 0..nb {
        let (_, r, t) = sk.bind_local[i].to_scale_rotation_translation();
        o.bone(&sk.names[i], kids[i], px_parent(i, sk.parents[i]), ue_rot(r.normalize(), i == 0), ue_pos(t));
    }
    o.chunk("ANIMINFO", 168, seqs.len());
    let mut first = 0;
    for s in seqs {
        o.name(&s.name, 64);
        o.name("None", 64);
        o.i(nb as i32);
        o.i(0); // root_include
        o.i(0); // compression_style
        o.i((s.frames * nb) as i32); // key_quotum
        o.f(1.0); // key_reduction
        o.f(s.frames as f32); // track_time
        o.f(s.fps);
        o.i(0); // start_bone
        o.i(first);
        o.i(s.frames as i32);
        first += s.frames as i32;
    }
    let total: usize = seqs.iter().map(|s| s.keys.len()).sum();
    o.chunk("ANIMKEYS", 32, total);
    for s in seqs {
        for (k, (_, r, t)) in s.keys.iter().enumerate() {
            o.v3(ue_pos(*t));
            o.q(ue_rot(*r, k % nb == 0));
            o.f(1.0);
        }
    }
    let scaled = seqs.iter().flat_map(|s| &s.keys).any(|k| (k.0 - Vec3::ONE).abs().max_element() > 1e-4);
    if scaled {
        o.chunk("SCALEKEYS", 16, total);
        for s in seqs {
            for k in &s.keys {
                o.v3(k.0);
                o.f(1.0);
            }
        }
    }
    Ok(o.0)
}

pub fn write_psa(sk: &Skeleton, seqs: &[Sequence], path: &Path) -> Result<()> {
    write(path, &psa_bytes(sk, seqs)?)
}

// ------------------------------------------------------------------------------------------------------- reading

// parsed in full for the tests and --psk-info; not every field is read elsewhere
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct Chunk {
    pub id: String,
    pub flag: i32,
    pub size: usize,
    pub count: usize,
    pub data: Vec<u8>,
}

pub fn chunks(b: &[u8]) -> Result<Vec<Chunk>> {
    let mut o = 0;
    let mut out = Vec::new();
    while o < b.len() {
        if o + 32 > b.len() {
            bail!("truncated chunk header at {o}");
        }
        let id = String::from_utf8_lossy(b[o..o + 20].split(|&c| c == 0).next().unwrap_or(&[])).into_owned();
        let rd = |at: usize| i32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        let (flag, size, count) = (rd(o + 20), rd(o + 24), rd(o + 28));
        if size < 0 || count < 0 {
            bail!("{id}: negative size/count");
        }
        let len = size as usize * count as usize;
        o += 32;
        if o + len > b.len() {
            bail!("{id}: {count} x {size} bytes, past the end of the file");
        }
        out.push(Chunk { id, flag, size: size as usize, count: count as usize, data: b[o..o + len].to_vec() });
        o += len;
    }
    Ok(out)
}

fn rf(b: &[u8], at: usize) -> f32 {
    f32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}
fn ri(b: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}
fn rv3(b: &[u8], at: usize) -> Vec3 {
    Vec3::new(rf(b, at), rf(b, at + 4), rf(b, at + 8))
}
fn rq(b: &[u8], at: usize) -> Quat {
    Quat::from_xyzw(rf(b, at), rf(b, at + 4), rf(b, at + 8), rf(b, at + 12))
}
fn rname(b: &[u8]) -> String {
    String::from_utf8_lossy(b.split(|&c| c == 0).next().unwrap_or(&[])).trim().to_string()
}

/// a REFSKELT / BONENAMES bone, raw (PSK space)
#[derive(Clone, Debug, PartialEq)]
pub struct PxBone {
    pub name: String,
    pub children: i32,
    pub parent: i32,
    pub rot: Quat,
    pub pos: Vec3,
}

fn bones(c: &Chunk) -> Result<Vec<PxBone>> {
    if c.size != 120 {
        bail!("{}: bone records of {} bytes, expected 120", c.id, c.size);
    }
    Ok(c.data
        .chunks_exact(120)
        .map(|r| PxBone { name: rname(&r[..64]), children: ri(r, 68), parent: ri(r, 72), rot: rq(r, 76), pos: rv3(r, 92) })
        .collect())
}

// parsed in full for the tests and --psk-info; not every field is read elsewhere
#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct PskFile {
    pub chunk_ids: Vec<String>,
    pub points: Vec<Vec3>,
    /// (point, u, v, material)
    pub wedges: Vec<(u32, f32, f32, u8)>,
    pub faces: Vec<([u32; 3], u8)>,
    pub materials: Vec<String>,
    pub bones: Vec<PxBone>,
    /// (weight, point, bone)
    pub weights: Vec<(f32, u32, u32)>,
    pub colors: Vec<[u8; 4]>,
    pub normals: Vec<Vec3>,
}

pub fn read_psk(b: &[u8]) -> Result<PskFile> {
    let cs = chunks(b)?;
    if cs.first().map(|c| c.id.as_str()) != Some("ACTRHEAD") {
        bail!("not a .psk (no ACTRHEAD first)");
    }
    let mut p = PskFile { chunk_ids: cs.iter().map(|c| c.id.clone()).collect(), ..Default::default() };
    for c in &cs {
        let d = &c.data;
        match c.id.as_str() {
            "PNTS0000" => p.points = d.chunks_exact(12).map(|r| rv3(r, 0)).collect(),
            "VTXW0000" if c.size == 16 => p.wedges = d.chunks_exact(16).map(|r| (ri(r, 0) as u32, rf(r, 4), rf(r, 8), r[12])).collect(),
            "FACE0000" if c.size == 12 => {
                p.faces = d
                    .chunks_exact(12)
                    .map(|r| ([0, 2, 4].map(|k| u16::from_le_bytes([r[k], r[k + 1]]) as u32), r[6]))
                    .collect()
            }
            "FACE3200" if c.size == 18 => p.faces = d.chunks_exact(18).map(|r| ([0, 4, 8].map(|k| ri(r, k) as u32), r[12])).collect(),
            "MATT0000" if c.size == 88 => p.materials = d.chunks_exact(88).map(|r| rname(&r[..64])).collect(),
            "REFSKELT" => p.bones = bones(c)?,
            "RAWWEIGHTS" if c.size == 12 => p.weights = d.chunks_exact(12).map(|r| (rf(r, 0), ri(r, 4) as u32, ri(r, 8) as u32)).collect(),
            "VERTEXCOLOR" if c.size == 4 => p.colors = d.chunks_exact(4).map(|r| [r[0], r[1], r[2], r[3]]).collect(),
            "VTXNORMS" if c.size == 12 => p.normals = d.chunks_exact(12).map(|r| rv3(r, 0)).collect(),
            "VTXW0000" | "FACE0000" | "FACE3200" | "MATT0000" | "RAWWEIGHTS" | "VERTEXCOLOR" | "VTXNORMS" => {
                bail!("{}: record size {} not understood", c.id, c.size)
            }
            _ => {}
        }
    }
    // as the add-on: with few points the index is 16 bits (older tools left junk in the padding)
    if p.points.len() <= 65536 {
        for w in p.wedges.iter_mut() {
            w.0 &= 0xffff;
        }
    }
    Ok(p)
}

#[derive(Clone, Debug)]
pub struct SeqInfo {
    pub name: String,
    pub bones: usize,
    pub fps: f32,
    pub first: usize,
    pub frames: usize,
}

// parsed in full for the tests and --psk-info; not every field is read elsewhere
#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct PsaFile {
    pub chunk_ids: Vec<String>,
    pub bones: Vec<PxBone>,
    pub seqs: Vec<SeqInfo>,
    /// raw PSA keys: (location, rotation, time)
    pub keys: Vec<(Vec3, Quat, f32)>,
    pub scales: Vec<Vec3>,
}

pub fn read_psa(b: &[u8]) -> Result<PsaFile> {
    let cs = chunks(b)?;
    let mut p = PsaFile { chunk_ids: cs.iter().map(|c| c.id.clone()).collect(), ..Default::default() };
    for need in ["BONENAMES", "ANIMINFO", "ANIMKEYS"] {
        if !p.chunk_ids.iter().any(|c| c == need) {
            bail!("not a .psa: no {need}");
        }
    }
    for c in &cs {
        let d = &c.data;
        match c.id.as_str() {
            "BONENAMES" => p.bones = bones(c)?,
            "ANIMINFO" => {
                if c.size != 168 {
                    bail!("ANIMINFO records of {} bytes, expected 168", c.size);
                }
                p.seqs = d
                    .chunks_exact(168)
                    .map(|r| SeqInfo { name: rname(&r[..64]), bones: ri(r, 128) as usize, fps: rf(r, 152), first: ri(r, 160) as usize, frames: ri(r, 164) as usize })
                    .collect()
            }
            "ANIMKEYS" => {
                if c.size != 32 {
                    bail!("ANIMKEYS records of {} bytes, expected 32", c.size);
                }
                p.keys = d.chunks_exact(32).map(|r| (rv3(r, 0), rq(r, 12), rf(r, 28))).collect()
            }
            "SCALEKEYS" if c.size == 16 => p.scales = d.chunks_exact(16).map(|r| rv3(r, 0)).collect(),
            _ => {}
        }
    }
    Ok(p)
}

/// a PSA sequence (by name, case-insensitive, or index) as a UE-space clip: one track per PSA bone, keyed every frame.
/// The Blender -> Studio direction; the same conversion as tools/anim/psa2ueanim.py with --rules raw
pub fn psa_to_anim(p: &PsaFile, seq: &str) -> Result<(String, Anim)> {
    let s = match seq.parse::<usize>() {
        Ok(i) => p.seqs.get(i),
        Err(_) if seq.is_empty() => p.seqs.first(),
        Err(_) => p.seqs.iter().find(|s| s.name.eq_ignore_ascii_case(seq)),
    }
    .with_context(|| format!("no sequence {seq:?} (has: {})", p.seqs.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ")))?;
    let nb = p.bones.len();
    if s.bones != nb {
        bail!("{}: {} bones, BONENAMES has {nb}", s.name, s.bones);
    }
    if (s.first + s.frames) * nb > p.keys.len() {
        bail!("{}: needs {} keys, ANIMKEYS has {}", s.name, (s.first + s.frames) * nb, p.keys.len());
    }
    let scaled = p.scales.len() >= (s.first + s.frames) * nb;
    let mut tracks: Vec<Track> = p.bones.iter().map(|b| Track { name: b.name.clone(), ..Default::default() }).collect();
    for f in 0..s.frames {
        for (b, t) in tracks.iter_mut().enumerate() {
            let k = (s.first + f) * nb + b;
            let (pos, rot, _) = p.keys[k];
            t.pos.push((f as i32, px_pos(pos)));
            t.rot.push((f as i32, px_rot(rot, b == 0).normalize()));
            t.scl.push((f as i32, if scaled { p.scales[k] } else { Vec3::ONE }));
        }
    }
    Ok((s.name.clone(), Anim { frames: s.frames as i32, fps: s.fps, tracks }))
}

/// the PSA's own skeleton (BONENAMES: hierarchy and rest, UE space)
pub fn psa_skeleton(p: &PsaFile) -> Skeleton {
    let bones = p
        .bones
        .iter()
        .enumerate()
        .map(|(i, b)| crate::ueformat::Bone {
            name: b.name.clone(),
            parent: if i == 0 { -1 } else { b.parent },
            pos: px_pos(b.pos),
            rot: px_rot(b.rot, i == 0).normalize(),
            scale: Vec3::ONE,
        })
        .collect();
    Skeleton::new(&Model { bones, ..Default::default() })
}

/// the joint helpers' tracks (`*_EX`, skel.rs find_helpers on the PSA's own skeleton) down to one rest key each, as
/// vanilla clips hold them: the game drives them from their joints. Blender's add-on keys every bone every frame, so
/// a PSA always carries the rig's helper motion. -> the helper bone names
pub fn rest_helper_tracks(p: &PsaFile, a: &mut Anim) -> Vec<String> {
    let sk = psa_skeleton(p);
    let mut done = Vec::new();
    for h in &sk.helpers {
        let n = &sk.names[h.bone];
        let Some(t) = a.tracks.iter_mut().find(|t| t.name.eq_ignore_ascii_case(n)) else { continue };
        let (s, r, pos) = sk.bind_local[h.bone].to_scale_rotation_translation();
        t.pos = vec![(0, pos)];
        t.rot = vec![(0, r.normalize())];
        t.scl = vec![(0, s)];
        done.push(n.clone());
    }
    done
}

/// one line per chunk plus what it holds, for `--psk-info`
pub fn describe(b: &[u8]) -> Result<String> {
    use std::fmt::Write;
    let cs = chunks(b)?;
    let mut s = String::new();
    for c in &cs {
        let _ = writeln!(s, "{:<12} {:>3} B x {}", c.id, c.size, c.count);
    }
    if cs.first().is_some_and(|c| c.id == "ACTRHEAD") {
        let p = read_psk(b)?;
        let _ = writeln!(s, "psk: {} points, {} wedges, {} faces, {} materials, {} bones, {} weights", p.points.len(), p.wedges.len(), p.faces.len(), p.materials.len(), p.bones.len(), p.weights.len());
        for (i, m) in p.materials.iter().enumerate() {
            let _ = writeln!(s, "  material {i}: {m}");
        }
    } else {
        let p = read_psa(b)?;
        let _ = writeln!(s, "psa: {} bones{}", p.bones.len(), if p.scales.is_empty() { "" } else { ", scale keys" });
        for q in &p.seqs {
            let _ = writeln!(s, "  {}: {} frames at {} fps (from frame {})", q.name, q.frames, q.fps, q.first);
        }
    }
    Ok(s)
}

// ------------------------------------------------------------------------------------------------------- the app side

/// the material slot names of the fighter's cached mesh (its fmcli JSON, `meshjson`, written when the model loaded
/// with costume-colour slots); empty when it isn't cached. Those slots are empty in the .uemodel (the game fills them
/// per costume at runtime)
pub(crate) fn slot_names(fm: &crate::import::Fmcli, pl: &str) -> Vec<String> {
    let owner = crate::import::model_owner(fm, pl, false, &|_| {});
    let Some(j) = crate::import::find_files(&fm.dir(&owner).join("meshjson"), ".json").next() else { return Vec::new() };
    let Ok(v) = std::fs::read(&j).map_err(anyhow::Error::from).and_then(|b| Ok(serde_json::from_slice::<serde_json::Value>(&b)?)) else { return Vec::new() };
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| o.get("SkeletalMaterials")?.as_array())
        .flatten()
        .map(|m| m.get("MaterialSlotName").and_then(|v| v.as_str()).unwrap_or("").to_string())
        .collect()
}

/// file-name-safe
pub fn file_safe(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect()
}

/// the move's clips as sequences (each segment's clip once, named by the clip)
pub(crate) fn move_sequences(f: &crate::Fighter, m: &crate::Move, out: &mut Vec<Sequence>) -> Vec<String> {
    let mut missing = Vec::new();
    for c in &m.clips {
        let name = c.seg.clip_name().to_string();
        if out.iter().any(|s| s.name == name) {
            continue;
        }
        match &c.anim {
            Some((a, _)) => out.push(sequence(&f.skel, a, &name)),
            None => missing.push(name),
        }
    }
    missing
}

/// what the GUI's Blender menu keeps between frames
struct UiState {
    dir: String,
    psk: bool,
    /// every anim of the open move's attack, not just the open one
    whole_attack: bool,
    status: String,
    running: bool,
}

static UI: std::sync::Mutex<Option<UiState>> = std::sync::Mutex::new(None);

fn set_status(s: String, done: bool) {
    if let Ok(mut g) = UI.lock() {
        if let Some(u) = g.as_mut() {
            u.status = s;
            if done {
                u.running = false;
            }
        }
    }
}

/// export the fighter's .psk and the clips' .psa into `dir`; `anims`: the attack's anim indices to load (the open move
/// is passed in already loaded)
/// `open`: the open move's anim index and its sequences, already baked
pub(crate) fn export_job(fm: &crate::import::Fmcli, f: &crate::Fighter, open: Option<(usize, Vec<Sequence>, Vec<String>)>, attack: usize, anims: &[usize], psk: bool, dir: &Path, log: &dyn Fn(String)) -> Result<Vec<String>> {
    let mut written = Vec::new();
    if psk {
        if f.model.positions.is_empty() {
            bail!("{}: no model loaded to export", f.pl);
        }
        let p = dir.join(format!("{}.psk", file_safe(&f.pl)));
        let s = write_psk(&f.model, &slot_names(fm, &f.pl), &p)?;
        written.push(format!("{} ({} points, {} faces, {} materials, {} bones)", p.display(), s.points, s.faces, s.materials, s.bones));
    }
    if !anims.is_empty() {
        let mut seqs = Vec::new();
        let mut missing = Vec::new();
        let mut open = open;
        for &ai in anims {
            match open.take_if(|o| o.0 == ai) {
                Some((_, v, miss)) => {
                    for s in v {
                        if !seqs.iter().any(|x: &Sequence| x.name == s.name) {
                            seqs.push(s);
                        }
                    }
                    missing.extend(miss);
                }
                None => {
                    log(format!("loading anim {ai}"));
                    let m = crate::load_move(fm, f, attack, ai, log)?;
                    missing.extend(move_sequences(f, &m, &mut seqs));
                }
            }
        }
        if seqs.is_empty() {
            bail!("no clip keys loaded (missing: {})", missing.join(", "));
        }
        let atk = f.attacks.get(attack).map(|a| a.name.as_str()).unwrap_or("move");
        let tag = if anims.len() == 1 { format!("_{}", anims[0]) } else { String::new() };
        let p = dir.join(format!("{}_{}{tag}.psa", file_safe(&f.pl), file_safe(atk)));
        write_psa(&f.skel, &seqs, &p)?;
        written.push(format!("{} ({} sequence(s): {})", p.display(), seqs.len(), seqs.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ")));
        if !missing.is_empty() {
            written.push(format!("no keys for: {}", missing.join(", ")));
        }
    }
    Ok(written)
}

impl crate::App {
    /// the "PSK/PSA" menu next to GIF: the fighter's mesh + skeleton and the open move's clips for Blender
    pub(crate) fn psk_psa_controls(&mut self, ui: &mut egui::Ui) {
        let (Some(f), Some(m)) = (self.fighter.clone(), self.mv.as_ref()) else { return };
        let mut g = UI.lock().unwrap_or_else(|e| e.into_inner());
        let u = g.get_or_insert_with(|| UiState {
            dir: self.project.dir.join("blender").display().to_string(),
            psk: true,
            whole_attack: false,
            status: String::new(),
            running: false,
        });
        let atk = f.attacks.get(m.attack);
        ui.menu_button("PSK/PSA", |ui| {
            ui.label("For Blender's PSK/PSA add-on: the fighter's mesh and skeleton as .psk, the move's clips as .psa (on the same skeleton, as the viewport plays them).");
            ui.horizontal(|ui| {
                ui.label("folder");
                ui.add(egui::TextEdit::singleline(&mut u.dir).desired_width(320.0));
            });
            ui.checkbox(&mut u.psk, "mesh + skeleton (.psk)");
            let n = atk.map(|a| a.anims.len()).unwrap_or(0);
            ui.radio_value(&mut u.whole_attack, false, format!("this anim's clips ({})", m.clips.len()));
            ui.radio_value(&mut u.whole_attack, true, format!("every anim of {} ({n})", atk.map(|a| a.name.as_str()).unwrap_or("the move")));
            if ui.add_enabled(!u.running && !u.dir.trim().is_empty(), egui::Button::new("Export PSK/PSA")).clicked() {
                let anims: Vec<usize> = if u.whole_attack { (0..n).collect() } else { vec![m.anim] };
                let dir = std::path::PathBuf::from(u.dir.trim());
                let (psk, fm, ctx) = (u.psk, self.fm.clone(), ui.ctx().clone());
                u.running = true;
                u.status = "exporting".into();
                // the open move is already loaded: export it here, load the rest on a thread
                let attack = m.attack;
                let mut pre = Vec::new();
                let miss = move_sequences(&f, m, &mut pre);
                let open = Some((m.anim, pre, miss));
                let f = f.clone();
                std::thread::spawn(move || {
                    let r = export_job(&fm, &f, open, attack, &anims, psk, &dir, &|s| set_status(s, false));
                    set_status(
                        match r {
                            Ok(v) => format!("saved {}", v.join("; ")),
                            Err(e) => format!("PSK/PSA export failed: {e:#}"),
                        },
                        true,
                    );
                    ctx.request_repaint();
                });
            }
            if !u.status.is_empty() {
                ui.label(egui::RichText::new(&u.status).weak().size(11.0));
            }
        });
    }
}

// ------------------------------------------------------------------------------------------------------- .ueanim out

/// '/Game/Dir/Name' -> (asset name, the path string a .ueanim stores), as tools/anim/uefmt.py objpath_fields
pub fn objpath_fields(objpath: &str) -> (String, String) {
    let name = objpath.trim_end_matches('/').rsplit('/').next().unwrap_or("").split('.').next().unwrap_or("").to_string();
    match objpath.strip_prefix("/Game/") {
        Some(rest) => (name.clone(), format!("HeroGame/Content/{}.{name}", rest.split('.').next().unwrap_or(""))),
        None => (name, objpath.to_string()),
    }
}

/// a UEFormat .ueanim (version 10, uncompressed), as tools/anim/uefmt.py write_ueanim: METADATA, TRACKS, empty CURVES
pub fn ueanim_bytes(name: &str, objpath: &str, a: &Anim) -> Vec<u8> {
    fn fs(o: &mut Vec<u8>, s: &str) {
        o.extend_from_slice(&(s.len() as i32).to_le_bytes());
        o.extend_from_slice(s.as_bytes());
    }
    let mut meta = Vec::new();
    meta.extend_from_slice(&a.frames.to_le_bytes());
    meta.extend_from_slice(&a.fps.to_le_bytes());
    fs(&mut meta, "");
    meta.extend_from_slice(&[0, 0]);
    meta.extend_from_slice(&0i32.to_le_bytes());
    let mut t = W(Vec::new());
    t.i(a.tracks.len() as i32);
    for tr in &a.tracks {
        fs(&mut t.0, &tr.name);
        t.i(tr.pos.len() as i32);
        for (f, v) in &tr.pos {
            t.i(*f);
            t.v3(*v);
        }
        t.i(tr.rot.len() as i32);
        for (f, q) in &tr.rot {
            t.i(*f);
            t.q(*q);
        }
        t.i(tr.scl.len() as i32);
        for (f, v) in &tr.scl {
            t.i(*f);
            t.v3(*v);
        }
    }
    let attrs: [(&str, Vec<u8>); 3] = [("METADATA", meta), ("TRACKS", t.0), ("CURVES", 0i32.to_le_bytes().to_vec())];
    let mut o = b"UEFORMAT".to_vec();
    fs(&mut o, "UEANIM");
    o.push(10);
    fs(&mut o, name);
    fs(&mut o, objpath);
    o.push(0);
    o.extend_from_slice(&(attrs.len() as i32).to_le_bytes());
    for (n, p) in &attrs {
        fs(&mut o, n);
        o.extend_from_slice(&(p.len() as i32).to_le_bytes());
        o.extend_from_slice(p);
    }
    o
}

/// bones of the clip the skeleton lacks, and skeleton bones the clip has no track for
pub fn bone_match(sk: &Skeleton, a: &Anim) -> (Vec<String>, Vec<String>) {
    let extra = a.tracks.iter().filter(|t| !sk.index.contains_key(&t.name.to_lowercase())).map(|t| t.name.clone()).collect();
    let have: std::collections::HashSet<String> = a.tracks.iter().map(|t| t.name.to_lowercase()).collect();
    let missing = sk.names.iter().filter(|n| !have.contains(&n.to_lowercase())).cloned().collect();
    (extra, missing)
}

// ------------------------------------------------------------------------------------------------------- CLI

fn cli_log(s: String) {
    eprintln!("{s}");
}

/// `--project <dir>` out of the args: (the rest, the project)
fn take_project<'a>(a: &[&'a str]) -> Result<(Vec<&'a str>, Option<crate::project::Project>)> {
    let mut rest = Vec::new();
    let mut proj = None;
    let mut it = a.iter();
    while let Some(&x) = it.next() {
        if x == "--project" {
            let d = it.next().context("--project needs a folder")?;
            proj = Some(crate::project::Project::open_or_new(Path::new(d))?);
        } else {
            rest.push(x);
        }
    }
    Ok((rest, proj))
}

fn out_path(out: &str, ext: &str, stem: &str) -> std::path::PathBuf {
    if out.to_lowercase().ends_with(ext) {
        out.into()
    } else {
        Path::new(out).join(format!("{}{ext}", file_safe(stem)))
    }
}

/// `--psk <PlNN> <out.psk | folder> [--project <dir>]`
pub(crate) fn cli_psk(a: &[&str]) -> Result<()> {
    let (a, proj) = take_project(a)?;
    let [pl, out] = a[..] else { bail!("--psk <PlNN> <out.psk | folder> [--project <dir>]") };
    let (fm, f) = crate::cli::fighter(pl, proj.as_ref())?;
    if f.model.positions.is_empty() {
        bail!("{pl}: no model in the cache");
    }
    let p = out_path(out, ".psk", &f.pl);
    let s = write_psk(&f.model, &slot_names(&fm, &f.pl), &p)?;
    println!("wrote {}: {} points, {} wedges, {} faces, {} materials, {} bones, {} weights{}", p.display(), s.points, s.wedges, s.faces, s.materials, s.bones, s.weights, if s.ue_order { "" } else { " (faces flipped to the normals)" });
    Ok(())
}

/// `--psa <PlNN> <out.psa | folder> <Attack>[:<anim>] | </Game/clip path> ... [--project <dir>] [--psk]`
pub(crate) fn cli_psa(a: &[&str]) -> Result<()> {
    let (a, proj) = take_project(a)?;
    let with_psk = a.contains(&"--psk");
    let a: Vec<&str> = a.into_iter().filter(|x| *x != "--psk").collect();
    if a.len() < 3 {
        bail!("--psa <PlNN> <out.psa | folder> <Attack>[:<anim>] | </Game/clip path> ... [--project <dir>] [--psk]");
    }
    let (fm, f) = crate::cli::fighter(a[0], proj.as_ref())?;
    let mut seqs: Vec<Sequence> = Vec::new();
    let mut missing = Vec::new();
    for spec in &a[2..] {
        if spec.starts_with("/Game/") {
            let path = spec.split('.').next().unwrap_or(spec);
            let (_, ua) = crate::import::clip_files(&fm, &f.pl, path, &f.containers)?;
            let clip = crate::ueformat::read_anim(&ua)?;
            let name = path.rsplit('/').next().unwrap_or(path);
            if !seqs.iter().any(|s| s.name == name) {
                seqs.push(sequence(&f.skel, &clip, name));
            }
            continue;
        }
        let (atk, anim) = match spec.split_once(':') {
            Some((x, y)) => (x, Some(y)),
            None => (*spec, None),
        };
        let ai = crate::cli::attack_index(&f, atk)?;
        let anims: Vec<usize> = match anim {
            Some(n) => vec![crate::cli::anim_index(&f, ai, n)?],
            None => (0..f.attacks[ai].anims.len()).collect(),
        };
        for ni in anims {
            let m = crate::load_move(&fm, &f, ai, ni, &cli_log)?;
            missing.extend(move_sequences(&f, &m, &mut seqs));
        }
    }
    if seqs.is_empty() {
        bail!("no clip keys loaded (missing: {})", missing.join(", "));
    }
    let stem = if a.len() == 3 { format!("{}_{}", f.pl, a[2].rsplit('/').next().unwrap_or(a[2]).replace(':', "_")) } else { format!("{}_clips", f.pl) };
    let p = out_path(a[1], ".psa", &stem);
    write_psa(&f.skel, &seqs, &p)?;
    println!("wrote {}: {} bones, {} sequence(s)", p.display(), f.skel.names.len(), seqs.len());
    for s in &seqs {
        println!("  {}: {} frames at {} fps", s.name, s.frames, s.fps);
    }
    if !missing.is_empty() {
        println!("no keys for: {}", missing.join(", "));
    }
    if with_psk {
        let k = p.with_extension("psk");
        let s = write_psk(&f.model, &slot_names(&fm, &f.pl), &k)?;
        println!("wrote {}: {} points, {} faces, {} bones", k.display(), s.points, s.faces, s.bones);
    }
    Ok(())
}

/// `--psk-info <file.psk | file.psa>`
pub(crate) fn cli_info(path: &str) -> Result<()> {
    let b = std::fs::read(path).with_context(|| format!("read {path}"))?;
    print!("{}", describe(&b)?);
    Ok(())
}

/// `--psa-import <in.psa> <out.ueanim> [--sequence <name|index>] [--objpath /Game/...] [--pl <PlNN>]`: a Blender PSA as
/// a .ueanim for the UE import step (tools/anim/README.md Pipeline A step 4; same numbers as psa2ueanim.py --rules raw).
/// --pl checks its bones against that fighter's skeleton. Joint helper tracks get one rest key, as vanilla clips (the
/// game drives them), unless --keep-helpers
pub(crate) fn cli_psa_import(a: &[&str]) -> Result<()> {
    let mut pos = Vec::new();
    let (mut seq, mut objpath, mut pl) = ("", None, None);
    let keep_helpers = a.contains(&"--keep-helpers");
    let a: Vec<&str> = a.iter().copied().filter(|x| *x != "--keep-helpers").collect();
    let mut it = a.iter();
    while let Some(&x) = it.next() {
        match x {
            "--sequence" => seq = it.next().context("--sequence needs a value")?,
            "--objpath" => objpath = Some(*it.next().context("--objpath needs a value")?),
            "--pl" => pl = Some(*it.next().context("--pl needs a value")?),
            _ => pos.push(x),
        }
    }
    let [input, output] = pos[..] else { bail!("--psa-import <in.psa> <out.ueanim> [--sequence <name|index>] [--objpath /Game/...] [--pl <PlNN>] [--keep-helpers]") };
    let p = read_psa(&std::fs::read(input).with_context(|| format!("read {input}"))?)?;
    let (name, mut anim) = psa_to_anim(&p, seq)?;
    if !keep_helpers {
        let d = rest_helper_tracks(&p, &mut anim);
        if !d.is_empty() {
            println!("{} joint helper track(s) held at rest as in vanilla clips, the game drives them (--keep-helpers keeps the PSA's keys): {}", d.len(), d.join(", "));
        }
    }
    let (name, path) = match objpath {
        Some(o) => objpath_fields(o),
        None => (name, String::new()),
    };
    if let Some(pl) = pl {
        let (_, f) = crate::cli::fighter(pl, None)?;
        let (extra, missing) = bone_match(&f.skel, &anim);
        println!("{pl}: {} of the clip's {} bones are on the skeleton", anim.tracks.len() - extra.len(), anim.tracks.len());
        if !extra.is_empty() {
            println!("  not on the skeleton (the UE import skips them): {}", extra.join(", "));
        }
        if !missing.is_empty() {
            println!("  skeleton bones with no track ({}): {}", missing.len(), missing.iter().take(20).cloned().collect::<Vec<_>>().join(", "));
        }
    }
    std::fs::write(output, ueanim_bytes(&name, &path, &anim)).with_context(|| format!("write {output}"))?;
    println!("wrote {output}: {name}, {} frames at {} fps, {} tracks", anim.frames, anim.fps, anim.tracks.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ueformat::{Bone, Section};

    fn q(axis: Vec3, deg: f32) -> Quat {
        Quat::from_axis_angle(axis.normalize(), deg.to_radians())
    }

    /// root -> spine -> arm, and a 4-point quad in two sections with a UV seam (vertex 4 repeats vertex 1)
    fn model(normal: Vec3) -> Model {
        let bones = vec![
            Bone { name: "root".into(), parent: -1, pos: Vec3::ZERO, rot: q(Vec3::Z, 90.0), scale: Vec3::ONE },
            Bone { name: "spine".into(), parent: 0, pos: Vec3::new(0.0, 2.0, 50.0), rot: q(Vec3::new(1.0, 0.3, 0.0), 20.0), scale: Vec3::ONE },
            Bone { name: "L_arm".into(), parent: 1, pos: Vec3::new(10.0, 5.0, 0.0), rot: q(Vec3::Y, -35.0), scale: Vec3::ONE },
        ];
        let positions = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 0.0), Vec3::new(0.0, 10.0, 0.0), Vec3::new(10.0, 0.0, 0.0)];
        let w = |b: u16| [(b, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)];
        Model {
            normals: vec![normal; 5],
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.25, 0.5]],
            colors: vec![[10, 20, 30, 255], [40, 50, 60, 255], [70, 80, 90, 255], [1, 2, 3, 4], [40, 50, 60, 255]],
            indices: vec![0, 1, 2, 4, 2, 3],
            sections: vec![
                Section { material: "MI_PlNNN_body".into(), path: String::new(), first_index: 0, tris: 1 },
                Section { material: "slot_face".into(), path: "/Game/Character/Player/PlNNN/Material/MI_PlNNN_face.MI_PlNNN_face".into(), first_index: 3, tris: 1 },
            ],
            weights: vec![w(0), [(1, 0.75), (2, 0.25), (0, 0.0), (0, 0.0)], w(2), w(1), [(1, 0.75), (2, 0.25), (0, 0.0), (0, 0.0)]],
            positions,
            bones,
            sockets: Vec::new(),
        }
    }

    fn anim(scaled: bool) -> Anim {
        let mut spine = Track { name: "SPINE".into(), ..Default::default() };
        spine.rot = vec![(0, q(Vec3::new(1.0, 0.3, 0.0), 20.0)), (4, q(Vec3::new(0.2, 1.0, 0.5), 70.0))];
        spine.pos = vec![(0, Vec3::new(0.0, 2.0, 50.0)), (4, Vec3::new(3.0, -4.0, 55.0))];
        if scaled {
            spine.scl = vec![(0, Vec3::ONE), (4, Vec3::new(1.5, 1.0, 0.5))];
        }
        let mut arm = Track { name: "L_arm".into(), ..Default::default() };
        arm.rot = vec![(0, q(Vec3::Y, -35.0)), (2, q(Vec3::new(1.0, 1.0, 0.0), 60.0)), (4, q(Vec3::X, 10.0))];
        Anim { frames: 5, fps: 30.0, tracks: vec![spine, arm] }
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).abs().max_element() < 1e-4
    }

    #[test]
    fn psk_chunks_counts_and_values() {
        let m = model(Vec3::Z);
        let (b, st) = psk_bytes(&m).unwrap();
        let cs = chunks(&b).unwrap();
        let ids: Vec<&str> = cs.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["ACTRHEAD", "PNTS0000", "VTXW0000", "FACE0000", "MATT0000", "REFSKELT", "RAWWEIGHTS", "VERTEXCOLOR", "VTXNORMS"]);
        assert!(cs.iter().all(|c| c.flag == TYPE_FLAG));
        let sizes: Vec<(usize, usize)> = cs.iter().map(|c| (c.size, c.count)).collect();
        // the seam vertex welds into point 1: 4 points; 6 wedges (3 corners x 2 faces, one material each)
        assert_eq!(sizes, [(0, 0), (12, 4), (16, 6), (12, 2), (88, 2), (120, 3), (12, 5), (4, 6), (12, 4)]);
        assert_eq!(b.len(), cs.iter().map(|c| 32 + c.size * c.count).sum::<usize>());
        assert_eq!(st, PskStats { points: 4, wedges: 6, faces: 2, materials: 2, bones: 3, weights: 5, ue_order: true });

        let p = read_psk(&b).unwrap();
        assert!(close(p.points[2], Vec3::new(10.0, -10.0, 0.0)), "Y mirrored");
        // the seam wedge: vertex 4's point is vertex 1's, its own UV, the second material
        assert_eq!(p.wedges[3], (1, 0.25, 0.5, 1));
        assert_eq!(p.faces, [([0, 1, 2], 0), ([3, 4, 5], 1)]);
        assert_eq!(p.materials, ["MI_PlNNN_body", "MI_PlNNN_face"]);
        assert_eq!(p.bones.iter().map(|b| (b.name.as_str(), b.parent, b.children)).collect::<Vec<_>>(), [("root", 0, 1), ("spine", 0, 1), ("L_arm", 1, 0)]);
        assert!(close(p.bones[1].pos, Vec3::new(0.0, -2.0, 50.0)));
        let r = m.bones[1].rot;
        assert!(p.bones[1].rot.abs_diff_eq(Quat::from_xyzw(r.x, -r.y, r.z, r.w), 1e-6), "non-root: (x, -y, z, w)");
        let r0 = m.bones[0].rot;
        assert!(p.bones[0].rot.abs_diff_eq(Quat::from_xyzw(-r0.x, r0.y, -r0.z, r0.w), 1e-6), "root: also conjugated");
        // weights per point, as the mesh's
        let mut wsum = vec![0.0; 4];
        for &(w, pt, _) in &p.weights {
            wsum[pt as usize] += w;
        }
        assert_eq!(wsum, [1.0, 1.0, 1.0, 1.0]);
        assert!(p.weights.contains(&(0.25, 1, 2)) && p.weights.contains(&(1.0, 3, 1)));
        assert_eq!(p.colors[3], [40, 50, 60, 255]);
        assert!(close(p.normals[0], Vec3::Z));
    }

    #[test]
    fn empty_material_slots_take_the_slot_name() {
        let mut m = model(Vec3::Z);
        m.sections[0].material = "None".into();
        let (b, _) = psk_bytes_slots(&m, &["PlNNN_body_CV".into(), "ignored".into()]).unwrap();
        assert_eq!(read_psk(&b).unwrap().materials, ["PlNNN_body_CV", "MI_PlNNN_face"]);
        let (b, _) = psk_bytes(&m).unwrap();
        assert_eq!(read_psk(&b).unwrap().materials[0], "None");
    }

    #[test]
    fn psk_faces_follow_the_normals() {
        // the same triangles with normals the other way: corners 2 and 3 swapped
        let (b, st) = psk_bytes(&model(-Vec3::Z)).unwrap();
        assert!(!st.ue_order);
        assert_eq!(read_psk(&b).unwrap().faces, [([0, 2, 1], 0), ([3, 5, 4], 1)]);
    }

    #[test]
    fn psk_big_meshes_use_face3200() {
        let mut m = model(Vec3::Z);
        let n = 70_000;
        m.positions = (0..n).map(|i| Vec3::new(i as f32, (i % 7) as f32, 0.0)).collect();
        m.normals = vec![Vec3::Z; n];
        m.uvs = vec![[0.0; 2]; n];
        m.colors.clear();
        m.weights = vec![[(0, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)]; n];
        m.indices = (0..n as u32 - 2).flat_map(|i| [i, i + 1, i + 2]).collect();
        m.sections = vec![Section { material: "MI_x".into(), path: String::new(), first_index: 0, tris: n as u32 - 2 }];
        let (b, st) = psk_bytes(&m).unwrap();
        let cs = chunks(&b).unwrap();
        let f = cs.iter().find(|c| c.id.starts_with("FACE")).unwrap();
        assert_eq!((f.id.as_str(), f.size, f.count), ("FACE3200", 18, st.faces));
        let p = read_psk(&b).unwrap();
        assert_eq!(p.wedges[69_999].0, 69_999, "32-bit point index");
        assert_eq!(p.faces.last().unwrap().0[2], 69_999);
    }

    #[test]
    fn psa_chunks_and_round_trip() {
        let m = model(Vec3::Z);
        let sk = Skeleton::new(&m);
        let a = anim(false);
        let s1 = sequence(&sk, &a, "at001_PlNNN_Attack");
        let s2 = sequence(&sk, &Anim { frames: 2, fps: 60.0, tracks: Vec::new() }, "co000_Idle");
        let b = psa_bytes(&sk, &[s1, s2]).unwrap();
        let cs = chunks(&b).unwrap();
        assert_eq!(cs.iter().map(|c| (c.id.as_str(), c.size, c.count)).collect::<Vec<_>>(), [("ANIMHEAD", 0, 0), ("BONENAMES", 120, 3), ("ANIMINFO", 168, 2), ("ANIMKEYS", 32, 21)]);
        let p = read_psa(&b).unwrap();
        assert_eq!(p.bones.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["root", "spine", "L_arm"]);
        assert_eq!(p.bones[2].parent, 1);
        let i = &p.seqs;
        assert_eq!((i[0].name.as_str(), i[0].bones, i[0].fps, i[0].first, i[0].frames), ("at001_PlNNN_Attack", 3, 30.0, 0, 5));
        assert_eq!((i[1].name.as_str(), i[1].fps, i[1].first, i[1].frames), ("co000_Idle", 60.0, 5, 2));
        // raw ANIMINFO fields the reader skips: key_quotum, track_time
        let info = &cs[2].data;
        assert_eq!((ri(info, 140), rf(info, 148)), (15, 5.0));
        // frame 4, spine (bone 1): the last key, mirrored
        let (loc, rot, time) = p.keys[4 * 3 + 1];
        assert!(close(loc, Vec3::new(3.0, 4.0, 55.0)));
        let r = q(Vec3::new(0.2, 1.0, 0.5), 70.0);
        assert!(rot.abs_diff_eq(Quat::from_xyzw(r.x, -r.y, r.z, r.w), 1e-5) || rot.abs_diff_eq(-Quat::from_xyzw(r.x, -r.y, r.z, r.w), 1e-5));
        assert_eq!(time, 1.0);
        // root (no track) holds its rest, in the root convention
        let r0 = m.bones[0].rot;
        let k0 = p.keys[3].1;
        assert!(k0.abs_diff_eq(Quat::from_xyzw(-r0.x, r0.y, -r0.z, r0.w), 1e-5) || k0.abs_diff_eq(-Quat::from_xyzw(-r0.x, r0.y, -r0.z, r0.w), 1e-5));

        // back to a clip: the same pose on the skeleton every frame
        let (name, back) = psa_to_anim(&p, "AT001_PLNNN_ATTACK").unwrap();
        assert_eq!((name.as_str(), back.frames, back.fps, back.tracks.len()), ("at001_PlNNN_Attack", 5, 30.0, 3));
        let (m0, m1) = (sk.track_map(&a), sk.track_map(&back));
        for f in 0..5 {
            let (g0, g1) = (sk.pose(Some((&a, &m0)), f as f32), sk.pose(Some((&back, &m1)), f as f32));
            for (x, y) in g0.iter().zip(&g1) {
                assert!(x.abs_diff_eq(*y, 1e-3), "frame {f}: {x:?} vs {y:?}");
            }
        }
        assert!(psa_to_anim(&p, "1").unwrap().1.tracks[0].pos.len() == 2);
        assert!(psa_to_anim(&p, "nope").is_err());
    }

    #[test]
    fn unkeyed_joint_helpers_stay_at_rest_for_the_rig() {
        // L_elbow_EX: a leaf helper at L_elbow's head, under the same parent (skel.rs find_helpers)
        let b = |name: &str, parent: i32, x: f32| Bone { name: name.into(), parent, pos: Vec3::new(x, 0.0, 0.0), rot: Quat::IDENTITY, scale: Vec3::ONE };
        let mut m = model(Vec3::Z);
        m.bones = vec![b("root", -1, 0.0), b("L_arm", 0, 10.0), b("L_elbow", 1, 30.0), b("L_hand", 2, 25.0), b("L_elbow_EX", 1, 30.0)];
        let sk = Skeleton::new(&m);
        assert_eq!(sk.helpers.iter().map(|h| (h.bone, h.joint)).collect::<Vec<_>>(), [(4, 2)]);
        let mut elbow = Track { name: "L_elbow".into(), ..Default::default() };
        elbow.rot = vec![(0, Quat::IDENTITY), (2, q(Vec3::Z, 90.0))];
        let a = Anim { frames: 3, fps: 30.0, tracks: vec![elbow] };
        // Studio drives the helper...
        let g = sk.pose(Some((&a, &sk.track_map(&a))), 2.0);
        assert!(!(g[1].inverse() * g[4]).abs_diff_eq(sk.bind_local[4], 1e-3));
        // ...the PSA leaves it at rest, and keeps the joint's own keys
        let s = sequence(&sk, &a, "x");
        assert!(s.keys[2 * 5 + 4].1.abs_diff_eq(Quat::IDENTITY, 1e-5));
        assert!(s.keys[2 * 5 + 2].1.abs_diff_eq(q(Vec3::Z, 90.0), 1e-5));
        // back from Blender (every bone keyed every frame): --psa-import holds the helper at one rest key, as vanilla
        // clips do, finding it from the PSA alone; other bones keep every key
        let mut s2 = s.clone();
        for f in 0..3 {
            s2.keys[f * 5 + 4].1 = q(Vec3::Y, 40.0);
        }
        let p = read_psa(&psa_bytes(&sk, &[s2]).unwrap()).unwrap();
        let mut back = psa_to_anim(&p, "").unwrap().1;
        assert_eq!(rest_helper_tracks(&p, &mut back), ["L_elbow_EX"]);
        let ex = &back.tracks[4];
        assert_eq!((ex.pos.len(), ex.rot.len(), ex.scl.len()), (1, 1, 1));
        assert!(ex.rot[0].1.abs_diff_eq(Quat::IDENTITY, 1e-5) && close(ex.pos[0].1, Vec3::new(30.0, 0.0, 0.0)));
        assert_eq!(back.tracks[2].rot.len(), 3);
        // a clip that keys the helper keeps its keys
        let mut ex = Track { name: "L_elbow_EX".into(), ..Default::default() };
        ex.rot = vec![(0, Quat::IDENTITY), (2, q(Vec3::Y, 30.0))];
        let a2 = Anim { tracks: vec![a.tracks[0].clone(), ex], ..a };
        assert!(sequence(&sk, &a2, "x").keys[2 * 5 + 4].1.abs_diff_eq(q(Vec3::Y, 30.0), 1e-5));
    }

    #[test]
    fn psa_scale_keys_only_when_scaled() {
        let sk = Skeleton::new(&model(Vec3::Z));
        let b = psa_bytes(&sk, &[sequence(&sk, &anim(true), "x")]).unwrap();
        let c = chunks(&b).unwrap();
        let s = c.iter().find(|c| c.id == "SCALEKEYS").expect("SCALEKEYS");
        assert_eq!((s.size, s.count), (16, 15));
        let p = read_psa(&b).unwrap();
        assert!(close(p.scales[4 * 3 + 1], Vec3::new(1.5, 1.0, 0.5)));
        let back = psa_to_anim(&p, "").unwrap().1;
        assert!(close(back.tracks[1].scl[4].1, Vec3::new(1.5, 1.0, 0.5)));
    }

    #[test]
    fn ueanim_out_reads_back() {
        let sk = Skeleton::new(&model(Vec3::Z));
        let p = read_psa(&psa_bytes(&sk, &[sequence(&sk, &anim(false), "at001")]).unwrap()).unwrap();
        let (_, a) = psa_to_anim(&p, "").unwrap();
        let (name, path) = objpath_fields("/Game/Character/Player/PlNNN/Animation/at/at001_Attack");
        assert_eq!((name.as_str(), path.as_str()), ("at001_Attack", "HeroGame/Content/Character/Player/PlNNN/Animation/at/at001_Attack.at001_Attack"));
        let d = std::env::temp_dir().join(format!("ms-pskpsa-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("a.ueanim");
        std::fs::write(&f, ueanim_bytes(&name, &path, &a)).unwrap();
        let r = crate::ueformat::read_anim(&f).unwrap();
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!((r.frames, r.fps, r.tracks.len()), (5, 30.0, 3));
        assert_eq!(r.tracks[1].name, "spine");
        assert!(close(r.tracks[1].pos[4].1, Vec3::new(3.0, -4.0, 55.0)));
        assert!(r.tracks[2].rot[2].1.abs_diff_eq(a.tracks[2].rot[2].1, 1e-6));
        let (extra, missing) = bone_match(&sk, &anim(false));
        assert!(extra.is_empty());
        assert_eq!(missing, ["root"]);
    }

    #[test]
    fn long_names_are_cut_with_a_terminator() {
        let mut w = W(Vec::new());
        w.name(&"é".repeat(40), 64);
        assert_eq!(w.0.len(), 64);
        assert_eq!(w.0[63], 0);
        assert!(String::from_utf8(w.0.split(|&c| c == 0).next().unwrap().to_vec()).is_ok());
    }
}
