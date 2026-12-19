//! UE 5.4's Gaussian bloom (PostProcessBloomSetup.cpp AddGaussianBloomPasses, PostProcessWeightedSampleSum.cpp),
//! which AJ runs unchanged (its own passes only scale character pixels and draw the character outline aura).
//! Scene colour (effects included: bloom runs after translucency is composited) is downsampled to 1/2 .. 1/64; then
//! from the smallest level up, each level is blurred horizontally and vertically with the stage's kernel, tinted, and
//! the previous (smaller) stage's result is added. The half-resolution result goes into the tonemap pass.

/// the post-process settings bloom reads (FPostProcessSettings Bloom*)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub intensity: f32,
    pub size_scale: f32,
    /// Bloom1..6 Size (percent of the view width) and grey Tint
    pub sizes: [f32; 6],
    pub tints: [f32; 6],
}

impl Settings {
    /// AJ's training map (Stage/Network/NetworkMatchingTraining): BloomIntensity 7, BloomSizeScale 7 over the stage
    /// blueprint's 4 / 20; stage sizes and tints are UE's defaults (nothing overrides them)
    pub fn aj_training() -> Settings {
        Settings { intensity: 7.0, size_scale: 7.0, sizes: [0.3, 1.0, 2.0, 10.0, 30.0, 64.0], tints: [0.3465, 0.138, 0.1176, 0.066, 0.066, 0.061] }
    }
}

/// downsample levels = Gaussian stages (r.BloomQuality 5 on PC)
pub const LEVELS: usize = 6;
/// MAX_FILTER_COMPILE_TIME_SAMPLES (SM5)
const SAMPLE_COUNT_MAX: u32 = 32;

/// Compute1DGaussianFilterKernel: (offset in texels, weight) pairs using the bilinear-tap optimisation, normalised
pub fn kernel(radius: f32) -> Vec<(f32, f32)> {
    let clamped = radius.clamp(1e-8, (SAMPLE_COUNT_MAX - 1) as f32);
    let int_radius = (clamped.ceil() as i32).min(SAMPLE_COUNT_MAX as i32 - 1);
    let normal = |x: f32| (-16.7 * (x.abs() / clamped).powi(2)).exp();
    let mut out = Vec::new();
    let mut i = -int_radius;
    while i <= int_radius {
        let w0 = normal(i as f32);
        let w1 = if i != int_radius { normal((i + 1) as f32) } else { 0.0 };
        let t = w0 + w1;
        out.push((i as f32 + w1 / t, t));
        i += 2;
    }
    let sum: f32 = out.iter().map(|o| o.1).sum();
    for o in &mut out {
        o.1 /= sum;
    }
    out
}

/// GetBlurRadius: the kernel radius in texels of a level `width` texels wide
pub fn blur_radius(width: u32, size_percent: f32) -> f32 {
    width as f32 * size_percent * 0.01 * 0.5
}

const SHADER: &str = r#"
struct B { taps: array<vec4<f32>, 32>, info: vec4<f32>, tint: vec4<f32> };
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var add: texture_2d<f32>;
@group(0) @binding(2) var smp: sampler;
@group(0) @binding(3) var<uniform> b: B;
struct VO { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32) -> VO {
    var o: VO;
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    o.pos = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    o.uv = uv;
    return o;
}
// PostProcessDownsample.usf, high quality: four bilinear taps one input texel off the centre
@fragment fn down(i: VO) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(src));
    var c = textureSampleLevel(src, smp, i.uv + vec2<f32>(-t.x, -t.y), 0.0);
    c += textureSampleLevel(src, smp, i.uv + vec2<f32>(t.x, -t.y), 0.0);
    c += textureSampleLevel(src, smp, i.uv + vec2<f32>(-t.x, t.y), 0.0);
    c += textureSampleLevel(src, smp, i.uv + vec2<f32>(t.x, t.y), 0.0);
    return vec4<f32>(c.rgb * 0.25, 1.0);
}
// FilterPS: weighted taps along info.xy (texel step), times tint, plus the additive input
@fragment fn blur(i: VO) -> @location(0) vec4<f32> {
    let t = b.info.xy / vec2<f32>(textureDimensions(src));
    var c = vec3<f32>(0.0);
    for (var k = 0u; k < u32(b.info.z); k++) {
        let tap = b.taps[k];
        c += textureSampleLevel(src, smp, i.uv + t * tap.x, 0.0).rgb * tap.y;
    }
    c *= b.tint.rgb;
    if (b.info.w > 0.5) {
        c += textureSampleLevel(add, smp, i.uv, 0.0).rgb;
    }
    return vec4<f32>(c, 1.0);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BlurU {
    taps: [[f32; 4]; 32],
    info: [f32; 4],
    tint: [f32; 4],
}

pub struct Gpu {
    down: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
}

struct Level {
    size: [u32; 2],
    down: wgpu::TextureView,
    tmp: wgpu::TextureView,
    acc: wgpu::TextureView,
    down_bind: wgpu::BindGroup,
    h_bind: wgpu::BindGroup,
    v_bind: wgpu::BindGroup,
    h_u: wgpu::Buffer,
    v_u: wgpu::Buffer,
}

/// the bloom textures for one viewport size
pub struct Chain {
    levels: Vec<Level>,
}

impl Chain {
    /// the finished bloom (half resolution)
    pub fn result(&self) -> &wgpu::TextureView {
        &self.levels[0].acc
    }
}

impl Gpu {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Gpu {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("bloom"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let tex = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
            count: None,
        };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bloom"),
            entries: &[
                tex(0),
                tex(1),
                wgpu::BindGroupLayoutEntry { binding: 2, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&bgl)], immediate_size: 0 });
        let pipe = |entry: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("bloom"),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), buffers: &[], compilation_options: Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        Gpu { down: pipe("down"), blur: pipe("blur"), bgl }
    }

    /// textures and bind groups for a viewport of `size`, reading `scene`
    pub fn chain(&self, device: &wgpu::Device, format: wgpu::TextureFormat, size: [u32; 2], scene: &wgpu::TextureView, black: &wgpu::TextureView, sampler: &wgpu::Sampler) -> Chain {
        let mk = |s: [u32; 2]| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("bloom"),
                    size: wgpu::Extent3d { width: s[0], height: s[1], depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let ubuf = || {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("bloom blur"),
                size: std::mem::size_of::<BlurU>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let bind = |src: &wgpu::TextureView, add: &wgpu::TextureView, u: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("bloom"),
                layout: &self.bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(add) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(sampler) },
                    wgpu::BindGroupEntry { binding: 3, resource: u.as_entire_binding() },
                ],
            })
        };
        // sizes: half, quarter, .. (each at least 1)
        let mut sizes = Vec::new();
        let mut s = size;
        for _ in 0..LEVELS {
            s = [s[0].div_ceil(2).max(1), s[1].div_ceil(2).max(1)];
            sizes.push(s);
        }
        let downs: Vec<_> = sizes.iter().map(|s| mk(*s)).collect();
        let tmps: Vec<_> = sizes.iter().map(|s| mk(*s)).collect();
        let accs: Vec<_> = sizes.iter().map(|s| mk(*s)).collect();
        let dummy = ubuf();
        let mut levels = Vec::new();
        for i in 0..LEVELS {
            let (h_u, v_u) = (ubuf(), ubuf());
            let src = if i == 0 { scene } else { &downs[i - 1] };
            let add = if i + 1 < LEVELS { &accs[i + 1] } else { black };
            levels.push(Level {
                size: sizes[i],
                down_bind: bind(src, black, &dummy),
                h_bind: bind(&downs[i], black, &h_u),
                v_bind: bind(&tmps[i], add, &v_u),
                down: downs[i].clone(),
                tmp: tmps[i].clone(),
                acc: accs[i].clone(),
                h_u,
                v_u,
            });
        }
        Chain { levels }
    }

    /// record the downsample and blur passes
    pub fn encode(&self, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, chain: &Chain, s: &Settings) {
        let pass = |enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, pipe: &wgpu::RenderPipeline, bind: &wgpu::BindGroup| {
            let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bloom"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            p.set_pipeline(pipe);
            p.set_bind_group(0, bind, &[]);
            p.draw(0..3, 0..1);
        };
        for l in &chain.levels {
            pass(enc, &l.down, &self.down, &l.down_bind);
        }
        let tint_scale = s.intensity / LEVELS as f32;
        // stage i (Bloom6 first) blurs level 5 - i; a level with a zero-size stage still passes the smaller result up
        for i in (0..LEVELS).rev() {
            let l = &chain.levels[i];
            let size = s.sizes[i] * s.size_scale;
            let taps = kernel(blur_radius(l.size[0], size));
            let mut u = BlurU { taps: [[0.0; 4]; 32], info: [1.0, 0.0, taps.len() as f32, 0.0], tint: [1.0; 4] };
            for (k, t) in taps.iter().enumerate().take(32) {
                u.taps[k] = [t.0, t.1, 0.0, 0.0];
            }
            if size <= 1e-8 {
                u.info[2] = 0.0;
            }
            queue.write_buffer(&l.h_u, 0, bytemuck::bytes_of(&u));
            u.info = [0.0, 1.0, u.info[2], if i + 1 < LEVELS { 1.0 } else { 0.0 }];
            u.tint = [s.tints[i] * tint_scale, s.tints[i] * tint_scale, s.tints[i] * tint_scale, 1.0];
            queue.write_buffer(&l.v_u, 0, bytemuck::bytes_of(&u));
            pass(enc, &l.tmp, &self.blur, &l.h_bind);
            pass(enc, &l.acc, &self.blur, &l.v_bind);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_is_normalised_and_symmetric() {
        for r in [0.5f32, 3.0, 12.7, 200.0] {
            let k = kernel(r);
            let sum: f32 = k.iter().map(|t| t.1).sum();
            assert!((sum - 1.0).abs() < 1e-4, "{r}: {sum}");
            assert!(k.len() <= 32);
            let first = k.first().unwrap().0;
            assert!(first <= 0.0 && first >= -31.0);
        }
        // a 64% stage at scale 7 on a 30-texel level clamps to the 31-texel maximum
        assert_eq!(blur_radius(30, 64.0 * 7.0), 67.2);
    }
}
