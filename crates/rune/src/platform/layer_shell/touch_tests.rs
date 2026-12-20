//! Wire-level tests for native touch phases and Wayland event time on a layer-shell surface.

use std::io::Read;
use std::os::unix::net::UnixStream;
use std::ptr::NonNull;

use rune_wayland::{Connection, Proxy};
use winit::raw_window_handle::{RawDisplayHandle, WaylandDisplayHandle};

use super::{Input, LayerSurface, touch::Sample};
use crate::el::Align;
use crate::overlay::{Placement, ScreenEdge};
use crate::platform::wayland::wire_test_support::{host_read_once, push_str, push_u32, send_msg, u32_at};
use crate::{OverlayOptions, TouchPhase::{Cancelled, Ended, Moved, Started}};

fn samples(input: &[Input]) -> Vec<Sample> {
    input.iter().map(|event| match event {
        Input::Touch(sample) => *sample,
        _ => panic!("a touchscreen event reached the mouse or keyboard path"),
    }).collect()
}

/// Sends `wl_touch.down` (opcode 0) on `touch_id` for `surface_id` at logical `(x, y)`.
#[allow(clippy::too_many_arguments)]
fn send_touch_down(
    tx: &mut UnixStream,
    touch_id: u32,
    serial: u32,
    time: u32,
    surface_id: u32,
    id: i32,
    x: i32,
    y: i32,
) -> std::io::Result<()> {
    let mut payload = Vec::new();
    push_u32(&mut payload, serial);
    push_u32(&mut payload, time);
    push_u32(&mut payload, surface_id);
    push_u32(&mut payload, id as u32);
    push_u32(&mut payload, (x << 8) as u32);
    push_u32(&mut payload, (y << 8) as u32);
    send_msg(tx, touch_id, 0, &payload)
}

/// Sends `wl_touch.up` (opcode 1) on `touch_id`.
fn send_touch_up(tx: &mut UnixStream, touch_id: u32, serial: u32, time: u32, id: i32) -> std::io::Result<()> {
    let mut payload = Vec::new();
    push_u32(&mut payload, serial);
    push_u32(&mut payload, time);
    push_u32(&mut payload, id as u32);
    send_msg(tx, touch_id, 1, &payload)
}

/// Sends `wl_touch.motion` (opcode 2) on `touch_id` at logical `(x, y)`.
fn send_touch_motion(tx: &mut UnixStream, touch_id: u32, time: u32, id: i32, x: i32, y: i32) -> std::io::Result<()> {
    let mut payload = Vec::new();
    push_u32(&mut payload, time);
    push_u32(&mut payload, id as u32);
    push_u32(&mut payload, (x << 8) as u32);
    push_u32(&mut payload, (y << 8) as u32);
    send_msg(tx, touch_id, 2, &payload)
}

/// Sends `wl_touch.cancel` (opcode 4) on `touch_id`.
fn send_touch_cancel(tx: &mut UnixStream, touch_id: u32) -> std::io::Result<()> {
    send_msg(tx, touch_id, 4, &[])
}

#[test]
fn wire_preserves_touch_phases_and_sample_times_even_when_events_arrive_together() -> std::io::Result<()> {
    let (client, mut server) = UnixStream::pair()?;
    let mut server_tx = server.try_clone()?;

    let server_thread = std::thread::spawn(move || {
        let mut registry_id = 0u32;
        let mut shell_id = 0u32;
        let mut header = [0u8; 8];
        while server.read_exact(&mut header).is_ok() {
            let sender_id = u32_at(&header, 0);
            let word1 = u32_at(&header, 4);
            let size = (word1 >> 16) as usize;
            let opcode = (word1 & 0xffff) as u16;
            if size < 8 {
                break;
            }
            let mut payload = vec![0u8; size - 8];
            if server.read_exact(&mut payload).is_err() {
                break;
            }
            if sender_id == 1 && opcode == 1 && payload.len() >= 4 {
                registry_id = u32_at(&payload, 0);
                for (name, iface, ver) in [
                    (1u32, "wl_compositor", 6u32),
                    (2, "zwlr_layer_shell_v1", 4),
                    (3, "wl_seat", 8),
                ] {
                    let mut p = Vec::new();
                    push_u32(&mut p, name);
                    push_str(&mut p, iface);
                    push_u32(&mut p, ver);
                    send_msg(&mut server, registry_id, 0, &p).ok();
                }
            } else if sender_id == 1 && opcode == 0 && payload.len() >= 4 {
                let cb_id = u32_at(&payload, 0);
                send_msg(&mut server, cb_id, 0, &0u32.to_ne_bytes()).ok();
            } else if sender_id == registry_id && registry_id != 0 && opcode == 0 && payload.len() >= 8 {
                let name = u32_at(&payload, 0);
                let str_len = u32_at(&payload, 4) as usize;
                let str_padded = (str_len + 3) & !3;
                let new_id_off = 8 + str_padded + 4;
                if payload.len() >= new_id_off + 4 {
                    let new_id = u32_at(&payload, new_id_off);
                    if name == 2 {
                        shell_id = new_id;
                    } else if name == 3 {
                        // Pointer (1) | Touch (4)
                        send_msg(&mut server, new_id, 0, &5u32.to_ne_bytes()).ok();
                    }
                }
            } else if sender_id == shell_id && shell_id != 0 && opcode == 0 && payload.len() >= 4 {
                let layer_id = u32_at(&payload, 0);
                let mut cfg = Vec::new();
                push_u32(&mut cfg, 1);
                push_u32(&mut cfg, 200);
                push_u32(&mut cfg, 100);
                send_msg(&mut server, layer_id, 0, &cfg).ok();
            }
        }
    });

    let Ok(host) = Connection::from_socket(client) else {
        return Ok(());
    };
    let display = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(
        NonNull::new(host.display().id().as_ptr().cast()).unwrap(),
    ));
    let placement = Placement {
        size: (200.0, 100.0),
        edge: ScreenEdge::Top,
        margin: 0.0,
        align: Align::Start,
        inset: 0.0,
    };
    let options = OverlayOptions::default();
    let mut layer = LayerSurface::new(display, "test-touch-cancel", placement, true, &options, None, false)
        .expect("layer surface");
    while !layer.is_configured() && layer.is_live() {
        host_read_once(&host);
        let _ = layer.dispatch();
    }
    assert!(layer.is_configured());

    let touch_id = layer.state.touch.as_ref().expect("bound wl_touch").id().protocol_id();
    let surface_id = layer.surface.id().protocol_id();

    // 1. Cancel with no active finger emits nothing (does not disrupt pointer drags).
    send_touch_cancel(&mut server_tx, touch_id)?;
    host_read_once(&host);
    assert!(samples(&layer.dispatch().input).is_empty(), "idle wl_touch.cancel must emit nothing");

    // All events are read in one turn, across the Wayland timestamp wrap.
    send_touch_down(&mut server_tx, touch_id, 10, u32::MAX - 5, surface_id, 0, 10, 12)?;
    send_touch_down(&mut server_tx, touch_id, 11, u32::MAX - 2, surface_id, 1, 60, 12)?;
    send_touch_motion(&mut server_tx, touch_id, 4, 0, 34, 18)?;
    send_touch_cancel(&mut server_tx, touch_id)?;
    host_read_once(&host);
    assert_eq!(samples(&layer.dispatch().input), [
        Sample { id: 0, phase: Started, x: 10., y: 12., time: 0., last: false },
        Sample { id: 1, phase: Started, x: 60., y: 12., time: 0., last: false },
        Sample { id: 0, phase: Moved, x: 34., y: 18., time: 0.010, last: false },
        Sample { id: 1, phase: Cancelled, x: 60., y: 12., time: 0., last: false },
        Sample { id: 0, phase: Cancelled, x: 34., y: 18., time: 0.010, last: true },
    ]);

    // A subsequent normal tap ends with its last position and the actual lift time.
    send_touch_down(&mut server_tx, touch_id, 12, 200, surface_id, 1, 20, 25)?;
    send_touch_up(&mut server_tx, touch_id, 13, 220, 1)?;
    host_read_once(&host);
    assert_eq!(samples(&layer.dispatch().input), [
        Sample { id: 1, phase: Started, x: 20., y: 25., time: 0., last: false },
        Sample { id: 1, phase: Ended, x: 20., y: 25., time: 0.020, last: true },
    ]);

    drop(layer);
    drop(host);
    drop(server_tx);
    server_thread.join().unwrap();
    Ok(())
}
