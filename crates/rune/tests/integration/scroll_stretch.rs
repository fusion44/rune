//! `El::scroll_stretch`: vertical edge overscroll spreads direct child rows away from the
//! pulled edge in the scroll painter, while rows keep their layout size and the native rubber
//! band and return spring still drive the motion.

use rune::render::Kind;
use rune::{Color, Cx, El, Env, Runtime, ScrollSpec, TouchPhase, col, el};

const FRAME: f64 = 1.0 / 60.0;
const ROWS: usize = 20;
const ROW_H: f32 = 20.0;
const VIEW_H: f32 = 200.0;

fn row_alpha(i: usize) -> f32 {
    0.2 + i as f32 * 0.03
}

struct S {
    stretch: bool,
}

fn view(s: &S, _: &mut Cx<S>) -> El {
    let rows = (0..ROWS).map(|i| {
        el()
            .key(format!("row{i}"))
            .w_full()
            .h(ROW_H)
            .fill(Color::WHITE.alpha(row_alpha(i)))
    });
    let vp = col()
        .key("scroll")
        .w_full()
        .h(VIEW_H)
        .scroll(ScrollSpec::default());
    let vp = if s.stretch { vp.scroll_stretch() } else { vp };
    col().w_full().h_full().child(vp.children(rows))
}

fn app(stretch: bool, scale: f32) -> Runtime<S> {
    let mut rt = Runtime::new(S { stretch }, view, (200.0, 300.0), Env::new(true, scale));
    rt.frame(0.0);
    rt
}

fn row_y(rt: &Runtime<S>, i: usize) -> f32 {
    let alpha = row_alpha(i);
    rt.instances
        .iter()
        .find(|inst| {
            inst.kind() == Some(Kind::Rect) && (inst.fill[3] - alpha).abs() < 0.005
        })
        .unwrap_or_else(|| panic!("missing painted rect for row {i}"))
        .rect[1]
}

fn scroll_axis(rt: &Runtime<S>) -> (f64, f64) {
    let id = rt
        .tree
        .nodes
        .iter()
        .find(|n| n.key.as_deref() == Some("scroll"))
        .expect("missing scroll viewport")
        .id;
    let st = &rt.scroll.scrolls[&id];
    (st.offset, st.max)
}

fn drag_down(rt: &mut Runtime<S>) {
    rt.touch(1, TouchPhase::Started, 100.0, 50.0, 0.0);
    rt.touch(1, TouchPhase::Moved, 100.0, 130.0, 0.02);
    rt.frame(FRAME);
}

fn drag_up(rt: &mut Runtime<S>) {
    rt.touch(1, TouchPhase::Started, 100.0, 150.0, 0.0);
    rt.touch(1, TouchPhase::Moved, 100.0, 70.0, 0.02);
    rt.frame(FRAME);
}

#[test]
fn vertical_stretch_spreads_direct_rows_from_the_pulled_edge_and_rebounds_to_rest() {
    for scale in [1.0f32, 1.5] {
        let mut rt = app(true, scale);
        rt.set_system_reduced_motion(false);
        rt.set_paint_keep_strict(true);
        let rest: Vec<f32> = (0..5).map(|i| row_y(&rt, i)).collect();
        for (i, &y) in rest.iter().enumerate() {
            assert!(
                (y - i as f32 * ROW_H * scale).abs() < 1e-3,
                "scale={scale}: row {i} rest y {y} does not match layout"
            );
        }
        let rest_tracks = rt.scene.store().active_len();

        drag_down(&mut rt);
        let (offset, max) = scroll_axis(&rt);
        assert!(max > 0.0, "viewport must overflow to rubber-band");
        assert!(offset < 0.0, "pulling down past the top must overscroll, got {offset}");

        let ys: Vec<f32> = (0..5).map(|i| row_y(&rt, i)).collect();
        assert!(
            (ys[0] - rest[0]).abs() < 1e-3,
            "scale={scale}: the row at the pulled top edge stays anchored at rest: {ys:?} vs {rest:?}"
        );
        let deltas: Vec<f32> = ys.iter().zip(&rest).map(|(y, r)| y - r).collect();
        assert!(
            deltas[1] > 0.0,
            "scale={scale}: rows below the pulled edge spread away from it: {deltas:?}"
        );
        for i in 2..deltas.len() {
            assert!(
                deltas[i] > deltas[i - 1] + 0.1,
                "scale={scale}: row displacement must grow away from the edge: {deltas:?}"
            );
        }
        assert_eq!(
            rt.scene.store().active_len(),
            rest_tracks,
            "scale={scale}: stretch must not publish one live Scene track per row"
        );
        assert_eq!(rt.paint_keep_mismatches(), 0, "scale={scale}: stretch paint keep mismatch");

        // Release and rebound: the edge row stays put and whole-pixel relative displacements
        // let PaintKeep reuse row rasters as the spring returns to rest.
        rt.touch(1, TouchPhase::Ended, 100.0, 130.0, 0.04);
        let mut settled = false;
        for _ in 0..240 {
            let animating = rt.frame(FRAME);
            assert!(
                (row_y(&rt, 0) - rest[0]).abs() < 1e-3,
                "scale={scale}: the edge row must stay at rest through the rebound"
            );
            assert_eq!(
                rt.scene.store().active_len(),
                rest_tracks,
                "scale={scale}: rebound must not publish per-row Scene tracks"
            );
            assert_eq!(rt.paint_keep_mismatches(), 0, "scale={scale}: rebound paint keep mismatch");
            if !animating {
                settled = true;
                break;
            }
        }
        assert!(settled, "scale={scale}: touch rebound must settle");
        for (i, &y) in rest.iter().enumerate() {
            assert!(
                (row_y(&rt, i) - y).abs() < 1e-3,
                "scale={scale}: row {i} must return to rest after rebound"
            );
        }
    }
}

#[test]
fn vertical_stretch_spreads_direct_rows_from_the_bottom_edge() {
    for scale in [1.0f32, 1.5] {
        let mut rt = app(true, scale);
        rt.set_system_reduced_motion(false);
        rt.set_paint_keep_strict(true);
        rt.update(|_, tx| tx.scroll_to_instant("scroll", 0.0, 10_000.0));
        rt.frame(FRAME);
        let (offset, max) = scroll_axis(&rt);
        assert!(offset >= max, "scale={scale}: scrolled to the bottom");

        let rest: Vec<f32> = (15..20).map(|i| row_y(&rt, i)).collect();
        drag_up(&mut rt);
        let (offset, _) = scroll_axis(&rt);
        assert!(offset > max, "scale={scale}: pulling up past the bottom must overscroll");

        let ys: Vec<f32> = (15..20).map(|i| row_y(&rt, i)).collect();
        assert!(
            (ys[4] - rest[4]).abs() < 1e-3,
            "scale={scale}: the bottom edge row stays anchored at rest: {ys:?} vs {rest:?}"
        );
        let deltas: Vec<f32> = ys.iter().zip(&rest).map(|(y, r)| y - r).collect();
        assert!(
            deltas[3] < 0.0,
            "scale={scale}: rows above the pulled bottom edge spread upward: {deltas:?}"
        );
        for i in (0..3).rev() {
            assert!(
                deltas[i] < deltas[i + 1] - 0.1,
                "scale={scale}: upward displacement must grow away from the bottom edge: {deltas:?}"
            );
        }
        assert_eq!(rt.paint_keep_mismatches(), 0, "scale={scale}: bottom stretch paint keep mismatch");
    }
}

#[test]
fn scroll_stretch_is_opt_in() {
    let mut rt = app(false, 1.0);
    // A plain scroll can keep the raster stationary and translate it via the
    // spatial table, so its raw instance coordinates are not screen positions.
    let rest0 = rt.presented("row0").unwrap().0[1];
    drag_down(&mut rt);
    let y0 = rt.presented("row0").unwrap().0[1];
    let y1 = rt.presented("row1").unwrap().0[1];
    assert!(y0 > rest0, "a plain viewport translates its whole content on overscroll");
    assert!(
        (y1 - y0 - ROW_H).abs() < 1e-3,
        "a plain viewport keeps uniform row spacing: y0={y0}, y1={y1}"
    );
    assert_eq!(rt.paint_keep_mismatches(), 0);
}
