//! `shades --bench`: renders every shader offscreen at a fixed size and reports
//! the GPU time per frame of each part (image, simulation state, points), as a
//! share of the frame budget (1000 / --fps ms), plus GPU power and busy figures
//! where the kernel exposes them. Each shader renders at its own `@scale`.
//!
//! Timing uses EXT_disjoint_timer_query (one GL_TIME_ELAPSED query per frame,
//! read back after the batch). Without it, the batch is wall-clock time between
//! two glFinish calls, which includes driver submission overhead.
//!
//! Power comes from hwmon `power1_average` (or `power1_input`), in microwatts,
//! and amdgpu's `gpu_busy_percent`, both read by a background thread about
//! five times a second. The figures are for the whole GPU, not just shades, so
//! the idle reading taken before the first shader is the baseline to compare
//! against. Other drivers show "n/a" unless they expose the same files.
//! The driver smooths power1_average over about a second, so per-shader power
//! is only meaningful for runs of a few seconds (--bench-frames at 60 fps).
//!
//! Headless use needs EGL with EGL_KHR_surfaceless_context. On Mesa, set
//! `EGL_PLATFORM=surfaceless` if no display server is running.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use glow::HasContext;
use khronos_egl as egl;

use crate::gfx::{Gfx, Inputs, Part, View, DEFAULT_PALETTE, MAX_TICKS};
use crate::{Args, Result};

const TIME_ELAPSED_EXT: u32 = 0x88BF;
const QUERY_RESULT: u32 = 0x8866;
const GPU_DISJOINT_EXT: u32 = 0x8FBB;
const SAMPLE_EVERY: Duration = Duration::from_millis(200);
const IDLE_FOR: Duration = Duration::from_secs(2);
/// Ticks a simulation is run for before anything is timed, so that what is
/// drawn and stepped is a grown state and not the seeds.
const SETTLE_TICKS: u32 = 600;
/// The output key the bench's simulations are kept under.
const BENCH_KEY: u32 = u32::MAX;

/// Parses "WIDTHxHEIGHT", both positive.
pub fn parse_size(text: &str) -> Option<(i32, i32)> {
    let (w, h) = text.split_once('x')?;
    let (w, h): (i32, i32) = (w.parse().ok()?, h.parse().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

/// Percent of the frame budget used by `ms` of work at `fps` frames a second.
pub fn budget_percent(ms: f64, fps: f64) -> f64 {
    ms * fps / 10.0
}

#[derive(Debug, PartialEq)]
pub struct Stats {
    pub median: f64,
    pub p95: f64,
    pub mean: f64,
}

/// Median, 95th percentile and mean of `samples`; None if there are none.
pub fn stats(mut samples: Vec<f64>) -> Option<Stats> {
    if samples.is_empty() {
        return None;
    }
    samples.sort_by(|a, b| a.total_cmp(b));
    let n = samples.len();
    let at = |p: f64| samples[((p * (n - 1) as f64).round() as usize).min(n - 1)];
    Some(Stats {
        median: at(0.5),
        p95: at(0.95),
        mean: samples.iter().sum::<f64>() / n as f64,
    })
}

/// What the kernel exposes for one GPU. Each file is optional.
#[derive(Clone, Debug)]
pub struct GpuSensors {
    /// Card and driver, e.g. "card1 (amdgpu)".
    pub name: String,
    /// Power in microwatts.
    power: Option<PathBuf>,
    /// Percent busy.
    busy: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    pub watts: Option<f64>,
    pub busy: Option<f64>,
}

impl GpuSensors {
    /// The first card under `drm` (normally /sys/class/drm) with a power or
    /// busy file. Connector entries such as card1-DP-1 are skipped.
    pub fn find(drm: &Path) -> Option<Self> {
        find_in(drm)
    }

    pub fn read(&self) -> Reading {
        Reading {
            watts: self.power.as_deref().and_then(read_u64).map(|uw| uw as f64 / 1e6),
            busy: self.busy.as_deref().and_then(read_u64).map(|p| p as f64),
        }
    }

    pub fn describe(&self) -> String {
        let mut files = Vec::new();
        if self.power.is_some() {
            files.push("power");
        }
        if self.busy.is_some() {
            files.push("busy%");
        }
        format!("{} ({})", self.name, files.join(", "))
    }
}

fn read_u64(path: &Path) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn find_in(drm: &Path) -> Option<GpuSensors> {
    let mut cards: Vec<PathBuf> = std::fs::read_dir(drm)
        .ok()?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                n.strip_prefix("card").is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
            })
        })
        .collect();
    cards.sort();
    for card in cards {
        let device = card.join("device");
        let power = std::fs::read_dir(device.join("hwmon"))
            .ok()
            .into_iter()
            .flatten()
            .filter_map(|e| Some(e.ok()?.path()))
            .find_map(|hwmon| {
                ["power1_average", "power1_input"]
                    .iter()
                    .map(|f| hwmon.join(f))
                    .find(|p| read_u64(p).is_some())
            });
        let busy = Some(device.join("gpu_busy_percent")).filter(|p| read_u64(p).is_some());
        if power.is_none() && busy.is_none() {
            continue;
        }
        let driver = std::fs::read_link(device.join("driver"))
            .ok()
            .and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "unknown driver".into());
        let name = format!("{} [{driver}]", card.file_name()?.to_string_lossy());
        return Some(GpuSensors { name, power, busy });
    }
    None
}

fn mean(values: &[f64]) -> Option<f64> {
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

/// Samples the sensors in a background thread until dropped.
struct Sampler {
    log: Arc<Mutex<Vec<(Instant, Reading)>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Sampler {
    fn start(sensors: Option<GpuSensors>) -> Self {
        let log = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = sensors.map(|s| {
            let (log, stop) = (log.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let reading = s.read();
                    if let Ok(mut log) = log.lock() {
                        log.push((Instant::now(), reading));
                    }
                    std::thread::sleep(SAMPLE_EVERY);
                }
            })
        });
        Sampler { log, stop, thread }
    }

    /// Mean of the readings taken between `from` and `to`.
    fn window(&self, from: Instant, to: Instant) -> Reading {
        let Ok(log) = self.log.lock() else { return Reading::default() };
        let inside = log.iter().filter(|(t, _)| *t >= from && *t <= to).map(|(_, r)| *r);
        let (mut watts, mut busy) = (Vec::new(), Vec::new());
        for r in inside {
            watts.extend(r.watts);
            busy.extend(r.busy);
        }
        Reading { watts: mean(&watts), busy: mean(&busy) }
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Times `n` calls of `draw` (given the frame index). Returns per-frame
/// milliseconds (one entry when only wall-clock time is available) and whether
/// the GPU clock changed during the batch, which makes the numbers suspect.
fn time_frames(
    gfx: &mut Gfx,
    timer: bool,
    n: usize,
    mut draw: impl FnMut(&mut Gfx, usize) -> Result<()>,
) -> Result<(Vec<f64>, bool)> {
    if !timer {
        unsafe { gfx.gl.finish() };
        let start = Instant::now();
        for f in 0..n {
            draw(gfx, f)?;
        }
        unsafe { gfx.gl.finish() };
        return Ok((vec![start.elapsed().as_secs_f64() * 1e3 / n as f64], false));
    }
    unsafe {
        let queries = (0..n).map(|_| gfx.gl.create_query()).collect::<std::result::Result<Vec<_>, _>>()?;
        gfx.gl.finish();
        let before = gfx.gl.get_parameter_i32(GPU_DISJOINT_EXT);
        for (f, query) in queries.iter().enumerate() {
            gfx.gl.begin_query(TIME_ELAPSED_EXT, *query);
            draw(gfx, f)?;
            gfx.gl.end_query(TIME_ELAPSED_EXT);
        }
        gfx.gl.finish();
        let gl = &gfx.gl;
        let disjoint = before != 0 || gl.get_parameter_i32(GPU_DISJOINT_EXT) != 0;
        // Result reads block until each query is ready; ns to ms.
        let samples = queries
            .iter()
            .map(|q| gl.get_query_parameter_u32(*q, QUERY_RESULT) as f64 * 1e-6)
            .collect();
        for query in queries {
            gl.delete_query(query);
        }
        Ok((samples, disjoint))
    }
}

/// Median, p95 and mean of one part, measured after a warmup. The run is
/// repeated once if the GPU clock changed during it.
fn measure(
    gfx: &mut Gfx,
    timer: bool,
    args: &Args,
    mut draw: impl FnMut(&mut Gfx, usize) -> Result<()>,
) -> Result<(Option<Stats>, bool)> {
    for f in 0..args.bench_warmup {
        draw(gfx, f)?;
    }
    unsafe { gfx.gl.finish() };
    let mut attempt = 0;
    loop {
        let (samples, disjoint) = time_frames(gfx, timer, args.bench_frames, &mut draw)?;
        attempt += 1;
        if !disjoint || attempt == 2 {
            return Ok((stats(samples), disjoint));
        }
    }
}

fn fmt_opt(value: Option<f64>, width: usize, precision: usize) -> String {
    match value {
        Some(v) => format!("{v:>width$.precision$}"),
        None => format!("{:>width$}", "n/a"),
    }
}

pub fn run(args: &Args) -> Result<()> {
    let palette = args.palette.as_ref().and_then(|path| std::fs::read_to_string(path).ok());
    let palette = palette.as_deref().unwrap_or(DEFAULT_PALETTE);
    let egl = unsafe { egl::DynamicInstance::<egl::EGL1_4>::load_required() }
        .map_err(|e| format!("cannot load libEGL: {e}"))?;
    let display = unsafe { egl.get_display(egl::DEFAULT_DISPLAY) }
        .ok_or("no EGL display (headless Mesa: set EGL_PLATFORM=surfaceless)")?;
    let mut gfx = Gfx::setup(egl, display, egl::PBUFFER_BIT, &args.shaders, palette)?;
    let names: Vec<String> = gfx.names().to_vec();
    for idx in 0..names.len() {
        gfx.ensure(idx);
    }

    let logical = args.bench_size;
    let (w, h) = logical;
    let budget_ms = 1000.0 / args.fps;
    let timer = gfx.gl.supported_extensions().contains("GL_EXT_disjoint_timer_query");
    let renderer = unsafe {
        format!("{} / {}", gfx.gl.get_parameter_string(glow::RENDERER), gfx.gl.get_parameter_string(glow::VERSION))
    };

    let sensors = GpuSensors::find(Path::new("/sys/class/drm"));
    let sampler = Sampler::start(sensors.clone());
    let idle_from = Instant::now();
    std::thread::sleep(IDLE_FOR);
    let idle = sampler.window(idle_from, Instant::now());

    println!("shades bench: {}x{} output, {} measured frames after {} warmup, budget {:.2} ms at {} fps", w, h, args.bench_frames, args.bench_warmup, budget_ms, args.fps);
    println!("renderer: {renderer}");
    println!(
        "timing: {}",
        if timer { "GL_EXT_disjoint_timer_query, per frame" } else { "wall clock over the batch (no timer queries)" }
    );
    println!(
        "sensors: {}",
        sensors.as_ref().map_or("none found (no hwmon power under /sys/class/drm)".into(), GpuSensors::describe)
    );
    println!("on AC: {}", if crate::power::on_ac() { "yes" } else { "no (battery throttling may apply)" });
    println!("idle GPU: power {} W, busy {}%", fmt_opt(idle.watts, 0, 1).trim(), fmt_opt(idle.busy, 0, 0).trim());
    println!();
    println!(
        "{:<14}{:>11}{:>9}{:>9}{:>9}{:>10}{:>9}{:>8}  note",
        "shader", "render", "image", "state", "points", "% budget", "GPU W", "busy%"
    );

    let view = View { key: BENCH_KEY, logical, scaling: true };
    for (i, name) in names.iter().enumerate() {
        let Some(p) = gfx.program(i) else {
            println!("{name:<14}{:>9}  did not compile", "-");
            continue;
        };
        let res = gfx.render_size(i, view);
        let target = gfx.scratch(res)?;
        let time = |f: usize| f as f32 / args.fps as f32;
        let mut parts: Vec<(Option<Stats>, bool)> = Vec::new();
        let from = Instant::now();

        if p.dir.state.is_some() {
            let inputs = Inputs::rest(logical);
            let spec = p.dir.state.expect("checked");
            for tick in 0..SETTLE_TICKS {
                gfx.step_sim((BENCH_KEY, i), logical, tick as f32 / spec.rate as f32, &inputs, spec.steps)?;
            }
        }

        // The image, at its render size.
        let inputs = Inputs::rest(logical);
        let image = measure(&mut gfx, timer, args, |gfx, f| unsafe {
            gfx.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.fbo));
            gfx.gl.viewport(0, 0, res.0, res.1);
            gfx.draw_part(i, Part::Image, view, time(f), &inputs);
            Ok(())
        })?;
        parts.push(image);

        // One pass of the simulation for each of its steps, per frame.
        let mut state = (None, false);
        if let Some(spec) = p.dir.state {
            state = measure(&mut gfx, timer, args, |gfx, f| {
                gfx.step_sim((BENCH_KEY, i), logical, time(f), &inputs, spec.steps)
            })?;
        }
        let points = if p.dir.points.is_some() {
            measure(&mut gfx, timer, args, |gfx, f| unsafe {
                gfx.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.fbo));
                gfx.gl.viewport(0, 0, res.0, res.1);
                gfx.draw_part(i, Part::Points, view, time(f), &inputs);
                Ok(())
            })?
        } else {
            (None, false)
        };
        let to = Instant::now();
        let note = if parts.iter().chain([&state, &points]).any(|(_, disjoint)| *disjoint) {
            "GPU clock changed during run"
        } else {
            ""
        };
        let Some(image_stats) = &parts[0].0 else { continue };
        // A simulation ticks at its own rate, not on every frame.
        let ticks = p.dir.state.map_or(0.0, |s| (f64::from(s.rate) / args.fps).min(f64::from(MAX_TICKS)));
        let total = image_stats.median
            + state.0.as_ref().map_or(0.0, |s| s.median * ticks)
            + points.0.as_ref().map_or(0.0, |s| s.median);
        // A run shorter than the sample interval gets one direct reading.
        let mut window = sampler.window(from, to);
        if let (Some(s), None, None) = (&sensors, window.watts, window.busy) {
            window = s.read();
        }
        let column = |s: &Option<Stats>| match s {
            Some(s) => fmt_opt(Some(s.median), 9, 3),
            None => format!("{:>9}", "-"),
        };
        println!(
            "{name:<14}{:>11}{}{}{}{:>10.1}{}{}  {note}",
            format!("{}x{}", res.0, res.1),
            column(&parts[0].0),
            column(&state.0),
            column(&points.0),
            budget_percent(total, args.fps),
            fmt_opt(window.watts, 9, 1),
            fmt_opt(window.busy, 8, 0),
        );
    }
    println!();
    println!("GPU W and busy% are whole-GPU figures (compositor and other apps included); compare with the idle line.");
    drop(sampler);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sizes() {
        assert_eq!(parse_size("1920x1080"), Some((1920, 1080)));
        assert_eq!(parse_size("0x1080"), None);
        assert_eq!(parse_size("1920"), None);
        assert_eq!(parse_size("wide x tall"), None);
    }

    #[test]
    fn budget_is_frame_time_share() {
        assert!((budget_percent(1000.0 / 60.0, 60.0) - 100.0).abs() < 1e-9);
        assert!((budget_percent(4.0, 60.0) - 24.0).abs() < 1e-9);
    }

    #[test]
    fn stats_give_median_p95_and_mean() {
        let s = stats(vec![5.0, 1.0, 3.0, 2.0, 4.0]).unwrap();
        assert_eq!(s, Stats { median: 3.0, p95: 5.0, mean: 3.0 });
        assert_eq!(stats(Vec::new()), None);
        assert_eq!(stats(vec![2.5]).unwrap().p95, 2.5);
    }

    /// A unique scratch directory for one test, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("shades-bench-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }

        fn write(&self, rel: &str, text: &str) {
            let path = self.0.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn finds_amdgpu_power_and_busy_and_skips_connectors() {
        let root = Scratch::new("amdgpu");
        root.write("card1-DP-1/status", "connected\n");
        root.write("card1/device/hwmon/hwmon6/power1_average", "38089000\n");
        root.write("card1/device/hwmon/hwmon6/power1_input", "1000000\n");
        root.write("card1/device/gpu_busy_percent", "21\n");
        let sensors = GpuSensors::find(&root.0).expect("card1 has sensors");
        assert_eq!(sensors.read(), Reading { watts: Some(38.089), busy: Some(21.0) });
        assert!(sensors.describe().contains("power"));
    }

    #[test]
    fn falls_back_to_power1_input_and_tolerates_missing_files() {
        let root = Scratch::new("fallback");
        root.write("card0/device/hwmon/hwmon2/power1_input", "2500000\n");
        let sensors = GpuSensors::find(&root.0).unwrap();
        assert_eq!(sensors.read(), Reading { watts: Some(2.5), busy: None });
    }

    #[test]
    fn no_sensors_means_none() {
        let root = Scratch::new("none");
        root.write("card0/device/vendor", "0x8086\n");
        root.write("card1-eDP-1/status", "connected\n");
        assert!(GpuSensors::find(&root.0).is_none());
        assert!(GpuSensors::find(&root.0.join("missing")).is_none());
    }

    #[test]
    fn sampler_window_averages_readings_inside_it() {
        let t0 = Instant::now();
        let sampler = Sampler { log: Arc::new(Mutex::new(vec![
            (t0, Reading { watts: Some(10.0), busy: Some(20.0) }),
            (t0 + Duration::from_secs(5), Reading { watts: Some(99.0), busy: None }),
            (t0 + Duration::from_secs(1), Reading { watts: Some(20.0), busy: Some(40.0) }),
        ])), stop: Arc::new(AtomicBool::new(true)), thread: None };
        let w = sampler.window(t0, t0 + Duration::from_secs(2));
        assert_eq!(w, Reading { watts: Some(15.0), busy: Some(30.0) });
        assert_eq!(sampler.window(t0 + Duration::from_secs(10), t0 + Duration::from_secs(11)), Reading::default());
    }
}
