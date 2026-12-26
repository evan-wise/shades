//! Pointer, touch and touchpad gestures from the Wayland seat, routed to the
//! output whose surface they hit (see `input.rs` for what they become).
//!
//! The wallpaper's surface takes input wherever no window is above it, so
//! these reach it only over bare desktop. Windows keep their input. Without a
//! seat or the gesture protocol, nothing arrives and the shaders stay still.

use std::time::Instant;

use wayland_client::globals::GlobalList;
use wayland_client::protocol::{
    wl_pointer::{self, WlPointer},
    wl_seat::{self, WlSeat},
    wl_surface::WlSurface,
    wl_touch::{self, WlTouch},
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::pointer_gestures::zv1::client::{
    zwp_pointer_gesture_pinch_v1::{self, ZwpPointerGesturePinchV1},
    zwp_pointer_gesture_swipe_v1::{self, ZwpPointerGestureSwipeV1},
    zwp_pointer_gestures_v1::ZwpPointerGesturesV1,
};

use crate::App;

/// Linux input event codes for the buttons we use.
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;

/// What the seat has told us so far. Objects are kept so they stay alive.
#[derive(Default)]
pub struct Seat {
    gestures: Option<ZwpPointerGesturesV1>,
    pointer: Option<WlPointer>,
    swipe: Option<ZwpPointerGestureSwipeV1>,
    pinch: Option<ZwpPointerGesturePinchV1>,
    touch: Option<WlTouch>,
    /// Surface under the pointer.
    focus: Option<WlSurface>,
    /// Surface with the first touch point, and that point's id.
    finger: Option<(WlSurface, i32)>,
    /// Surface a gesture began on.
    gesture_on: Option<WlSurface>,
    pinch_scale: f64,
}

impl Seat {
    /// Binds the seat and the gesture manager. Without them the wallpaper
    /// simply gets no input, as before.
    pub fn bind(globals: &GlobalList, qh: &QueueHandle<App>) -> Seat {
        let _ = globals.bind::<WlSeat, _, _>(qh, 1..=9, ());
        Seat {
            gestures: globals.bind::<ZwpPointerGesturesV1, _, _>(qh, 1..=3, ()).ok(),
            ..Seat::default()
        }
    }
}

/// Converts a surface position (y down) to the pixels, y up, that `Input` uses.
fn local(x: f64, y: f64, height: i32) -> [f32; 2] {
    [x as f32, height as f32 - y as f32]
}

impl App {
    fn output_for(&mut self, surface: &WlSurface) -> Option<&mut super::Output> {
        self.outputs.iter_mut().find(|o| o.surface == *surface)
    }

    fn output_height(&self, surface: &WlSurface) -> i32 {
        self.outputs.iter().find(|o| o.surface == *surface).map_or(0, |o| o.size.1)
    }
}

impl Dispatch<WlSeat, ()> for App {
    fn event(
        app: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(caps) } = event else {
            return;
        };
        if !caps.contains(wl_seat::Capability::Pointer) {
            if let Some(pointer) = app.seat.pointer.take() {
                release_pointer(app, pointer);
            }
        }
        if !caps.contains(wl_seat::Capability::Touch) {
            if let Some(touch) = app.seat.touch.take() {
                release_touch(app, touch);
            }
        }
        if caps.contains(wl_seat::Capability::Pointer) && app.seat.pointer.is_none() {
            let pointer = seat.get_pointer(qh, ());
            if let Some(g) = &app.seat.gestures {
                app.seat.swipe = Some(g.get_swipe_gesture(&pointer, qh, ()));
                app.seat.pinch = Some(g.get_pinch_gesture(&pointer, qh, ()));
            }
            app.seat.pointer = Some(pointer);
        }
        if caps.contains(wl_seat::Capability::Touch) && app.seat.touch.is_none() {
            app.seat.touch = Some(seat.get_touch(qh, ()));
        }
    }
}

/// Destroys a pointer and the gesture objects made from it, and ends any
/// input it had started. A new one is made if the seat gets pointers back.
fn release_pointer(app: &mut App, pointer: WlPointer) {
    if let Some(swipe) = app.seat.swipe.take() {
        swipe.destroy();
    }
    if let Some(pinch) = app.seat.pinch.take() {
        pinch.destroy();
    }
    // wl_pointer.release exists from version 3; older ones are just dropped.
    if pointer.version() >= 3 {
        pointer.release();
    }
    app.seat.focus = None;
    app.seat.gesture_on = None;
    for out in app.outputs.iter_mut() {
        out.input.cancel();
    }
}

/// Destroys a touch and ends the touch point it had, if any.
fn release_touch(app: &mut App, touch: WlTouch) {
    if touch.version() >= 3 {
        touch.release();
    }
    if let Some((surface, _)) = app.seat.finger.take() {
        if let Some(out) = app.output_for(&surface) {
            out.input.cancel();
        }
    }
}

impl Dispatch<WlPointer, ()> for App {
    fn event(
        app: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let now = Instant::now();
        match event {
            wl_pointer::Event::Enter { surface, surface_x, surface_y, .. } => {
                let h = app.output_height(&surface);
                if let Some(out) = app.output_for(&surface) {
                    out.input.motion(local(surface_x, surface_y, h));
                }
                app.seat.focus = Some(surface);
            }
            wl_pointer::Event::Leave { surface, .. } => {
                if let Some(out) = app.output_for(&surface) {
                    out.input.cancel();
                }
                app.seat.focus = None;
            }
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => {
                let Some(surface) = app.seat.focus.clone() else { return };
                let h = app.output_height(&surface);
                if let Some(out) = app.output_for(&surface) {
                    out.input.motion(local(surface_x, surface_y, h));
                }
            }
            wl_pointer::Event::Button { button, state, .. } => {
                if button != BTN_LEFT && button != BTN_RIGHT {
                    return;
                }
                let Some(surface) = app.seat.focus.clone() else { return };
                let Some(out) = app.output_for(&surface) else { return };
                let pressed = matches!(state, WEnum::Value(wl_pointer::ButtonState::Pressed));
                if pressed {
                    let at = out.input.position();
                    out.input.press(at, now, button == BTN_RIGHT);
                } else {
                    out.input.release(now);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlTouch, ()> for App {
    fn event(
        app: &mut Self,
        _: &WlTouch,
        event: wl_touch::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let now = Instant::now();
        match event {
            wl_touch::Event::Down { surface, id, x, y, .. } if app.seat.finger.is_none() => {
                let h = app.output_height(&surface);
                if let Some(out) = app.output_for(&surface) {
                    out.input.press(local(x, y, h), now, false);
                }
                app.seat.finger = Some((surface, id));
            }
            wl_touch::Event::Motion { id, x, y, .. } => {
                let Some((surface, finger)) = app.seat.finger.clone() else { return };
                if id != finger {
                    return;
                }
                let h = app.output_height(&surface);
                if let Some(out) = app.output_for(&surface) {
                    out.input.motion(local(x, y, h));
                }
            }
            wl_touch::Event::Up { id, .. } => {
                let Some((surface, finger)) = app.seat.finger.clone() else { return };
                if id != finger {
                    return;
                }
                if let Some(out) = app.output_for(&surface) {
                    out.input.release(now);
                }
                app.seat.finger = None;
            }
            wl_touch::Event::Cancel => {
                if let Some((surface, _)) = app.seat.finger.take() {
                    if let Some(out) = app.output_for(&surface) {
                        out.input.cancel();
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpPointerGestureSwipeV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &ZwpPointerGestureSwipeV1,
        event: zwp_pointer_gesture_swipe_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_pointer_gesture_swipe_v1::Event::Begin { surface, .. } => {
                app.seat.gesture_on = Some(surface);
            }
            zwp_pointer_gesture_swipe_v1::Event::Update { dx, dy, .. } => {
                let Some(surface) = app.seat.gesture_on.clone() else { return };
                if let Some(out) = app.output_for(&surface) {
                    out.input.swipe([dx as f32, dy as f32]);
                }
            }
            zwp_pointer_gesture_swipe_v1::Event::End { .. } => app.seat.gesture_on = None,
            _ => {}
        }
    }
}

impl Dispatch<ZwpPointerGesturePinchV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &ZwpPointerGesturePinchV1,
        event: zwp_pointer_gesture_pinch_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_pointer_gesture_pinch_v1::Event::Begin { surface, .. } => {
                app.seat.gesture_on = Some(surface);
                app.seat.pinch_scale = 1.0;
            }
            zwp_pointer_gesture_pinch_v1::Event::Update { scale, .. } => {
                let Some(surface) = app.seat.gesture_on.clone() else { return };
                let ratio = scale / app.seat.pinch_scale;
                app.seat.pinch_scale = scale;
                if let Some(out) = app.output_for(&surface) {
                    out.input.pinch(ratio as f32);
                }
            }
            zwp_pointer_gesture_pinch_v1::Event::End { .. } => app.seat.gesture_on = None,
            _ => {}
        }
    }
}

impl Dispatch<ZwpPointerGesturesV1, ()> for App {
    fn event(_: &mut Self, _: &ZwpPointerGesturesV1, _: <ZwpPointerGesturesV1 as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
