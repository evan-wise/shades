//! When to draw, and how fast shader time runs.
//!
//! The compositor asks for each frame (a `wl_surface.frame` callback) at its
//! vertical blank, so the callback is the clock: a frame is drawn a whole number
//! of blanks after the last one, counted from the callback. A free-running timer
//! would beat against the display and now and then drop or double a frame.

use std::time::Duration;

/// Seconds to come to speed or to rest when resumed or paused.
const RAMP: f64 = 0.7;
/// Added to a wait, so that the frame is drawn just past the blank before the
/// one aimed for, never just ahead of it.
const MARGIN: Duration = Duration::from_millis(1);

/// How long after a frame callback to draw the next frame, at `fps` at most on
/// a display of `refresh` Hz.
pub fn wait_after_callback(fps: f64, refresh: f64) -> Duration {
    // Whole blanks per frame. A little slack, so that 60 fps on a 59.95 Hz
    // display, or 30 on 60.05, means what it says.
    let blanks = (refresh / fps - 0.1).ceil().max(1.0);
    if blanks <= 1.0 {
        Duration::ZERO
    } else {
        Duration::from_secs_f64((blanks - 1.0) / refresh) + MARGIN
    }
}

/// Rounds a frame's time step to a whole number of blanks when it is near one,
/// so that the jitter of when we are woken does not show as uneven motion.
pub fn snap_step(dt: f64, refresh: f64) -> f64 {
    let blanks = (dt * refresh).round();
    if blanks >= 1.0 && (dt * refresh - blanks).abs() < 0.25 {
        blanks / refresh
    } else {
        dt
    }
}

/// How fast shader time runs: 0 paused to 1 running, easing between the two so
/// that pausing and resuming are a slowing down and a setting off.
#[derive(Default)]
pub struct Tempo {
    ramp: f64,
}

impl Tempo {
    /// Advances `dt` seconds and returns the current speed.
    pub fn advance(&mut self, running: bool, dt: f64) -> f64 {
        let way = if running { 1.0 } else { -1.0 };
        self.ramp = (self.ramp + way * dt / RAMP).clamp(0.0, 1.0);
        self.ramp * self.ramp * (3.0 - 2.0 * self.ramp)
    }

    pub fn stopped(&self) -> bool {
        self.ramp == 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The blanks on which frames appear, with callbacks and wakes up to a few
    /// milliseconds late, as they are.
    fn frames(fps: f64, refresh: f64) -> Vec<u32> {
        let blank = 1.0 / refresh;
        let wait = wait_after_callback(fps, refresh).as_secs_f64();
        let mut seed = 7u32;
        let mut late = move || {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            f64::from(seed >> 16) / 65536.0 * 0.0025
        };
        let mut now: f64 = 0.0005;
        (0..300)
            .map(|_| {
                let shown = (now / blank).floor() as u32 + 1;
                now = f64::from(shown) * blank + late() + wait + late() * 0.5;
                shown
            })
            .collect()
    }

    #[test]
    fn frames_appear_a_whole_number_of_blanks_apart() {
        for (fps, refresh, blanks) in [
            (60.0, 59.95, 1),
            (60.0, 60.0, 1),
            (30.0, 59.95, 2),
            (30.0, 60.05, 2),
            (20.0, 60.0, 3),
            (60.0, 120.0, 2),
            (60.0, 144.0, 3),
        ] {
            let shown = frames(fps, refresh);
            assert!(shown.windows(2).all(|w| w[1] - w[0] == blanks), "{fps} on {refresh}: {shown:?}");
        }
    }

    #[test]
    fn steps_snap_to_blanks_only_when_near() {
        assert_eq!(snap_step(0.0171, 60.0), 1.0 / 60.0);
        assert_eq!(snap_step(0.0329, 60.0), 2.0 / 60.0);
        assert_eq!(snap_step(0.008, 60.0), 0.008);
    }

    #[test]
    fn tempo_eases_in_and_out() {
        let mut t = Tempo::default();
        assert!(t.stopped());
        let first = t.advance(true, 1.0 / 60.0);
        assert!(first > 0.0 && first < 0.01);
        assert_eq!(t.advance(true, 1.0), 1.0);
        let slowing = t.advance(false, RAMP / 2.0);
        assert!((slowing - 0.5).abs() < 1e-9);
        t.advance(false, 1.0);
        assert!(t.stopped());
    }
}
