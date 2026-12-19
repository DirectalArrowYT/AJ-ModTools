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
    /// vertex colours (COLOR0 of the mesh particle shaders); empty: white, as UE's null colour buffer
    pub colors: Vec<[u8; 4]>,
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

pub(crate) fn load_mesh(fm: &Fmcli, path: &str) -> Result<FxMesh> {
    let d = import::effect_export(fm, path)?;
    let name = import::slug(path);
    let f = import::find_files(&d, ".uemodel")
        .find(|p| p.file_stem().is_some_and(|s| s.to_string_lossy() == name))
        .with_context(|| format!("{path}: no .uemodel"))?;
    let m = crate::ueformat::read_model(&f)?;
    Ok(FxMesh {
        verts: m.positions.iter().zip(&m.normals).map(|(p, n)| [p.x, p.y, p.z, n.x, n.y, n.z]).collect(),
        uvs: m.uvs.clone(),
        colors: m.colors.clone(),
        indices: m.indices.clone(),
        sections: m.sections.iter().map(|s| (s.first_index, s.tris * 3, s.path.clone())).collect(),
    })
}

/// texture parameter names that hold the main (colour/opacity) texture, best first
const MAIN_TEX: &[&str] = &["texture", "main grayscale texture", "base texture", "basetexture", "maintex", "tex", "main texture", "diffuse"];

/// the main texture of a material instance, following parents; Err for distortion/refraction materials
pub(crate) fn material_texture(fm: &Fmcli, path: &str, depth: u32) -> Result<Option<String>, ()> {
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

pub(crate) fn load_texture(fm: &Fmcli, path: &str) -> Result<Image> {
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
            if r.kind == "Sprite" && r.enabled {
                if let Some(mat) = r.materials.first() {
                    load_material(fm, &mut a, mat);
                }
                for (k, v) in [("Alignment", "ENiagaraSpriteAlignment::Unaligned"), ("FacingMode", "ENiagaraSpriteFacingMode::FaceCamera")] {
                    let s = r.props[k].as_str().unwrap_or(v);
                    if !matches!(s, "ENiagaraSpriteAlignment::Unaligned" | "ENiagaraSpriteAlignment::VelocityAligned" | "ENiagaraSpriteFacingMode::FaceCamera" | "ENiagaraSpriteFacingMode::FaceCameraPlane" | "ENiagaraSpriteFacingMode::FaceCameraPosition" | "ENiagaraSpriteFacingMode::FaceCameraDistanceBlend") {
                        a.notes.push(format!("{}: sprite {} drawn camera-facing", e.name, s.rsplit("::").next().unwrap_or(s)));
                    }
                }
                continue;
            }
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
                load_material(fm, &mut a, &mat);
            }
        }
    }
    a
}

/// a material's stand-in texture and its own translated shader, once
fn load_material(fm: &Fmcli, a: &mut FxAssets, mat: &str) {
    if mat.is_empty() || a.material_tex.contains_key(mat) {
        return;
    }
    let t = match material_texture(fm, mat, 0) {
        Ok(t) => t,
        Err(()) => {
            a.skipped.push(mat.to_string());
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
    if !a.skipped.iter().any(|s| s == mat) {
        let m = crate::fxmat::load(fm, mat).map(std::sync::Arc::new).map_err(|e| format!("{e:#}"));
        if let Err(e) = &m {
            a.notes.push(format!("{}: stand-in material ({e})", crate::import::slug(mat)));
        }
        a.materials.insert(mat.to_string(), m);
    }
    a.material_tex.insert(mat.to_string(), t);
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
    /// a sprite renderer's quad (mesh is render::SPRITE_MESH), oriented at render time
    pub sprite: Option<crate::render::Sprite>,
    /// sub-UV cells (render::FxInstance sub, sub2)
    pub sub: [[f32; 4]; 2],
    /// emitter/renderer group, sort mode and normalized age (render::FxSort)
    pub sort: crate::render::FxSort,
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
            // Attached = false: UE spawns the effect at the socket's transform on the notify's frame and leaves it there
            detach: if props["Attached"].as_bool() == Some(false) { 1e-6 } else { props["DetachOnTimeElapsed"].as_f64().unwrap_or(0.0) as f32 },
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
        for (ei, ri) in renderer_order(&self.sys) {
            let e = &self.sys.emitters[ei];
            let r = &e.renderers[ri];
            let space = if e.local_space { *owner } else { Mat4::IDENTITY };
            if r.kind == "Sprite" {
                let sort = |age: f32| crate::render::FxSort { group: (ei * 64 + ri) as u32, mode: crate::render::SortMode::parse(r.props["SortMode"].as_str().unwrap_or("")), age };
                let Some(material) = r.materials.first().cloned() else { continue };
                if assets.skipped.contains(&material) {
                    continue;
                }
                let (sub, blend) = renderer_sub(&r.props);
                let velocity = r.props["Alignment"].as_str() == Some("ENiagaraSpriteAlignment::VelocityAligned");
                let position = r.props["FacingMode"].as_str().is_some_and(|f| f.contains("FaceCameraPosition") || f.contains("DistanceBlend"));
                for p in &parts[ei] {
                    if p.color[3] <= 0.0 && p.color[..3].iter().all(|c| *c <= 0.0) {
                        continue;
                    }
                    let facing = if velocity {
                        crate::render::Facing::Velocity(space.transform_vector3(p.vel))
                    } else if position {
                        crate::render::Facing::CameraPosition
                    } else {
                        crate::render::Facing::Camera
                    };
                    let sprite = crate::render::Sprite { center: space.transform_point3(p.pos), size: p.sprite_size, rot: p.sprite_rot.to_radians(), facing };
                    out.push(FxInst {
                        mesh: crate::render::SPRITE_MESH.to_string(),
                        section: 0,
                        material: material.clone(),
                        model: Mat4::IDENTITY,
                        color: p.color,
                        dyn0: p.dyn0,
                        dyn_mask: p.dyn_mask,
                        sprite: Some(sprite),
                        sub: sub_cells(sub, p.sub_image, blend),
                        sort: sort(p.age01),
                    });
                }
            } else {

                let sort = |age: f32| crate::render::FxSort { group: (ei * 64 + ri) as u32, mode: crate::render::SortMode::parse(r.props["SortMode"].as_str().unwrap_or("")), age };
                // several meshes: Niagara picks one per particle (MeshIndex); the first stands in for now
                let Some(me) = r.meshes.first() else { continue };
                let Some(Some(mesh)) = assets.meshes.get(&me.mesh) else { continue };
                if me.scale == [0.0; 3] {
                    continue;
                }
                // sprite sheets on meshes: the renderer's SubImageSize and the particle's SubImageIndex, as for sprites
                let (sub, blend) = renderer_sub(&r.props);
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
                        // UE moves only the SubUV interpolants into the cell: a material reading plain UVs keeps them
                        // (the stand-in draws one cell, the nearest it gets)
                        let cells = match assets.materials.get(&material) {
                            Some(Ok(m)) if !m.subuv => NO_SUB,
                            _ => sub_cells(sub, p.sub_image, blend),
                        };
                        out.push(FxInst { mesh: me.mesh.clone(), section: s, material, model, color: p.color, dyn0: p.dyn0, dyn_mask: p.dyn_mask, sprite: None, sub: cells, sort: sort(p.age01) });
                    }
                }
            }
        }
    }
}

/// a Niagara sprite or mesh renderer's sprite sheet: SubImageSize (columns, rows) and bSubImageBlend
pub fn renderer_sub(props: &serde_json::Value) -> ((f32, f32), bool) {
    let size = props["SubImageSize"]
        .as_object()
        .map(|s| (s["X"].as_f64().unwrap_or(1.0).max(1.0) as f32, s["Y"].as_f64().unwrap_or(1.0).max(1.0) as f32))
        .unwrap_or((1.0, 1.0));
    (size, props["bSubImageBlend"].as_bool().unwrap_or(false))
}

/// the enabled sprite and mesh renderers of the enabled emitters in drawing order: by SortOrderHint, low first,
/// emitter and renderer order otherwise (UE 5.4 NiagaraSystemRenderData sorts its renderers the same way)
pub fn renderer_order(sys: &System) -> Vec<(usize, usize)> {
    let mut v: Vec<(i64, usize, usize)> = Vec::new();
    for (ei, e) in sys.emitters.iter().enumerate().filter(|(_, e)| e.enabled) {
        for (ri, r) in e.renderers.iter().enumerate().filter(|(_, r)| r.enabled && (r.kind == "Sprite" || r.kind == "Mesh")) {
            v.push((r.props["SortOrderHint"].as_i64().unwrap_or(0), ei, ri));
        }
    }
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| (x.1, x.2)).collect()
}

/// the whole texture (no sub-UV)
pub const NO_SUB: [[f32; 4]; 2] = [[0.0; 4], [1.0, 1.0, 0.0, 0.0]];

/// a sub-UV image index as the cells of frame A and B (`cols` x `rows` images, row-major from the top left)
/// and the blend between them
pub fn sub_cells((cols, rows): (f32, f32), index: f32, blend: bool) -> [[f32; 4]; 2] {
    if cols <= 1.0 && rows <= 1.0 {
        return NO_SUB;
    }
    let a = index.floor().max(0.0);
    let cell = |i: f32| ((i % cols) / cols, ((i / cols).floor() % rows) / rows);
    let ((ax, ay), (bx, by)) = (cell(a), cell(a + 1.0));
    [[ax, ay, bx, by], [1.0 / cols, 1.0 / rows, if blend { index - a } else { 0.0 }, 0.0]]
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

/// a red line in the Effects panel when materials fell back to the stand-in because no Oodle library was found
/// (the game's shaders are Oodle-compressed: without it nothing looks like the game)
pub fn oodle_warning<'a, T: 'a, E: std::fmt::Display + 'a>(ui: &mut egui::Ui, materials: impl Iterator<Item = &'a Result<T, E>>) {
    let n = materials.filter(|m| m.as_ref().err().is_some_and(|e| e.to_string().contains("no Oodle library"))).count();
    if n > 0 {
        ui.colored_label(
            egui::Color32::from_rgb(230, 90, 80),
            egui::RichText::new(format!(
                "{n} material(s) drawn with the plain stand-in: no Oodle library to read the game's shaders. Set MS_OODLE to \
                 liboodle-data-shared.so (Linux) / oodle-data-shared.dll (Windows), or keep it next to fmcli."
            ))
            .size(11.0),
        );
    }
}

#[cfg(test)]
mod sub_tests {
    use super::*;

    #[test]
    fn mesh_renderer_sprite_sheet() {
        // NS_ef_Pl02_Unguard_*: a mesh renderer with a 4x4 sheet, no blend
        let props = serde_json::json!({"SubImageSize": {"X": 4.0, "Y": 4.0}, "bSubImageBlend": false});
        let (size, blend) = renderer_sub(&props);
        assert_eq!((size, blend), ((4.0, 4.0), false));
        // image 5: column 1, row 1 of a 4x4 sheet, a quarter cell
        let c = sub_cells(size, 5.0, blend);
        assert_eq!(c[0][..2], [0.25, 0.25]);
        assert_eq!(c[1][..3], [0.25, 0.25, 0.0]);
        // no SubImageSize: the whole texture, as before
        assert_eq!(sub_cells(renderer_sub(&serde_json::json!({})).0, 3.0, false), NO_SUB);
    }
}
