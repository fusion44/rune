//! The layer surface's own state, kept out of `platform/layer_shell.rs` (which only builds on
//! unix) so its tests run headless on every host.

/// Track each contact delivered to the layer, including secondary fingers.
#[doc(hidden)] pub mod touch {
    use crate::TouchPhase;

    #[derive(Debug, Default)]
    #[doc(hidden)] pub struct State {
        first: Option<Contact>,
        others: Vec<Contact>,
    }

    impl State {
        pub(crate) fn single_clock(&self) -> Option<(u64, u32, u32)> {
            let c = self.first?;
            self.others.is_empty().then_some((c.id as u32 as u64, c.started, c.time))
        }

        fn get(&mut self, id: i32) -> Option<&mut Contact> {
            if self.first.is_some_and(|c| c.id == id) {
                self.first.as_mut()
            } else {
                self.others.iter_mut().find(|c| c.id == id)
            }
        }

        fn remove(&mut self, id: i32) -> Option<Contact> {
            if self.first.is_some_and(|c| c.id == id) {
                std::mem::replace(&mut self.first, self.others.pop())
            } else {
                let i = self.others.iter().position(|c| c.id == id)?;
                Some(self.others.swap_remove(i))
            }
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Contact {
        id: i32,
        x: f32,
        y: f32,
        started: u32,
        time: u32,
    }

    impl Contact {
        fn sample(self, phase: TouchPhase, last: bool) -> Sample {
            // Wayland events carry wrapping 32-bit milliseconds. Keep the time
            // between samples even when all events arrived in one socket read.
            let time = f64::from(self.time.wrapping_sub(self.started)) * 0.001;
            Sample { id: self.id as u32 as u64, phase, x: self.x, y: self.y, time, last }
        }
    }

    /// What the compositor said about a touch.
    #[derive(Clone, Copy, Debug, PartialEq)]
    #[doc(hidden)] pub enum Event {
        Down { id: i32, x: f32, y: f32, time: u32 },
        Motion { id: i32, x: f32, y: f32, time: u32 },
        Up { id: i32, time: u32 },
        /// The compositor took the touch for a system gesture of its own.
        Cancel,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    #[doc(hidden)] pub struct Sample {
        pub id: u64,
        pub phase: TouchPhase,
        pub x: f32,
        pub y: f32,
        pub time: f64,
        /// On release or cancel, no contacts remain on this surface.
        pub last: bool,
    }

    #[doc(hidden)] pub fn step(state: &mut State, event: Event, mut emit: impl FnMut(Sample)) {
        match event {
            Event::Down { id, x, y, time } => {
                if state.get(id).is_some() { return; }
                let contact = Contact { id, x, y, started: time, time };
                if state.first.is_none() {
                    state.first = Some(contact);
                } else {
                    state.others.push(contact);
                }
                emit(contact.sample(TouchPhase::Started, false));
            }
            Event::Motion { id, x, y, time } => {
                if let Some(contact) = state.get(id) {
                    *contact = Contact { x, y, time, ..*contact };
                    emit(contact.sample(TouchPhase::Moved, false));
                }
            }
            Event::Up { id, time } => {
                if let Some(contact) = state.remove(id) {
                    emit(Contact { time, ..contact }.sample(TouchPhase::Ended, state.first.is_none()));
                }
            }
            Event::Cancel => {
                for contact in state.others.drain(..) {
                    emit(contact.sample(TouchPhase::Cancelled, false));
                }
                if let Some(contact) = state.first.take() {
                    emit(contact.sample(TouchPhase::Cancelled, true));
                }
            }
        }
    }
}

/// Wayland reader watch loop, kept under `#[cfg(test)]` so its queue-draining, read-guard
/// cancellation, wake gating and hangup/stop paths remain covered on every host.
#[cfg(any(test, feature = "test-hooks"))]
#[doc(hidden)] pub mod watch_loop {
    /// Result of polling the Wayland display socket alongside the watch's stop signal.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[doc(hidden)] pub enum Poll {
        /// The watch was asked to stop.
        Stop,
        /// The display socket is readable or reported hangup/error; read events now.
        Readable,
        /// Interrupted by a signal (`EINTR`); cancel the prepared read and retry.
        Interrupted,
        /// Fatal poll error (`POLLNVAL` or unexpected `poll` failure).
        Error,
    }

    /// Result of reading the Wayland socket or draining the backend's inner queue.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[doc(hidden)] pub enum Dispatch {
        /// Moved `usize` events into this surface's `EventQueue` (`0` means nothing for us).
        Events(usize),
        /// The socket read would block (`EAGAIN`/`EWOULDBLOCK`); retry from `prepare_read`.
        WouldBlock,
        /// The Wayland connection failed or hung up; exit the watch loop.
        Error,
    }

    /// Platform operations needed by [`run`].
    #[doc(hidden)] pub trait Driver {
        /// Guard representing a prepared libwayland read. Dropping it without calling
        /// [`Self::read`] cancels the read intent (`wl_display_cancel_read`).
        type Guard;
        /// Whether the watch has been stopped.
        fn stopped(&self) -> bool;
        /// Prepares a synchronized read on the layer's queue, or returns `None` when another
        /// reader (winit or the GPU) already left events in that queue.
        fn prepare_read(&mut self) -> Option<Self::Guard>;
        /// Moves events waiting in libwayland's queue for this backend into the `EventQueue` and
        /// returns how many arrived.
        fn dispatch_inner_queue(&mut self) -> Dispatch;
        /// Polls the display socket and stop signal without a timeout until one is ready.
        fn poll(&mut self, guard: &Self::Guard) -> Poll;
        /// Consumes the prepared-read guard to read the socket and dispatch this backend's queue.
        fn read(&mut self, guard: Self::Guard) -> Dispatch;
        /// Wakes the event loop and waits (holding no read guard) until the overlay turns, the
        /// watch is stopped, or a short safety timeout passes.
        fn wake_and_wait(&mut self);
    }

    /// Runs the Wayland reader watch until stopped or the connection fails.
    #[doc(hidden)] pub fn run<D: Driver>(driver: &mut D) {
        while !driver.stopped() {
            let outcome = match driver.prepare_read() {
                None => driver.dispatch_inner_queue(),
                Some(guard) => match driver.poll(&guard) {
                    Poll::Stop | Poll::Error => {
                        drop(guard);
                        break;
                    }
                    Poll::Interrupted => {
                        drop(guard);
                        continue;
                    }
                    Poll::Readable => driver.read(guard),
                },
            };
            match outcome {
                Dispatch::Events(0) | Dispatch::WouldBlock => {}
                Dispatch::Events(_) => driver.wake_and_wait(),
                Dispatch::Error => break,
            }
        }
    }
}

#[doc(hidden)] pub mod activation;
#[doc(hidden)] pub mod compose_cache;
#[doc(hidden)] pub mod dnd;
#[doc(hidden)] pub mod frame_callback;
#[doc(hidden)] pub mod globals_pool;
#[doc(hidden)] pub mod idle_inhibit;
#[doc(hidden)] pub mod key_watchdog;
#[doc(hidden)] pub mod keyboard;
#[doc(hidden)] pub mod keymap_cache;
#[doc(hidden)] pub mod output;
#[doc(hidden)] pub mod outside;
#[doc(hidden)] pub mod pinch;
#[doc(hidden)] pub mod placement;
#[doc(hidden)] pub mod pointer;
#[doc(hidden)] pub mod readiness;
#[doc(hidden)] pub mod repeat;
#[doc(hidden)] pub mod scale;
#[doc(hidden)] pub mod shortcuts_inhibit;
#[doc(hidden)] pub mod text_input;

/// The `zwlr_layer_surface_v1.set_exclusive_zone` value for `placement` and `zone`:
/// `ExclusiveZone::Auto` uses `-1` for `OverlayPlacement::FullScreen` and `0` otherwise.
#[cfg_attr(not(any(test, feature = "test-hooks")), allow(dead_code))]
#[doc(hidden)] pub fn exclusive_zone(placement: Option<crate::OverlayPlacement>) -> i32 {
    crate::ExclusiveZone::Auto.resolve(placement)
}

/// Dead-connection decisions for a Wayland layer surface and its socket watch thread, kept
/// cross-platform so they compile and run tests on every host without a compositor.
#[doc(hidden)] pub mod connection {
    /// What one `poll(2)` call on a display socket saw.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[cfg_attr(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android")), not(feature = "x11")), allow(dead_code))]
    #[doc(hidden)] pub enum WatchPoll {
        /// `poll` timed out without socket activity.
        TimedOut,
        /// `poll` failed with `EINTR`.
        Interrupted,
        /// `poll` failed with another OS error (for example `EBADF`).
        Error,
        /// `poll` reported socket flags (`readable`: `POLLIN`, `hangup_or_error`:
        /// `POLLHUP | POLLERR`, `invalid`: `POLLNVAL`).
        Ready { readable: bool, hangup_or_error: bool, invalid: bool },
    }

    /// What `Watch::spawn` does next after one `poll(2)` call.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[cfg_attr(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android")), not(feature = "x11")), allow(dead_code))]
    #[doc(hidden)] pub enum WatchAction {
        /// Keep polling without waking the event loop.
        Continue,
        /// Wake the event loop, wait for a turn, and keep polling.
        Wake,
        /// Wake the event loop once so it observes the dead connection, then exit the thread.
        WakeAndStop,
        /// Exit the watch thread immediately without waking.
        Stop,
    }

    #[cfg_attr(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android")), not(feature = "x11")), allow(dead_code))]
    #[doc(hidden)] pub fn watch_action(poll: WatchPoll) -> WatchAction {
        match poll {
            WatchPoll::TimedOut | WatchPoll::Interrupted => WatchAction::Continue,
            WatchPoll::Error => WatchAction::Stop,
            WatchPoll::Ready { invalid: true, .. } => WatchAction::Stop,
            WatchPoll::Ready { hangup_or_error: true, .. } => WatchAction::WakeAndStop,
            WatchPoll::Ready { readable: true, .. } => WatchAction::Wake,
            WatchPoll::Ready { .. } => WatchAction::Continue,
        }
    }

    /// Platform-independent classification of a Wayland queue operation error.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[doc(hidden)] pub enum ErrorKind {
        /// Transient `EAGAIN` / `WouldBlock` on a live socket.
        WouldBlock,
        /// Wayland protocol error (`wl_display.error`) or malformed message on the queue.
        Protocol,
        /// Fatal socket I/O error (peer closed, reset, broken pipe).
        Io,
    }

    /// Whether `kind` means the Wayland display connection is permanently dead.
    #[doc(hidden)] pub fn is_fatal(kind: ErrorKind) -> bool {
        !matches!(kind, ErrorKind::WouldBlock)
    }

    /// What a layer surface does after a queue turn (`dispatch_pending` + `flush`).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[doc(hidden)] pub enum TurnAction {
        /// Connection is live and the surface is still open: notify the watch that the loop turned.
        Continue,
        /// Compositor closed the surface cleanly: stop the watch without logging an error.
        StopClosed,
        /// Connection died for the first time on this surface: close readiness, stop repeat and
        /// the watch, and report the cause once.
        FailAndClose,
        /// Surface was already closed before this turn: do nothing and do not log again.
        AlreadyClosed,
    }

    #[doc(hidden)] pub fn turn_action(was_closed: bool, error: Option<ErrorKind>, now_closed: bool) -> TurnAction {
        if was_closed {
            return TurnAction::AlreadyClosed;
        }
        if error.is_some_and(is_fatal) {
            return TurnAction::FailAndClose;
        }
        if now_closed {
            return TurnAction::StopClosed;
        }
        TurnAction::Continue
    }
}
