//! Skeleton posing and CPU skinning. UE space throughout: global = parent_global * local.

use crate::ueformat::{Anim, Model};
use glam::{Mat4, Vec3};
use std::collections::HashMap;

pub struct Skeleton {
    pub names: Vec<String>,
    pub parents: Vec<i32>,
    pub bind_local: Vec<Mat4>,
    pub bind_global: Vec<Mat4>,
    pub inv_bind_global: Vec<Mat4>,
    pub index: HashMap<String, usize>,
    /// socket name -> (bone index, socket local transform)
    pub sockets: HashMap<String, (usize, Mat4)>,
}

fn globals(parents: &[i32], local: &[Mat4]) -> Vec<Mat4> {
    let mut g: Vec<Mat4> = Vec::with_capacity(local.len());
    for (i, l) in local.iter().enumerate() {
        let p = parents[i];
        g.push(if p >= 0 && (p as usize) < i { g[p as usize] * *l } else { *l });
    }
    g
}

impl Skeleton {
    pub fn new(m: &Model) -> Self {
        let names: Vec<String> = m.bones.iter().map(|b| b.name.clone()).collect();
        let parents: Vec<i32> = m.bones.iter().map(|b| b.parent).collect();
        let bind_local: Vec<Mat4> =
            m.bones.iter().map(|b| Mat4::from_scale_rotation_translation(b.scale, b.rot.normalize(), b.pos)).collect();
        let bind_global = globals(&parents, &bind_local);
        let inv_bind_global = bind_global.iter().map(|g| g.inverse()).collect();
        let index: HashMap<String, usize> = names.iter().enumerate().map(|(i, n)| (n.to_lowercase(), i)).collect();
        let sockets = m
            .sockets
            .iter()
            .filter_map(|s| {
                let b = *index.get(&s.bone.to_lowercase())?;
                Some((s.name.to_lowercase(), (b, Mat4::from_rotation_translation(s.rot.normalize(), s.pos))))
            })
            .collect();
        Skeleton { names, parents, bind_local, bind_global, inv_bind_global, index, sockets }
    }

    /// anim track index per bone
    pub fn track_map(&self, a: &Anim) -> Vec<Option<usize>> {
        let by: HashMap<String, usize> = a.tracks.iter().enumerate().map(|(i, t)| (t.name.to_lowercase(), i)).collect();
        self.names.iter().map(|n| by.get(&n.to_lowercase()).copied()).collect()
    }

    /// global bone transforms at an anim frame (bind pose for bones the anim has no keys for)
    pub fn pose(&self, anim: Option<(&Anim, &[Option<usize>])>, frame: f32) -> Vec<Mat4> {
        let Some((a, map)) = anim else { return self.bind_global.clone() };
        let local: Vec<Mat4> = self
            .bind_local
            .iter()
            .enumerate()
            .map(|(i, bind)| {
                let Some(t) = map[i].map(|k| &a.tracks[k]) else { return *bind };
                let (bs, br, bp) = bind.to_scale_rotation_translation();
                let s = t.sample_scl(frame).unwrap_or(bs);
                let r = t.sample_rot(frame).unwrap_or(br);
                let p = t.sample_pos(frame).unwrap_or(bp);
                Mat4::from_scale_rotation_translation(s, r, p)
            })
            .collect();
        globals(&self.parents, &local)
    }

    /// world transform of a bone or socket by name
    pub fn locate(&self, pose: &[Mat4], name: &str) -> Option<Mat4> {
        let n = name.to_lowercase();
        if let Some(&i) = self.index.get(&n) {
            return Some(pose[i]);
        }
        let (b, l) = self.sockets.get(&n)?;
        Some(pose[*b] * *l)
    }
}

/// CPU linear blend skinning into interleaved (pos, normal) vertices
pub fn skin(m: &Model, sk: &Skeleton, pose: &[Mat4], out: &mut Vec<[f32; 6]>) {
    let skin: Vec<Mat4> = pose.iter().zip(&sk.inv_bind_global).map(|(g, ib)| *g * *ib).collect();
    out.clear();
    out.reserve(m.positions.len());
    for (i, p) in m.positions.iter().enumerate() {
        let mut pos = Vec3::ZERO;
        let mut nrm = Vec3::ZERO;
        for &(b, w) in &m.weights[i] {
            if w <= 0.0 {
                continue;
            }
            let s = skin.get(b as usize).copied().unwrap_or(Mat4::IDENTITY);
            pos += s.transform_point3(*p) * w;
            nrm += s.transform_vector3(m.normals[i]) * w;
        }
        let n = nrm.normalize_or_zero();
        out.push([pos.x, pos.y, pos.z, n.x, n.y, n.z]);
    }
}
