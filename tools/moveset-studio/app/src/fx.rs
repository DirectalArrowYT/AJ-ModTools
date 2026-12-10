//! Effects in the viewport: the meshes and textures a Niagara system draws with, and a per-notify run of the
//! simulation cached frame by frame (1/60 s from the notify's start), so scrubbing the timeline scrubs the effect.
//!
//! Drawing is approximate until materials are translated (phase 3): each mesh particle draws with its material's
//! main texture, opacity from the texture's brightness, tinted by the particle colour.

use crate::import::{self, Fmcli, Image};
use crate::niagara::{MeshEntry, System};
use crate::niagara_sim::Sim;
use anyhow::{Context, Result};
use glam::{EulerRot, Mat4, Quat, Vec3};
use std::collections::HashMap;
use std::sync::Arc;

pub const FPS: f32 = 60.0;
/// longest run kept per notify
const MAX_FRAMES: usize = 600;

#[derive(Clone)]
pub struct FxMesh {
    pub verts: Vec<[f32; 6]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    /// per section: (first index, index count, material path)
    pub sections: Vec<(u32, u32, String)>,
}

#[derive(Default, Clone)]
pub struct FxAssets {
    /// static mesh path -> mesh (None: export failed)
    pub meshes: HashMap<String, Option<FxMesh>>,
    /// material path -> main texture path (None: none found, or a material that is not drawn)
    pub material_tex: HashMap<String, Option<String>>,
    pub textures: HashMap<String, Image>,
    /// material path -> the material with its own translated shader, or why it falls back to the stand-in
    pub materials: HashMap<String, Result<std::sync::Arc<crate::fxmat::FxMaterial>, String>>,
    /// materials skipped as distortion/refraction
    pub skipped: Vec<String>,
    pub notes: Vec<String>,
}

/// UE rotator (degrees) -> quaternion
pub fn rotator(pitch: f32, yaw: f32, roll: f32) -> Quat {
    Quat::from_euler(EulerRot::ZYX, yaw.to_radians(), -pitch.to_radians(), -roll.to_radians())
}

fn load_mesh(fm: &Fmcli, path: &str) -> Result<FxMesh> {
    let d = import::effect_export(fm, path)?;
    let name = import::slug(path);
    let f = import::find_files(&d, ".uemodel")
        .find(|p| p.file_stem().is_some_and(|s| s.to_string_lossy() == name))
        .with_context(|| format!("{path}: no .uemodel"))?;
    let m = crate::ueformat::read_model(&f)?;
    Ok(FxMesh {
        verts: m.positions.iter().zip(&m.normals).map(|(p, n)| [p.x, p.y, p.z, n.x, n.y, n.z]).collect(),
        uvs: m.uvs.clone(),
        indices: m.indices.clone(),
        sections: m.sections.iter().map(|s| (s.first_index, s.tris * 3, s.path.clone())).collect(),
    })
}

/// texture parameter names that hold the main (colour/opacity) texture, best first
const MAIN_TEX: &[&str] = &["texture", "main grayscale texture", "base texture", "basetexture", "maintex", "tex", "main texture", "diffuse"];

/// the main texture of a material instance, following parents; Err for distortion/refraction materials
fn material_texture(fm: &Fmcli, path: &str, depth: u32) -> Result<Option<String>, ()> {
    let low = path.to_lowercase();
    if low.contains("distortion") || low.contains("refract") {
        return Err(());
    }
    if depth > 5 {
        return Ok(None);
    }
    let Ok(j) = import::effect_json(fm, path) else { return Ok(None) };
    let Ok(v) = std::fs::read_to_string(&j).map(|s| serde_json::from_str::<serde_json::Value>(&s).unwrap_or_default()) else {
        return Ok(None);
    };
    let Some(o) = v.as_array().and_then(|a| a.iter().find(|o| o["Type"].as_str().is_some_and(|t| t.starts_with("Material")))) else {
        return Ok(None);
    };
    let p = &o["Properties"];
    let mut params: Vec<(String, String)> = Vec::new();
    for t in p["TextureParameterValues"].as_array().into_iter().flatten() {
        let n = t["ParameterInfo"]["Name"].as_str().unwrap_or("").to_lowercase();
        if let Some(op) = t["ParameterValue"]["ObjectPath"].as_str() {
            params.push((n, op.rsplit_once('.').map(|x| x.0).unwrap_or(op).to_string()));
        }
    }
    for want in MAIN_TEX {
        if let Some((_, t)) = params.iter().find(|(n, _)| n == want) {
            return Ok(Some(t.clone()));
        }
    }
    let parent = p["Parent"]["ObjectPath"].as_str().map(|s| s.rsplit_once('.').map(|x| x.0).unwrap_or(s).to_string());
    if let Some(par) = &parent {
        if let Ok(Some(t)) = material_texture(fm, par, depth + 1) {
            return Ok(Some(t));
        }
        if material_texture(fm, par, depth + 1).is_err() {
            return Err(());
        }
    }
    // any colour texture that is not a normal map, mask or noise
    Ok(params
        .iter()
        .find(|(n, t)| !(n.contains("nomal") || n.contains("normal") || n.contains("mask") || t.ends_with("_N")))
        .map(|x| x.1.clone()))
}

fn load_texture(fm: &Fmcli, path: &str) -> Result<Image> {
    let d = import::effect_export(fm, path)?;
    let name = import::slug(path);
    let f = import::find_files(&d, ".png")
        .find(|p| p.file_stem().is_some_and(|s| s.to_string_lossy() == name))
        .with_context(|| format!("{path}: no png"))?;
    import::read_png(&f)
}

/// renderer -> material per mesh section: the renderer's overrides when it uses them, else the mesh's own
pub fn section_material(r: &crate::niagara::Renderer, mesh: &FxMesh, section: usize) -> String {
    if r.props["bOverrideMaterials"].as_bool().unwrap_or(false) {
        if let Some(m) = r.materials.get(section).or(r.materials.last()) {
            return m.clone();
        }
    }
    mesh.sections.get(section).map(|s| s.2.clone()).unwrap_or_default()
}

/// everything a system's mesh renderers draw with (runs fmcli: call off the UI thread)
pub fn load_assets(fm: &Fmcli, sys: &System) -> FxAssets {
    let mut a = FxAssets::default();
    for e in &sys.emitters {
        for r in &e.renderers {
            if r.kind != "Mesh" {
                if r.enabled {
                    a.notes.push(format!("{}: {} renderer not drawn yet", e.name, r.kind));
                }
                continue;
            }
            for me in &r.meshes {
                if me.mesh.is_empty() || a.meshes.contains_key(&me.mesh) {
                    continue;
                }
                let m = load_mesh(fm, &me.mesh);
                if let Err(err) = &m {
                    a.notes.push(format!("{}: {err:#}", me.mesh));
                }
                a.meshes.insert(me.mesh.clone(), m.ok());
            }
            let mats: Vec<String> = r
                .meshes
                .iter()
                .filter_map(|me| a.meshes.get(&me.mesh).and_then(|m| m.as_ref()))
                .flat_map(|m| (0..m.sections.len().max(1)).map(|s| section_material(r, m, s)).collect::<Vec<_>>())
                .collect();
            for mat in mats {
                if mat.is_empty() || a.material_tex.contains_key(&mat) {
                    continue;
                }
                let t = match material_texture(fm, &mat, 0) {
                    Ok(t) => t,
                    Err(()) => {
                        a.skipped.push(mat.clone());
                        None
                    }
                };
                if let Some(t) = &t {
                    if !a.textures.contains_key(t) {
                        match load_texture(fm, t) {
                            Ok(img) => {
                                a.textures.insert(t.clone(), img);
                            }
                            Err(err) => a.notes.push(format!("{t}: {err:#}")),
                        }
                    }
                }
                if !a.skipped.contains(&mat) {
                    let m = crate::fxmat::load(fm, &mat).map(std::sync::Arc::new).map_err(|e| format!("{e:#}"));
                    if let Err(e) = &m {
                        a.notes.push(format!("{}: stand-in material ({e})", crate::import::slug(&mat)));
                    }
                    a.materials.insert(mat.clone(), m);
                }
                a.material_tex.insert(mat, t);
            }
        }
    }
    a
}

/// one mesh particle to draw: world matrix and colour (linear, HDR)
pub struct FxInst {
    pub mesh: String,
    pub section: usize,
    pub material: String,
    pub model: Mat4,
    pub color: [f32; 4],
    pub dyn0: [f32; 4],
    /// which DynamicMaterialParameter sets the emitter writes (bit 0: the first)
    pub dyn_mask: u32,
}

/// the notify's attachment: socket, offset, rotation, scale, detach time
#[derive(Clone, Debug, PartialEq)]
pub struct Attach {
    pub socket: String,
    pub offset: Vec3,
    pub rot: Quat,
    pub scale: Vec3,
    /// seconds after which the effect stops following the socket (0: never detaches)
    pub detach: f32,
}

impl Attach {
    pub fn of(props: &serde_json::Value) -> Attach {
        let v = |k: &str, keys: [&str; 3], d: f32| {
            let o = &props[k];
            Vec3::new(
                o[keys[0]].as_f64().map(|x| x as f32).unwrap_or(d),
                o[keys[1]].as_f64().map(|x| x as f32).unwrap_or(d),
                o[keys[2]].as_f64().map(|x| x as f32).unwrap_or(d),
            )
        };
        let r = v("RotationOffset", ["Pitch", "Yaw", "Roll"], 0.0);
        Attach {
            socket: props["SocketName"].as_str().unwrap_or("None").to_string(),
            offset: v("LocationOffset", ["X", "Y", "Z"], 0.0),
            rot: rotator(r.x, r.y, r.z),
            scale: v("RelativeScale3D", ["X", "Y", "Z"], 1.0),
            detach: props["DetachOnTimeElapsed"].as_f64().unwrap_or(0.0) as f32,
        }
    }

    /// component transform given the socket's world transform
    pub fn component(&self, socket: Mat4) -> Mat4 {
        socket * Mat4::from_scale_rotation_translation(self.scale, self.rot, self.offset)
    }
}

/// one notify's simulation, advanced on demand and kept per frame
pub struct FxRun {
    pub sys: Arc<System>,
    sim: Option<Sim>,
    pub attach: Attach,
    /// per frame: (owner transform, per emitter its particles)
    pub frames: Vec<(Mat4, Vec<Vec<crate::niagara_sim::Particle>>)>,
    pub done: bool,
    pub error: Option<String>,
}

impl FxRun {
    pub fn new(sys: Arc<System>, attach: Attach) -> FxRun {
        let (sim, error) = match Sim::new(sys.clone(), 1) {
            Ok(s) => (Some(s), None),
            Err(e) => (None, Some(format!("{e:#}"))),
        };
        FxRun { sys, sim, attach, frames: Vec::new(), done: false, error }
    }

    /// simulate up to frame `k` (0 = the notify's first frame). `owner_at(s)` is the component transform
    /// `s` seconds after the notify starts (the caller poses the skeleton).
    pub fn advance(&mut self, k: usize, owner_at: &dyn Fn(f32) -> Mat4) {
        let k = k.min(MAX_FRAMES);
        while self.frames.len() <= k && !self.done {
            let Some(sim) = self.sim.as_mut() else {
                self.done = true;
                break;
            };
            let f = self.frames.len();
            let mut s = f as f32 / FPS;
            if self.attach.detach > 0.0 {
                s = s.min(self.attach.detach);
            }
            let owner = owner_at(s);
            sim.owner = owner;
            if let Err(e) = sim.step(1.0 / FPS) {
                self.error = Some(format!("{e:#}"));
                self.done = true;
                break;
            }
            let parts: Vec<_> = (0..self.sys.emitters.len()).map(|ei| sim.particles(ei)).collect();
            let alive = parts.iter().any(|p| !p.is_empty());
            self.frames.push((owner, parts));
            // the system finished: every emitter complete or idle and nothing left alive
            if !alive && f > 2 && sim.finished() {
                self.done = true;
            }
            if self.frames.len() > MAX_FRAMES {
                self.done = true;
            }
        }
    }

    /// mesh instances to draw at frame k (call `advance` first)
    pub fn draw(&self, k: usize, assets: &FxAssets, out: &mut Vec<FxInst>) {
        let Some((owner, parts)) = self.frames.get(k) else { return };
        for (ei, e) in self.sys.emitters.iter().enumerate() {
            if !e.enabled {
                continue;
            }
            let space = if e.local_space { *owner } else { Mat4::IDENTITY };
            for r in e.renderers.iter().filter(|r| r.enabled && r.kind == "Mesh") {
                // several meshes: Niagara picks one per particle (MeshIndex); the first stands in for now
                let Some(me) = r.meshes.first() else { continue };
                let Some(Some(mesh)) = assets.meshes.get(&me.mesh) else { continue };
                if me.scale == [0.0; 3] {
                    continue;
                }
                for p in &parts[ei] {
                    if p.color[3] <= 0.0 && p.color[..3].iter().all(|c| *c <= 0.0) {
                        continue;
                    }
                    let model = space * particle_matrix(p, me);
                    for s in 0..mesh.sections.len().max(1) {
                        let material = section_material(r, mesh, s);
                        if assets.skipped.contains(&material) {
                            continue;
                        }
                        out.push(FxInst { mesh: me.mesh.clone(), section: s, material, model, color: p.color, dyn0: p.dyn0, dyn_mask: p.dyn_mask });
                    }
                }
            }
        }
    }
}

/// a mesh particle's transform: position, orientation, then the renderer entry's rotation and scale
fn particle_matrix(p: &crate::niagara_sim::Particle, me: &MeshEntry) -> Mat4 {
    let erot = rotator(me.rotation[0], me.rotation[1], me.rotation[2]);
    let scale = p.scale * Vec3::from(me.scale);
    Mat4::from_translation(p.pos)
        * Mat4::from_quat(p.rot)
        * Mat4::from_translation(Vec3::from(me.pivot) * scale)
        * Mat4::from_quat(erot)
        * Mat4::from_scale(scale)
}
