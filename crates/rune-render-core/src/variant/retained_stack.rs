use crate::{Blend, blend_state, shader_check};
use rune_gpu as wgpu;

pub(crate) fn pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    bindings: &wgpu::BindGroupLayout,
) -> Option<wgpu::RenderPipeline> {
    if rune_core::env::var("RUNE_RETAINED_STACK").as_deref() == Some("off")
        || !matches!(
            format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
        )
    {
        return None;
    }
    shader_check::checked_sync(device, || {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("retained stack"), source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/retained_stack.wgsl").into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("retained stack"), bind_group_layouts: &[Some(bindings), Some(bindings)], immediate_size: 0,
        });
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("retained stack"), layout: Some(&layout),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_stack"), compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout { array_stride: 80, step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4] })] },
            fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("fs_stack"), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: Some(blend_state(Blend::SourceOver)), write_mask: wgpu::ColorWrites::ALL })] }),
            primitive: Default::default(), multisample: Default::default(), depth_stencil: None, multiview_mask: None, cache: None,
        })
    }).ok()
}
