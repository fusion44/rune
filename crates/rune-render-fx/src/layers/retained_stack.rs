//! Draw two retained layers and their intervening scrim in painter order. Only cut out the
//! lower draws where the retained foreground is provably opaque; keep attachment rounding.
use super::*;

type Rect = [f32; 4];

pub(crate) struct Batch {
    vertices: rune_gpu::Buffer,
    pair: Option<[usize; 2]>,
}

pub(crate) fn enabled() -> bool {
    static ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        rune_core::env::var("RUNE_RETAINED_STACK").as_deref() != Some("off")
    });
    *ON
}

fn bounds([x, y, w, h]: Rect) -> Rect { [x, y, x + w, y + h] }
fn intersect(a: Rect, b: Rect) -> Rect { [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])] }
fn covers(a: Rect, b: Rect) -> bool { a[0] <= b[0] && a[1] <= b[1] && a[2] >= b[2] && a[3] >= b[3] }
fn area([l, t, r, b]: Rect) -> f32 { (r - l).max(0.0) * (b - t).max(0.0) }
fn fill(i: &Instance) -> bool {
    i.kind() == Some(Kind::Rect) && i.params[0] == 0.0 && i.uv == [0.0; 4] && i.fade == [0; 4]
}

fn opaque_texels(content: &[Instance], capture: Rect) -> Option<[Rect; 2]> {
    let mut best = [[0.0; 4]; 2];
    for i in content {
        match i.kind() {
            None | Some(Kind::Layer | Kind::LayerEnd | Kind::Effect | Kind::BackdropBlur) => return None,
            Some(Kind::Rect) if fill(i) && i.fill[3] == 1.0 => {
                let [x, y, r, b] = bounds(i.rect);
                let inset = i.radii.into_iter().map(crate::corner_extent).fold(0.0, f32::max);
                let aa = i.params[2].max(0.5);
                let strips = [[x + inset + aa, y + aa, r - inset - aa, b - aa],
                              [x + aa, y + inset + aa, r - aa, b - inset - aa]];
                for (best, strip) in best.iter_mut().zip(strips) {
                    let [l, t, r, b] = intersect(intersect(strip, i.clip), bounds(capture));
                    let local = [(l - capture[0]).ceil(), (t - capture[1]).ceil(),
                                 (r - capture[0]).floor(), (b - capture[1]).floor()];
                    if area(local) > area(*best) { *best = local; }
                }
            }
            _ => {}
        }
    }
    best.iter().any(|r| area(*r) > 0.0).then_some(best)
}

fn plain_capture(l: &Layer) -> bool {
    l.cache.is_some() && l.blend == Blend::SourceOver && l.blend_mode.is_normal()
        && l.blur == 0.0 && !l.free && l.turn.is_none() && l.shader.is_none() && l.mask.is_none()
        && l.motion_blur.is_none() && l.scroll_fade_blur.is_none() && l.drop_shadow.is_none()
        && l.fade_stops.is_none() && l.filter.is_linear() && !l.mips && !l.blur_atlas
        && l.inline_cutout == super::cutout::InlineCutout::None && l.hole == [0.0; 4] && l.fade == [0; 4]
}

pub(crate) fn forget_surface_captures(layers: &mut Layers) {
    for target in layers.targets.iter_mut().flatten() {
        target.opaque_texels = None;
    }
}

fn has_surfaces(renderer: &crate::Renderer) -> bool {
    #[cfg(feature = "media")]
    {
        renderer.surfaces.as_ref().is_some_and(|s| s.len() != 0)
    }
    #[cfg(not(feature = "media"))]
    {
        let _ = renderer;
        false
    }
}

pub(crate) fn prepare(
    renderer: &mut crate::Renderer,
    device: &rune_gpu::Device,
    staging: &rune_staging::Staging,
    instances: &[Instance],
    planned: bool,
) {
    if let Some(fx) = renderer.layers.fx.layers_mut()
        && let Some(batch) = &mut fx.stack_batch
    {
        batch.pair = None;
    }
    if !enabled() || device.adapter_info().backend != rune_gpu::Backend::Gl { return; }
    let surfaces_present = has_surfaces(renderer);
    let plain = renderer.vertex_entry == "vs" && !surfaces_present;
    let pipeline_ready = renderer.pinned.as_deref()
        .and_then(|p| p.get(crate::variant::PINNED_SLOT_RETAINED_STACK))
        .and_then(Option::as_ref)
        .is_some();
    let can_batch = plain && renderer.effects.is_empty() && !renderer.lcd_frame && pipeline_ready;
    let (w, h) = renderer.layers.viewport;
    let count = renderer.count;
    let Some(fx) = renderer.layers.fx.layers_mut() else { return };
    if planned {
        for index in 0..fx.plan.len() {
            let l = fx.plan[index];
            let disposition = fx.planner.dispositions[index];
            let Some(t) = fx.targets[index].as_mut() else { continue };
            if matches!(disposition, Disposition::Render { .. }) && !t.skip_render {
                t.opaque_texels = if plain && plain_capture(&l) && l.frost[1] == 0.0 && t.cache.is_some() {
                    instances.get((l.begin + 1) as usize..l.end as usize)
                        .and_then(|content| opaque_texels(content, disposition.rect()))
                } else { None };
            }
        }
    } else if !plain {
        for target in fx.targets.iter_mut().flatten() {
            target.opaque_texels = None;
        }
    }
    if !can_batch { return; }
    let mut roots = fx.plan.iter().enumerate().filter(|(_, l)| l.parent.is_none());
    let (Some((bi, bg)), Some((fi, fg)), None) = (roots.next(), roots.next(), roots.next()) else { return };
    let (bi, fi) = (bi, fi);
    let (bg, fg) = (*bg, *fg);
    if bg.begin != 0 || fg.begin != bg.end + 2 || fg.end + 1 != count || count as usize != instances.len() { return; }
    let frame = [0.0, 0.0, w as f32, h as f32];
    if ![bg, fg].iter().all(|l| plain_capture(l) && l.opacity == 1.0 && covers(l.clip, frame)) || bg.frost[0] <= 0.0 || fg.frost[0] != 0.0 { return; }
    let scrim = &instances[bg.end as usize + 1];
    let [x, y, r, b] = bounds(scrim.rect);
    let pad = (scrim.params[2].max(0.5) - 0.5).max(0.0);
    if !fill(scrim) || scrim.radii != [0.0; 4] || !covers([x + pad, y + pad, r - pad, b - pad], frame) || !covers(scrim.clip, frame) { return; }
    let (br, fr) = (fx.planner.dispositions[bi].rect(), fx.planner.dispositions[fi].rect());
    let Some(strips) = (|| {
        let back = fx.targets[bi].as_ref()?;
        let front = fx.targets[fi].as_ref()?;
        if back.cache.is_none() || front.cache.is_none() || back.frost.is_none() || !covers(bounds(br), frame)
            || ![br, fr].iter().flatten().all(|v| v.fract() == 0.0)
            || back.content_size != [br[2], br[3]] || front.content_size != [fr[2], fr[3]] { return None; }
        let strips = front.opaque_texels?;
        Some(strips)
    })() else { return };
    let [a, b] = strips.map(|[l, t, r, b]| intersect([l + fr[0], t + fr[1], r + fr[0], b + fr[1]], frame));
    let cut = if area(a) > area(b) { a } else { b };
    if area(cut) == 0.0 { return; }
    let batch = fx.stack_batch.get_or_insert_with(|| Batch {
        vertices: crate::Renderer::instance_buffer(device, 1), pair: None,
    });
    staging.write_buffer(&batch.vertices, 0, bytemuck::cast_slice(&[br, fr, cut, scrim.fill, [bg.frost[0], 0.0, 0.0, 0.0]]));
    batch.pair = Some([bi, fi]);
}

impl Layers {
    pub(crate) fn draw_retained_stack(
        &self,
        pass: &mut rune_gpu::RenderPass<'_>,
        pipeline: &rune_gpu::RenderPipeline,
        view: &rune_gpu::TextureView,
    ) -> bool {
        let Some(batch) = &self.stack_batch else { return false };
        let Some([bi, fi]) = batch.pair else { return false };
        if view.texture().mip_level_count() != 1 { return false; }
        let Some(back) = self.targets.get(bi).and_then(Option::as_ref) else { return false };
        let Some(front) = self.targets.get(fi).and_then(Option::as_ref) else { return false };
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &back.composite, &[]);
        pass.set_bind_group(1, &front.composite, &[]);
        pass.set_vertex_buffer(0, batch.vertices.slice(..));
        pass.draw(0..54, 0..1);
        true
    }
}
