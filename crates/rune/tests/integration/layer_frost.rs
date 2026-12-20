//! `El::live_cache_frost`: live progress mixes a retained layer's sharp raster toward its
//! blurred frost output without recapturing the layer, and zero restores the sharp raster.

use rune::render::{Gpu, KIND_LAYER, OFFSCREEN_FORMAT, Offscreen, Renderer};
use rune::{Color, Cx, El, Env, Live, Runtime, el};

const WIDTH: u32 = 160;
const HEIGHT: u32 = 96;
const EDGE_X: u32 = 80;
const SAMPLE_Y: u32 = 48;
/// A six-point frost at 1x.
const FROST_SIGMA: f32 = 6.0;

/// A hard white/black boundary inside a retained layer: the left half of the panel is white,
/// the right half is black, and the rest of the window is black.
fn view(progress: &Live<f32>, _: &mut Cx<Live<f32>>) -> El {
    el().size(WIDTH as f32, HEIGHT as f32).fill(Color::BLACK).child(
        el().key("frosted")
            .absolute(32.0, 16.0)
            .size(96.0, 64.0)
            .fill(Color::BLACK)
            .live_cache_frost(progress)
            .child(el().absolute(0.0, 0.0).size(48.0, 64.0).fill(Color::WHITE)),
    )
}

fn draw<S: 'static>(
    gpu: &Gpu,
    renderer: &mut Renderer,
    target: &Offscreen,
    rt: &mut Runtime<S>,
) -> Vec<u8> {
    renderer.prepare(&gpu.device, &gpu.queue, &mut rt.text.atlas, &rt.instances, (WIDTH, HEIGHT));
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    renderer.draw(&mut encoder, &target.view, [0.0; 4]);
    target.copy(&mut encoder);
    renderer.submit(&gpu.queue, encoder);
    target.read(&gpu.device)
}

fn frost_layer<S: 'static>(rt: &Runtime<S>) -> [f32; 2] {
    let mut layers = rt.instances.iter().filter(|inst| inst.params[1] == KIND_LAYER);
    let layer = layers.next().expect("the retained cache emits a layer");
    assert!(layers.next().is_none(), "expected one retained cache layer");
    layer.layer_frost()
}

fn red(px: &[u8], x: u32) -> i32 {
    i32::from(px[((SAMPLE_Y * WIDTH + x) * 4) as usize])
}

fn edge_ramp(px: &[u8]) -> Vec<i32> {
    (EDGE_X - 12..=EDGE_X + 12).map(|x| red(px, x)).collect()
}

/// Adjacent column contrast across the white/black boundary.
fn edge_step(px: &[u8]) -> i32 {
    (red(px, EDGE_X - 1) - red(px, EDGE_X)).abs()
}

fn assert_sharp(px: &[u8], label: &str) {
    let ramp = edge_ramp(px);
    assert!(red(px, EDGE_X - 1) >= 250, "{label}: white left of the boundary: {ramp:?}");
    assert!(red(px, EDGE_X) <= 5, "{label}: black right of the boundary: {ramp:?}");
    assert!(edge_step(px) >= 245, "{label}: boundary must be hard, ramp {ramp:?}");
    assert!(
        ramp.iter().all(|&v| v <= 5 || v >= 250),
        "{label}: sharp boundary has no intermediate pixels: {ramp:?}"
    );
}

fn assert_blurred(px: &[u8], label: &str) {
    let ramp = edge_ramp(px);
    let near_left = red(px, EDGE_X - 1);
    let near_right = red(px, EDGE_X);
    let intermediate = ramp.iter().filter(|&&v| (16..=239).contains(&v)).count();
    assert!(edge_step(px) <= 30, "{label}: frost must soften the hard boundary: {ramp:?}");
    assert!(
        (25..=230).contains(&near_left) && (25..=230).contains(&near_right),
        "{label}: both sides of the boundary soften into the midtones: {ramp:?}"
    );
    assert!(
        intermediate >= 4,
        "{label}: frost spreads the edge into a ramp, not one hard step: {ramp:?}"
    );
    assert!(red(px, EDGE_X - 28) >= 240, "{label}: far side stays white: {ramp:?}");
    assert!(red(px, EDGE_X + 28) <= 15, "{label}: far side stays black: {ramp:?}");
}

#[test]
fn live_cache_frost_blurs_the_retained_layer_and_change_back_restores_sharp() {
    let Some(gpu) = Gpu::test_headless() else { return };
    let progress = Live::new(0.0);
    let mut rt = Runtime::new(progress.clone(), view, (WIDTH as f32, HEIGHT as f32), Env::new(true, 1.0));
    let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
    let target = Offscreen::new(&gpu.device, WIDTH, HEIGHT);

    rt.frame(0.0);
    let sharp = draw(&gpu, &mut renderer, &target, &mut rt);
    assert_eq!(frost_layer(&rt), [0.0, FROST_SIGMA], "zero progress keeps the layer sharp");
    assert_sharp(&sharp, "initial");

    progress.set(1.0);
    rt.frame(1.0 / 60.0);
    let blurred = draw(&gpu, &mut renderer, &target, &mut rt);
    assert_eq!(frost_layer(&rt), [1.0, FROST_SIGMA], "progress is applied when compositing the retained layer");
    assert_blurred(&blurred, "frosted");
    assert_ne!(blurred, sharp, "frost changes the composited pixels");

    progress.set(0.0);
    rt.frame(1.0 / 60.0);
    let restored = draw(&gpu, &mut renderer, &target, &mut rt);
    assert_eq!(frost_layer(&rt), [0.0, FROST_SIGMA], "zero progress clears the layer frost mix");
    assert_sharp(&restored, "restored");
    let max_diff = restored.iter().zip(&sharp).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
    assert!(max_diff <= 1, "turning frost back to zero restores the sharp retained layer (max diff {max_diff})");
}
