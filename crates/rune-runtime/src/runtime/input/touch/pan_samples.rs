// Resampling algorithm adapted from AOSP frameworks/native/libs/input/Resampler.cpp.
// Copyright 2024 The Android Open Source Project
// SPDX-License-Identifier: Apache-2.0
// DerivOS changes: Rust pan displacement, refresh phase correction, 8 ms target,
// and direct handling of stops and reversals. See rune-touch-pan.NOTICE.
//! Use a consistent point in the refresh cycle despite irregular touch delivery.
//! Times are milliseconds since contact, not wall-clock or animation time.
#[derive(Default)]
pub(crate) struct PanSamples {
    points: [(f64, f32); 4], // newest first, in points from the original pan anchor
    len: usize,
    frame: Option<f64>,
    pub(crate) adjusted: bool,
}

impl PanSamples {
    pub(crate) fn latest(&self) -> f32 { self.points[0].1 }

    pub(crate) fn record(&mut self, time: f64, along: f32) {
        let dt = time - self.points[0].0;
        if !(2.0..=20.0).contains(&dt) { *self = Self::default(); }
        self.points.rotate_right(1);
        self.points[0] = (time, along);
        self.len = (self.len + 1).min(self.points.len());
        self.adjusted = false;
    }

    pub(crate) fn sample(&mut self, last: f64, now: f64, period: f64) -> Option<f32> {
        if self.adjusted || last != self.points[0].0 { return None; }
        // Follow the refresh grid with slow phase correction for variable wakeup
        // times. Re-anchor after stalls instead of simulating missed frames.
        let frame = self.frame.and_then(|prev| {
            let n = ((now - prev) / period).round();
            (1.0..=4.0).contains(&n).then(|| {
                let grid = prev + n * period;
                grid + (now - grid) * 0.2
            })
        }).unwrap_or(now);
        self.frame = Some(frame);
        if self.len < 3 { return None; }
        let [(t, y), (t1, y1), (_, y2), _] = self.points;
        // Stops and reversals take the actual position immediately.
        if (y - y1) * (y1 - y2) <= 0.0 { return None; }
        // Raven samples are typically ~8 ms old at frame preparation. Prefer
        // interpolation; predict by at most half a sample interval or 8 ms.
        let target = (frame - 8.0).min(t + ((t - t1) * 0.5).min(8.0));
        for pair in self.points[..self.len].windows(2) {
            let (b, by) = pair[0];
            let (a, ay) = pair[1];
            if target >= a {
                if (by - ay) * (y - y1) <= 0.0 { return None; }
                return Some(ay + (by - ay) * ((target - a) / (b - a)) as f32);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moving() -> PanSamples {
        let mut pan = PanSamples::default();
        for (t, y) in [(0., 0.), (5., 10.), (10., 20.), (15., 30.)] { pan.record(t, y); }
        pan
    }

    #[test]
    fn uneven_samples_follow_frame_time_without_changing_release_position() {
        let mut p = moving();
        assert_eq!(p.sample(15., 20., 8.), Some(24.));
        p.adjusted = true;
        assert_eq!(p.latest(), 30.);
        assert_eq!(p.sample(15., 28., 8.), None);
        p.record(21., 42.);
        assert_eq!(p.sample(21., 28., 8.), Some(40.));
    }

    #[test]
    fn prediction_is_bounded_and_never_crosses_a_stop_or_reversal() {
        assert_eq!(moving().sample(15., 32., 8.), Some(35.));
        for (time, pos) in [(20., 30.), (20., 25.), (15., 40.), (50., 40.)] {
            let mut p = moving();
            p.record(time, pos);
            assert_eq!(p.sample(time, time + 10., 8.), None);
        }
    }
}
