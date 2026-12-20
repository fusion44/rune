//! Shared exact-texel presentation pass for retained frames and copyable GLES targets.
use crate::pipelines;

/// Fullscreen exact-texel blit shader used when the presentation drawable lacks `COPY_DST`
/// (for example WebGL2 canvas targets): copies every texel via `textureLoad` with no filtering
/// and no blending.
pub const BLIT_WGSL: &str = r#"
@group(0) @binding(0) var source: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let points = array(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    return vec4(points[index], 0.0, 1.0);
}
@fragment fn fs(@builtin(position) point: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(source, vec2<i32>(point.xy), 0);
}
"#;

/// Cached fullscreen blit pipeline for targets without `COPY_DST` or preferring render-pass blit.
pub struct Blit {
    pub layout: rune_gpu::BindGroupLayout,
    pub pipeline: rune_gpu::RenderPipeline,
    pub format: rune_gpu::TextureFormat,
}

impl Blit {
    pub fn new(device: &rune_gpu::Device, format: rune_gpu::TextureFormat) -> Self {
        let cache = pipelines::cache::for_device(device);
        let mut base_missing = false;
        let mut base = cache.as_ref().and_then(|c| c.get_damage_blit_base()).unwrap_or_else(|| {
            base_missing = true;
            let layout = device.create_bind_group_layout(&rune_gpu::BindGroupLayoutDescriptor {
                label: Some("damage blit source"),
                entries: &[rune_gpu::BindGroupLayoutEntry {
                    binding: 0, visibility: rune_gpu::ShaderStages::FRAGMENT, count: None,
                    ty: rune_gpu::BindingType::Texture {
                        sample_type: rune_gpu::TextureSampleType::Float { filterable: false },
                        view_dimension: rune_gpu::TextureViewDimension::D2, multisampled: false,
                    },
                }],
            });
            let pipeline_layout = device.create_pipeline_layout(&rune_gpu::PipelineLayoutDescriptor {
                label: Some("damage blit"), bind_group_layouts: &[Some(&layout)], immediate_size: 0,
            });
            pipelines::cache::DamageBlitBase { layout, pipeline_layout, module: None }
        });
        let pipeline = cache.as_ref().and_then(|c| c.get_damage_blit(format)).unwrap_or_else(|| {
            let m = base.module.get_or_insert_with(|| {
                base_missing = false;
                let m = crate::dxbc::shader_from_wgsl(device, Some("damage blit"), BLIT_WGSL);
                if let Some(c) = &cache { c.put_damage_blit_base(pipelines::cache::DamageBlitBase { layout: base.layout.clone(), pipeline_layout: base.pipeline_layout.clone(), module: Some(m.clone()) }); }
                m
            });
            let p = pipelines::fullscreen::fullscreen_pipeline(device, pipelines::fullscreen::FullscreenPipeline::tracked("damage blit", &base.pipeline_layout, m, format));
            if let Some(c) = &cache { c.put_damage_blit(format, p.clone()); }
            p
        });
        // Move `base` into the cache and clone only the layout kept here, not every handle in it.
        let layout = if base_missing && let Some(c) = &cache {
            let layout = base.layout.clone();
            c.put_damage_blit_base(base);
            layout
        } else {
            base.layout
        };
        Self { layout, pipeline, format }
    }

    pub fn bind(&self, device: &rune_gpu::Device, view: &rune_gpu::TextureView) -> rune_gpu::BindGroup {
        device.create_bind_group(&rune_gpu::BindGroupDescriptor {
            label: Some("damage blit source"),
            layout: &self.layout,
            entries: &[rune_gpu::BindGroupEntry {
                binding: 0,
                resource: rune_gpu::BindingResource::TextureView(view),
            }],
        })
    }
}
