//! Clicks, drags, presses and gestures, as the shaders see them.
//!
//! Fed by the Wayland seat (`seat.rs`) with positions in pixels, y up, like
//! `pointer.rs`. Knows nothing of Wayland, so it is tested on its own.
//!
//! Uniforms (see the conventions in the shader notes):
//! - `iClick[8]`: vec4 (x, y, age in seconds, kind); kind 0 is a tap or left
//!   button, 1 a long press or right button. Unused slots have age 1e6.
//! - `iDrag`: vec4 (x, y, dx, dy): the held position and the movement since
//!   the last frame. Outside a drag it holds the last position with no movement.
//! - `iPress`: 0..1, eased toward 1 while something is held down.
//! - `iGesture`: vec3 (swipe velocity x, y in px/s, decaying; pinch, the
//!   accumulated log of the scale change, decaying).
//! - `iPan`: vec2, the offset of a drag: it follows the held pointer or finger,
//!   carries on with its speed when let go, and springs back to 0.

use std::time::Instant;

/// Number of recent clicks kept; also the size of `iClick`.
pub const CLICKS: usize = 8;
/// Seconds after which a click is no longer passed to the shaders.
pub const CLICK_LIFE: f32 = 1.5;
/// Held at least this long, a press counts as a long press (kind 1).
pub const LONG_PRESS: f32 = 0.45;
/// Movement (px) beyond which a press is a drag and no longer a click.
const SLOP: f32 = 8.0;
const PRESS_TAU: f32 = 0.08;
const SWIPE_TAU: f32 = 0.5;
const PINCH_TAU: f32 = 0.6;
/// Spring that returns the pan to rest: stiffness (1/s^2) and damping (1/s).
const PAN_STIFFNESS: f32 = 100.0;
const PAN_DAMPING: f32 = 12.0;

/// Least time between frames' decay steps; like the shader clock, nothing
/// should jump after a stall.
const MAX_DT: f32 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Click {
    pos: [f32; 2],
    /// Seconds since `origin`; f64 so that it stays exact for days.
    born: f64,
    kind: f32,
}

#[derive(Clone, Copy, Debug)]
struct Held {
    start: [f32; 2],
    pos: [f32; 2],
    since: f64,
    moved: bool,
}

/// Values of the input uniforms for one frame.
#[derive(Debug, PartialEq)]
pub struct Uniforms {
    pub clicks: [[f32; 4]; CLICKS],
    pub drag: [f32; 4],
    pub press: f32,
    pub gesture: [f32; 3],
    pub pan: [f32; 2],
}

impl Default for Uniforms {
    /// Nothing happening: no clicks, no press, no movement.
    fn default() -> Self {
        Uniforms {
            clicks: [[0.0, 0.0, UNUSED_AGE, 0.0]; CLICKS],
            drag: [0.0; 4],
            press: 0.0,
            gesture: [0.0; 3],
            pan: [0.0; 2],
        }
    }
}

/// The age of a click slot that holds no click.
pub const UNUSED_AGE: f32 = 1e6;

/// One output's input state.
pub struct Input {
    origin: Instant,
    /// Seconds since `origin` at the last `frame`.
    time: f64,
    clicks: [Option<Click>; CLICKS],
    newest: usize,
    held: Option<Held>,
    /// Last known position, kept after a release for `iDrag`.
    last: [f32; 2],
    /// Movement of the held position since the last `frame`.
    delta: [f32; 2],
    /// The movement that the last `frame` closed, for this frame's uniforms.
    step: [f32; 2],
    press: f32,
    swipe: [f32; 2],
    pinch: f32,
    pan: [f32; 2],
    pan_velocity: [f32; 2],
}

impl Input {
    pub fn new(now: Instant) -> Self {
        Input {
            origin: now,
            time: 0.0,
            clicks: [None; CLICKS],
            newest: 0,
            held: None,
            last: [0.0; 2],
            delta: [0.0; 2],
            step: [0.0; 2],
            press: 0.0,
            swipe: [0.0; 2],
            pinch: 0.0,
            pan: [0.0; 2],
            pan_velocity: [0.0; 2],
        }
    }

    fn secs(&self, now: Instant) -> f64 {
        now.duration_since(self.origin).as_secs_f64()
    }

    /// A finger or button went down at `pos`. `right` is the secondary
    /// button, which always counts as a long press. A second finger is ignored.
    pub fn press(&mut self, pos: [f32; 2], now: Instant, right: bool) {
        if self.held.is_none() {
            let t = self.secs(now);
            let right = if right { f64::from(LONG_PRESS) } else { 0.0 };
            self.held = Some(Held { start: pos, pos, since: t - right, moved: false });
            self.last = pos;
        }
    }

    /// Where the pointer or finger was last seen, for button events, which
    /// carry no position of their own.
    pub fn position(&self) -> [f32; 2] {
        self.last
    }

    /// The held pointer or finger moved to `pos`. Movement when nothing is
    /// held is only remembered as the last position.
    pub fn motion(&mut self, pos: [f32; 2]) {
        if let Some(h) = &mut self.held {
            self.delta[0] += pos[0] - h.pos[0];
            self.delta[1] += pos[1] - h.pos[1];
            h.pos = pos;
            if distance(h.start, pos) > SLOP {
                h.moved = true;
            }
        }
        self.last = pos;
    }

    /// The button or finger came up. A press that did not move becomes a
    /// click at the place it began.
    pub fn release(&mut self, now: Instant) {
        let t = self.secs(now);
        if let Some(h) = self.held.take() {
            if !h.moved {
                let kind = if t - h.since >= f64::from(LONG_PRESS) { 1.0 } else { 0.0 };
                self.clicks[self.newest] = Some(Click { pos: h.start, born: t, kind });
                self.newest = (self.newest + 1) % CLICKS;
            }
        }
    }

    /// The press was interrupted (pointer left, touch cancelled): no click.
    pub fn cancel(&mut self) {
        self.held = None;
    }

    /// Touchpad swipe movement, in px.
    pub fn swipe(&mut self, delta: [f32; 2]) {
        // Each step adds delta/tau, so a steady swipe settles at its speed.
        self.swipe[0] += delta[0] / SWIPE_TAU;
        self.swipe[1] += delta[1] / SWIPE_TAU;
    }

    /// Pinch as the ratio of this scale to the last one reported.
    pub fn pinch(&mut self, ratio: f32) {
        if ratio > 0.0 && ratio.is_finite() {
            self.pinch += ratio.ln();
        }
    }

    /// Advances the eased and decaying values to `now`.
    /// Advances to `now`. The pan stays within `limit` (pixels either side of rest).
    pub fn frame(&mut self, now: Instant, limit: [f32; 2]) {
        let t = self.secs(now);
        let dt = (t - self.time).clamp(0.0, f64::from(MAX_DT)) as f32;
        self.time = t;
        let decay = |tau: f32| (-dt / tau).exp();
        let target = if self.held.is_some() { 1.0 } else { 0.0 };
        self.press += (target - self.press) * (1.0 - decay(PRESS_TAU));
        self.swipe = self.swipe.map(|v| v * decay(SWIPE_TAU));
        self.pinch *= decay(PINCH_TAU);
        self.step = std::mem::take(&mut self.delta);
        for i in 0..2 {
            if self.held.is_some() {
                self.pan[i] += self.step[i];
                if dt > 0.0 {
                    self.pan_velocity[i] = self.step[i] / dt;
                }
            } else {
                // A damped spring, starting at the speed of the release.
                let accel = -PAN_STIFFNESS * self.pan[i] - PAN_DAMPING * self.pan_velocity[i];
                self.pan_velocity[i] += accel * dt;
                self.pan[i] += self.pan_velocity[i] * dt;
            }
            let reach = limit[i].abs();
            if self.pan[i].abs() > reach {
                self.pan[i] = reach.copysign(self.pan[i]);
                self.pan_velocity[i] = 0.0;
            }
        }
    }

    pub fn uniforms(&self, now: Instant) -> Uniforms {
        let t = self.secs(now);
        let mut clicks = Uniforms::default().clicks;
        for (out, click) in clicks.iter_mut().zip(&self.clicks) {
            if let Some(c) = click {
                let age = t - c.born;
                if (0.0..f64::from(CLICK_LIFE)).contains(&age) {
                    *out = [c.pos[0], c.pos[1], age as f32, c.kind];
                }
            }
        }
        let (at, delta) = match self.held {
            Some(h) => (h.pos, self.step),
            None => (self.last, [0.0; 2]),
        };
        Uniforms {
            clicks,
            drag: [at[0], at[1], delta[0], delta[1]],
            press: self.press,
            gesture: [self.swipe[0], self.swipe[1], self.pinch],
            pan: self.pan,
        }
    }
}

fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn pan_stays_within_the_limit() {
        let t0 = Instant::now();
        let mut i = Input::new(t0);
        i.press([100.0, 100.0], t0, false);
        // A huge fling, many frames: the pan must never leave the output.
        let mut now = t0;
        for _ in 0..30 {
            i.motion([100.0 + 5000.0, 100.0]);
            now += Duration::from_millis(16);
            i.frame(now, [300.0, 200.0]);
            assert!(i.pan[0].abs() <= 300.0 + 1e-3, "pan {}", i.pan[0]);
        }
        i.release(now);
        for _ in 0..200 {
            now += Duration::from_millis(16);
            i.frame(now, [300.0, 200.0]);
            assert!(i.pan[0].abs() <= 300.0 + 1e-3);
            assert!(i.pan[0].is_finite());
        }
    }

    #[test]
    fn clicks_age_correctly_after_a_day_of_uptime() {
        // An f32 clock would have lost the click's timing by now.
        let t0 = Instant::now();
        let mut i = Input::new(t0);
        let later = t0 + Duration::from_secs(86_400 * 3);
        i.press([10.0, 20.0], later, false);
        i.release(later + Duration::from_millis(50));
        let u = i.uniforms(later + Duration::from_millis(100));
        assert!((u.clicks[0][2] - 0.05).abs() < 1e-3, "age {}", u.clicks[0][2]);
    }

    /// Frames at 60 Hz from `now`; returns the time after `frames` frames.
    fn run(input: &mut Input, now: Instant, frames: u32) -> Instant {
        let mut now = now;
        for _ in 0..frames {
            now += Duration::from_millis(16);
            input.frame(now, [1e6; 2]);
        }
        now
    }

    #[test]
    fn a_quick_tap_is_a_left_click_where_it_began() {
        let t0 = Instant::now();
        let mut i = Input::new(t0);
        i.press([100.0, 200.0], t0, false);
        let t1 = run(&mut i, t0, 3);
        i.release(t1);
        let u = i.uniforms(t1);
        assert_eq!(u.clicks[0][..2], [100.0, 200.0]);
        assert!(u.clicks[0][2] < 0.1);
        assert_eq!(u.clicks[0][3], 0.0);
        assert!(u.clicks[1..].iter().all(|c| c[2] == 1e6));
    }

    #[test]
    fn a_long_press_is_kind_one_and_a_click_expires() {
        let t0 = Instant::now();
        let mut i = Input::new(t0);
        i.press([10.0, 20.0], t0, false);
        let t1 = run(&mut i, t0, 40); // ~0.64 s
        i.release(t1);
        assert_eq!(i.uniforms(t1).clicks[0][3], 1.0);
        let later = run(&mut i, t1, 120); // 2 s on
        assert!(i.uniforms(later).clicks.iter().all(|c| c[2] == 1e6));
    }

    #[test]
    fn the_right_button_is_a_long_press_at_once() {
        let t0 = Instant::now();
        let mut i = Input::new(t0);
        i.press([3.0, 4.0], t0, true);
        i.release(t0);
        assert_eq!(i.uniforms(t0).clicks[0][3], 1.0);
    }

    #[test]
    fn a_drag_is_not_a_click_and_reports_movement() {
        let t0 = Instant::now();
        let mut i = Input::new(t0);
        i.press([10.0, 10.0], t0, false);
        i.motion([30.0, 10.0]);
        let t1 = run(&mut i, t0, 1);
        let u = i.uniforms(t1);
        assert_eq!(u.drag, [30.0, 10.0, 20.0, 0.0]);
        i.release(t1);
        assert!(i.uniforms(t1).clicks.iter().all(|c| c[2] == 1e6));
        // The movement is reported once, on the frame it happened.
        let t2 = run(&mut i, t1, 1);
        assert_eq!(i.uniforms(t2).drag, [30.0, 10.0, 0.0, 0.0]);
    }

    #[test]
    fn press_eases_up_while_held_and_down_after() {
        let t0 = Instant::now();
        let mut i = Input::new(t0);
        i.press([0.0, 0.0], t0, false);
        let t1 = run(&mut i, t0, 60);
        assert!(i.uniforms(t1).press > 0.99);
        i.release(t1);
        let t2 = run(&mut i, t1, 60);
        assert!(i.uniforms(t2).press < 0.01);
    }

    #[test]
    fn a_second_finger_and_a_cancel_do_not_click() {
        let t0 = Instant::now();
        let mut i = Input::new(t0);
        i.press([5.0, 5.0], t0, false);
        i.press([500.0, 500.0], t0, false); // ignored
        i.cancel();
        i.release(t0);
        assert!(i.uniforms(t0).clicks.iter().all(|c| c[2] == 1e6));
    }

    #[test]
    fn pan_follows_the_drag_then_springs_back_with_inertia() {
        let t0 = Instant::now();
        let mut i = Input::new(t0);
        i.press([100.0, 100.0], t0, false);
        let mut now = t0;
        for _ in 0..30 {
            i.motion([i.last[0] + 4.0, 100.0]);
            now += Duration::from_millis(16);
            i.frame(now, [1e6; 2]);
        }
        let held = i.uniforms(now).pan;
        assert!((held[0] - 120.0).abs() < 1.0 && held[1] == 0.0, "{held:?}");
        i.release(now);
        // Still moving after the release, past rest, then back at rest.
        let mut peak: f32 = 0.0;
        let mut later = now;
        for _ in 0..30 {
            later += Duration::from_millis(16);
            i.frame(later, [1e6; 2]);
            peak = peak.max(i.uniforms(later).pan[0]);
        }
        assert!(peak > held[0], "{peak}");
        let settled = run(&mut i, later, 300);
        assert!(i.uniforms(settled).pan[0].abs() < 0.5);
    }

    #[test]
    fn swipe_settles_at_its_speed_and_decays() {
        let t0 = Instant::now();
        let mut i = Input::new(t0);
        let mut now = t0;
        // 600 px/s for two seconds, in 120 steps of 9.6 px.
        for _ in 0..120 {
            i.swipe([9.6, 0.0]);
            now += Duration::from_millis(16);
            i.frame(now, [1e6; 2]);
        }
        let speed = i.uniforms(now).gesture[0];
        assert!((speed - 600.0).abs() < 30.0, "speed {speed}");
        let later = run(&mut i, now, 300); // 5 s on
        assert!(i.uniforms(later).gesture[0] < 1.0);
    }

    #[test]
    fn pinch_accumulates_log_scale_and_decays() {
        let t0 = Instant::now();
        let mut i = Input::new(t0);
        i.pinch(2.0);
        i.pinch(0.5); // back where it started
        i.pinch(f32::NAN); // ignored
        assert!(i.uniforms(t0).gesture[2].abs() < 1e-6);
        i.pinch(2.0);
        assert!((i.uniforms(t0).gesture[2] - 2f32.ln()).abs() < 1e-6);
        let later = run(&mut i, t0, 300);
        assert!(i.uniforms(later).gesture[2].abs() < 0.01);
    }
}
