//! The compositor can interleave configure, scale and close, as well as native
//! finger down, motion, lift and cancel.

use super::{readiness, scale::SurfaceScale, touch};

/// Every sequence of up to `depth` symbols, shortest first, through `each`.
fn each_sequence<T: Copy>(alphabet: &[T], depth: usize, seq: &mut Vec<T>, each: &mut impl FnMut(&[T])) {
    each(seq);
    if seq.len() == depth {
        return;
    }
    for &symbol in alphabet {
        seq.push(symbol);
        each_sequence(alphabet, depth, seq, each);
        seq.pop();
    }
}

#[test]
fn touch_contacts_keep_independent_positions_and_release_times() {
    use crate::TouchPhase::{Cancelled, Ended, Moved, Started};
    use touch::{Event, Sample};
    let mut contacts = touch::State::default();
    let mut input = |event| {
        let mut samples = Vec::new();
        touch::step(&mut contacts, event, |sample| samples.push(sample));
        samples
    };
    assert_eq!(input(Event::Down { id: 1, x: 10., y: 20., time: 100 })[0].phase, Started);
    assert_eq!(input(Event::Down { id: 2, x: 0., y: 0., time: 110 })[0].id, 2);
    assert!(input(Event::Motion { id: 3, x: 0., y: 0., time: 111 }).is_empty());
    assert_eq!(input(Event::Motion { id: 1, x: 15., y: 25., time: 120 })[0].phase, Moved);
    assert_eq!(input(Event::Up { id: 1, time: 125 }), [
        Sample { id: 1, x: 15., y: 25., time: 0.025, phase: Ended, last: false },
    ]);
    assert_eq!(input(Event::Motion { id: 2, x: 2., y: 4., time: 126 })[0].phase, Moved);
    input(Event::Down { id: 1, x: 30., y: 40., time: 130 });
    assert_eq!(input(Event::Cancel), [
        Sample { id: 1, x: 30., y: 40., time: 0., phase: Cancelled, last: false },
        Sample { id: 2, x: 2., y: 4., time: 0.016, phase: Cancelled, last: true },
    ]);
    assert!(input(Event::Up { id: 1, time: 140 }).is_empty());
    assert!(input(Event::Cancel).is_empty());
}

/// The old `configured`/`scale`/`closed` fields, transcribed literally: `configured` was the
/// size the compositor asked for (taken by a read, which is why it couldn't say "ready"), `scale`
/// the last one it sent, and `closed` latched. All three kept taking new values after a close;
/// nothing read them, because the caller hides on `closed`. `ever` is what readiness means, kept
/// beside them so the machine's `configured()` can be compared on every step.
#[derive(Default)]
struct OldReadiness {
    configured: Option<(u32, u32)>,
    scale: Option<SurfaceScale>,
    closing: bool,
    closed: bool,
    ever: bool,
}

impl OldReadiness {
    fn step(&mut self, event: readiness::Event) {
        if self.closed {
            return;
        }
        match event {
            readiness::Event::Configure { width, height } if !self.closing => {
                self.configured = Some((width, height));
                self.ever = true;
            }
            readiness::Event::Scale(scale) if !self.closing => self.scale = Some(scale),
            readiness::Event::Closed => {
                self.closing = true;
                self.configured = None;
                self.scale = None;
            }
            readiness::Event::CloseSyncDone if self.closing => {
                self.closing = false;
                self.closed = true;
            }
            readiness::Event::OutputRemoved | readiness::Event::ConnectionFailed => {
                self.closing = false;
                self.closed = true;
                self.configured = None;
                self.scale = None;
            }
            _ => {}
        }
    }
}

/// What `overlay/draw.rs` uses from one `dispatch`: it hides on `closed`, and reads a size and a
/// scale only while the surface is still open. Both sides are projected through this, so a read
/// after a close is compared like any other instead of being skipped.
#[derive(Debug, PartialEq)]
struct Used {
    closed: bool,
    size: Option<(u32, u32)>,
    scale: Option<SurfaceScale>,
}

fn used(closed: bool, size: Option<(u32, u32)>, scale: Option<SurfaceScale>) -> Used {
    match closed {
        true => Used { closed, size: None, scale: None },
        false => Used { closed, size, scale },
    }
}

#[test]
fn every_readiness_sequence_reports_the_same_size_and_scale() {
    #[derive(Clone, Copy, Debug)]
    enum Symbol {
        Event(readiness::Event),
        Read,
    }
    use readiness::Event;
    let alphabet = [
        Symbol::Event(Event::Configure { width: 10, height: 20 }),
        Symbol::Event(Event::Scale(SurfaceScale::integer(2))),
        Symbol::Event(Event::Closed),
        Symbol::Event(Event::CloseSyncDone),
        Symbol::Event(Event::OutputRemoved),
        Symbol::Read,
    ];
    each_sequence(&alphabet, 6, &mut Vec::new(), &mut |seq| {
        let (mut state, mut old) = (readiness::State::default(), OldReadiness::default());
        for (i, symbol) in seq.iter().enumerate() {
            match symbol {
                Symbol::Event(event) => {
                    let _ = readiness::step(&mut state, *event);
                    old.step(*event);
                }
                Symbol::Read => {
                    let got = used(state.closed(), state.take_size(), state.take_scale());
                    let was = used(old.closed, old.configured.take(), old.scale.take());
                    assert_eq!(got, was, "read {i} of {seq:?}");
                }
            }
            assert_eq!(state.closed(), old.closed, "closed after {seq:?}");
            assert_eq!(state.closing(), old.closing, "closing after {seq:?}");
            assert_eq!(state.configured(), (old.ever && !old.closing) || old.closed, "configured after {seq:?}");
            assert_eq!(state.is_ready(), old.ever && !old.closing && !old.closed, "is_ready after {seq:?}");
        }
    });
}

#[test]
fn a_second_configure_replaces_the_size_nobody_read() {
    let mut state = readiness::State::default();
    let _ = readiness::step(&mut state, readiness::Event::Scale(SurfaceScale::Fractional(180)));
    assert!(!state.configured());
    assert_eq!(state.size(), None, "no size before the first configure");
    let _ = readiness::step(&mut state, readiness::Event::Configure { width: 10, height: 20 });
    assert!(state.configured());
    let _ = readiness::step(&mut state, readiness::Event::Configure { width: 30, height: 40 });
    assert_eq!(state.size(), Some((30, 40)));
    assert_eq!(state.take_size(), Some((30, 40)));
    assert_eq!(state.take_size(), None, "read once");
    assert!(state.configured(), "reading the size doesn't unconfigure the surface");
    assert_eq!(
        state.take_scale(),
        Some(SurfaceScale::Fractional(180)),
        "a scale sent before the first configure is kept"
    );
    let _ = readiness::step(&mut state, readiness::Event::Closed);
    assert!(state.closing());
    assert!(!state.closed());
    assert_eq!(state.take_size(), None);
    let _ = readiness::step(&mut state, readiness::Event::CloseSyncDone);
    assert!(state.closed());
    assert_eq!(state.close_kind(), Some(readiness::CloseKind::Closed));
    assert_eq!(state.take_size(), None);
}

#[test]
fn fullscreen_placement_uses_exclusive_zone_minus_one_and_others_stay_zero() {
    use super::exclusive_zone;
    use crate::overlay::ScreenEdge;
    use crate::{Align, OverlayPlacement};

    assert_eq!(exclusive_zone(Some(OverlayPlacement::FullScreen)), -1);
    assert_eq!(exclusive_zone(None), 0);
    assert_eq!(
        exclusive_zone(Some(OverlayPlacement::Edge {
            edge: ScreenEdge::Top,
            margin: 8.0,
            align: Align::Center,
            inset: 0.0,
        })),
        0
    );
    assert_eq!(
        exclusive_zone(Some(OverlayPlacement::Rect { x: 10.0, y: 20.0, width: 200.0, height: 100.0 })),
        0
    );
    assert_eq!(
        exclusive_zone(Some(OverlayPlacement::AtPointer { offset: (8.0, 12.0) })),
        0
    );
}
