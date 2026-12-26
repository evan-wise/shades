//! Yielding the GPU: whether something else needs it more than a wallpaper.
//!
//! On an integrated GPU the wallpaper competes with everything, above all with
//! local models. amdgpu reports how busy the whole GPU is, and separately its
//! video decoder. Our own share comes from this process's fdinfo and is taken
//! off, or the wallpaper would pause itself, recover, and pause again. Where
//! the driver has no such files (other GPUs) nothing ever yields.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How often the load is read while the wallpaper could be running.
pub const EVERY: Duration = Duration::from_secs(1);
/// Readings in a row above the limit before yielding. One alone may be a
/// window opening.
const PATIENCE: u32 = 2;
/// Readings in a row that must be calm before resuming, so that the pauses
/// between a model's answers don't start and stop the wallpaper.
const CALM: u32 = 6;
/// Calm means below this share of the limit.
const RELEASE: f64 = 0.6;

/// Percentages of the time that others keep the GPU and the decoder busy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Load {
    pub others: f64,
    pub video: f64,
}

pub struct Meter {
    device: Option<PathBuf>,
    /// When our own use was last read, and its total in nanoseconds.
    own: Option<(Instant, u64)>,
}

impl Meter {
    pub fn open() -> Self {
        let mut cards: Vec<PathBuf> = fs::read_dir("/sys/class/drm")
            .into_iter()
            .flatten()
            .filter_map(|e| Some(e.ok()?.path().join("device")))
            .filter(|d| d.join("gpu_busy_percent").exists())
            .collect();
        cards.sort();
        Meter { device: cards.into_iter().next(), own: None }
    }

    pub fn read(&mut self, now: Instant) -> Option<Load> {
        let device = self.device.as_ref()?;
        let busy = percent(&device.join("gpu_busy_percent"))?;
        let total = own_nanoseconds(Path::new("/proc/self/fdinfo"));
        let ours = self.own.replace((now, total)).map_or(0.0, |(then, before)| {
            let elapsed = now.duration_since(then).as_nanos().max(1) as f64;
            100.0 * total.saturating_sub(before) as f64 / elapsed
        });
        Some(Load {
            others: (busy - ours).max(0.0),
            video: percent(&device.join("vcn_busy_percent")).unwrap_or(0.0),
        })
    }
}

fn percent(path: &Path) -> Option<f64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Graphics engine time used through this process's file descriptors. Several
/// can share one client, which must count once.
fn own_nanoseconds(dir: &Path) -> u64 {
    let mut clients = HashMap::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(text) = fs::read_to_string(entry.path()) else { continue };
        let field = |key: &str| {
            text.lines().find_map(|l| l.strip_prefix(key)?.split_whitespace().next()?.parse::<u64>().ok())
        };
        if let (Some(client), Some(ns)) = (field("drm-client-id:"), field("drm-engine-gfx:")) {
            clients.insert(client, ns);
        }
    }
    clients.values().sum()
}

/// Turns readings into a steady decision.
pub struct Yield {
    /// Limits in percent; 0 switches that one off.
    gpu: f64,
    video: f64,
    streak: u32,
    yielding: bool,
}

impl Yield {
    pub fn new(gpu: f64, video: f64) -> Self {
        Yield { gpu, video, streak: 0, yielding: false }
    }

    pub fn enabled(&self) -> bool {
        self.gpu > 0.0 || self.video > 0.0
    }

    pub fn update(&mut self, load: Load) -> bool {
        let over = |scale: f64| {
            (self.gpu > 0.0 && load.others >= self.gpu * scale)
                || (self.video > 0.0 && load.video >= self.video * scale)
        };
        // Counts readings that speak against the present state.
        let (against, needed) = if self.yielding { (!over(RELEASE), CALM) } else { (over(1.0), PATIENCE) };
        self.streak = if against { self.streak + 1 } else { 0 };
        if self.streak >= needed {
            self.yielding = !self.yielding;
            self.streak = 0;
        }
        self.yielding
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(y: &mut Yield, others: f64, video: f64, times: usize) -> Vec<bool> {
        (0..times).map(|_| y.update(Load { others, video })).collect()
    }

    #[test]
    fn yields_to_sustained_load_and_comes_back() {
        let mut y = Yield::new(60.0, 0.0);
        assert_eq!(run(&mut y, 95.0, 0.0, 1), [false]); // a blip
        assert_eq!(run(&mut y, 15.0, 0.0, 1), [false]);
        assert_eq!(run(&mut y, 95.0, 0.0, 2), [false, true]);
        assert_eq!(run(&mut y, 50.0, 0.0, 20), [true; 20]); // neither high nor calm
        assert_eq!(run(&mut y, 15.0, 0.0, 5), [true; 5]);
        assert_eq!(run(&mut y, 95.0, 0.0, 1), [true]); // the next answer starts
        assert_eq!(run(&mut y, 15.0, 0.0, 6), [true, true, true, true, true, false]);
    }

    #[test]
    fn video_counts_separately_and_zero_disables() {
        let mut y = Yield::new(60.0, 12.0);
        assert_eq!(run(&mut y, 10.0, 30.0, 2), [false, true]);
        let mut off = Yield::new(0.0, 0.0);
        assert!(!off.enabled());
        assert_eq!(run(&mut off, 100.0, 100.0, 5), [false; 5]);
    }

    #[test]
    fn shared_clients_count_once() {
        let dir = std::env::temp_dir().join(format!("shades-fdinfo-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let info = |id: u32, ns: u32| format!("pos:\t0\ndrm-driver:\tamdgpu\ndrm-client-id:\t{id}\ndrm-engine-gfx:\t{ns} ns\n");
        for (fd, text) in [("3", info(7, 100)), ("4", info(7, 100)), ("5", info(8, 20)), ("6", "pos:\t0\n".into())] {
            fs::write(dir.join(fd), text).unwrap();
        }
        assert_eq!(own_nanoseconds(&dir), 120);
        fs::remove_dir_all(&dir).unwrap();
    }
}
