//! New animation clips without Unreal (NO_UNREAL_PLAN.md, part a). A cooked AJ AnimSequence keeps its keys in a
//! native tail after the tagged properties (UAssetAPI's `Extras`). Most of the game's clips use UE's classic
//! `AnimCompress_PerTrackCompression` codec, which the runtime decodes per track. So a new clip is a vanilla
//! PerTrack clip (the donor: its skeleton GUID, compression settings and codec handle) with our own tracks in that
//! tail, every key stored as Float96NoW (plain floats, rotation w rebuilt from x, y, z), saved under a new package.
//!
//! montages.txt: `clip <package> <file.ueanim> [<donor clip>|-] [root|noroot]`. The file is relative to the project
//! folder; the clip is resampled to 60 fps (every cooked AJ clip is). A `new` montage line that plays the package
//! then takes the clip's length from here.
//!
//! Layout of the tail (UE 5.4, as AJ cooks it; CUE4Parse UAnimSequence.SerializeCompressedData3 reads the same):
//!   SkeletonGuid[16] | strip flags[2] | bSerializeCompressedData i32 | CompressedRawDataSize i32
//!   | TrackToSkeleton i32[] | curve names (0) | stream: i32 size, i32 bulk, bytes | bone codec FString
//!   | curve codec FString | curve bytes: i32 size, bytes
//!   | classic codecs: NumFrames i32, key format u8 + 3 format u8, data size i32, track offset count i32,
//!     scale offset count i32, scale strip size i32 | one more i32 (1 on every clip seen; copied from the donor)
//! The stream holds TrackOffsets (2 per track: translation, rotation), ScaleOffsets (1 per track or none) and the key
//! data, back to back. A track's data: u32 header (format << 28 | component mask << 24 | key count), the keys, padding
//! to 4; mask bit 3 = a key-time table follows (u8 times under 256 frames, else u16).

use crate::modpaks::Container;
use crate::zen::{self, ZenTools};
use anyhow::{bail, Context, Result};
use glam::{Quat, Vec3};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// a PerTrack clip with no notifies and no root motion: one export, nothing to drop
pub const DEFAULT_DONOR: &str = "/Game/Character/Player/Pl12/Animation/co/co022_JumpTop";
pub const FPS: f64 = 60.0;
const SKELETON: &str = "/Game/Character/Player/Pl00/Model/Pl00_001/Mesh/SK_pl00_001_Skeleton";

// ------------------------------------------------------------------------------------------------ native tail

/// the classic-codec header (absent for ACL clips)
#[derive(Clone, Debug, PartialEq)]
pub struct Classic {
    pub frames: i32,
    /// key encoding (2 = per track) and the translation / rotation / scale formats (6 = per track)
    pub kef: [u8; 4],
    pub data_size: i32,
    pub track_offsets: i32,
    pub scale_offsets: i32,
    pub strip_size: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tail {
    pub guid: [u8; 16],
    pub strip: [u8; 2],
    pub compressed: i32,
    pub raw_size: i32,
    pub t2s: Vec<i32>,
    pub bulk: i32,
    pub stream: Vec<u8>,
    pub codec: String,
    pub curve_codec: String,
    pub curve_bytes: Vec<u8>,
    pub classic: Option<Classic>,
    /// what follows (the trailing i32 for classic codecs; the codec's own data for ACL)
    pub rest: Vec<u8>,
}

struct Rd<'a> {
    b: &'a [u8],
    o: usize,
}

impl<'a> Rd<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let s = self.b.get(self.o..self.o + n).with_context(|| format!("tail ends at {} (wanted {n} bytes at {})", self.b.len(), self.o))?;
        self.o += n;
        Ok(s)
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.bytes(4)?.try_into()?))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into()?))
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.bytes(2)?.try_into()?))
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.bytes(1)?[0])
    }
    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.bytes(4)?.try_into()?))
    }
    fn count(&mut self) -> Result<usize> {
        let n = self.i32()?;
        usize::try_from(n).ok().filter(|n| *n <= self.b.len()).with_context(|| format!("bad count {n} at {}", self.o - 4))
    }
    fn fstring(&mut self) -> Result<String> {
        let n = self.i32()?;
        if n < 0 {
            let u: Vec<u16> = self.bytes(2 * (-n) as usize)?.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            return Ok(String::from_utf16_lossy(&u).trim_end_matches('\0').to_string());
        }
        Ok(String::from_utf8_lossy(self.bytes(n as usize)?).trim_end_matches('\0').to_string())
    }
    fn align4(&mut self) {
        self.o = (self.o + 3) & !3;
    }
}

pub fn parse_tail(b: &[u8]) -> Result<Tail> {
    let mut r = Rd { b, o: 0 };
    let guid: [u8; 16] = r.bytes(16)?.try_into()?;
    let strip: [u8; 2] = r.bytes(2)?.try_into()?;
    let compressed = r.i32()?;
    if compressed != 1 {
        bail!("the clip has no compressed data (bSerializeCompressedData {compressed})");
    }
    let raw_size = r.i32()?;
    let n = r.count()?;
    let t2s = (0..n).map(|_| r.i32()).collect::<Result<Vec<_>>>()?;
    if r.i32()? != 0 {
        bail!("the clip has curve names (no AJ clip seen has any)");
    }
    let ns = r.count()?;
    let bulk = r.i32()?;
    if bulk != 0 {
        bail!("the clip's keys are in bulk data (none seen are)");
    }
    let stream = r.bytes(ns)?.to_vec();
    let codec = r.fstring()?;
    let curve_codec = r.fstring()?;
    let nc = r.count()?;
    let curve_bytes = r.bytes(nc)?.to_vec();
    let classic = if codec.contains("ACL") {
        None
    } else {
        Some(Classic {
            frames: r.i32()?,
            kef: r.bytes(4)?.try_into()?,
            data_size: r.i32()?,
            track_offsets: r.i32()?,
            scale_offsets: r.i32()?,
            strip_size: r.i32()?,
        })
    };
    let rest = b[r.o..].to_vec();
    Ok(Tail { guid, strip, compressed, raw_size, t2s, bulk, stream, codec, curve_codec, curve_bytes, classic, rest })
}

fn put_fstring(o: &mut Vec<u8>, s: &str) {
    o.extend(((s.len() + 1) as i32).to_le_bytes());
    o.extend(s.as_bytes());
    o.push(0);
}

pub fn write_tail(t: &Tail) -> Vec<u8> {
    let mut o = Vec::new();
    o.extend(t.guid);
    o.extend(t.strip);
    o.extend(t.compressed.to_le_bytes());
    o.extend(t.raw_size.to_le_bytes());
    o.extend((t.t2s.len() as i32).to_le_bytes());
    for b in &t.t2s {
        o.extend(b.to_le_bytes());
    }
    o.extend(0i32.to_le_bytes());
    o.extend((t.stream.len() as i32).to_le_bytes());
    o.extend(t.bulk.to_le_bytes());
    o.extend(&t.stream);
    put_fstring(&mut o, &t.codec);
    put_fstring(&mut o, &t.curve_codec);
    o.extend((t.curve_bytes.len() as i32).to_le_bytes());
    o.extend(&t.curve_bytes);
    if let Some(c) = &t.classic {
        o.extend(c.frames.to_le_bytes());
        o.extend(c.kef);
        for v in [c.data_size, c.track_offsets, c.scale_offsets, c.strip_size] {
            o.extend(v.to_le_bytes());
        }
    }
    o.extend(&t.rest);
    o
}

// ------------------------------------------------------------------------------------------------ per-track keys

/// one bone's keys as stored: (frame, value); a single key holds for the whole clip
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoneKeys {
    pub bone: i32,
    pub pos: Vec<(f32, Vec3)>,
    pub rot: Vec<(f32, Quat)>,
    pub scl: Vec<(f32, Vec3)>,
}

const ACF_NONE: u32 = 0;
const ACF_FLOAT96: u32 = 1;
const ACF_FIXED48: u32 = 2;
const ACF_INTERVAL32: u32 = 3;
const ACF_IDENTITY: u32 = 6;

fn q16(v: u16) -> f32 {
    (v as i32 - 32767) as f32 / 32767.0
}

fn w_of(x: f32, y: f32, z: f32) -> Quat {
    let w2 = 1.0 - x * x - y * y - z * z;
    Quat::from_xyzw(x, y, z, if w2 > 0.0 { w2.sqrt() } else { 0.0 })
}

fn interval(r: &mut Rd, mask: u32) -> Result<([f32; 3], [f32; 3])> {
    let (mut mins, mut ranges) = ([0.0; 3], [0.0; 3]);
    for c in 0..3 {
        if mask & (1 << c) != 0 {
            mins[c] = r.f32()?;
            ranges[c] = r.f32()?;
        }
    }
    Ok((mins, ranges))
}

fn times(r: &mut Rd, mask: u32, n: usize, frames: i32) -> Result<Vec<f32>> {
    let mut t: Vec<f32> = (0..n).map(|k| k as f32).collect();
    if mask & 8 != 0 && n > 1 {
        for x in t.iter_mut() {
            *x = if frames < 256 { r.u8()? as f32 } else { r.u16()? as f32 };
        }
        r.align4();
    }
    Ok(t)
}

/// uniform keys (no time table) spread over the clip: key k of n sits at frame k * (frames - 1) / (n - 1)
fn spread(t: Vec<f32>, uniform: bool, frames: i32) -> Vec<f32> {
    let n = t.len();
    if !uniform || n < 2 || n as i32 == frames {
        return t;
    }
    t.iter().map(|k| k * (frames - 1) as f32 / (n - 1) as f32).collect()
}

fn read_vec(data: &[u8], off: i32, frames: i32) -> Result<Vec<(f32, Vec3)>> {
    let mut r = Rd { b: data, o: off as usize };
    let h = r.u32()?;
    let (fmt, mask, n) = (h >> 28, (h >> 24) & 15, (h & 0xff_ffff) as usize);
    let (mins, ranges) = if fmt == ACF_INTERVAL32 { interval(&mut r, mask)? } else { ([0.0; 3], [0.0; 3]) };
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        v.push(match fmt {
            ACF_NONE | ACF_FLOAT96 => {
                if mask & 7 == 0 {
                    Vec3::new(r.f32()?, r.f32()?, r.f32()?)
                } else {
                    let mut c = [0.0; 3];
                    for (i, x) in c.iter_mut().enumerate() {
                        if mask & (1 << i) != 0 {
                            *x = r.f32()?;
                        }
                    }
                    Vec3::from(c)
                }
            }
            ACF_FIXED48 => {
                let mut c = [0.0; 3];
                for (i, x) in c.iter_mut().enumerate() {
                    if mask & (1 << i) != 0 {
                        *x = (r.u16()? as i32 - 255) as f32; // DecodeFixed48_PerTrackComponent, log2 7
                    }
                }
                Vec3::from(c)
            }
            ACF_INTERVAL32 => {
                let p = r.u32()?;
                let (ux, uy, uz) = (p & 0x3ff, (p >> 10) & 0x7ff, p >> 21);
                Vec3::new(
                    (ux as i32 - 511) as f32 / 511.0 * ranges[0] + mins[0],
                    (uy as i32 - 1023) as f32 / 1023.0 * ranges[1] + mins[1],
                    (uz as i32 - 1023) as f32 / 1023.0 * ranges[2] + mins[2],
                )
            }
            ACF_IDENTITY => Vec3::ZERO,
            f => bail!("vector format {f} is not read here"),
        });
    }
    r.align4();
    let t = times(&mut r, mask, n, frames)?;
    Ok(spread(t, mask & 8 == 0, frames).into_iter().zip(v).collect())
}

fn read_quat(data: &[u8], off: i32, frames: i32) -> Result<Vec<(f32, Quat)>> {
    let mut r = Rd { b: data, o: off as usize };
    let h = r.u32()?;
    let (fmt, mask, n) = (h >> 28, (h >> 24) & 15, (h & 0xff_ffff) as usize);
    let (mins, ranges) = if fmt == ACF_INTERVAL32 { interval(&mut r, mask)? } else { ([0.0; 3], [0.0; 3]) };
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        v.push(match fmt {
            ACF_NONE | ACF_FLOAT96 => w_of(r.f32()?, r.f32()?, r.f32()?),
            ACF_FIXED48 => {
                let mut c = [0.0; 3];
                for (i, x) in c.iter_mut().enumerate() {
                    if mask & (1 << i) != 0 {
                        *x = q16(r.u16()?);
                    }
                }
                w_of(c[0], c[1], c[2])
            }
            ACF_INTERVAL32 => {
                let p = r.u32()?;
                let (ux, uy, uz) = (p >> 21, (p >> 10) & 0x7ff, p & 0x3ff);
                w_of(
                    (ux as i32 - 1023) as f32 / 1023.0 * ranges[0] + mins[0],
                    (uy as i32 - 1023) as f32 / 1023.0 * ranges[1] + mins[1],
                    (uz as i32 - 511) as f32 / 511.0 * ranges[2] + mins[2],
                )
            }
            ACF_IDENTITY => Quat::IDENTITY,
            f => bail!("rotation format {f} is not read here"),
        });
    }
    r.align4();
    let t = times(&mut r, mask, n, frames)?;
    Ok(spread(t, mask & 8 == 0, frames).into_iter().zip(v).collect())
}

/// the stream's three views: track offsets, scale offsets, key data
fn views<'a>(t: &'a Tail, c: &Classic) -> Result<(Vec<i32>, Vec<i32>, &'a [u8])> {
    let mut r = Rd { b: &t.stream, o: 0 };
    let to = (0..c.track_offsets).map(|_| r.i32()).collect::<Result<Vec<_>>>()?;
    let so = (0..c.scale_offsets).map(|_| r.i32()).collect::<Result<Vec<_>>>()?;
    let data = r.bytes(c.data_size as usize)?;
    Ok((to, so, data))
}

/// every track of a PerTrack clip, as stored
pub fn decode(t: &Tail) -> Result<Vec<BoneKeys>> {
    let c = t.classic.as_ref().with_context(|| format!("{}: not a classic codec", t.codec))?;
    if c.kef[0] != 2 {
        bail!("{}: key encoding {} (only per-track clips are read)", t.codec, c.kef[0]);
    }
    let (to, so, data) = views(t, c)?;
    if to.len() != 2 * t.t2s.len() || !(so.is_empty() || so.len() == t.t2s.len()) {
        bail!("{} tracks but {} track and {} scale offsets", t.t2s.len(), to.len(), so.len());
    }
    let mut out = Vec::new();
    for (i, &bone) in t.t2s.iter().enumerate() {
        let get_v = |off: i32, def: Vec3| -> Result<Vec<(f32, Vec3)>> { if off < 0 { Ok(vec![(0.0, def)]) } else { read_vec(data, off, c.frames) } };
        let rot = if to[2 * i + 1] < 0 { vec![(0.0, Quat::IDENTITY)] } else { read_quat(data, to[2 * i + 1], c.frames)? };
        let scl = match so.get(i) {
            Some(&o) => get_v(o, Vec3::ONE)?,
            None => vec![(0.0, Vec3::ONE)],
        };
        out.push(BoneKeys { bone, pos: get_v(to[2 * i], Vec3::ZERO)?, rot, scl });
    }
    Ok(out)
}

// ------------------------------------------------------------------------------------------------ writing

/// per-frame values of one bone (one entry: constant)
#[derive(Clone, Debug, PartialEq)]
pub struct BoneFrames {
    pub bone: i32,
    pub pos: Vec<Vec3>,
    pub rot: Vec<Quat>,
    pub scl: Vec<Vec3>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub frames: usize,
    /// sorted by bone index
    pub bones: Vec<BoneFrames>,
    pub scale: bool,
}

impl Clip {
    pub fn seconds(&self) -> f64 {
        (self.frames.max(1) - 1) as f64 / FPS
    }
}

fn constant<T: Copy>(v: &[T], same: impl Fn(&T, &T) -> bool) -> Vec<T> {
    if v.iter().all(|x| same(x, &v[0])) {
        vec![v[0]]
    } else {
        v.to_vec()
    }
}

fn put_track(d: &mut Vec<u8>, keys: &[[f32; 3]]) {
    d.extend(((ACF_FLOAT96 << 28) | (7 << 24) | keys.len() as u32).to_le_bytes());
    for k in keys {
        for c in k {
            d.extend(c.to_le_bytes());
        }
    }
}

/// a rotation as Float96NoW stores it: unit length, w >= 0 (the decoder rebuilds a positive w)
pub fn stored_rot(q: Quat) -> Quat {
    let q = q.normalize();
    if q.w < 0.0 {
        -q
    } else {
        q
    }
}

/// the donor's tail with `c`'s tracks in it
pub fn tail_for(donor: &Tail, c: &Clip) -> Result<Tail> {
    if donor.classic.is_none() || !donor.codec.starts_with("AnimCompress_PerTrackCompression") {
        bail!("the donor clip uses {}; pick a PerTrack clip (AnimCompress_PerTrackCompression_*) as the donor", donor.codec);
    }
    let (mut data, mut to, mut so) = (Vec::new(), Vec::new(), Vec::new());
    let eq3 = |a: &Vec3, b: &Vec3| a.abs_diff_eq(*b, 1e-7);
    for b in &c.bones {
        to.push(data.len() as i32);
        put_track(&mut data, &constant(&b.pos, eq3).iter().map(|v| v.to_array()).collect::<Vec<_>>());
        to.push(data.len() as i32);
        let rot: Vec<Vec3> = b.rot.iter().map(|q| stored_rot(*q).xyz()).collect();
        put_track(&mut data, &constant(&rot, eq3).iter().map(|v| v.to_array()).collect::<Vec<_>>());
        if c.scale {
            so.push(data.len() as i32);
            put_track(&mut data, &constant(&b.scl, eq3).iter().map(|v| v.to_array()).collect::<Vec<_>>());
        }
    }
    let mut stream = Vec::new();
    for v in to.iter().chain(&so) {
        stream.extend(v.to_le_bytes());
    }
    stream.extend(&data);
    let n = c.frames as i32;
    Ok(Tail {
        raw_size: (c.bones.len() * c.frames * (12 + 16 + if c.scale { 12 } else { 0 })) as i32,
        t2s: c.bones.iter().map(|b| b.bone).collect(),
        stream,
        curve_bytes: Vec::new(),
        classic: Some(Classic {
            frames: n,
            kef: [2, 6, 6, 6],
            data_size: data.len() as i32,
            track_offsets: to.len() as i32,
            scale_offsets: so.len() as i32,
            strip_size: if c.scale { 1 } else { 2 },
        }),
        rest: if donor.rest.is_empty() { 1i32.to_le_bytes().to_vec() } else { donor.rest.clone() },
        ..donor.clone()
    })
}

/// read back what `tail_for` wrote and check every value (the first mismatch is the error)
pub fn verify(t: &Tail, c: &Clip) -> Result<()> {
    let back = decode(&parse_tail(&write_tail(t))?)?;
    if back.len() != c.bones.len() {
        bail!("{} tracks read back, {} written", back.len(), c.bones.len());
    }
    let at = |k: &[(f32, Vec3)], f: usize| if k.len() == 1 { k[0].1 } else { k[f].1 };
    for (b, w) in back.iter().zip(&c.bones) {
        if b.bone != w.bone {
            bail!("track for bone {} read back as bone {}", w.bone, b.bone);
        }
        for f in 0..c.frames {
            let i = |v: &[Vec3]| if v.len() == 1 { v[0] } else { v[f] };
            let iq = |v: &[Quat]| if v.len() == 1 { v[0] } else { v[f] };
            if (at(&b.pos, f) - i(&w.pos)).abs().max_element() > 1e-6 * (1.0 + i(&w.pos).abs().max_element()) {
                bail!("bone {} frame {f}: position {:?} read back as {:?}", w.bone, i(&w.pos), at(&b.pos, f));
            }
            let q = if b.rot.len() == 1 { b.rot[0].1 } else { b.rot[f].1 };
            if q.dot(stored_rot(iq(&w.rot))).abs() < 1.0 - 2e-6 {
                bail!("bone {} frame {f}: rotation {:?} read back as {q:?}", w.bone, iq(&w.rot));
            }
            if c.scale && (at(&b.scl, f) - i(&w.scl)).abs().max_element() > 1e-6 {
                bail!("bone {} frame {f}: scale read back wrong", w.bone);
            }
        }
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------ source clips

/// a skeleton bone and its reference pose (local)
#[derive(Clone, Debug, PartialEq)]
pub struct RefBone {
    pub name: String,
    pub parent: i32,
    pub t: Vec3,
    pub r: Quat,
    pub s: Vec3,
}

/// a source clip's length in seconds. Blender clips (PSA, psa2ueanim) count frames at a real rate: (frames - 1) / fps.
/// FModel's exports give fps = frames / length (e.g. 24 frames at 62.6 for a 0.383 s clip), so a rate that isn't a
/// usual one is read that way
pub fn source_seconds(frames: i32, fps: f32) -> f64 {
    if frames <= 1 || fps <= 0.0 {
        return 0.0;
    }
    let usual = [12.0, 15.0, 24.0, 25.0, 29.97, 30.0, 48.0, 50.0, 59.94, 60.0, 90.0, 120.0];
    if usual.iter().any(|u| (fps as f64 - u).abs() < 1e-3) {
        (frames - 1) as f64 / fps as f64
    } else {
        frames as f64 / fps as f64
    }
}

/// keys per 60 fps frame for a clip of `secs` (at least 2: a pose is 2 frames, as the game's are)
pub fn frames_for(secs: f64) -> usize {
    ((secs * FPS).round() as usize + 1).max(2)
}

/// the source clip sampled at 60 fps on the game skeleton. Tracks for bones the skeleton lacks are dropped (named in
/// the notes); a track that never leaves the skeleton's reference pose is dropped too (the bone keeps the mesh's
/// pose, as on vanilla clips), except the root
pub fn resample(a: &crate::ueformat::Anim, skel: &[RefBone]) -> Result<(Clip, Vec<String>)> {
    let secs = source_seconds(a.frames, a.fps);
    let n = frames_for(secs);
    let src_last = (a.frames - 1).max(0) as f64;
    let src_frame = |k: usize| -> f32 {
        if secs <= 0.0 {
            0.0
        } else {
            ((k as f64 / FPS) / secs * src_last).min(src_last) as f32
        }
    };
    let mut notes = Vec::new();
    let mut missing = Vec::new();
    let mut bones = Vec::new();
    for t in &a.tracks {
        if t.pos.is_empty() && t.rot.is_empty() && t.scl.is_empty() {
            continue;
        }
        let bi = skel.iter().position(|b| b.name == t.name).or_else(|| skel.iter().position(|b| b.name.eq_ignore_ascii_case(&t.name)));
        let Some(bi) = bi else {
            missing.push(t.name.clone());
            continue;
        };
        let rb = &skel[bi];
        let pos: Vec<Vec3> = (0..n).map(|k| t.sample_pos(src_frame(k)).unwrap_or(rb.t)).collect();
        let rot: Vec<Quat> = (0..n).map(|k| t.sample_rot(src_frame(k)).unwrap_or(rb.r).normalize()).collect();
        let scl: Vec<Vec3> = (0..n).map(|k| t.sample_scl(src_frame(k)).unwrap_or(Vec3::ONE)).collect();
        let at_rest = pos.iter().all(|p| p.abs_diff_eq(rb.t, 1e-3))
            && rot.iter().all(|q| q.as_dquat().dot(rb.r.as_dquat()).abs() > 1.0 - 1e-7)
            && scl.iter().all(|s| s.abs_diff_eq(Vec3::ONE, 1e-5));
        if at_rest && bi != 0 {
            continue;
        }
        if bones.iter().any(|b: &BoneFrames| b.bone == bi as i32) {
            notes.push(format!("{}: a second track for the bone, ignored", t.name));
            continue;
        }
        bones.push(BoneFrames { bone: bi as i32, pos, rot, scl });
    }
    if bones.is_empty() {
        bail!("no track of the clip is on the game skeleton");
    }
    bones.sort_by_key(|b| b.bone);
    let scale = bones.iter().any(|b| b.scl.iter().any(|s| !s.abs_diff_eq(Vec3::ONE, 1e-5)));
    if !missing.is_empty() {
        notes.push(format!("{} track(s) not on the game skeleton, dropped: {}", missing.len(), missing.iter().take(8).cloned().collect::<Vec<_>>().join(", ")));
    }
    if (a.fps - FPS as f32).abs() > 1e-3 || n as i32 != a.frames {
        notes.push(format!("resampled {} frames at {:.3} fps to {n} at 60 ({:.4} s)", a.frames, a.fps, (n - 1) as f64 / FPS));
    }
    Ok((Clip { frames: n, bones, scale }, notes))
}

/// the source as Studio's viewport reads a game clip (fmcli's convention: frames at frames / length fps), so a project
/// clip previews as it will be cooked
pub fn preview_anim(c: &Clip, skel: &[RefBone]) -> crate::ueformat::Anim {
    let fps = if c.frames > 1 { (c.frames as f64 / c.seconds()) as f32 } else { FPS as f32 };
    let tracks = c
        .bones
        .iter()
        .map(|b| {
            let keys = |n: usize| (0..n as i32).collect::<Vec<_>>();
            crate::ueformat::Track {
                name: skel.get(b.bone as usize).map(|r| r.name.clone()).unwrap_or_default(),
                pos: keys(b.pos.len()).into_iter().zip(b.pos.iter().copied()).collect(),
                rot: keys(b.rot.len()).into_iter().zip(b.rot.iter().copied()).collect(),
                scl: keys(b.scl.len()).into_iter().zip(b.scl.iter().copied()).collect(),
            }
        })
        .collect();
    crate::ueformat::Anim { frames: c.frames as i32, fps, tracks }
}

/// the json array under `"key":` in a large json text, without parsing the whole file
fn json_array(json: &str, key: &str) -> Option<Value> {
    let at = json.find(&format!("\"{key}\""))?;
    let open = at + json[at..].find('[')?;
    let mut depth = 0;
    for (i, ch) in json[open..].char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return serde_json::from_str(&json[open..open + i + 1]).ok();
                }
            }
            _ => {}
        }
    }
    None
}

fn v3(v: &Value) -> Vec3 {
    let g = |k: &str| v[k].as_f64().unwrap_or(0.0) as f32;
    Vec3::new(g("X"), g("Y"), g("Z"))
}

/// bones and reference pose of the skeleton asset's fmcli json (`ReferenceSkeleton.FinalRefBoneInfo` / `...Pose`)
pub fn skeleton_from_json(json: &str) -> Result<Vec<RefBone>> {
    let info = json_array(json, "FinalRefBoneInfo").context("no FinalRefBoneInfo in the skeleton json")?;
    let pose = json_array(json, "FinalRefBonePose").context("no FinalRefBonePose in the skeleton json")?;
    let (info, pose) = (info.as_array().cloned().unwrap_or_default(), pose.as_array().cloned().unwrap_or_default());
    if info.len() != pose.len() || info.is_empty() {
        bail!("skeleton json: {} bones, {} pose entries", info.len(), pose.len());
    }
    Ok(info
        .iter()
        .zip(&pose)
        .map(|(i, p)| {
            let r = &p["Rotation"];
            let g = |k: &str| r[k].as_f64().unwrap_or(0.0) as f32;
            RefBone {
                name: i["Name"].as_str().unwrap_or("").to_string(),
                parent: i["ParentIndex"].as_i64().unwrap_or(-1) as i32,
                t: v3(&p["Translation"]),
                r: Quat::from_xyzw(g("X"), g("Y"), g("Z"), g("W")).normalize(),
                s: v3(&p["Scale3D"]),
            }
        })
        .collect())
}

fn skeleton_text(s: &[RefBone]) -> String {
    let mut o = String::new();
    for b in s {
        let (t, r, sc) = (b.t, b.r, b.s);
        o.push_str(&format!(
            "{}\t{}\t{:?} {:?} {:?}\t{:?} {:?} {:?} {:?}\t{:?} {:?} {:?}\n",
            b.name, b.parent, t.x, t.y, t.z, r.x, r.y, r.z, r.w, sc.x, sc.y, sc.z
        ));
    }
    o
}

fn skeleton_parse(t: &str) -> Option<Vec<RefBone>> {
    t.lines()
        .map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let nums = |s: &str| s.split(' ').map(|x| x.parse::<f32>().ok()).collect::<Option<Vec<f32>>>();
            let (t, r, s) = (nums(f.get(2)?)?, nums(f.get(3)?)?, nums(f.get(4)?)?);
            Some(RefBone {
                name: f[0].to_string(),
                parent: f.get(1)?.parse().ok()?,
                t: Vec3::new(*t.first()?, *t.get(1)?, *t.get(2)?),
                r: Quat::from_xyzw(*r.first()?, *r.get(1)?, *r.get(2)?, *r.get(3)?),
                s: Vec3::new(*s.first()?, *s.get(1)?, *s.get(2)?),
            })
        })
        .collect()
}

/// the game's shared fighter skeleton, cached in <cache>/skeleton/refpose.txt (stamped with the mount)
pub fn skeleton(fm: &crate::import::Fmcli) -> Result<Vec<RefBone>> {
    let d = fm.cache.join("skeleton");
    let f = d.join("refpose.txt");
    let sig = fm.mount_sig();
    if let Some(s) = std::fs::read_to_string(&f).ok().and_then(|t| {
        let (head, body) = t.split_once('\n')?;
        (head == sig).then(|| skeleton_parse(body)).flatten()
    }) {
        return Ok(s);
    }
    std::fs::create_dir_all(&d)?;
    let tmp = d.join("json-refpose");
    let _ = std::fs::remove_dir_all(&tmp);
    fm.run_pub(&["json", &format!("{}.uasset", crate::import::game_to_pak(SKELETON)), "-o", &tmp.to_string_lossy()])?;
    let j = crate::import::find_files(&tmp, ".json").next().context("no skeleton json")?;
    let s = skeleton_from_json(&std::fs::read_to_string(&j)?)?;
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::write(&f, format!("{sig}\n{}", skeleton_text(&s)))?;
    Ok(s)
}

// ------------------------------------------------------------------------------------------------ the asset

fn b64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            o.push(if i <= c.len() { A[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    o
}

/// the AnimSequence export of a clip's UAssetAPI json
pub fn sequence_export(j: &mut Value) -> Result<&mut Value> {
    let imports = j["Imports"].as_array().cloned().unwrap_or_default();
    let is_seq = |e: &Value| {
        let ci = e["ClassIndex"].as_i64().unwrap_or(0);
        ci < 0 && imports.get((-ci - 1) as usize).is_some_and(|i| i["ObjectName"] == "AnimSequence" && i["ClassName"] == "Class")
    };
    j["Exports"].as_array_mut().context("no Exports")?.iter_mut().find(|e| is_seq(e)).context("no AnimSequence export")
}

pub fn tail_of(j: &mut Value) -> Result<Vec<u8>> {
    crate::matshader::base64(sequence_export(j)?["Extras"].as_str().context("the AnimSequence export has no native data")?)
}

/// `clip` line of montages.txt
#[derive(Clone, Debug, PartialEq)]
pub struct ClipOp {
    pub path: String,
    pub file: String,
    pub donor: String,
    pub root_motion: bool,
}

impl ClipOp {
    pub fn donor(&self) -> &str {
        if self.donor.is_empty() {
            DEFAULT_DONOR
        } else {
            &self.donor
        }
    }
    pub fn source(&self, project: &Path) -> PathBuf {
        let p = Path::new(&self.file);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            project.join(p)
        }
    }
}

/// what export wrote for a clip: its package, the tail (for the container check) and the length
pub struct Written {
    pub pkg: String,
    /// the packages it imports (for the container's import checks)
    pub imports: Vec<String>,
    pub tail: Vec<u8>,
    pub seconds: f64,
    pub report: String,
}

fn fighter_of(path: &str) -> Option<&str> {
    let i = path.find("/Character/Player/")? + "/Character/Player/".len();
    path[i..].split('/').next().filter(|s| s.starts_with("Pl"))
}

/// the donor's json made into the new clip (no files written)
pub fn build(donor_json: &Value, op: &ClipOp, clip: &Clip) -> Result<(Value, Vec<u8>, String)> {
    let mut j = donor_json.clone();
    let donor_tail = parse_tail(&tail_of(&mut j)?)?;
    let t = tail_for(&donor_tail, clip)?;
    verify(&t, clip).context("the written keys don't read back")?;
    let bytes = write_tail(&t);
    let short = op.path.rsplit('/').next().unwrap_or(&op.path).to_string();
    let n_exports = j["Exports"].as_array().map(|a| a.len()).unwrap_or(0);
    let mut report = String::new();
    let retarget = fighter_of(&op.path).map(|pl| format!("SK_{pl}_001"));
    {
        let e = sequence_export(&mut j)?;
        e["Extras"] = Value::String(b64(&bytes));
        e["ObjectName"] = Value::String(short.clone());
        let d = e["Data"].as_array_mut().context("no Data")?;
        d.retain(|p| p["Name"] != "Notifies" && p["Name"] != "bEnableRootMotion");
        for p in d.iter_mut() {
            if p["Name"] == "SequenceLength" {
                p["Value"] = zen::fl(clip.seconds());
            }
            if p["Name"] == "RetargetSource" {
                if let Some(r) = &retarget {
                    p["Value"] = Value::String(r.clone());
                }
            }
        }
        if op.root_motion {
            let at = d.iter().position(|p| p["Name"] == "RetargetSource").map(|i| i + 1).unwrap_or(d.len());
            d.insert(
                at,
                serde_json::json!({"$type": "UAssetAPI.PropertyTypes.Objects.BoolPropertyData, UAssetAPI", "Name": "bEnableRootMotion",
                    "ArrayIndex": 0, "PropertyGuid": null, "IsZero": false, "PropertyTagFlags": "BoolTrue",
                    "PropertyTypeName": [{"$type": "UAssetAPI.UnrealTypes.FPropertyTypeNameNode, UAssetAPI", "Name": "BoolProperty", "InnerCount": 0}],
                    "PropertyTagExtensions": "NoExtension", "Value": true}),
            );
        }
    }
    if n_exports > 1 {
        report.push_str(&format!("{short}: the donor's {} notify object(s) stay in the package, unused (its Notifies list is cleared)\n", n_exports - 1));
    }
    j["FolderName"] = Value::String(op.path.clone());
    for n in [op.path.as_str(), short.as_str(), "bEnableRootMotion", "BoolProperty"].into_iter().chain(retarget.as_deref()) {
        zen::add_name(&mut j, n);
    }
    report.push_str(&format!(
        "{short}: new clip from {} ({} tracks, {} frames at 60 fps, {:.4} s{}, root motion {}; donor {})\n",
        op.file,
        clip.bones.len(),
        clip.frames,
        clip.seconds(),
        if clip.scale { ", with scale" } else { "" },
        if op.root_motion { "on" } else { "off" },
        op.donor().rsplit('/').next().unwrap_or("")
    ));
    Ok((j, bytes, report))
}

/// a project clip, read and resampled (for export, the preview and a new montage's length)
pub fn load(project: &Path, op: &ClipOp, skel: &[RefBone]) -> Result<(Clip, Vec<String>)> {
    let src = op.source(project);
    let a = crate::ueformat::read_anim(&src).with_context(|| format!("clip {}: read {}", op.path, src.display()))?;
    resample(&a, skel).with_context(|| format!("clip {}", op.path))
}

/// each project clip's length in seconds (a `new` montage playing it is fit to this)
pub fn lengths(project: &Path, ops: &[ClipOp], fm: &crate::import::Fmcli) -> Result<std::collections::BTreeMap<String, f64>> {
    if ops.is_empty() {
        return Ok(Default::default());
    }
    let skel = skeleton(fm)?;
    ops.iter().map(|op| Ok((op.path.clone(), load(project, op, &skel)?.0.seconds()))).collect()
}

/// export: every `clip` line written into `content` (before the montages that play them)
#[allow(clippy::too_many_arguments)]
pub fn write(project: &Path, ops: &[ClipOp], fm: &crate::import::Fmcli, z: &ZenTools, cache: &Path, cs: &[Container], work: &Path, content: &Path, log: &dyn Fn(String)) -> Result<Vec<Written>> {
    if ops.is_empty() {
        return Ok(Vec::new());
    }
    let skel = skeleton(fm)?;
    let mut out = Vec::new();
    for op in ops {
        let short = op.path.rsplit('/').next().unwrap_or(&op.path);
        log(format!("clip {short} (new, from {})", op.file));
        let (clip, notes) = load(project, op, &skel)?;
        let donor = zen::legacy(z, cache, cs, op.donor()).with_context(|| format!("clip {short}: donor {}", op.donor()))?;
        let dj = zen::tojson(z, &donor, &work.join(format!("{short}.donor.json")))?;
        let (j, tail, mut report) = build(&dj, op, &clip).with_context(|| format!("clip {short}"))?;
        for n in notes {
            report.push_str(&format!("{short}: {n}\n"));
        }
        let imports = zen::package_imports(&j);
        zen::write_asset(z, work, content, &op.path, j)?;
        out.push(Written { pkg: op.path.clone(), imports, tail, seconds: clip.seconds(), report });
    }
    Ok(out)
}

/// the container check: each clip's tail reads back byte for byte from the converted container
pub fn check(written: &[Written], z: &ZenTools, work: &Path, back: &Path) -> Result<String> {
    for w in written {
        let short = w.pkg.rsplit('/').next().unwrap_or(&w.pkg);
        let f = back.join(zen::rel(&w.pkg)?.1);
        let mut j = zen::tojson(z, &f, &work.join(format!("{short}.clipback.json"))).with_context(|| format!("{} is missing from the container", w.pkg))?;
        if tail_of(&mut j)? != w.tail {
            bail!("{short}: the clip's keys differ after the container round trip");
        }
    }
    Ok(if written.is_empty() { String::new() } else { format!("{} new clip(s): keys read back exactly\n", written.len()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skel() -> Vec<RefBone> {
        let b = |n: &str, p: i32, t: Vec3| RefBone { name: n.into(), parent: p, t, r: Quat::IDENTITY, s: Vec3::ONE };
        vec![b("root", -1, Vec3::ZERO), b("hips", 0, Vec3::new(0.0, 0.0, 90.0)), b("spine", 1, Vec3::new(0.0, 0.0, 10.0)), b("still", 1, Vec3::new(5.0, 0.0, 0.0))]
    }

    fn donor_tail() -> Tail {
        Tail {
            guid: [7; 16],
            strip: [5, 0],
            compressed: 1,
            raw_size: 0,
            t2s: vec![],
            bulk: 0,
            stream: vec![],
            codec: "AnimCompress_PerTrackCompression_0".into(),
            curve_codec: "/Engine/Animation/DefaultAnimCurveCompressionSettings.DefaultAnimCurveCompressionSettings:CurveCompressionCodec".into(),
            curve_bytes: vec![],
            classic: Some(Classic { frames: 2, kef: [2, 6, 6, 6], data_size: 0, track_offsets: 0, scale_offsets: 0, strip_size: 2 }),
            rest: 1i32.to_le_bytes().to_vec(),
        }
    }

    fn anim30() -> crate::ueformat::Anim {
        // 1 s at 30 fps (31 frames): hips turn 90 degrees about Z and rise, spine scales up, "still" stays at rest
        use crate::ueformat::Track;
        let f = 31;
        let hips = Track {
            name: "hips".into(),
            pos: (0..f).map(|k| (k, Vec3::new(0.0, 0.0, 90.0 + k as f32))).collect(),
            rot: (0..f).map(|k| (k, Quat::from_rotation_z(std::f32::consts::FRAC_PI_2 * k as f32 / 30.0))).collect(),
            scl: vec![],
        };
        let spine = Track { name: "spine".into(), pos: vec![(0, Vec3::new(0.0, 0.0, 10.0))], rot: vec![(0, Quat::from_rotation_x(0.3))], scl: vec![(0, Vec3::ONE), (30, Vec3::splat(2.0))] };
        let still = Track { name: "still".into(), pos: vec![(0, Vec3::new(5.0, 0.0, 0.0))], rot: vec![(0, Quat::IDENTITY)], scl: vec![] };
        let extra = Track { name: "not_a_bone".into(), pos: vec![(0, Vec3::ONE)], rot: vec![], scl: vec![] };
        let root = Track { name: "root".into(), pos: vec![(0, Vec3::ZERO)], rot: vec![(0, Quat::IDENTITY)], scl: vec![] };
        crate::ueformat::Anim { frames: f, fps: 30.0, tracks: vec![root, hips, spine, still, extra] }
    }

    #[test]
    fn seconds_conventions() {
        assert!((source_seconds(31, 30.0) - 1.0).abs() < 1e-9);
        // fmcli: 24 frames at 24 / 0.38333 fps
        assert!((source_seconds(24, 62.608_7) - 0.383_333).abs() < 1e-5);
        assert_eq!(frames_for(source_seconds(24, 62.608_7)), 24);
        assert_eq!(frames_for(0.0), 2);
    }

    #[test]
    fn resample_and_roundtrip() {
        let (c, notes) = resample(&anim30(), &skel()).unwrap();
        assert_eq!(c.frames, 61);
        // root kept, "still" dropped (at rest), the unknown track named
        assert_eq!(c.bones.iter().map(|b| b.bone).collect::<Vec<_>>(), vec![0, 1, 2]);
        assert!(notes.iter().any(|n| n.contains("not_a_bone")));
        assert!(c.scale);
        // frame 30 of 60 fps = frame 15 of the 30 fps source
        let h = &c.bones[1];
        assert!((h.pos[30].z - 105.0).abs() < 1e-4);
        assert!(h.rot[60].dot(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)).abs() > 1.0 - 1e-6);
        let t = tail_for(&donor_tail(), &c).unwrap();
        verify(&t, &c).unwrap();
        let bytes = write_tail(&t);
        let p = parse_tail(&bytes).unwrap();
        assert_eq!(p, t);
        assert_eq!(p.guid, [7; 16]);
        let back = decode(&p).unwrap();
        // constant tracks are one key
        assert_eq!(back[2].pos.len(), 1);
        assert_eq!(back[1].rot.len(), 61);
    }

    #[test]
    fn acl_donor_refused() {
        let mut d = donor_tail();
        d.codec = "AnimBoneCompressionCodec_ACL_0".into();
        d.classic = None;
        let (c, _) = resample(&anim30(), &skel()).unwrap();
        assert!(tail_for(&d, &c).is_err());
    }

    #[test]
    fn reads_quantised_formats() {
        // one track: Fixed48NoW rotation (x only), IntervalFixed32NoW translation, 2 keys each; as vanilla clips store them
        let mut data = Vec::new();
        data.extend(((ACF_INTERVAL32 << 28) | (7 << 24) | 2u32).to_le_bytes());
        for (m, r) in [(0.0f32, 10.0f32), (-1.0, 2.0), (5.0, 0.0)] {
            data.extend(m.to_le_bytes());
            data.extend(r.to_le_bytes());
        }
        // key 0: x at max (1023 of 10 bits = +1 -> 0 + 10*1 ... ) use mid values: x 511 -> 0, y 1023 -> 0, z 1023 -> 0
        let pack = |x: u32, y: u32, z: u32| x | y << 10 | z << 21;
        data.extend(pack(511, 1023, 1023).to_le_bytes());
        data.extend(pack(1022, 2046, 1023).to_le_bytes());
        let rot_off = data.len() as i32;
        data.extend(((ACF_FIXED48 << 28) | (1 << 24) | 2u32).to_le_bytes());
        data.extend(32767u16.to_le_bytes());
        data.extend(((0.5f32 * 32767.0) as u16 + 32767).to_le_bytes());
        while data.len() % 4 != 0 {
            data.push(0);
        }
        let v = read_vec(&data, 0, 2).unwrap();
        assert!(v[0].1.abs_diff_eq(Vec3::new(0.0, -1.0, 5.0), 1e-6));
        assert!(v[1].1.abs_diff_eq(Vec3::new(10.0 * 511.0 / 511.0, -1.0 + 2.0, 5.0), 1e-3));
        let q = read_quat(&data, rot_off, 2).unwrap();
        assert!(q[0].1.abs_diff_eq(Quat::IDENTITY, 1e-6));
        assert!((q[1].1.x - 0.5).abs() < 1e-4 && (q[1].1.w - 0.75f32.sqrt()).abs() < 1e-4);
        assert_eq!(q[1].0, 1.0);
    }

    #[test]
    fn b64_matches_decoder() {
        for n in 0..10 {
            let d: Vec<u8> = (0..n * 7 + 1).map(|i| (i * 37 + n) as u8).collect();
            assert_eq!(crate::matshader::base64(&b64(&d)).unwrap(), d);
        }
    }

    #[test]
    fn skeleton_text_roundtrip() {
        let s = skel();
        assert_eq!(skeleton_parse(&skeleton_text(&s)).unwrap(), s);
        let j = r#"{"x":{"FinalRefBoneInfo":[{"Name":"root","ParentIndex":-1},{"Name":"a","ParentIndex":0}],
            "FinalRefBonePose":[{"Rotation":{"X":0,"Y":0,"Z":0,"W":1},"Translation":{"X":1,"Y":2,"Z":3},"Scale3D":{"X":1,"Y":1,"Z":1}},
            {"Rotation":{"X":0,"Y":0,"Z":0,"W":1},"Translation":{"X":0,"Y":0,"Z":9},"Scale3D":{"X":1,"Y":1,"Z":1}}]}}"#;
        let k = skeleton_from_json(j).unwrap();
        assert_eq!(k[1].name, "a");
        assert_eq!(k[1].t, Vec3::new(0.0, 0.0, 9.0));
    }
}
