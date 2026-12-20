//! Compact native GLES fragments; the general shader is the fallback until validation succeeds.
use super::*;
use crate::variant::PINNED_SLOT_SOLID_RECT;
use crate::{Instance, uber_wgsl};

#[inline]
pub(crate) fn is_solid_rect(i: &Instance) -> bool {
    i.kind() == Some(Kind::Rect) && i.params[0] == 0.0 && i.radii == [0.0; 4]
        && i.uv == [0.0; 4] && i.fade == [0; 4]
}

pub(crate) fn solid_rect_span(instances: Option<&[Instance]>, span: std::ops::Range<u32>) -> bool {
    instances.and_then(|items| items.get(span.start as usize..span.end as usize))
        .is_some_and(|items| !items.is_empty() && items.iter().all(is_solid_rect))
}

/// Builds the per-instance solid-rect eligibility bitset used by chunk-arena draws (only
/// allocated when the GLES solid-rect pinned pipeline is ready).
pub(crate) fn fill_solid_rect_bits(instances: &[Instance], out: &mut Vec<u64>) {
    out.clear();
    out.resize(instances.len().div_ceil(64), 0);
    for (idx, inst) in instances.iter().enumerate() {
        if is_solid_rect(inst) {
            out[idx >> 6] |= 1u64 << (idx & 63);
        }
    }
}

#[cfg_attr(not(any(feature = "uber-shaders", test)), allow(dead_code))]
pub(crate) fn solid_rect_span_bits(bits: &[u64], span: std::ops::Range<u32>) -> bool {
    if span.is_empty() {
        return false;
    }
    let (start, end) = (span.start as usize, span.end as usize);
    if end > bits.len() * 64 {
        return false;
    }
    let first = start >> 6;
    let last = (end - 1) >> 6;
    let lo = !0u64 << (start & 63);
    let hi = u64::MAX >> (63 - ((end - 1) & 63));
    if first == last {
        let mask = lo & hi;
        return bits[first] & mask == mask;
    }
    bits[first] & lo == lo
        && bits[first + 1..last].iter().all(|&word| word == u64::MAX)
        && bits[last] & hi == hi
}

impl Renderer {
    pub(super) fn start_gles_pinned(&mut self, device: &rune_gpu::Device, defer_bg: bool) -> bool {
        if self.vertex_entry != "vs" || !matches!(self.uber, Uber::Windfoil { .. })
            || device.adapter_info().backend != rune_gpu::Backend::Gl
        {
            return false;
        }
        let key = PinnedKey {
            format: self.format,
            precompiled: false,
            windfoil: true,
        };
        self.start_pinned_with(device, key, defer_bg, false, make_pinned_gles)
    }
}

fn make_pinned_gles(
    device: &rune_gpu::Device,
    layout: &rune_gpu::PipelineLayout,
    bind_layout: &rune_gpu::BindGroupLayout,
    format: rune_gpu::TextureFormat,
    cancel: &AtomicBool,
) -> Option<Vec<Option<rune_gpu::RenderPipeline>>> {
    #[cfg(not(feature = "retained-stack"))]
    let _ = bind_layout;
    static OFF: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        rune_core::env::var("RUNE_PINNED").as_deref() == Some("off")
    });
    let slots = PINNED_SLOT_SOLID_RECT + 1;
    #[cfg(feature = "retained-stack")]
    let slots = slots + 1;
    let pinned = compile_slots(slots, cancel, |slot| {
        #[cfg(feature = "retained-stack")]
        if slot == crate::variant::PINNED_SLOT_RETAINED_STACK {
            return crate::variant::retained_stack::pipeline(device, format, bind_layout);
        }
        let (body, label) = match slot {
            PINNED_SLOT_LAYER => ("return composite_layer(i);", "GLES layer composite"),
            PINNED_SLOT_SOLID_RECT if !*OFF => (SOLID_RECT, "GLES solid rect"),
            _ => return None,
        };
        // The shared vertex and clip routines must match the general path. Drop its
        // fragment entry entirely, rather than relying on GLES to fold a kind branch.
        let (shared, _) = uber_wgsl::classic().split_once("@fragment\nfn fs(i: Out)")?;
        let source = [shared, "@fragment fn fs(i: Out) -> @location(0) vec4<f32> {", body, "}"].concat();
        compile(device, &source, |shader| {
            Renderer::pipeline_with(device, layout, shader, format, "vs", label,
                crate::blend_state(Blend::SourceOver))
        }).ok().map(|(_, pipeline)| pipeline)
    })?;
    Some(if pinned.iter().any(Option::is_some) { pinned } else { Vec::new() })
}

const SOLID_RECT: &str = r#"
    let screen_win = i.pos.xy + projection.xy;
    var screen = screen_win;
    var spatial_a = 1.0;
    if (i.spatial_id != 0u) {
        let sp = eval_spatial(i.spatial_id, screen_win);
        spatial_a = sp.z;
        if (!(spatial_a > 0.0)) {
            return vec4<f32>(0.0);
        }
        screen = screen_win - sp.xy;
    }
    let half = i.rect.zw * 0.5;
    let d = sd_rounded(screen - (i.rect.xy + half), half, vec4<f32>(0.0));
    let soft = max(i.params.z, 0.5);
    let col = i.fill * clamp(0.5 - d / (soft * 2.0), 0.0, 1.0);
    let source = col * clip_alpha_stops(screen, i.clip, i.fade, g.flags.zw) * spatial_a;
    if (g.flags.y > 0.5 && projection.z == 0.0 && i.fill.a > 0.0 && i.fill.a < 1.0) {
        return round(clamp(source, vec4<f32>(0.0), vec4<f32>(1.0)) * 255.0) / 255.0;
    }
    return source;
"#;
