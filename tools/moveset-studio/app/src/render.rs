//! Offscreen viewport: CPU-skinned mesh, checker floor, translucent hitbox spheres.
//! Renders into its own texture each frame; egui shows it as an image.

use glam::{Mat4, Vec3, Vec4};
use std::f32::consts::PI;
use wgpu::util::DeviceExt;

/// the viewport renders into sRGB (shaders write linear, blending happens in linear) and egui reads the same texture
/// through a plain Rgba8Unorm view, so it gets display values
const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

const SHADER: &str = r#"
struct U { view_proj: mat4x4<f32>, color: vec4<f32>, params: vec4<f32> };
@group(0) @binding(0) var<uniform> u: U;

struct VO { @builtin(position) clip: vec4<f32>, @location(0) world: vec3<f32>, @location(1) n: vec3<f32>, @location(2) color: vec4<f32> };

// display value -> linear (the target encodes back to sRGB)
fn lin(c: vec4<f32>) -> vec4<f32> {
    let x = clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let l = select(pow((x + 0.055) / 1.055, vec3<f32>(2.4)), x / 12.92, x <= vec3<f32>(0.04045));
    return vec4<f32>(l, c.a);
}

@vertex fn vs_solid(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>) -> VO {
    var o: VO;
    o.clip = u.view_proj * vec4<f32>(p, 1.0);
    o.world = p; o.n = n; o.color = u.color;
    return o;
}

@vertex fn vs_inst(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>,
                   @location(2) m0: vec4<f32>, @location(3) m1: vec4<f32>, @location(4) m2: vec4<f32>, @location(5) m3: vec4<f32>,
                   @location(6) c: vec4<f32>) -> VO {
    let m = mat4x4<f32>(m0, m1, m2, m3);
    let w = m * vec4<f32>(p, 1.0);
    var o: VO;
    o.clip = u.view_proj * w;
    o.world = w.xyz; o.n = normalize((m * vec4<f32>(n, 0.0)).xyz); o.color = c;
    return o;
}

@fragment fn fs_main(i: VO, @builtin(front_facing) ff: bool) -> @location(0) vec4<f32> {
    var n = normalize(i.n);
    if (!ff) { n = -n; }
    if (u.params.x > 0.5) {           // floor checker, 50 cm squares
        let c = floor(i.world.x / 50.0) + floor(i.world.y / 50.0);
        let k = select(0.20, 0.25, (c - 2.0 * floor(c / 2.0)) > 0.5);
        let fade = clamp(1.0 - length(i.world.xy) / 600.0, 0.0, 1.0);
        return lin(vec4<f32>(vec3<f32>(k) * (0.4 + 0.6 * fade), 1.0));
    }
    let l = normalize(vec3<f32>(0.4, -0.5, 0.75));
    let d = max(dot(n, l), 0.0);
    let rim = pow(1.0 - abs(n.z * 0.3 + 0.7 * dot(n, l)), 2.0);
    if (u.params.y > 0.5) {           // translucent volume
        return lin(vec4<f32>(i.color.rgb * (0.6 + 0.4 * d), i.color.a));
    }
    return lin(vec4<f32>(i.color.rgb * (0.25 + 0.75 * d) + vec3<f32>(0.04) * rim, 1.0));
}

// textured character: diffuse texture with a soft two-tone (toon-ish) light
@group(1) @binding(0) var t_diffuse: texture_2d<f32>;
@group(1) @binding(1) var s_diffuse: sampler;

struct TO { @builtin(position) clip: vec4<f32>, @location(0) n: vec3<f32>, @location(1) uv: vec2<f32> };

@vertex fn vs_tex(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>, @location(2) uv: vec2<f32>) -> TO {
    var o: TO;
    o.clip = u.view_proj * vec4<f32>(p, 1.0);
    o.n = n; o.uv = uv;
    return o;
}

@fragment fn fs_tex(i: TO, @builtin(front_facing) ff: bool) -> @location(0) vec4<f32> {
    var n = normalize(i.n);
    if (!ff) { n = -n; }
    let c = textureSample(t_diffuse, s_diffuse, i.uv);
    let l = normalize(vec3<f32>(0.4, -0.5, 0.75));
    let d = dot(n, l);
    let shade = mix(0.62, 1.0, smoothstep(0.0, 0.12, d));
    return lin(vec4<f32>(c.rgb * shade, 1.0));
}

// effect mesh particles (approximate until materials are translated): the main texture's brightness is the
// opacity, the particle colour (HDR) is the emission, rolled off with 1 - exp(-c); premultiplied alpha blend
struct FO { @builtin(position) clip: vec4<f32>, @location(0) uv: vec2<f32>, @location(1) color: vec4<f32> };

@vertex fn vs_fx(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>, @location(2) uv: vec2<f32>,
                 @location(3) m0: vec4<f32>, @location(4) m1: vec4<f32>, @location(5) m2: vec4<f32>, @location(6) m3: vec4<f32>,
                 @location(7) c: vec4<f32>) -> FO {
    let m = mat4x4<f32>(m0, m1, m2, m3);
    var o: FO;
    o.clip = u.view_proj * (m * vec4<f32>(p, 1.0));
    o.uv = uv; o.color = c;
    return o;
}

@fragment fn fs_fx(i: FO) -> @location(0) vec4<f32> {
    let t = textureSample(t_diffuse, s_diffuse, i.uv);
    let lum = max(t.r, max(t.g, t.b));
    let op = clamp(clamp(i.color.a, 0.0, 1.0) * lum * t.a, 0.0, 1.0);
    let e = vec3<f32>(1.0) - exp(-max(i.color.rgb, vec3<f32>(0.0)));
    return vec4<f32>(lin(vec4<f32>(e, 1.0)).rgb * op, op);
}
"#;

/// one effect mesh instance: mesh key, index range, its material (key of `add_fx_mat`, drawn with its own
/// translated shader) or else the stand-in texture key ("" = white)
pub struct FxDraw {
    pub mesh: String,
    pub first: u32,
    pub count: u32,
    pub mat: String,
    pub tex: String,
    pub dyn_mask: u32,
    pub inst: FxInstance,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct FxInstance {
    pub model: [[f32; 4]; 4],
    pub color: [f32; 4],
    pub dyn0: [f32; 4],
}

/// a material's pipeline and its resources; bind group 0 per dynamic-parameter mask (cb2 differs)
struct FxMatGpu {
    pipeline: wgpu::RenderPipeline,
    layout0: wgpu::BindGroupLayout,
    cbs: std::collections::BTreeMap<u32, wgpu::Buffer>,
    views: std::collections::BTreeMap<u32, wgpu::TextureView>,
    storage: std::collections::BTreeMap<u32, wgpu::Buffer>,
    samplers: std::collections::BTreeMap<u32, wgpu::Sampler>,
    groups: std::collections::HashMap<u32, wgpu::BindGroup>,
    vf_keep: Vec<wgpu::Buffer>,
    vf_rows: usize,
    view_rows: usize,
    vsu: wgpu::Buffer,
    vsu_bind: wgpu::BindGroup,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vsu {
    raster: [[f32; 4]; 4],
    ue_clip: [[f32; 4]; 4],
    pvt: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniform {
    view_proj: [[f32; 4]; 4],
    color: [f32; 4],
    params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Instance {
    pub model: [[f32; 4]; 4],
    pub color: [f32; 4],
}

struct Uni {
    buf: wgpu::Buffer,
    bind: wgpu::BindGroup,
}

/// one draw of the character mesh: index range and its texture
struct Part {
    first: u32,
    count: u32,
    bind: wgpu::BindGroup,
}

pub struct Viewport {
    solid: wgpu::RenderPipeline,
    tex: wgpu::RenderPipeline,
    tbgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uv: Option<wgpu::Buffer>,
    parts: Vec<Part>,
    inst: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    u_mesh: Uni,
    u_floor: Uni,
    u_inst: Uni,
    floor: wgpu::Buffer,
    sphere: (wgpu::Buffer, wgpu::Buffer, u32),
    mesh: Option<(wgpu::Buffer, wgpu::Buffer, u32, usize)>,
    inst_buf: Option<(wgpu::Buffer, usize)>,
    fx: wgpu::RenderPipeline,
    fx_meshes: std::collections::HashMap<String, (wgpu::Buffer, wgpu::Buffer, wgpu::Buffer)>,
    fx_tex: std::collections::HashMap<String, wgpu::BindGroup>,
    fx_white: Option<wgpu::BindGroup>,
    fx_buf: Option<(wgpu::Buffer, usize)>,
    fx_mats: std::collections::HashMap<String, Result<FxMatGpu, String>>,
    target: Option<(wgpu::Texture, wgpu::TextureView, wgpu::TextureView, [u32; 2])>,
    pub tex_id: Option<egui::TextureId>,
}

fn uni(device: &wgpu::Device, bgl: &wgpu::BindGroupLayout) -> Uni {
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("uniform"),
        size: std::mem::size_of::<Uniform>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: bgl,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() }],
    });
    Uni { buf, bind }
}

fn sphere_mesh() -> (Vec<[f32; 6]>, Vec<u32>) {
    let (rings, segs) = (12u32, 20u32);
    let mut v = Vec::new();
    for r in 0..=rings {
        let th = PI * r as f32 / rings as f32;
        for s in 0..=segs {
            let ph = 2.0 * PI * s as f32 / segs as f32;
            let n = Vec3::new(th.sin() * ph.cos(), th.sin() * ph.sin(), th.cos());
            v.push([n.x, n.y, n.z, n.x, n.y, n.z]);
        }
    }
    let mut i = Vec::new();
    for r in 0..rings {
        for s in 0..segs {
            let a = r * (segs + 1) + s;
            let b = a + segs + 1;
            i.extend([a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    (v, i)
}

const VERT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: 24,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
};
const UV: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: 8,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![2 => Float32x2],
};
const FXINST: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: 96,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &wgpu::vertex_attr_array![3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Float32x4],
};
const INST: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: 80,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &wgpu::vertex_attr_array![2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4],
};

impl Viewport {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("viewport"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let tbgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("diffuse"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let tlayout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bgl), Some(&tbgl)],
            immediate_size: 0,
        });
        let pipe = |vs: &str, fs: &str, layout: &wgpu::PipelineLayout, buffers: &[wgpu::VertexBufferLayout], blend: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(vs),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(!blend),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR,
                        blend: blend.then_some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let solid = pipe("vs_solid", "fs_main", &layout, &[VERT], false);
        let inst = pipe("vs_inst", "fs_main", &layout, &[VERT, INST], true);
        let tex = pipe("vs_tex", "fs_tex", &tlayout, &[VERT, UV], false);
        let fx = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fx"),
            layout: Some(&tlayout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_fx"),
                compilation_options: Default::default(),
                buffers: &[VERT, UV, FXINST],
            },
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_fx"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("diffuse"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let s = 4000.0f32; // big enough for root-motion rushes in the training stage
        let floor: Vec<[f32; 6]> = [[-s, -s], [s, -s], [s, s], [-s, -s], [s, s], [-s, s]]
            .iter()
            .map(|p| [p[0], p[1], 0.0, 0.0, 0.0, 1.0])
            .collect();
        let floor = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("floor"),
            contents: bytemuck::cast_slice(&floor),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let (sv, si) = sphere_mesh();
        let sphere = (
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("sphere"),
                contents: bytemuck::cast_slice(&sv),
                usage: wgpu::BufferUsages::VERTEX,
            }),
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("sphere idx"),
                contents: bytemuck::cast_slice(&si),
                usage: wgpu::BufferUsages::INDEX,
            }),
            si.len() as u32,
        );
        Viewport {
            u_mesh: uni(device, &bgl),
            u_floor: uni(device, &bgl),
            u_inst: uni(device, &bgl),
            solid,
            tex,
            tbgl,
            sampler,
            uv: None,
            parts: Vec::new(),
            inst,
            fx,
            fx_meshes: Default::default(),
            fx_tex: Default::default(),
            fx_white: None,
            fx_buf: None,
            fx_mats: Default::default(),
            bgl,
            floor,
            sphere,
            mesh: None,
            inst_buf: None,
            target: None,
            tex_id: None,
        }
    }

    pub fn set_mesh(&mut self, device: &wgpu::Device, verts: &[[f32; 6]], indices: &[u32]) {
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh"),
            contents: bytemuck::cast_slice(verts),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        });
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh idx"),
            contents: bytemuck::cast_slice(indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        self.mesh = Some((vb, ib, indices.len() as u32, verts.len()));
        self.uv = None;
        self.parts.clear();
    }

    /// Textures for the mesh set by `set_mesh`: per section (first index, index count, RGBA image or None for plain
    /// grey). Without this the mesh draws untextured.
    pub fn set_textures(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        uvs: &[[f32; 2]],
        parts: &[(u32, u32, Option<&crate::import::Image>)],
    ) {
        self.uv = Some(device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh uv"),
            contents: bytemuck::cast_slice(uvs),
            usage: wgpu::BufferUsages::VERTEX,
        }));
        let grey = crate::import::Image { w: 1, h: 1, rgba: vec![184, 179, 173, 255] };
        self.parts = parts
            .iter()
            .map(|&(first, count, img)| Part { first, count, bind: self.texture_bind(device, queue, img.unwrap_or(&grey)) })
            .collect();
    }

    fn texture_bind(&self, device: &wgpu::Device, queue: &wgpu::Queue, img: &crate::import::Image) -> wgpu::BindGroup {
                let size = wgpu::Extent3d { width: img.w, height: img.h, depth_or_array_layers: 1 };
                let t = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("diffuse"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                queue.write_texture(
                    t.as_image_copy(),
                    &img.rgba,
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(img.w * 4), rows_per_image: None },
                    size,
                );
                let view = t.create_view(&Default::default());
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &self.tbgl,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    ],
                })
    }

    pub fn has_fx_mesh(&self, key: &str) -> bool {
        self.fx_meshes.contains_key(key)
    }

    pub fn add_fx_mesh(&mut self, device: &wgpu::Device, key: &str, verts: &[[f32; 6]], uvs: &[[f32; 2]], indices: &[u32]) {
        let mk = |label, contents: &[u8], usage| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents, usage });
        let uvs: Vec<[f32; 2]> = if uvs.len() == verts.len() { uvs.to_vec() } else { vec![[0.0; 2]; verts.len()] };
        self.fx_meshes.insert(
            key.to_string(),
            (
                mk("fx mesh", bytemuck::cast_slice(verts), wgpu::BufferUsages::VERTEX),
                mk("fx uv", bytemuck::cast_slice(&uvs), wgpu::BufferUsages::VERTEX),
                mk("fx idx", bytemuck::cast_slice(indices), wgpu::BufferUsages::INDEX),
            ),
        );
    }

    pub fn has_fx_tex(&self, key: &str) -> bool {
        self.fx_tex.contains_key(key)
    }

    pub fn add_fx_tex(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, key: &str, img: &crate::import::Image) {
        let b = self.texture_bind(device, queue, img);
        self.fx_tex.insert(key.to_string(), b);
    }

    pub fn has_fx_mat(&self, key: &str) -> bool {
        self.fx_mats.contains_key(key)
    }

    /// the material's own pipeline; Err (kept, so it isn't retried) when wgpu rejects it, and the stand-in draws
    pub fn fx_mat_status(&self, key: &str) -> Option<Result<(), String>> {
        self.fx_mats.get(key).map(|r| r.as_ref().map(|_| ()).map_err(|e| e.clone()))
    }

    pub fn add_fx_mat(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, key: &str, m: &crate::fxmat::FxMaterial) {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let r = fx_material(device, queue, m);
        let err = pollster::block_on(scope.pop());
        let r = match (r, err) {
            (Ok(g), None) => Ok(g),
            (_, Some(e)) => Err(format!("{e}")),
            (Err(e), None) => Err(e),
        };
        match &r {
            Ok(_) => eprintln!("fx material {key}: own shader"),
            Err(e) => eprintln!("fx material {key}: stand-in ({e})"),
        }
        self.fx_mats.insert(key.to_string(), r);
    }

    /// the last rendered frame as sRGB RGBA8 (width, height, pixels), read back from the GPU (blocks until done)
    pub fn read_pixels(&self, rs: &egui_wgpu::RenderState) -> Option<(u32, u32, Vec<u8>)> {
        let (tex, _, _, [w, h]) = self.target.as_ref()?;
        let (device, queue) = (&rs.device, &rs.queue);
        let row = (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(*h) } },
            wgpu::Extent3d { width: *w, height: *h, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().ok()?.ok()?;
        let data = slice.get_mapped_range();
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..*h as usize {
            out.extend_from_slice(&data[y * row as usize..y * row as usize + *w as usize * 4]);
        }
        drop(data);
        buf.unmap();
        Some((*w, *h, out))
    }

    pub fn update_mesh(&self, queue: &wgpu::Queue, verts: &[[f32; 6]]) {
        if let Some((vb, _, _, n)) = &self.mesh {
            if *n == verts.len() {
                queue.write_buffer(vb, 0, bytemuck::cast_slice(verts));
            }
        }
    }

    /// render one frame; returns the egui texture to show
    pub fn render(
        &mut self,
        rs: &egui_wgpu::RenderState,
        size: [u32; 2],
        view_proj: Mat4,
        spheres: &[Instance],
        fx: &[FxDraw],
        fx_time: f32,
    ) -> egui::TextureId {
        let (device, queue) = (&rs.device, &rs.queue);
        let size = [size[0].max(16), size[1].max(16)];
        if self.target.as_ref().map(|t| t.3) != Some(size) {
            let mk = |format, usage| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("viewport"),
                    size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
            };
            let color = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("viewport"),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: COLOR,
                // COPY_SRC: read_pixels (GIF export)
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[wgpu::TextureFormat::Rgba8Unorm],
            });
            let depth = mk(DEPTH, wgpu::TextureUsages::RENDER_ATTACHMENT);
            let cv = color.create_view(&Default::default());
            let ev = color.create_view(&wgpu::TextureViewDescriptor { format: Some(wgpu::TextureFormat::Rgba8Unorm), ..Default::default() });
            let dv = depth.create_view(&Default::default());
            let mut r = rs.renderer.write();
            match self.tex_id {
                Some(id) => r.update_egui_texture_from_wgpu_texture(device, &ev, wgpu::FilterMode::Linear, id),
                None => self.tex_id = Some(r.register_native_texture(device, &ev, wgpu::FilterMode::Linear)),
            }
            drop(r);
            self.target = Some((color, cv, dv, size));
        }
        let vp = view_proj.to_cols_array_2d();
        let w = |u: &Uni, color: [f32; 4], params: [f32; 4]| {
            queue.write_buffer(&u.buf, 0, bytemuck::bytes_of(&Uniform { view_proj: vp, color, params }))
        };
        w(&self.u_mesh, [0.72, 0.70, 0.68, 1.0], [0.0; 4]);
        w(&self.u_floor, [1.0; 4], [1.0, 0.0, 0.0, 0.0]);
        w(&self.u_inst, [1.0; 4], [0.0, 1.0, 0.0, 0.0]);
        if !spheres.is_empty() {
            let need = spheres.len();
            if self.inst_buf.as_ref().map(|b| b.1 < need).unwrap_or(true) {
                self.inst_buf = Some((
                    device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("instances"),
                        size: (need.max(16) * std::mem::size_of::<Instance>()) as u64,
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    }),
                    need.max(16),
                ));
            }
            queue.write_buffer(&self.inst_buf.as_ref().unwrap().0, 0, bytemuck::cast_slice(spheres));
        }
        if !fx.is_empty() {
            if self.fx_white.is_none() {
                let white = crate::import::Image { w: 1, h: 1, rgba: vec![255; 4] };
                self.fx_white = Some(self.texture_bind(device, queue, &white));
            }
            let need = fx.len();
            if self.fx_buf.as_ref().map(|b| b.1 < need).unwrap_or(true) {
                self.fx_buf = Some((
                    device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("fx instances"),
                        size: (need.next_power_of_two().max(64) * std::mem::size_of::<FxInstance>()) as u64,
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    }),
                    need.next_power_of_two().max(64),
                ));
            }
            let inst: Vec<FxInstance> = fx.iter().map(|d| d.inst).collect();
            queue.write_buffer(&self.fx_buf.as_ref().unwrap().0, 0, bytemuck::cast_slice(&inst));
            // per-frame material state: the View buffer, the VS camera, a bind group per dynamic-parameter mask
            let vparams = crate::fxmat::ViewParams { raster: view_proj, size: [size[0] as f32, size[1] as f32], time: fx_time };
            let mut masks: std::collections::HashMap<&str, Vec<u32>> = Default::default();
            for d in fx {
                let e = masks.entry(d.mat.as_str()).or_default();
                if !e.contains(&d.dyn_mask) {
                    e.push(d.dyn_mask);
                }
            }
            for (key, ms) in masks {
                let Some(Ok(g)) = self.fx_mats.get_mut(key) else { continue };
                let (view, ue_clip, eye) = crate::fxmat::view_buffer(&vparams, g.view_rows);
                if let Some(b) = g.cbs.get(&crate::fxmat::VIEW_SLOT) {
                    queue.write_buffer(b, 0, bytemuck::cast_slice(&view));
                }
                let vsu = Vsu { raster: vp, ue_clip: ue_clip.to_cols_array_2d(), pvt: [-eye.x, -eye.y, -eye.z, 0.0] };
                queue.write_buffer(&g.vsu, 0, bytemuck::bytes_of(&vsu));
                for m in ms {
                    if !g.groups.contains_key(&m) {
                        let b = fx_group(device, queue, g, m);
                        g.groups.insert(m, b);
                    }
                }
            }
        }
        let (_, cv, dv, _) = self.target.as_ref().unwrap();
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("viewport"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: cv,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.0116, g: 0.0137, b: 0.0185, a: 1.0 }), // linear for sRGB 0.11, 0.12, 0.14
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: dv,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&self.solid);
            pass.set_bind_group(0, &self.u_floor.bind, &[]);
            pass.set_vertex_buffer(0, self.floor.slice(..));
            pass.draw(0..6, 0..1);
            if let (Some((vb, ib, _, _)), Some(uv), false) = (&self.mesh, &self.uv, self.parts.is_empty()) {
                pass.set_pipeline(&self.tex);
                pass.set_bind_group(0, &self.u_mesh.bind, &[]);
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.set_vertex_buffer(1, uv.slice(..));
                pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                for p in &self.parts {
                    pass.set_bind_group(1, &p.bind, &[]);
                    pass.draw_indexed(p.first..p.first + p.count, 0, 0..1);
                }
            } else if let Some((vb, ib, n, _)) = &self.mesh {
                pass.set_bind_group(0, &self.u_mesh.bind, &[]);
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..*n, 0, 0..1);
            }
            if !spheres.is_empty() {
                pass.set_pipeline(&self.inst);
                pass.set_bind_group(0, &self.u_inst.bind, &[]);
                pass.set_vertex_buffer(0, self.sphere.0.slice(..));
                pass.set_vertex_buffer(1, self.inst_buf.as_ref().unwrap().0.slice(..));
                pass.set_index_buffer(self.sphere.1.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..self.sphere.2, 0, 0..spheres.len() as u32);
            }
            if !fx.is_empty() {
                pass.set_vertex_buffer(2, self.fx_buf.as_ref().unwrap().0.slice(..));
                // consecutive draws of the same mesh range and material go in one instanced call
                let mut i = 0;
                while i < fx.len() {
                    let d = &fx[i];
                    let mut j = i + 1;
                    while j < fx.len()
                        && fx[j].mesh == d.mesh
                        && fx[j].first == d.first
                        && fx[j].count == d.count
                        && fx[j].mat == d.mat
                        && fx[j].tex == d.tex
                        && fx[j].dyn_mask == d.dyn_mask
                    {
                        j += 1;
                    }
                    if let Some((vb, uvb, ib)) = self.fx_meshes.get(&d.mesh) {
                        match self.fx_mats.get(&d.mat) {
                            Some(Ok(g)) if g.groups.contains_key(&d.dyn_mask) => {
                                pass.set_pipeline(&g.pipeline);
                                pass.set_bind_group(0, &g.groups[&d.dyn_mask], &[]);
                                pass.set_bind_group(1, &g.vsu_bind, &[]);
                            }
                            _ => {
                                pass.set_pipeline(&self.fx);
                                pass.set_bind_group(0, &self.u_inst.bind, &[]);
                                let bind = self.fx_tex.get(&d.tex).or(self.fx_white.as_ref()).unwrap();
                                pass.set_bind_group(1, bind, &[]);
                            }
                        }
                        pass.set_vertex_buffer(0, vb.slice(..));
                        pass.set_vertex_buffer(1, uvb.slice(..));
                        pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                        pass.draw_indexed(d.first..d.first + d.count, 0, i as u32..j as u32);
                    }
                    i = j;
                }
            }
        }
        queue.submit([enc.finish()]);
        let _ = &self.bgl;
        self.tex_id.unwrap()
    }
}

fn mipmapped(device: &wgpu::Device, queue: &wgpu::Queue, img: &crate::import::Image, format: wgpu::TextureFormat) -> wgpu::Texture {
    // box-filtered mips on the CPU (in the stored encoding; close enough for effect masks)
    let mut levels = vec![(img.w, img.h, img.rgba.clone())];
    while let Some(&(w, h, ref px)) = levels.last() {
        if w == 1 && h == 1 {
            break;
        }
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut out = vec![0u8; (nw * nh * 4) as usize];
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let mut sum = 0u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (sx, sy) = ((x * 2 + dx).min(w - 1), (y * 2 + dy).min(h - 1));
                        sum += px[((sy * w + sx) * 4 + c) as usize] as u32;
                    }
                    out[((y * nw + x) * 4 + c) as usize] = ((sum + 2) / 4) as u8;
                }
            }
        }
        levels.push((nw, nh, out));
    }
    let t = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("fx material"),
        size: wgpu::Extent3d { width: img.w, height: img.h, depth_or_array_layers: 1 },
        mip_level_count: levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (i, (w, h, px)) in levels.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &t, mip_level: i as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            px,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: None },
            wgpu::Extent3d { width: *w, height: *h, depth_or_array_layers: 1 },
        );
    }
    t
}

fn fx_material(device: &wgpu::Device, queue: &wgpu::Queue, m: &crate::fxmat::FxMaterial) -> Result<FxMatGpu, String> {
    fx_material_with(device, queue, m, &m.vs, COLOR, true, &[VERT, UV, FXINST], std::mem::size_of::<Vsu>())
}

#[allow(clippy::too_many_arguments)]
fn fx_material_with(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    m: &crate::fxmat::FxMaterial,
    vs_src: &str,
    format: wgpu::TextureFormat,
    blended: bool,
    buffers: &[wgpu::VertexBufferLayout],
    vsu_size: usize,
) -> Result<FxMatGpu, String> {
    use crate::fxmat::Blend;
    use crate::wgsl::ResKind;
    let fs = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("fx material ps"), source: wgpu::ShaderSource::Wgsl(m.t.wgsl.as_str().into()) });
    let vs = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("fx material vs"), source: wgpu::ShaderSource::Wgsl(vs_src.into()) });
    let c = |src, dst| wgpu::BlendComponent { src_factor: src, dst_factor: dst, operation: wgpu::BlendOperation::Add };
    use wgpu::BlendFactor as F;
    let blend = match m.blend {
        Blend::Translucent => wgpu::BlendState { color: c(F::SrcAlpha, F::OneMinusSrcAlpha), alpha: c(F::Zero, F::OneMinusSrcAlpha) },
        Blend::Additive => wgpu::BlendState { color: c(F::One, F::One), alpha: c(F::Zero, F::One) },
        Blend::Modulate => wgpu::BlendState { color: c(F::Dst, F::Zero), alpha: c(F::Zero, F::One) },
        Blend::AlphaComposite => wgpu::BlendState { color: c(F::One, F::OneMinusSrcAlpha), alpha: c(F::Zero, F::OneMinusSrcAlpha) },
    };
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("fx material"),
        layout: None,
        vertex: wgpu::VertexState { module: &vs, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers },
        primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
        depth_stencil: blended.then(|| wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &fs,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend: blended.then_some(blend), write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: None,
    });
    let mut cbs = std::collections::BTreeMap::new();
    for (slot, rows) in &m.cbs {
        let b = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fx cb"),
            size: (rows.len().max(4) * 4) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&b, 0, bytemuck::cast_slice(rows));
        cbs.insert(*slot, b);
    }
    let (mut views, mut storage) = (std::collections::BTreeMap::new(), std::collections::BTreeMap::new());
    for (reg, kind) in &m.t.resources {
        let tb = m.textures.get(reg);
        let fill = tb.map(|t| t.fill).unwrap_or([0.0; 4]);
        let px: Vec<u8> = fill.iter().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
        let one = |dim, vdim| {
            let t = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("fx engine stand-in"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: dim,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            queue.write_texture(
                t.as_image_copy(),
                &px,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: Some(1) },
                wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            );
            t.create_view(&wgpu::TextureViewDescriptor { dimension: Some(vdim), ..Default::default() })
        };
        match kind {
            ResKind::Structured(_) | ResKind::Raw => {
                let b = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("fx structured stand-in"),
                    size: 16 * 64 * 4,
                    usage: wgpu::BufferUsages::STORAGE,
                    mapped_at_creation: true,
                });
                drop(b.slice(..).get_mapped_range_mut());
                b.unmap();
                storage.insert(*reg, b);
            }
            ResKind::Tex3d => {
                views.insert(*reg, one(wgpu::TextureDimension::D3, wgpu::TextureViewDimension::D3));
            }
            ResKind::Tex2dArray => {
                views.insert(*reg, one(wgpu::TextureDimension::D2, wgpu::TextureViewDimension::D2Array));
            }
            ResKind::Cube => return Err(format!("t{reg}: cube textures not supported yet")),
            _ => {
                let v = match tb.and_then(|t| t.image.as_ref().map(|i| (i, t.srgb))) {
                    Some((img, srgb)) => {
                        let f = if srgb { wgpu::TextureFormat::Rgba8UnormSrgb } else { wgpu::TextureFormat::Rgba8Unorm };
                        mipmapped(device, queue, img, f).create_view(&Default::default())
                    }
                    None => one(wgpu::TextureDimension::D2, wgpu::TextureViewDimension::D2),
                };
                views.insert(*reg, v);
            }
        }
    }
    let mut samplers = std::collections::BTreeMap::new();
    for (s, st) in &m.samplers {
        let am = |clamp: bool| if clamp { wgpu::AddressMode::ClampToEdge } else { wgpu::AddressMode::Repeat };
        samplers.insert(
            *s,
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("fx material"),
                address_mode_u: am(st.clamp_u),
                address_mode_v: am(st.clamp_v),
                address_mode_w: am(st.clamp_u),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                anisotropy_clamp: 8,
                ..Default::default()
            }),
        );
    }
    let vsu = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("fx vsu"),
        size: vsu_size as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let vsu_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(1),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: vsu.as_entire_binding() }],
    });
    let vf_rows = m.t.cbs.get(&crate::fxmat::VF_SLOT).copied().unwrap_or(0) as usize;
    let view_rows = m.t.cbs.get(&crate::fxmat::VIEW_SLOT).copied().unwrap_or(0) as usize;
    Ok(FxMatGpu { layout0: pipeline.get_bind_group_layout(0), pipeline, cbs, views, storage, samplers, groups: Default::default(), vf_keep: Vec::new(), vf_rows, view_rows, vsu, vsu_bind })
}

/// bind group 0 with the NiagaraMeshVF buffer for one dynamic-parameter mask
fn fx_group(device: &wgpu::Device, queue: &wgpu::Queue, g: &mut FxMatGpu, mask: u32) -> wgpu::BindGroup {
    let vf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("fx vf"),
        size: (g.vf_rows.max(1) * 16) as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&vf, 0, bytemuck::cast_slice(&crate::fxmat::vf_buffer(g.vf_rows.max(1), mask)));
    let mut entries = Vec::new();
    for (slot, b) in &g.cbs {
        let b = if *slot == crate::fxmat::VF_SLOT { &vf } else { b };
        entries.push(wgpu::BindGroupEntry { binding: *slot, resource: b.as_entire_binding() });
    }
    for (reg, v) in &g.views {
        entries.push(wgpu::BindGroupEntry { binding: crate::wgsl::TEX_BASE + reg, resource: wgpu::BindingResource::TextureView(v) });
    }
    for (reg, b) in &g.storage {
        entries.push(wgpu::BindGroupEntry { binding: crate::wgsl::TEX_BASE + reg, resource: b.as_entire_binding() });
    }
    for (s, smp) in &g.samplers {
        entries.push(wgpu::BindGroupEntry { binding: crate::wgsl::SAMPLER_BASE + s, resource: wgpu::BindingResource::Sampler(smp) });
    }
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("fx material"), layout: &g.layout0, entries: &entries });
    // keep the VF buffer alive with the group
    g.vf_keep.push(vf);
    bg
}

/// Render a material's translated pixel shader for `n` (<= 64) pixels of an 8x8 target, each with its own input
/// registers (`inputs[i]`: 15 registers + ue_zw), unblended into Rgba32Float; returns o0 per pixel. For checking
/// the translation against a reference.
pub fn probe(device: &wgpu::Device, queue: &wgpu::Queue, m: &crate::fxmat::FxMaterial, inputs: &[[[f32; 4]; 16]], view: &[u32], dyn_mask: u32) -> Result<Vec<[f32; 4]>, String> {
    let n = inputs.len().min(64);
    let mut vs = String::new();
    vs += "struct P { d: array<vec4<f32>, 1024> };\n@group(1) @binding(0) var<uniform> pu: P;\n";
    vs += "struct VsOut {\n    @builtin(position) clip: vec4<f32>,\n";
    for (r, flat) in &m.t.inputs {
        vs += &format!("    @location({r}){} o{r}: vec4<f32>,\n", if *flat { " @interpolate(flat)" } else { "" });
    }
    vs += "    @location(15) ue_zw: vec4<f32>,\n};\n";
    vs += "@vertex fn vs_main(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VsOut {\n";
    vs += "    let px = f32(ii % 8u); let py = f32(ii / 8u);\n";
    vs += "    var c = vec2<f32>(px, py); if (vi == 1u) { c.x += 1.8; } if (vi == 2u) { c.y += 1.8; }\n";
    vs += "    var o: VsOut;\n    o.clip = vec4<f32>(c.x / 4.0 - 1.0, 1.0 - c.y / 4.0, 0.5, 1.0);\n";
    for r in m.t.inputs.keys() {
        vs += &format!("    o.o{r} = pu.d[ii * 16u + {r}u];\n");
    }
    vs += "    o.ue_zw = pu.d[ii * 16u + 15u];\n    return o;\n}\n";
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let g = fx_material_with(device, queue, m, &vs, wgpu::TextureFormat::Rgba32Float, false, &[], 1024 * 16);
    let mut g = match g {
        Ok(g) => g,
        Err(e) => return Err(e),
    };
    if let Some(b) = g.cbs.get(&crate::fxmat::VIEW_SLOT) {
        queue.write_buffer(b, 0, bytemuck::cast_slice(view));
    }
    let mut flat: Vec<[f32; 4]> = vec![[0.0; 4]; 1024];
    for (i, regs) in inputs.iter().take(n).enumerate() {
        flat[i * 16..i * 16 + 16].copy_from_slice(regs);
    }
    queue.write_buffer(&g.vsu, 0, bytemuck::cast_slice(&flat));
    let bg = fx_group(device, queue, &mut g, dyn_mask);
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("probe"),
        size: wgpu::Extent3d { width: 8, height: 8, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let tv = target.create_view(&Default::default());
    let read = device.create_buffer(&wgpu::BufferDescriptor { label: Some("probe read"), size: 256 * 8, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    let mut enc = device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("probe"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &tv,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&g.pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.set_bind_group(1, &g.vsu_bind, &[]);
        pass.draw(0..3, 0..n as u32);
    }
    enc.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo { buffer: &read, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: Some(8) } },
        wgpu::Extent3d { width: 8, height: 8, depth_or_array_layers: 1 },
    );
    queue.submit([enc.finish()]);
    read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    if let Some(e) = pollster::block_on(scope.pop()) {
        return Err(format!("{e}"));
    }
    let data = read.slice(..).get_mapped_range();
    let px: &[f32] = bytemuck::cast_slice(&data);
    Ok((0..n).map(|i| {
        let (x, y) = (i % 8, i / 8);
        let o = y * 64 + x * 4;
        [px[o], px[o + 1], px[o + 2], px[o + 3]]
    }).collect())
}

pub fn sphere_instance(center: Vec3, radius: f32, color: Vec4) -> Instance {
    Instance {
        model: Mat4::from_scale_rotation_translation(Vec3::splat(radius), glam::Quat::IDENTITY, center).to_cols_array_2d(),
        color: color.to_array(),
    }
}

/// orbit camera; UE space is left-handed (X fwd, Y right, Z up): mirror Y so the view is not flipped
pub struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    pub dist: f32,
    pub target: Vec3,
}

impl Default for Camera {
    fn default() -> Self {
        Camera { yaw: -1.2, pitch: 0.15, dist: 450.0, target: Vec3::new(0.0, 0.0, 100.0) }
    }
}

impl Camera {
    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        let dir = Vec3::new(self.pitch.cos() * self.yaw.cos(), self.pitch.cos() * self.yaw.sin(), self.pitch.sin());
        let eye = self.target + dir * self.dist;
        let view = Mat4::look_at_rh(eye, self.target, Vec3::Z);
        let proj = Mat4::perspective_rh(40f32.to_radians(), aspect, 2.0, 20000.0);
        proj * view * Mat4::from_scale(Vec3::new(1.0, -1.0, 1.0))
    }
}
