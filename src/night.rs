//! Warmer colors after dark, for the whole screen.
//!
//! The display's own gamma tables do it (wlr-gamma-control), not a tinted layer
//! drawn on top: that covers every program and the cursor, costs the GPU
//! nothing, keeps blacks black, and stays out of screenshots. The compositor
//! restores the tables when shades exits.
//!
//! A red screen, for eyes adapted to the dark, works the same way at any hour. It
//! shows each picture's red channel alone, so pure greens and blues go black.
//!
//! The change follows the sun (`sky.rs`): it begins shortly before sunset, is
//! complete at the end of civil twilight, and reverses around sunrise.

use std::fs::File;
use std::io::{Seek, Write};
use std::os::fd::{AsFd, FromRawFd};
use std::time::{Duration, Instant};

use nix::libc;
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_output::WlOutput;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols_wlr::gamma_control::v1::client::{
    zwlr_gamma_control_manager_v1::{self, ZwlrGammaControlManagerV1},
    zwlr_gamma_control_v1::{self, ZwlrGammaControlV1},
};

use crate::App;

/// The screen's own white, which leaves colors as they are.
const DAY: f64 = 6500.0;
/// Solar elevation, in degrees, where the change begins and is complete.
const BEGIN: f64 = 3.0;
const COMPLETE: f64 = -6.0;
/// Fastest change, in mireds a second, for a toggle or waking from sleep. The
/// sun itself takes most of an hour.
const RATE: f64 = 35.0;
/// Seconds to turn the screen red, or back.
const RED_FADE: f64 = 0.6;
const FRAME: Duration = Duration::from_millis(33);
const REST: Duration = Duration::from_secs(15);

struct Screen {
    name: u32,
    control: ZwlrGammaControlV1,
    /// Entries per channel, once the compositor has said.
    size: Option<usize>,
    /// The tint last set.
    set: Option<Tint>,
}

/// What the tables do to the screen's white.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tint {
    /// Equal steps in mireds look equal, unlike kelvin.
    mired: f64,
    /// 0 leaves green and blue, 1 takes them away.
    red: f64,
}

impl Tint {
    fn white(self) -> [f64; 3] {
        let [r, g, b] = whitepoint(1e6 / self.mired);
        [r, g * (1.0 - self.red), b * (1.0 - self.red)]
    }
}

pub struct Night {
    manager: Option<ZwlrGammaControlManagerV1>,
    /// Kelvin at night; 0 never changes anything.
    kelvin: f64,
    pub off: bool,
    pub red: bool,
    /// What is showing now.
    tint: Tint,
    stepped: Instant,
    due: Instant,
    screens: Vec<Screen>,
}

fn mired(kelvin: f64) -> f64 {
    1e6 / kelvin
}

impl Night {
    pub fn bind(globals: &GlobalList, qh: &QueueHandle<App>, kelvin: f64) -> Self {
        let manager = (kelvin > 0.0).then(|| globals.bind(qh, 1..=1, ()).ok()).flatten();
        if kelvin > 0.0 && manager.is_none() {
            eprintln!("shades: the compositor lacks wlr-gamma-control, so no night colors");
        }
        let now = Instant::now();
        Night { manager, kelvin, off: false, red: false, tint: Tint { mired: mired(DAY), red: 0.0 }, stepped: now, due: now, screens: Vec::new() }
    }

    pub fn add(&mut self, name: u32, output: &WlOutput, qh: &QueueHandle<App>) {
        if let Some(manager) = &self.manager {
            let control = manager.get_gamma_control(output, qh, name);
            self.screens.push(Screen { name, control, size: None, set: None });
        }
    }

    pub fn remove(&mut self, name: u32) {
        self.screens.retain(|s| {
            if s.name == name {
                s.control.destroy();
            }
            s.name != name
        });
    }

    /// When `step` next has something to do.
    pub fn due(&self) -> Option<Instant> {
        (!self.screens.is_empty()).then_some(self.due)
    }

    /// Whether there is a screen whose colors can be changed.
    pub fn available(&self) -> bool {
        !self.screens.is_empty()
    }

    /// Brings the next `step` forward, after a change to `off` or `red`.
    pub fn wake(&mut self) {
        self.stepped = Instant::now();
        self.due = self.stepped;
    }

    /// Moves toward the color for a sun at `sine` (of its elevation).
    pub fn step(&mut self, sine: f64, now: Instant) {
        if now < self.due || self.screens.is_empty() {
            return;
        }
        let goal = if self.off { mired(DAY) } else { target(sine, self.kelvin) };
        let dt = now.duration_since(self.stepped).min(FRAME * 2).as_secs_f64();
        self.stepped = now;
        let goal = Tint { mired: goal, red: f64::from(u8::from(self.red)) };
        self.tint.mired += (goal.mired - self.tint.mired).clamp(-RATE * dt, RATE * dt);
        self.tint.red += (goal.red - self.tint.red).clamp(-dt / RED_FADE, dt / RED_FADE);
        self.due = now + if self.tint == goal { REST } else { FRAME };
        let white = self.tint.white();
        for screen in &mut self.screens {
            let Some(size) = screen.size.filter(|_| screen.set != Some(self.tint)) else { continue };
            match table(size, white) {
                Ok(file) => {
                    screen.control.set_gamma(file.as_fd());
                    screen.set = Some(self.tint);
                }
                Err(e) => eprintln!("shades: cannot set night colors: {e}"),
            }
        }
    }
}

/// Mireds for a sun whose elevation has this sine.
fn target(sine: f64, night: f64) -> f64 {
    let elevation = sine.clamp(-1.0, 1.0).asin().to_degrees();
    let t = ((BEGIN - elevation) / (BEGIN - COMPLETE)).clamp(0.0, 1.0);
    let eased = t * t * (3.0 - 2.0 * t);
    mired(DAY) + (mired(night) - mired(DAY)) * eased
}

/// The gamma tables: red, green and blue ramps of 16-bit values.
fn table(size: usize, white: [f64; 3]) -> std::io::Result<File> {
    let last = size.saturating_sub(1).max(1) as f64;
    let bytes: Vec<u8> = white
        .iter()
        .flat_map(|w| (0..size).map(move |i| (65535.0 * w * i as f64 / last).round() as u16))
        .flat_map(u16::to_ne_bytes)
        .collect();
    // SAFETY: the name is a valid C string, and the new descriptor is ours alone.
    let mut file = unsafe {
        let fd = libc::memfd_create(c"shades-gamma".as_ptr(), libc::MFD_CLOEXEC);
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        File::from_raw_fd(fd)
    };
    file.write_all(&bytes)?;
    file.rewind()?;
    Ok(file)
}

/// How much of each sRGB channel makes this white: none lost at 6500 K, blue
/// and then green reduced below it.
fn whitepoint(kelvin: f64) -> [f64; 3] {
    let (white, day) = (linear_white(kelvin), linear_white(DAY));
    let relative: [f64; 3] = std::array::from_fn(|i| white[i] / day[i]);
    let top = relative.iter().fold(0.0, |a: f64, &b| a.max(b));
    relative.map(|v| (v / top).max(0.0).powf(1.0 / 2.2))
}

/// Linear sRGB of a black body (below 2500 K), of daylight (above 4000 K), and
/// of a blend in between.
fn linear_white(kelvin: f64) -> [f64; 3] {
    let t = kelvin.clamp(2000.0, 10000.0);
    let r = 1000.0 / t;
    // Black body: Kim et al.'s cubic fit to the Planckian locus.
    let px = |r: f64| -0.2661239 * r.powi(3) - 0.2343589 * r * r + 0.8776956 * r + 0.179910;
    let py = |x: f64| {
        if t < 2222.0 {
            -1.1063814 * x.powi(3) - 1.34811020 * x * x + 2.18555832 * x - 0.20219683
        } else {
            -0.9549476 * x.powi(3) - 1.37418593 * x * x + 2.09137015 * x - 0.16748867
        }
    };
    // Daylight: the CIE's D series.
    let dx = |r: f64| 0.244063 + 0.09911 * r + 2.9678 * r * r - 4.6070 * r.powi(3);
    let dy = |x: f64| -3.0 * x * x + 2.870 * x - 0.275;
    let blend = ((t - 2500.0) / 1500.0).clamp(0.0, 1.0);
    let blend = 0.5 - 0.5 * (std::f64::consts::PI * blend).cos();
    let mix = |a: f64, b: f64| if blend <= 0.0 { a } else if blend >= 1.0 { b } else { a + (b - a) * blend };
    let (x, y) = (mix(px(r), dx(r)), mix(py(px(r)), dy(dx(r))));
    let (big_x, big_z) = (x / y, (1.0 - x - y) / y);
    [
        3.2404542 * big_x - 1.5371385 - 0.4985314 * big_z,
        -0.9692660 * big_x + 1.8760108 + 0.0415560 * big_z,
        0.0556434 * big_x - 0.2040259 + 1.0572252 * big_z,
    ]
}

impl Dispatch<ZwlrGammaControlManagerV1, ()> for App {
    fn event(
        _: &mut Self,
        _: &ZwlrGammaControlManagerV1,
        _: zwlr_gamma_control_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrGammaControlV1, u32> for App {
    fn event(
        app: &mut Self,
        _: &ZwlrGammaControlV1,
        event: zwlr_gamma_control_v1::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_gamma_control_v1::Event::GammaSize { size } => {
                if let Some(screen) = app.night.screens.iter_mut().find(|s| s.name == *name) {
                    screen.size = Some(size as usize);
                    screen.set = None;
                }
                app.night.wake();
            }
            zwlr_gamma_control_v1::Event::Failed => {
                eprintln!("shades: no night colors on an output: another program or an ICC profile has its gamma");
                app.night.remove(*name);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(degrees: f64) -> f64 {
        degrees.to_radians().sin()
    }

    #[test]
    fn follows_the_sun() {
        let kelvin = |degrees| 1e6 / target(sine(degrees), 4000.0);
        assert!((kelvin(40.0) - 6500.0).abs() < 1e-6);
        assert!((kelvin(BEGIN) - 6500.0).abs() < 1e-6);
        assert!((kelvin(-30.0) - 4000.0).abs() < 1e-6);
        let falling: Vec<f64> = (-6..=3).rev().map(|d| kelvin(f64::from(d))).collect();
        assert!(falling.windows(2).all(|w| w[1] < w[0] + 1e-9), "{falling:?}");
    }

    #[test]
    fn white_warms_smoothly_from_neutral() {
        assert!(whitepoint(DAY).iter().all(|v| (v - 1.0).abs() < 1e-9));
        // 4000 K is #ffd1a3 in Mitchell Charity's blackbody table for sRGB.
        let [r, g, b] = whitepoint(4000.0);
        assert!(r == 1.0 && (g - 0.82).abs() < 0.03 && (b - 0.64).abs() < 0.03, "{r} {g} {b}");
        let mut last = whitepoint(DAY);
        for k in (2000..6500).rev().step_by(10) {
            let next = whitepoint(f64::from(k));
            for i in 0..3 {
                assert!(next[i] <= last[i] + 1e-3 && last[i] - next[i] < 0.01, "{k} K: {last:?} {next:?}");
            }
            last = next;
        }
    }

    #[test]
    fn red_takes_away_the_other_channels() {
        let day = mired(DAY);
        assert_eq!(Tint { mired: day, red: 1.0 }.white(), [1.0, 0.0, 0.0]);
        assert_eq!(Tint { mired: day, red: 0.0 }.white(), whitepoint(1e6 / day));
    }

    #[test]
    fn table_holds_three_ramps() {
        use std::io::Read;
        let mut bytes = Vec::new();
        table(256, [1.0, 0.5, 0.0]).unwrap().read_to_end(&mut bytes).unwrap();
        let at = |i: usize| u16::from_ne_bytes([bytes[2 * i], bytes[2 * i + 1]]);
        assert_eq!(bytes.len(), 256 * 3 * 2);
        assert_eq!((at(0), at(255), at(511), at(767)), (0, 65535, 32768, 0));
    }
}
