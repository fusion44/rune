//! Derived image of a layer raster. All three filter passes write at quarter resolution.
use std::sync::Arc;

use bytemuck::Zeroable;
use rune_gpu::util::DeviceExt as _;

use super::{Pipeline, Uniforms, kernel};
use crate::layers::descriptor::DescriptorCtx;
use crate::layers::encode::TargetEncodeSync;

pub(crate) struct Frost {
    pub(crate) output: rune_staging::OwnedTexture,
    _work: rune_staging::OwnedTexture,
    views: [rune_gpu::TextureView; 2],
    groups: [rune_gpu::BindGroup; 3],
    size: [u32; 2],
    sigma: f32,
    additive: bool,
    epochs: (u64, u64),
    pub(crate) sync: Arc<TargetEncodeSync>,
}

impl Frost {
    pub(crate) fn storage(size: [u32; 2], bpp: u64) -> u64 {
        let [w, h] = size.map(|n| n.div_ceil(4));
        u64::from(w) * u64::from(h) * bpp * 2
    }

    pub(crate) fn bytes(&self) -> u64 {
        Self::storage(self.size, u64::from(self.output.format().block_copy_size(None).unwrap()))
    }

    pub(crate) fn check_source(&mut self, ctx: DescriptorCtx, changed: bool) {
        let epochs = (ctx.lost_gen, ctx.error_gen);
        if changed || self.epochs != epochs { self.sync.invalidate(); }
        self.epochs = epochs;
    }

    pub(crate) fn valid_source_epoch(&self, ctx: DescriptorCtx) -> bool {
        self.epochs == (ctx.lost_gen, ctx.error_gen)
    }

    pub(crate) fn uniform_bytes(&self) -> u64 { (3 * std::mem::size_of::<Uniforms>()) as u64 }

    pub(crate) fn matches(&self, size: [u32; 2], sigma: f32, additive: bool) -> bool {
        (self.size, self.sigma, self.additive) == (size, sigma, additive)
    }

    pub(crate) fn new(
        device: &rune_gpu::Device, pipe: &Pipeline, source: &rune_gpu::TextureView,
        size: [u32; 2], sigma: f32, additive: bool,
    ) -> Self {
        let extent = size.map(|n| n.div_ceil(4));
        let (output, output_view) = pipe.make_texture(device, "retained frost", extent);
        let (work, work_view) = pipe.make_texture(device, "retained frost work", extent);
        let views = [output_view, work_view];
        let [w, h] = extent.map(|n| n as f32);
        let scale = [size[0] as f32 / w, size[1] as f32 / h];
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
                u.meta = [w, h, axis as f32, u.meta[3]];
                u.mapping = [1.0, 1.0, 1.0, 0.0]; // extend edges, not transparent black
                (&views[axis], u)
            };
            let buffer = device.create_buffer_init(&rune_gpu::util::BufferInitDescriptor {
                label: Some("retained frost taps"), contents: bytemuck::bytes_of(&u), usage: rune_gpu::BufferUsages::UNIFORM,
            });
            pipe.bind_input(device, "retained frost input", input, &buffer)
        });
        Self { output, _work: work, views, groups, size, sigma, additive, epochs: (0, 0), sync: Arc::new(TargetEncodeSync::default()) }
    }

    pub(crate) fn encode(&self, encoder: &mut rune_gpu::CommandEncoder, pipe: &Pipeline) {
        for (i, group) in self.groups.iter().enumerate() {
            let mut pass = encoder.begin_render_pass(&rune_gpu::RenderPassDescriptor {
                label: Some("retained frost"),
                color_attachments: &[Some(rune_gpu::RenderPassColorAttachment {
                    view: &self.views[i % 2], depth_slice: None, resolve_target: None,
                    ops: rune_gpu::Operations { load: rune_gpu::LoadOp::Clear(rune_gpu::Color::TRANSPARENT), store: rune_gpu::StoreOp::Store },
                })], ..Default::default()
            });
            pass.set_pipeline(&pipe.pipelines[if i == 0 { 2 + usize::from(self.additive) } else { 0 }]);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
