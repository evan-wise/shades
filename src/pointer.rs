//! The cursor, as the shaders see it: eased, and per output.
//!
//! The wallpaper is click-through and mostly covered by (translucent) windows,
//! so Wayland pointer events would rarely reach it. The position is instead
//! asked of Hyprland over its IPC socket, once per frame. Under other
//! compositors the wallpapers simply don't react.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Length of the trail of recent positions; also the size of `iWake`.
pub const WAKE: usize = 24;
/// Seconds after which a point of the trail is forgotten (`ripples.frag`
/// fades its rings out within this).
const WAKE_LIFE: f32 = 2.8;
/// Least time between trail points, so that the trail outlasts WAKE_LIFE.
const WAKE_EVERY: f32 = 0.12;
/// Least distance between trail points, in screen heights.
const WAKE_SPACING: f32 = 0.045;
/// Seconds without movement before the cursor stops counting as present.
const IDLE: f32 = 3.0;

pub struct Cursor {
    socket: Option<PathBuf>,
}

impl Cursor {
    pub fn open() -> Self {
        let socket = std::env::var_os("XDG_RUNTIME_DIR")
            .zip(std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE"))
            .map(|(dir, sig)| PathBuf::from(dir).join("hypr").join(sig).join(".socket.sock"));
        Cursor { socket }
    }

    /// Position in the compositor's global logical coordinates.
    pub fn position(&self) -> Option<(f32, f32)> {
        let mut stream = UnixStream::connect(self.socket.as_ref()?).ok()?;
        // A busy compositor must not stall the animation.
        stream.set_read_timeout(Some(Duration::from_millis(10))).ok()?;
        stream.write_all(b"cursorpos").ok()?;
        let mut reply = String::new();
        stream.read_to_string(&mut reply).ok()?;
        parse(&reply)
    }
}

fn parse(reply: &str) -> Option<(f32, f32)> {
    let (x, y) = reply.trim().split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

/// Values of the pointer uniforms for one frame. Positions are in pixels with
/// y up, like `fragCoord`.
pub struct Uniforms {
    /// Follows the cursor closely, for effects under it.
    pub mouse: [f32; 2],
    /// Drifts after it, for parallax; never jumps.
    pub look: [f32; 2],
    pub hover: f32,
    /// (x, y, age in seconds) triples; unused ones have a very large age.
    pub wake: [f32; WAKE * 3],
}

/// One output's view of the cursor.
pub struct Pointer {
    updated: Instant,
    /// Eased positions (mouse, look); None (the center) until the cursor has
    /// been here.
    eased: Option<[[f32; 2]; 2]>,
    target: [f32; 2],
    /// Last position seen on this output, to detect movement.
    seen: Option<[f32; 2]>,
    idle: f32,
    hover: f32,
    wake: [Option<([f32; 2], Instant)>; WAKE],
    newest: usize,
}

impl Pointer {
    pub fn new(now: Instant) -> Self {
        Pointer {
            updated: now,
            eased: None,
            target: [0.0; 2],
            seen: None,
            idle: IDLE,
            hover: 0.0,
            wake: [None; WAKE],
            newest: 0,
        }
    }

    /// `cursor` is relative to the output's top left corner.
    pub fn update(&mut self, cursor: Option<(f32, f32)>, size: (i32, i32), now: Instant) {
        // Capped like shader time: nothing should jump after a pause.
        let dt = now.duration_since(self.updated).as_secs_f32().min(0.1);
        self.updated = now;
        let (w, h) = (size.0 as f32, size.1 as f32);
        let here = cursor
            .filter(|&(x, y)| (0.0..w).contains(&x) && (0.0..h).contains(&y))
            .map(|(x, y)| [x, h - y]);

        self.idle += dt;
        if let Some(pos) = here {
            // Merely finding the cursor somewhere is not movement.
            if self.seen.is_some_and(|last| distance(last, pos) > 0.5) {
                self.idle = 0.0;
                self.drop_wake(pos, h, now);
            }
            self.target = pos;
            let [mouse, _] = self.eased.get_or_insert([[w / 2.0, h / 2.0]; 2]);
            // A hover effect that is invisible can start where the cursor is.
            if self.hover < 0.01 {
                *mouse = pos;
            }
        }
        // Off this output, the position stays where the cursor left.
        self.seen = here;

        if let Some(eased) = &mut self.eased {
            for (point, tau) in eased.iter_mut().zip([0.12, 0.6]) {
                let k = 1.0 - (-dt / tau).exp();
                for (v, goal) in point.iter_mut().zip(self.target) {
                    *v += (goal - *v) * k;
                }
            }
        }
        let present = here.is_some() && self.idle < IDLE;
        let (goal, tau) = if present { (1.0, 0.4) } else { (0.0, 1.2) };
        self.hover += (goal - self.hover) * (1.0 - (-dt / tau).exp());
    }

    fn drop_wake(&mut self, pos: [f32; 2], height: f32, now: Instant) {
        if let Some((last, born)) = self.wake[self.newest] {
            if now.duration_since(born).as_secs_f32() < WAKE_EVERY
                || distance(last, pos) < WAKE_SPACING * height
            {
                return;
            }
        }
        self.newest = (self.newest + 1) % WAKE;
        self.wake[self.newest] = Some((pos, now));
    }

    pub fn uniforms(&self, size: (i32, i32), now: Instant) -> Uniforms {
        let mut wake = [1e6; WAKE * 3];
        for (out, point) in wake.as_chunks_mut::<3>().0.iter_mut().zip(&self.wake) {
            if let Some((pos, born)) = point {
                let age = now.duration_since(*born).as_secs_f32();
                if age < WAKE_LIFE {
                    out.copy_from_slice(&[pos[0], pos[1], age]);
                }
            }
        }
        let center = [size.0 as f32 / 2.0, size.1 as f32 / 2.0];
        let [mouse, look] = self.eased.unwrap_or([center; 2]);
        Uniforms {
            mouse,
            look,
            hover: self.hover,
            wake,
        }
    }
}

fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (i32, i32) = (1000, 500);

    /// Feeds one position per 1/60 s, returning the time after the last.
    fn feed(
        p: &mut Pointer,
        mut now: Instant,
        frames: u32,
        at: impl Fn(u32) -> (f32, f32),
    ) -> Instant {
        for i in 0..frames {
            now += Duration::from_millis(16);
            p.update(Some(at(i)), SIZE, now);
        }
        now
    }

    #[test]
    fn parses_hyprland_reply() {
        assert_eq!(parse("1203, 455\n"), Some((1203.0, 455.0)));
        assert_eq!(parse("-12, 0"), Some((-12.0, 0.0)));
        assert_eq!(parse("unknown request"), None);
    }

    #[test]
    fn rests_at_the_center_without_a_cursor() {
        let now = Instant::now();
        let mut p = Pointer::new(now);
        p.update(None, SIZE, now);
        p.update(Some((2000.0, 10.0)), SIZE, now); // on another output
        let u = p.uniforms(SIZE, now);
        assert_eq!((u.look, u.hover), ([500.0, 250.0], 0.0));
    }

    #[test]
    fn a_still_cursor_leans_but_does_not_hover() {
        let now = Instant::now();
        let mut p = Pointer::new(now);
        let now = feed(&mut p, now, 600, |_| (900.0, 100.0));
        let u = p.uniforms(SIZE, now);
        assert!(distance(u.look, [900.0, 400.0]) < 1.0);
        assert_eq!(u.hover, 0.0);
        assert!(u.wake.iter().all(|&v| v == 1e6));
    }

    #[test]
    fn coming_back_elsewhere_does_not_jerk_the_view() {
        let now = Instant::now();
        let mut p = Pointer::new(now);
        let now = feed(&mut p, now, 600, |_| (900.0, 100.0));
        let now = feed(&mut p, now, 1, |_| (2000.0, 100.0));
        let now = feed(&mut p, now, 1, |_| (100.0, 100.0));
        let u = p.uniforms(SIZE, now);
        assert_eq!(u.mouse, [100.0, 400.0]);
        assert!(u.look[0] > 850.0);
    }

    #[test]
    fn movement_hovers_and_leaves_a_wake_that_both_fade() {
        let now = Instant::now();
        let mut p = Pointer::new(now);
        let now = feed(&mut p, now, 120, |i| (100.0 + 5.0 * i as f32, 100.0));
        let u = p.uniforms(SIZE, now);
        assert!(u.hover > 0.9);
        assert!(u.wake.chunks(3).filter(|w| w[2] < WAKE_LIFE).count() > 5);

        let now = feed(&mut p, now, 600, |_| (695.0, 100.0));
        let u = p.uniforms(SIZE, now);
        assert!(u.hover < 0.01);
        assert!(u.wake.iter().all(|&v| v == 1e6));
    }
}
