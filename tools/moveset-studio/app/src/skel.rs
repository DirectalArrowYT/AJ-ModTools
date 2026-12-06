//! Skeleton posing and CPU skinning. UE space throughout: global = parent_global * local.

use crate::ueformat::{Anim, Model};
use glam::{Mat4, Quat, Vec3};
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
    /// joint helper bones (`L_elbow_EX`...) the game drives from their joint at runtime
    pub helpers: Vec<Helper>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HelperRule {
    /// follows the joint without its twist (shoulders, hips)
    Swing,
    /// half the joint's bend, no twist (elbows, knees)
    Bend,
    /// half the joint's twist about the limb (wrists, ankles)
    Twist,
}

/// A rotation helper at a limb joint: a leaf `*_EX` bone with the joint's parent and head. Rules as in the
/// io_scene_psk_psa rig (measured from game clips that key them): swing for the upper limb, 0.5 bend for the
/// middle joint, 0.5 twist for the hand/foot.
#[derive(Clone, Debug)]
pub struct Helper {
    pub bone: usize,
    pub joint: usize,
    pub rule: HelperRule,
    /// the limb's direction in the joint's local frame
    pub axis: Vec3,
}

fn is_helper_name(n: &str) -> bool {
    n.to_lowercase().ends_with("_ex")
}

fn helper_rule(joint: &str) -> Option<HelperRule> {
    let n = joint.to_lowercase();
    let has = |ks: &[&str]| ks.iter().any(|k| n.contains(k));
    if has(&["elbow", "knee", "forearm", "calf", "codo", "rodilla"]) {
        Some(HelperRule::Bend)
    } else if has(&["hand", "wrist", "ankle", "foot", "mano", "muneca", "tobillo", "pie"]) {
        Some(HelperRule::Twist)
    } else if has(&["arm", "leg", "thigh", "shoulder", "brazo", "pierna", "muslo"]) {
        Some(HelperRule::Swing)
    } else {
        None
    }
}

fn find_helpers(names: &[String], parents: &[i32], bind_local: &[Mat4], bind_global: &[Mat4]) -> Vec<Helper> {
    let children = |p: usize| (0..names.len()).filter(move |&c| parents[c] == p as i32);
    let mut out = Vec::new();
    for h in 0..names.len() {
        if !is_helper_name(&names[h]) || children(h).next().is_some() || parents[h] < 0 {
            continue;
        }
        let hp = bind_global[h].w_axis.truncate();
        // the joint: a non-helper sibling at the same head (L_elbow_EX -> L_elbow, L_wrist_EX -> L_hand)
        let Some(j) = children(parents[h] as usize)
            .filter(|&j| j != h && !is_helper_name(&names[j]))
            .filter(|&j| bind_global[j].w_axis.truncate().distance(hp) < 0.5)
            .min_by(|&a, &b| {
                let d = |j: usize| bind_global[j].w_axis.truncate().distance(hp);
                d(a).total_cmp(&d(b))
            })
        else {
            continue;
        };
        let Some(rule) = helper_rule(&names[j]).or_else(|| helper_rule(&names[h])) else { continue };
        let (_, jr, jt) = bind_local[j].to_scale_rotation_translation();
        let axis = match rule {
            // the limb coming into the joint (the forearm for a wrist)
            HelperRule::Twist => jr.inverse() * jt,
            // the limb leaving the joint: the child carrying the rest of the chain (the biggest subtree)
            _ => children(j)
                .filter(|&c| !is_helper_name(&names[c]))
                .max_by_key(|&c| subtree(parents, c))
                .map(|c| bind_local[c].w_axis.truncate())
                .unwrap_or(Vec3::X),
        };
        if axis.length() < 1e-4 {
            continue;
        }
        out.push(Helper { bone: h, joint: j, rule, axis: axis.normalize() });
    }
    out
}

fn subtree(parents: &[i32], b: usize) -> usize {
    (0..parents.len())
        .filter(|&i| {
            let mut p = i as i32;
            while p >= 0 {
                if p as usize == b {
                    return true;
                }
                p = parents[p as usize];
            }
            false
        })
        .count()
}

/// swing-twist split of `q` about unit `axis`: (swing, twist), q = swing * twist
fn swing_twist(q: Quat, axis: Vec3) -> (Quat, Quat) {
    let v = Vec3::new(q.x, q.y, q.z);
    let p = axis * v.dot(axis);
    let mut twist = Quat::from_xyzw(p.x, p.y, p.z, q.w);
    if twist.length_squared() < 1e-12 {
        twist = Quat::IDENTITY;
    }
    let twist = twist.normalize();
    (q * twist.inverse(), twist)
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
        let helpers = find_helpers(&names, &parents, &bind_local, &bind_global);
        Skeleton { names, parents, bind_local, bind_global, inv_bind_global, index, sockets, helpers }
    }

    /// anim track index per bone
    pub fn track_map(&self, a: &Anim) -> Vec<Option<usize>> {
        let by: HashMap<String, usize> = a.tracks.iter().enumerate().map(|(i, t)| (t.name.to_lowercase(), i)).collect();
        self.names.iter().map(|n| by.get(&n.to_lowercase()).copied()).collect()
    }

    /// global bone transforms at an anim frame (bind pose for bones the anim has no keys for).
    /// Like the game: a translation the clip only holds constant (one key) comes from this mesh's skeleton, not
    /// the clip (UE "Skeleton" translation retargeting; clips are shared between body shapes, and their constant
    /// face/helper offsets are another skeleton's), and joint helpers the clip doesn't animate follow their joint.
    pub fn pose(&self, anim: Option<(&Anim, &[Option<usize>])>, frame: f32) -> Vec<Mat4> {
        let Some((a, map)) = anim else { return self.bind_global.clone() };
        let mut animated_rot = vec![false; self.names.len()];
        let mut local: Vec<(Vec3, Quat, Vec3)> = self
            .bind_local
            .iter()
            .enumerate()
            .map(|(i, bind)| {
                let (bs, br, bp) = bind.to_scale_rotation_translation();
                let Some(t) = map[i].map(|k| &a.tracks[k]) else { return (bs, br, bp) };
                animated_rot[i] = t.rot.len() > 1;
                let s = if t.scl.len() > 1 { t.sample_scl(frame).unwrap_or(bs) } else { bs };
                let r = t.sample_rot(frame).unwrap_or(br);
                let p = if t.pos.len() > 1 { t.sample_pos(frame).unwrap_or(bp) } else { bp };
                (s, r, p)
            })
            .collect();
        for h in &self.helpers {
            if animated_rot[h.bone] {
                continue;
            }
            let (_, jr0, _) = self.bind_local[h.joint].to_scale_rotation_translation();
            let (_, hr0, _) = self.bind_local[h.bone].to_scale_rotation_translation();
            let jr = local[h.joint].1;
            // the joint's rotation from rest, in its own rest frame
            let d = jr0.inverse() * jr;
            let dl = match h.rule {
                HelperRule::Swing => Quat::from_rotation_arc(h.axis, (d * h.axis).normalize()),
                HelperRule::Bend => Quat::IDENTITY.slerp(swing_twist(d, h.axis).0, 0.5),
                HelperRule::Twist => Quat::IDENTITY.slerp(swing_twist(d, h.axis).1, 0.5),
            };
            // back to the parent's frame, applied on the helper's own rest orientation
            local[h.bone].1 = (jr0 * dl * jr0.inverse() * hr0).normalize();
        }
        let local: Vec<Mat4> = local.into_iter().map(|(s, r, p)| Mat4::from_scale_rotation_translation(s, r, p)).collect();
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
