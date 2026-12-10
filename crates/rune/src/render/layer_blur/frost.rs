//! A retained *derived* image, never the isolated layer's render target. All three filter
//! passes write at quarter resolution; subsequent composites read the sharp and soft images.
use std::sync::atomic::{AtomicBool, Ordering};
use wgpu::util::DeviceExt;
use super::{Pipeline, Uniforms, kernel};
use bytemuck::Zeroable;

pub(in crate::render) struct Frost {
    pub(in crate::render) output: wgpu::Texture,
    views: [wgpu::TextureView; 2],
    groups: [wgpu::BindGroup; 3],
    size: [u32; 2],
    sigma: f32,
    additive: bool,
    dirty: AtomicBool,
}

impl Frost {
    pub(in crate::render) fn storage(size: [u32; 2]) -> u64 {
        let [w, h] = size.map(|n| n.div_ceil(4));
        u64::from(w) * u64::from(h) * 8 * 2
    }

    pub(in crate::render) fn bytes(&self) -> u64 { Self::storage(self.size) }
    pub(in crate::render) fn matches(&self, size: [u32; 2], sigma: f32, additive: bool) -> bool {
        (self.size, self.sigma, self.additive) == (size, sigma, additive)
    }
    pub(in crate::render) fn invalidate(&mut self) { *self.dirty.get_mut() = true; }
    pub(in crate::render) fn dirty(&self) -> bool { self.dirty.load(Ordering::Relaxed) }

    pub(in crate::render) fn new(device: &wgpu::Device, pipe: &Pipeline, source: &wgpu::TextureView,
        size: [u32; 2], sigma: f32, additive: bool) -> Self {
        let [w, h] = size.map(|n| n.div_ceil(4));
        let make = |label| device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label), size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
            format: crate::render::layers::FORMAT, view_formats: &[],
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        });
        let output = make("retained frost");
        let views = [output.create_view(&Default::default()), make("retained frost work").create_view(&Default::default())];
        let scale = [size[0] as f32 / w as f32, size[1] as f32 / h as f32];
        let groups = std::array::from_fn(|i| {
            let (input, u) = if i == 0 {
                let mut u = Uniforms::zeroed();
                u.meta = [size[0] as f32, size[1] as f32, 2.0, 0.0];
                u.mapping = [scale[0], scale[1], 0.0, 0.0];
                (source, u)
            } else {
                let axis = i - 1;
                // Subtract the box prefilter and bilinear reconstruction variance.
                let mut u = kernel((sigma * sigma - (scale[axis].powi(2) - 1.0) * 0.25).max(0.01).sqrt() / scale[axis]);
                u.meta = [w as f32, h as f32, axis as f32, u.meta[3]];
                u.mapping = [1.0, 1.0, 1.0, 0.0]; // extend edges, not transparent black
                (&views[axis], u)
            };
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("retained frost filter"), contents: bytemuck::bytes_of(&u), usage: wgpu::BufferUsages::UNIFORM,
            });
            device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("retained frost"), layout: &pipe.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(input) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&pipe.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: buffer.as_entire_binding() },
                ],
            })
        });
        Self { output, views, groups, size, sigma, additive, dirty: AtomicBool::new(true) }
    }

    pub(in crate::render) fn encode(&self, encoder: &mut wgpu::CommandEncoder, pipe: &Pipeline) {
        for (i, group) in self.groups.iter().enumerate() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("retained frost"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.views[i % 2], depth_slice: None, resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })], ..Default::default()
            });
            pass.set_pipeline(&pipe.pipelines[if i == 0 { 2 + usize::from(self.additive) } else { 0 }]);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.dirty.store(false, Ordering::Relaxed);
    }
}
