//! A real layer changes once, then rests. Observing that commit must not create another.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use rune::{App, AppSpec, OverlaySpec, PresentedOutcome, el, oklcha};

static BUILDS: AtomicUsize = AtomicUsize::new(0);
static SAMPLED: AtomicUsize = AtomicUsize::new(0);
static CONFIRMED: AtomicUsize = AtomicUsize::new(0);

pub fn main() {
    if rune::env::var("WAYLAND_DISPLAY").is_none()
        || (rune::env::var("SWAYSOCK").is_none() && rune::env::var("NIRI_SOCKET").is_none())
    {
        println!("wayland_layer_present: skipped (requires a visible layer on Sway or niri)");
        return;
    }
    rune::orderly_exit();
    let mut app = App::new(AppSpec::new("passive-present", (40., 40.), || (), |_, _| el()))
        .args(Vec::new()).windowless();
    let layer = app.overlay(OverlaySpec::new("sample", (40., 40.), |value: &bool, _| {
        BUILDS.fetch_add(1, Ordering::SeqCst);
        let panel = el().size(40., 40.).fill(oklcha(if *value { 0.8 } else { 0.2 }, 0., 0., 1.));
        if *value {
            panel.child(el().size(24., 24.).backdrop_blur(4.))
        } else {
            panel
        }
    }).observe_layer_presents(
        |value| {
            if !*value { return None; }
            SAMPLED.fetch_add(1, Ordering::SeqCst);
            Some(7)
        },
        |token, outcome| {
            if token == 7 && matches!(outcome, Some(PresentedOutcome::Presented(_))) {
                CONFIRMED.fetch_add(1, Ordering::SeqCst);
            }
        },
    ), false);
    layer.show();
    let quit = app.handle();
    let driver = std::thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let wait = |predicate: &dyn Fn() -> bool| {
                let start = rune::time::now();
                while !predicate() {
                    assert!(start.elapsed() < Duration::from_secs(8), "layer failed to present: {:?}", layer.failure());
                    std::thread::sleep(Duration::from_millis(10));
                }
            };
            wait(&|| layer.surface_stats().totals.presents > 0);
            if rune::env::var("DERIVOS_REQUIRE_GL").is_some() {
                let description = layer.surface_description().expect("GPU surface");
                assert!(description.starts_with("Gl on "), "expected GLES, got {description}");
            }
            std::thread::sleep(Duration::from_millis(200));
            let before = (layer.surface_stats().totals.presents, BUILDS.load(Ordering::SeqCst));
            layer.update(|value, tx| { *value = true; tx.instant(); });
            wait(&|| CONFIRMED.load(Ordering::SeqCst) != 0);
            std::thread::sleep(Duration::from_millis(200));
            assert_eq!(layer.surface_stats().totals.presents, before.0 + 1, "observer drew an idle frame");
            assert_eq!(BUILDS.load(Ordering::SeqCst), before.1 + 1, "feedback invalidated the view");
            assert_eq!(SAMPLED.load(Ordering::SeqCst), 1, "state was sampled outside a submission");
        }));
        quit.quit();
        result
    });
    app.run();
    if let Err(panic) = driver.join().unwrap() { std::panic::resume_unwind(panic); }
}
