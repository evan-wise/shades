//! shades: render a Shadertoy-style fragment shader as the wallpaper on every
//! output, using wlr-layer-shell (Hyprland, sway, ...) and OpenGL ES 3.
//!
//! Several shaders can be given; with `--cycle` they crossfade into one another
//! by drawing the incoming shader over the current one with alpha blending.
//! A palette (--palette, else Gruvbox) and a noise library (`common.glsl`) are
//! prepended to every shader. Each shader file defines `void mainImage(out vec4 fragColor, in vec2 fragCoord)`
//! and may use the uniforms `iResolution` (vec3) and `iTime` (float), and for
//! reacting to the cursor (see `pointer.rs`) `iMouse` and `iLook`
//! (vec2, pixels), `iHover` (float, 1 while the cursor is moving) and `iWake`
//! (its recent trail).
//!
//! Power management is built in (see `power.rs`): the animation pauses on
//! battery (the last frame stays on screen) and resumes on AC, or on battery
//! throttles to --low-fps or keeps running, per --battery. SIGUSR1 toggles it
//! at any time. It also pauses while hyprlock is running, and outputs that the
//! compositor reports as hidden are not drawn. It pauses as well while other
//! programs keep the GPU or its video decoder busy (`gpu.rs`). SIGUSR2 skips to the next shader.
//! `shades-menu` picks a shader or holds one over a socket (see `control.rs`).
//!
//! Surfaces are rendered at the output's logical resolution, or at the render
//! scale a shader asks for (`directives.rs`), and upscaled by the compositor,
//! which is plenty for a wallpaper and keeps GPU cost low. Clicks, drags and
//! gestures reach the shaders through `seat.rs` and `input.rs` (over bare desktop
//! only: windows keep their input). After dark the whole screen turns warmer
//! (`night.rs`). `shades --bench` times the shaders (`bench.rs`).

mod bench;
mod blackhole;
mod check;
mod control;
mod directives;
mod gfx;
mod gpu;
mod input;
mod motion;
mod night;
mod pacing;
mod pointer;
mod power;
mod seat;
mod sky;

use std::error::Error;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nix::errno::Errno;
use nix::poll::{poll, PollFd, PollFlags, PollTimeout};
use nix::sys::signal::{SigSet, Signal};
use nix::sys::signalfd::{SfdFlags, SignalFd};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{
    wl_callback::{self, WlCallback}, wl_compositor::WlCompositor, wl_output::{self, WlOutput}, wl_region::WlRegion,
    wl_registry::{self, WlRegistry}, wl_surface::WlSurface,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, ZwlrLayerSurfaceV1},
};

use control::{Control, Request};
use night::Night;
use gfx::{Gfx, Inputs, View, Window, DEFAULT_PALETTE};
use input::Input;
use pacing::Tempo;
use pointer::{Cursor, Pointer};
use power::{BatteryMode, Power};
use seat::Seat;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

struct Args {
    shaders: Vec<PathBuf>,
    fps: f64,
    low_fps: f64,
    battery: BatteryMode,
    /// Seconds between the start of one crossfade and the next; 0 disables cycling.
    cycle: f64,
    fade: f64,
    shuffle: bool,
    palette: Option<PathBuf>,
    /// Percent of the GPU, or of its video decoder, that others may use before
    /// the wallpaper pauses; 0 for no limit.
    yield_gpu: f64,
    yield_video: f64,
    /// Color temperature after dark in kelvin; 0 leaves the screen alone.
    night: f64,
    /// `--check`: say whether the one shader given is fit to show, and exit.
    check: bool,
    /// `--bench`: time each shader offscreen and exit.
    bench: bool,
    bench_size: (i32, i32),
    bench_frames: usize,
    bench_warmup: usize,
}

const USAGE: &str = "usage: shades (--shader FILE)... | --shader-dir DIR  [options]
  -s, --shader FILE     fragment shader (Shadertoy mainImage style); repeatable
  -d, --shader-dir DIR  use every *.frag in DIR
  -c, --cycle SECS      crossfade to the next shader every SECS (default 0: off)
      --fade SECS       crossfade duration (default 4)
      --shuffle         pick the next shader at random instead of in order
  -f, --fps N           frame rate while running (default 60)
      --palette FILE    colors, as written by `theme` (default Gruvbox dark)
  -b, --battery MODE    on battery: pause, throttle or run (default pause)
  -l, --low-fps N       frame rate when throttled on battery (default 20)
      --yield-gpu PCT   pause while others use this much of the GPU (default 60, 0: never)
      --yield-video PCT the same for the video decoder (default 12, 0: never)
      --night KELVIN    warmth of the screen after dark (default 4000, 0: off)
      --check           test one shader offscreen (compiles, moves, is cheap enough) and exit
      --bench           time each shader offscreen (GPU ms, % of frame budget) and exit
      --bench-size WxH  bench render size (default 1920x1080)
      --bench-frames N  measured frames per shader (default 300)
      --bench-warmup N  unmeasured frames per shader (default 30)
SIGUSR1 pauses or resumes the animation; SIGUSR2 skips to the next shader. Always pauses while hyprlock is running.";

fn parse_args() -> Result<Args> {
    let mut a = Args {
        shaders: Vec::new(),
        fps: 60.0,
        low_fps: 20.0,
        battery: BatteryMode::Pause,
        cycle: 0.0,
        fade: 4.0,
        shuffle: false,
        palette: None,
        yield_gpu: 60.0,
        yield_video: 12.0,
        night: 4000.0,
        check: false,
        bench: false,
        bench_size: (1920, 1080),
        bench_frames: 300,
        bench_warmup: 30,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut value = || it.next().ok_or(format!("{flag} needs a value"));
        let mut number = || value()?.parse::<f64>().map_err(|_| format!("bad {flag}"));
        match flag.as_str() {
            "-s" | "--shader" => a.shaders.push(value()?.into()),
            "-d" | "--shader-dir" => {
                let dir = value()?;
                let mut found: Vec<PathBuf> = std::fs::read_dir(&dir)
                    .map_err(|e| format!("cannot read {dir}: {e}"))?
                    .filter_map(|e| Some(e.ok()?.path()))
                    .filter(|p| p.extension().is_some_and(|x| x == "frag"))
                    .collect();
                found.sort();
                a.shaders.extend(found);
            }
            "-c" | "--cycle" => a.cycle = number()?,
            "--fade" => a.fade = number()?,
            "--shuffle" => a.shuffle = true,
            "--palette" => a.palette = Some(value()?.into()),
            "-f" | "--fps" => a.fps = number()?,
            "-l" | "--low-fps" => a.low_fps = number()?,
            "--yield-gpu" => a.yield_gpu = number()?,
            "--yield-video" => a.yield_video = number()?,
            "--night" => a.night = number()?,
            "--check" => a.check = true,
            "--bench" => a.bench = true,
            "--bench-size" => a.bench_size = bench::parse_size(&value()?).ok_or(format!("bad {flag}"))?,
            "--bench-frames" => a.bench_frames = number()? as usize,
            "--bench-warmup" => a.bench_warmup = number()? as usize,
            "-b" | "--battery" => {
                a.battery = match value()?.as_str() {
                    "run" => BatteryMode::Run,
                    "throttle" => BatteryMode::Throttle,
                    "pause" => BatteryMode::Pause,
                    other => return Err(format!("unknown battery mode {other}").into()),
                }
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other}").into()),
        }
    }
    if a.shaders.is_empty() {
        return Err("no shaders given".into());
    }
    if a.bench && a.bench_frames == 0 {
        return Err("--bench-frames must be at least 1".into());
    }
    if [a.fps, a.low_fps].iter().any(|fps| !(0.1..=1000.0).contains(fps)) {
        return Err("frame rates must be between 0.1 and 1000".into());
    }
    if [a.yield_gpu, a.yield_video].iter().any(|p| !(0.0..=100.0).contains(p)) {
        return Err("--yield-gpu and --yield-video must be between 0 and 100".into());
    }
    if a.night != 0.0 && !(2000.0..=6500.0).contains(&a.night) {
        return Err("--night must be 0, or between 2000 and 6500".into());
    }
    if !(a.fade > 0.0 && a.fade.is_finite() && a.cycle >= 0.0) {
        return Err("--fade must be positive and --cycle not negative".into());
    }
    Ok(a)
}

/// Which shaders to draw this frame, and how far each one has progressed.
struct Scene {
    current: (usize, f32),
    /// (shader, its time, blend alpha) while crossfading into the next shader.
    incoming: Option<(usize, f32, f32)>,
}

/// Shader clocks restart from 0 after this many seconds. A float has too few
/// digits for a clock that runs for days, so a shader that stays on screen
/// that long jumps back once in about 28 hours; a shader periodic at that
/// scale (none are) would not notice.
const CLOCK_WRAP: f64 = 100_000.0;

fn shader_clock(secs: f64) -> f32 {
    (secs % CLOCK_WRAP) as f32
}

/// Seconds in which a running fade finishes when another switch is asked for.
const RUSH: f64 = 0.4;

/// Decides when to crossfade between shaders. Driven by shader time, so
/// pausing or throttling never skips ahead.
struct Cycle {
    count: usize,
    /// Seconds between fades asked for; 0 never moves on by itself.
    every: f64,
    /// Infinite when there is nothing to cycle through.
    interval: f64,
    fade: f64,
    /// Random state when shuffling, None to go in order.
    rng: Option<u64>,
    current: usize,
    current_start: f64,
    next: usize,
    /// When the fade into the next shader starts (or started), and how long it
    /// takes. A hurried fade moves both, so that its progress doesn't jump.
    fade_start: f64,
    span: f64,
    /// When the next shader's clock starts.
    born: f64,
    /// Asked for during a fade: faded to as soon as that one ends.
    pending: Option<usize>,
    /// Stay on the current shader instead of moving on by itself.
    held: bool,
}

impl Cycle {
    /// Shuffles if given a (nonzero) random seed.
    fn new(count: usize, cycle: f64, fade: f64, seed: Option<u64>) -> Self {
        let interval = Self::interval(count, cycle, fade);
        let mut c = Cycle {
            count,
            every: cycle,
            interval,
            fade,
            rng: seed,
            current: 0,
            current_start: 0.0,
            next: 0,
            fade_start: interval,
            span: fade,
            born: interval,
            pending: None,
            held: false,
        };
        if let Some(seed) = seed {
            c.current = (seed >> 11) as usize % count;
        }
        c.next = c.pick(c.current);
        c
    }

    fn interval(count: usize, every: f64, fade: f64) -> f64 {
        // Each shader must be fully visible for at least as long as it fades.
        if every > 0.0 && count > 1 { every.max(fade * 2.0) } else { f64::INFINITY }
    }

    /// Takes in a shader added at the end. Cycling starts with the second one.
    fn grow(&mut self, count: usize, t: f64) {
        self.count = count;
        let interval = Self::interval(count, self.every, self.fade);
        if interval != self.interval {
            self.interval = interval;
            self.next = self.pick(self.current);
            self.hold(self.held, t);
        }
    }

    /// The shader to show after `from`; never the same one again unless it is
    /// the only one.
    fn pick(&mut self, from: usize) -> usize {
        let step = match &mut self.rng {
            Some(rng) if self.count > 1 => {
                // xorshift64
                *rng ^= *rng << 13;
                *rng ^= *rng >> 7;
                *rng ^= *rng << 17;
                1 + (*rng >> 11) as usize % (self.count - 1)
            }
            _ => 1,
        };
        (from + step) % self.count
    }

    /// Starts a fade into `next` at `t`.
    fn begin(&mut self, t: f64) {
        (self.fade_start, self.born, self.span) = (t, t, self.fade);
    }

    /// Makes the next shader current. Its clock started with its fade.
    fn advance(&mut self) {
        self.current = self.next;
        self.current_start = self.born;
        match self.pending.take().filter(|&p| p != self.current) {
            Some(pending) => {
                self.next = pending;
                self.begin(self.fade_start + self.span);
            }
            None => {
                let due = if self.held { f64::INFINITY } else { self.born + self.interval };
                self.begin(due);
                self.next = self.pick(self.current);
            }
        }
    }

    /// Finishes a running fade within RUSH seconds.
    fn hurry(&mut self, t: f64) {
        let done = (t - self.fade_start) / self.span;
        if (1.0 - done) * self.span > RUSH {
            self.span = RUSH / (1.0 - done);
            self.fade_start = t - done * self.span;
        }
    }

    /// Leaves the current shader early: with a crossfade, or at once if
    /// nothing is animating. Skipping during a fade hurries it and then fades on.
    fn skip(&mut self, t: f64, animate: bool) {
        if self.count < 2 {
            return;
        }
        let fading = t >= self.fade_start;
        if !animate {
            self.pending = None;
            if !fading {
                self.begin(t);
            }
            self.advance();
        } else if fading {
            self.hurry(t);
            let from = self.pending.unwrap_or(self.next);
            self.pending = Some(self.pick(from));
        } else {
            self.begin(t);
        }
    }

    /// The shader being shown, or faded to.
    fn showing(&self, t: f64) -> usize {
        if t >= self.fade_start { self.pending.unwrap_or(self.next) } else { self.current }
    }

    /// Holding lets a running fade finish; releasing starts a full interval.
    fn hold(&mut self, held: bool, t: f64) {
        self.held = held;
        if t < self.fade_start {
            let due = if held { f64::INFINITY } else { t + self.interval };
            self.begin(due);
        }
    }

    /// Switches to a particular shader, with a crossfade if animating.
    fn select(&mut self, index: usize, t: f64, animate: bool) {
        if t >= self.fade_start {
            if animate {
                if index == self.next {
                    self.pending = None;
                } else if Some(index) != self.pending {
                    self.hurry(t);
                    self.pending = Some(index);
                }
                return;
            }
            self.pending = None;
            self.advance(); // complete the running fade first
        }
        if index == self.current {
            return;
        }
        self.next = index;
        self.begin(t);
        if !animate {
            self.advance();
        }
    }

    fn scene(&mut self, t: f64) -> Scene {
        while t >= self.fade_start + self.span {
            self.advance();
        }
        let fading = t - self.fade_start;
        Scene {
            current: (self.current, shader_clock(t - self.current_start)),
            incoming: (t >= self.fade_start).then(|| {
                let x = fading / self.span;
                (self.next, shader_clock(t - self.born), (x * x * (3.0 - 2.0 * x)) as f32)
            }),
        }
    }
}

// ---------------------------------------------------------------------------
// Wayland
// ---------------------------------------------------------------------------

struct Output {
    /// wl_registry global name; identifies the output across hotplug events.
    name: u32,
    wl_output: WlOutput,
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    /// Stretches the window's buffer over the output (with wp_viewporter).
    viewport: Option<WpViewport>,
    /// Logical size, from the compositor's configure; (0, 0) until then.
    size: (i32, i32),
    /// Created on the first configure event.
    window: Option<Window>,
    /// The compositor has yet to ask for another frame. It doesn't ask while
    /// the output is off or covered, so nothing is rendered in vain.
    awaiting_frame: bool,
    /// Earliest time to draw.
    next_draw: Instant,
    /// How long to let pass after the next frame callback.
    wait: Duration,
    /// The display's refresh rate in Hz.
    refresh: f64,
    /// Top left corner in the compositor's global coordinates.
    position: (i32, i32),
    pointer: Pointer,
    input: Input,
}

impl Output {
    fn ready(&self) -> bool {
        self.window.is_some() && !self.awaiting_frame
    }

    fn draw(&mut self, gfx: &mut Gfx, scene: &Scene, qh: &QueueHandle<App>, scaling: bool, now: Instant) -> Result<()> {
        let Some(window) = &mut self.window else { return Ok(()) };
        if !self.awaiting_frame {
            self.surface.frame(qh, self.name); // committed by the buffer swap
            self.awaiting_frame = true;
        }
        let limit = [self.size.0 as f32 / 2.0, self.size.1 as f32 / 2.0];
        self.input.frame(now, limit);
        let inputs = Inputs {
            pointer: self.pointer.uniforms(self.size, now),
            events: self.input.uniforms(now),
            sky: sky::now(),
        };
        if !gfx.draw(window, View { key: self.name, logical: self.size, scaling }, scene, &inputs)? {
            // No buffer swap, so commit the frame request or it is never answered.
            self.surface.commit();
        }
        Ok(())
    }

    fn track(&mut self, cursor: Option<(f32, f32)>, now: Instant) {
        if self.window.is_none() {
            return;
        }
        let (x, y) = self.position;
        let local = cursor.map(|c| (c.0 - x as f32, c.1 - y as f32));
        self.pointer.update(local, self.size, now);
    }
}

struct App {
    compositor: WlCompositor,
    layer_shell: ZwlrLayerShellV1,
    /// Lets shaders render below full size; without it they always render at full size.
    viewporter: Option<WpViewporter>,
    seat: Seat,
    outputs: Vec<Output>,
    gfx: Gfx,
    shader_time: f64,
    last_draw: Instant,
    tempo: Tempo,
    /// When to compile the next shader that hasn't been; None once all have.
    warm_at: Option<Instant>,
    cycle: Cycle,
    cursor: Cursor,
    /// Last cursor query, and when it was made.
    cursor_asked: Option<(Instant, Option<(f32, f32)>)>,
    night: Night,
    /// Shader names (file stems), in cycle order.
    names: Vec<String>,
    /// Where a held shader's name is kept across restarts.
    held_file: Option<PathBuf>,
    /// Set by event handlers, which cannot return errors.
    error: Option<Box<dyn Error>>,
}

impl App {
    fn scaling(&self) -> bool {
        self.viewporter.is_some()
    }

    fn add_output(&mut self, registry: &WlRegistry, name: u32, version: u32, qh: &QueueHandle<App>) {
        let wl_output: WlOutput = registry.bind(name, version.min(3), qh, name);
        self.night.add(name, &wl_output, qh);
        let surface = self.compositor.create_surface(qh, ());
        let layer = self.layer_shell.get_layer_surface(
            &surface,
            Some(&wl_output),
            Layer::Background,
            "shades".into(),
            qh,
            name,
        );
        layer.set_size(0, 0);
        layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
        layer.set_exclusive_zone(-1);
        // The whole surface takes input, so that bare desktop clicks and touches
        // reach it (windows above it keep theirs).
        surface.set_input_region(None);
        let viewport = self.viewporter.as_ref().map(|v| v.get_viewport(&surface, qh, ()));
        surface.commit();
        let now = Instant::now();
        self.outputs.push(Output {
            name,
            wl_output,
            surface,
            layer,
            viewport,
            size: (0, 0),
            window: None,
            awaiting_frame: false,
            next_draw: now,
            wait: Duration::ZERO,
            refresh: 60.0,
            position: (0, 0),
            pointer: Pointer::new(now),
            input: Input::new(now),
        });
    }

    fn remove_output(&mut self, name: u32) {
        let Some(i) = self.outputs.iter().position(|o| o.name == name) else { return };
        let out = self.outputs.remove(i);
        self.night.remove(name);
        self.gfx.forget_output(name);
        if let Some(window) = out.window {
            self.gfx.destroy_window(window);
        }
        if let Some(viewport) = out.viewport {
            viewport.destroy();
        }
        out.layer.destroy();
        out.surface.destroy();
        if out.wl_output.version() >= 3 {
            out.wl_output.release();
        }
    }

    fn configure(&mut self, name: u32, w: i32, h: i32, qh: &QueueHandle<App>) -> Result<()> {
        let scene = self.cycle.scene(self.shader_time);
        let scaling = self.scaling();
        let Some(out) = self.outputs.iter_mut().find(|o| o.name == name) else { return Ok(()) };
        out.size = (w, h);
        // Nothing shows through a wallpaper: tell the compositor, which can
        // then skip what is beneath and blending.
        let opaque = self.compositor.create_region(qh, ());
        opaque.add(0, 0, w, h);
        out.surface.set_opaque_region(Some(&opaque));
        opaque.destroy();
        if let Some(viewport) = &out.viewport {
            viewport.set_destination(w, h);
        }
        if out.window.is_none() {
            out.window = Some(self.gfx.create_window(&out.surface, w, h)?);
        }
        // Always render once (even while paused) so the surface is mapped and
        // shows a frame.
        out.draw(&mut self.gfx, &scene, qh, scaling, Instant::now())
    }

    /// Skips to the next shader. If the animation is stopped, this draws the
    /// one frame that shows it.
    fn skip(&mut self, animate: bool, qh: &QueueHandle<App>) -> Result<()> {
        self.cycle.skip(self.shader_time, animate);
        self.remember_held();
        self.redraw_if_stopped(animate, qh)
    }

    fn redraw_if_stopped(&mut self, animate: bool, qh: &QueueHandle<App>) -> Result<()> {
        if !animate {
            let scene = self.cycle.scene(self.shader_time);
            let (scaling, now) = (self.scaling(), Instant::now());
            for out in &mut self.outputs {
                out.draw(&mut self.gfx, &scene, qh, scaling, now)?;
            }
        }
        Ok(())
    }

    /// Carries out a request from the control socket and returns the reply.
    fn request(
        &mut self,
        request: Option<Request>,
        animate: bool,
        power: &mut Power,
        qh: &QueueHandle<App>,
    ) -> Result<String> {
        let t = self.shader_time;
        match request {
            None => return Ok("error unknown request\n".into()),
            Some(Request::Status) => {}
            Some(Request::Show(name)) => {
                let Some(index) = self.names.iter().position(|n| n == name) else {
                    return Ok("error no such shader\n".into());
                };
                self.cycle.select(index, t, animate);
                self.remember_held();
                self.redraw_if_stopped(animate, qh)?;
            }
            Some(Request::Load(path)) => {
                let index = match self.gfx.load(path) {
                    Ok(index) => index,
                    Err(e) => return Ok(format!("error {e}\n")),
                };
                self.names = self.gfx.names().to_vec();
                self.cycle.grow(self.names.len(), t);
                if self.cycle.showing(t) == index {
                    self.redraw_if_stopped(animate, qh)?;
                }
            }
            Some(Request::Pause(switch)) => power.set_paused(switch.apply(power.paused())),
            Some(Request::Rest(time)) => power.set_rest(time, Instant::now()),
            Some(Request::Hold(switch)) => {
                self.cycle.hold(switch.apply(self.cycle.held), t);
                self.remember_held();
            }
            Some(Request::Night(_) | Request::Red(_)) if !self.night.available() => {
                return Ok("error the screen's colors can't be changed here\n".into());
            }
            Some(Request::Night(switch)) => {
                self.night.off = !switch.apply(!self.night.off);
                self.night.wake();
            }
            Some(Request::Red(switch)) => {
                self.night.red = switch.apply(self.night.red);
                self.night.wake();
            }
        }
        let (lat, lon) = sky::place();
        let mut reply = format!(
            "held {}\ncolors {}\nnight {}\nred {}\npaused {}\nplace {:.2} {:.2}\ncycle {}\ncurrent {}\n",
            u8::from(self.cycle.held),
            u8::from(self.night.available()),
            u8::from(!self.night.off),
            u8::from(self.night.red),
            u8::from(power.paused()),
            lat,
            lon,
            if self.cycle.interval.is_finite() { self.cycle.interval } else { 0.0 },
            self.names[self.cycle.showing(t)],
        );
        for name in &self.names {
            reply += &format!("shader {name}\n");
        }
        Ok(reply)
    }

    fn remember_held(&self) {
        let Some(path) = &self.held_file else { return };
        let result = if self.cycle.held {
            let name = &self.names[self.cycle.showing(self.shader_time)];
            path.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(path, name))
        } else {
            match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        };
        if let Err(e) = result {
            eprintln!("shades: cannot save {}: {e}", path.display());
        }
    }

    /// Draws every output that is ready for its next frame, at `fps` at most
    /// (less if the shader on screen asks for less). While not `running`, time
    /// slows to a stop.
    fn draw_due(&mut self, fps: f64, running: bool, qh: &QueueHandle<App>) -> Result<()> {
        let now = Instant::now();
        let due: Vec<usize> = (0..self.outputs.len())
            .filter(|&i| self.outputs[i].ready() && self.outputs[i].next_draw <= now)
            .collect();
        let Some(&first) = due.first() else { return Ok(()) };
        let scene = self.cycle.scene(self.shader_time);
        let mut fps = fps.min(self.gfx.fps_cap(&scene));
        let now_busy = |out: &Output| !out.pointer.quiet() && self.gfx.responds_to_pointer(&scene) || out.input.uniforms(now).busy();
        if !due.iter().any(|&i| now_busy(&self.outputs[i])) {
            fps = fps.min(self.gfx.idle_cap(&scene));
        }
        let period = 1.0 / fps;
        // Time advances only while we are rendering: a pause or a long stall
        // must not make the animation jump.
        let dt = if self.tempo.stopped() {
            period
        } else {
            now.duration_since(self.last_draw).as_secs_f64().min(period.max(0.1))
        };
        let dt = pacing::snap_step(dt, self.outputs[first].refresh);
        self.last_draw = now;
        self.shader_time += dt * self.tempo.advance(running, dt);
        let scene = self.cycle.scene(self.shader_time);
        // A cursor that something responds to is asked for every frame; otherwise
        // every QUIET_EVERY is enough to notice it moving.
        let moving = due.iter().any(|&i| !self.outputs[i].pointer.quiet());
        let every = if moving && self.gfx.responds_to_pointer(&scene) {
            Duration::ZERO
        } else {
            pointer::QUIET_EVERY
        };
        let cursor = match self.cursor_asked {
            Some((at, pos)) if now.duration_since(at) < every => pos,
            _ => {
                let pos = self.cursor.position();
                self.cursor_asked = Some((now, pos));
                pos
            }
        };
        let scaling = self.scaling();
        for i in due {
            let out = &mut self.outputs[i];
            out.track(cursor, now);
            out.draw(&mut self.gfx, &scene, qh, scaling, now)?;
            out.wait = pacing::wait_after_callback(fps, out.refresh);
            // Until the callback says when. The floor only stops a compositor
            // that calls back at once from spinning the GPU.
            out.next_draw = now + Duration::from_secs_f64(0.5 / fps);
        }
        Ok(())
    }

    /// Compiles one more shader ahead of its turn, so that no fade stutters.
    fn warm(&mut self) {
        let now = Instant::now();
        if self.warm_at.is_some_and(|at| at <= now) {
            self.warm_at = self.gfx.warm().then(|| now + Duration::from_millis(100));
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for App {
    fn event(
        app: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global { name, interface, version } if interface == "wl_output" => {
                app.add_output(registry, name, version, qh);
            }
            wl_registry::Event::GlobalRemove { name } => app.remove_output(name),
            _ => {}
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, u32> for App {
    fn event(
        app: &mut Self,
        layer: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        name: &u32,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                layer.ack_configure(serial);
                if width > 0 && height > 0 {
                    if let Err(e) = app.configure(*name, width as i32, height as i32, qh) {
                        if gfx::is_fatal(e.as_ref()) {
                            app.error = Some(e);
                        } else {
                            app.gfx.report(e.as_ref());
                        }
                    }
                }
            }
            zwlr_layer_surface_v1::Event::Closed => app.remove_output(*name),
            _ => {}
        }
    }
}

impl Dispatch<WlCallback, u32> for App {
    fn event(
        app: &mut Self,
        _: &WlCallback,
        _: wl_callback::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let Some(out) = app.outputs.iter_mut().find(|o| o.name == *name) {
            out.awaiting_frame = false;
            out.next_draw = out.next_draw.max(Instant::now() + out.wait);
        }
    }
}

impl Dispatch<WlOutput, u32> for App {
    fn event(
        app: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(out) = app.outputs.iter_mut().find(|o| o.name == *name) else { return };
        match event {
            wl_output::Event::Geometry { x, y, .. } => out.position = (x, y),
            // Refresh is in mHz, and 0 if unknown.
            wl_output::Event::Mode { flags: WEnum::Value(flags), refresh, .. }
                if flags.contains(wl_output::Mode::Current) && refresh > 0 =>
            {
                out.refresh = f64::from(refresh) / 1000.0;
            }
            _ => {}
        }
    }
}

// Objects whose events we don't care about.
macro_rules! ignore_events {
    ($($ty:ty),*) => {$(
        impl Dispatch<$ty, ()> for App {
            fn event(_: &mut Self, _: &$ty, _: <$ty as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}
ignore_events!(WlCompositor, WlRegion, WlSurface, ZwlrLayerShellV1, WpViewporter, WpViewport);

// ---------------------------------------------------------------------------
// Main loop
// ---------------------------------------------------------------------------

fn run(args: &Args) -> Result<()> {
    // Handle signals through a signalfd so they wake poll() without races.
    let mask: SigSet =
        [Signal::SIGUSR1, Signal::SIGUSR2, Signal::SIGTERM, Signal::SIGINT, Signal::SIGHUP]
            .into_iter()
            .collect();
    mask.thread_block()?;
    let signals = SignalFd::with_flags(&mask, SfdFlags::SFD_CLOEXEC | SfdFlags::SFD_NONBLOCK)?;

    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<App>(&conn)?;
    let qh = queue.handle();

    // A missing palette file (theme not built yet) must not stop the wallpaper.
    let palette = args.palette.as_ref().and_then(|path| {
        std::fs::read_to_string(path)
            .map_err(|e| eprintln!("shades: cannot read {}: {e}", path.display()))
            .ok()
    });
    let gfx = Gfx::new(&conn, &args.shaders, palette.as_deref().unwrap_or(DEFAULT_PALETTE))?;
    let names: Vec<String> = gfx.names().to_vec();
    let compositor: WlCompositor = globals.bind(&qh, 4..=6, ())?;
    let layer_shell: ZwlrLayerShellV1 =
        globals.bind(&qh, 1..=4, ()).map_err(|_| "compositor lacks wlr-layer-shell")?;
    let viewporter = globals.bind::<WpViewporter, _, _>(&qh, 1..=1, ()).ok();
    let seat = Seat::bind(&globals, &qh);
    let night = Night::bind(&globals, &qh, args.night);
    let seed = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64 | 1);
    let mut app = App {
        compositor,
        layer_shell,
        viewporter,
        seat,
        outputs: Vec::new(),
        gfx,
        shader_time: 0.0,
        last_draw: Instant::now(),
        tempo: Tempo::default(),
        warm_at: Some(Instant::now() + Duration::from_secs(1)),
        cycle: Cycle::new(names.len(), args.cycle, args.fade, args.shuffle.then_some(seed)),
        cursor: Cursor::open(),
        cursor_asked: None,
        night,
        names,
        held_file: std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state")))
            .map(|dir| dir.join("shades/held")),
        error: None,
    };
    let held = app.held_file.as_ref().and_then(|p| std::fs::read_to_string(p).ok());
    if let Some(index) = held.and_then(|h| app.names.iter().position(|n| *n == h.trim())) {
        app.cycle.select(index, 0.0, false);
        app.cycle.hold(true, 0.0);
    }
    let control = Control::open();

    let initial: Vec<(u32, u32)> = globals.contents().with_list(|list| {
        list.iter().filter(|g| g.interface == "wl_output").map(|g| (g.name, g.version)).collect()
    });
    for (name, version) in initial {
        app.add_output(globals.registry(), name, version, &qh);
    }

    // Safety net in case a uevent is missed, and the only way to notice hyprlock.
    const RECHECK: Duration = Duration::from_secs(5);
    let watcher = power::Watcher::open();
    let mut power = Power::new(args.battery, power::on_ac());
    // Scanning for hyprlock is pointless while paused anyway.
    let animating = |power: &Power| !power.paused() && !power.resting(Instant::now()) && !power::screen_locked();
    let mut awake = animating(&power);
    let mut next_check = Instant::now() + RECHECK;
    // Others' GPU load matters only while the wallpaper would otherwise run.
    let mut meter = gpu::Meter::open();
    let mut yielder = gpu::Yield::new(args.yield_gpu, args.yield_video);
    let mut yielding = false;
    let mut next_load = Instant::now() + gpu::EVERY;

    loop {
        queue.dispatch_pending(&mut app)?;
        if let Some(e) = app.error.take() {
            return Err(e);
        }
        if awake && yielder.enabled() && Instant::now() >= next_load {
            let now = Instant::now();
            next_load = now + gpu::EVERY;
            yielding = meter.read(now).is_some_and(|load| yielder.update(load));
        }
        let animate = awake && !yielding;
        app.night.step(f64::from(sky::now().sun[1]), Instant::now());
        // A pause takes a moment: frames go on until time has come to a stop. What
        // covers the wallpaper needs the GPU at once.
        let drawing = animate || (!app.tempo.stopped() && !power.resting(Instant::now()));
        if drawing {
            let fps = if power.throttled() { args.low_fps } else { args.fps };
            app.draw_due(fps, animate, &qh)?;
            app.warm();
        }
        queue.flush()?;
        let Some(guard) = queue.prepare_read() else { continue };

        // Wake for the next frame or the next periodic check.
        let next_draw = app.outputs.iter().filter(|o| drawing && o.ready()).map(|o| o.next_draw).min();
        let load_due = (awake && yielder.enabled()).then_some(next_load);
        let wake = [next_draw, load_due, app.night.due()].into_iter().flatten().fold(next_check, Instant::min);
        let ms = wake.saturating_duration_since(Instant::now()).as_secs_f64() * 1000.0;
        let mut fds = vec![
            PollFd::new(guard.connection_fd(), PollFlags::POLLIN),
            PollFd::new(signals.as_fd(), PollFlags::POLLIN),
        ];
        fds.extend(watcher.fd().map(|fd| PollFd::new(fd, PollFlags::POLLIN)));
        // After the others, whose positions are used below.
        fds.extend(control.fd().map(|fd| PollFd::new(fd, PollFlags::POLLIN)));
        match poll(&mut fds, PollTimeout::try_from(ms.ceil() as i32)?) {
            Ok(_) | Err(Errno::EINTR) => {}
            Err(e) => return Err(e.into()),
        }
        let ready = |i: usize| fds.get(i).and_then(|f| f.any()).unwrap_or(false);
        let (wl_ready, signalled) = (ready(0), ready(1));
        let power_ready = watcher.fd().is_some() && ready(2);
        if wl_ready {
            guard.read()?;
        } else {
            drop(guard);
        }

        let mut recheck = Instant::now() >= next_check;
        recheck |= power_ready && watcher.drain();
        if recheck {
            next_check = Instant::now() + RECHECK;
            power.set_ac(power::on_ac());
            awake = animating(&power);
        }
        if signalled {
            while let Some(info) = signals.read_signal()? {
                match Signal::try_from(info.ssi_signo as i32)? {
                    Signal::SIGUSR1 => {
                        power.toggle();
                        awake = animating(&power);
                    }
                    Signal::SIGUSR2 => tolerate(app.skip(animate, &qh), &mut app.gfx)?,
                    _ => return Ok(()),
                }
            }
        }
        while let Some(client) = control.accept() {
            let mut result = Ok(());
            control::serve(client, |request| {
                app.request(request, animate, &mut power, &qh).unwrap_or_else(|e| {
                    let reply = format!("error {e}\n");
                    result = Err(e);
                    reply
                })
            });
            tolerate(result, &mut app.gfx)?;
            awake = animating(&power);
        }
    }
}

/// Passes on a fatal error. Any other error has already cost its frame, and
/// is printed here instead of ending the wallpaper.
fn tolerate(result: Result<()>, gfx: &mut Gfx) -> Result<()> {
    match result {
        Err(e) if !gfx::is_fatal(e.as_ref()) => {
            gfx.report(e.as_ref());
            Ok(())
        }
        other => other,
    }
}

fn main() {
    let args = parse_args().unwrap_or_else(|e| {
        eprintln!("shades: {e}\n{USAGE}");
        std::process::exit(2);
    });
    let result = if args.check { check::run(&args) } else if args.bench { bench::run(&args) } else { run(&args) };
    if let Err(e) = result {
        eprintln!("shades: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use khronos_egl as egl;

    #[test]
    fn shader_clock_wraps_before_f32_loses_precision() {
        assert_eq!(shader_clock(12.5), 12.5);
        let day = 86_400.0 * 3.0 + 0.25;
        assert!((shader_clock(day) - 59_200.25).abs() < 1e-2);
        assert!(shader_clock(CLOCK_WRAP * 7.0 + 1.5) < CLOCK_WRAP as f32);
    }

    #[test]
    fn only_context_loss_is_fatal() {
        let fatal: Box<dyn Error> = Box::new(egl::Error::ContextLost);
        assert!(gfx::is_fatal(fatal.as_ref()));
        let other: Box<dyn Error> = Box::new(egl::Error::BadSurface);
        assert!(!gfx::is_fatal(other.as_ref()));
        let text: Box<dyn Error> = "render target incomplete".into();
        assert!(!gfx::is_fatal(text.as_ref()));
    }

    #[test]
    fn single_shader_never_fades() {
        let mut c = Cycle::new(1, 10.0, 2.0, None);
        let s = c.scene(1000.0);
        assert_eq!(s.current.0, 0);
        assert!(s.incoming.is_none());
    }

    #[test]
    fn crossfades_then_advances_in_order() {
        let mut c = Cycle::new(3, 10.0, 2.0, None);
        assert!(c.scene(9.9).incoming.is_none());
        let mid = c.scene(11.0);
        assert_eq!(mid.current.0, 0);
        let (idx, time, alpha) = mid.incoming.unwrap();
        assert_eq!(idx, 1);
        assert!((time - 1.0).abs() < 1e-6 && (alpha - 0.5).abs() < 1e-6);
        // The fade ends at t=12; shader 1's clock started with its fade (t=10).
        let after = c.scene(12.5);
        assert_eq!(after.current.0, 1);
        assert!((after.current.1 - 2.5).abs() < 1e-6);
        assert!(after.incoming.is_none());
        assert_eq!(c.scene(25.0).current.0, 2);
    }

    #[test]
    fn shuffle_never_repeats_immediately() {
        let mut c = Cycle::new(4, 4.0, 1.0, Some(12345));
        let mut last = c.scene(0.0).current.0;
        for i in 1..200 {
            let cur = c.scene(i as f64 * 4.0 + 1.5).current.0;
            assert_ne!(cur, last);
            last = cur;
        }
    }

    #[test]
    fn skip_fades_now_and_restarts_the_interval() {
        let mut c = Cycle::new(3, 10.0, 2.0, None);
        c.skip(4.0, true);
        assert_eq!(c.scene(5.0).incoming.unwrap().0, 1);
        // Again during the fade: shader 1 is shown at once, 2 fades in.
        c.skip(5.0, true);
        let s = c.scene(5.5);
        assert_eq!((s.current.0, s.incoming.unwrap().0), (1, 2));
        assert_eq!(c.scene(14.9).current.0, 2);
        assert!(c.scene(14.9).incoming.is_none());
        assert!(c.scene(15.5).incoming.is_some());
    }

    #[test]
    fn skipping_during_a_fade_hurries_it_without_a_jump() {
        let mut c = Cycle::new(3, 10.0, 4.0, None);
        c.skip(4.0, true);
        let before = c.scene(5.0).incoming.unwrap();
        c.skip(5.0, true);
        let after = c.scene(5.0).incoming.unwrap();
        assert_eq!((before.0, before.1), (after.0, after.1));
        assert!((before.2 - after.2).abs() < 1e-6, "{before:?} {after:?}");
        assert_eq!(c.showing(5.0), 2);
        let next = c.scene(5.0 + RUSH + 0.01);
        assert_eq!((next.current.0, next.incoming.unwrap().0), (1, 2));
        assert!(next.incoming.unwrap().2 < 0.01);
    }

    #[test]
    fn skip_while_stopped_switches_at_once() {
        let mut c = Cycle::new(3, 0.0, 2.0, None);
        c.skip(4.0, false);
        let s = c.scene(4.0);
        assert_eq!(s.current, (1, 0.0));
        assert!(s.incoming.is_none());
        c.skip(4.0, true); // works without --cycle, and then stays put
        assert_eq!(c.scene(500.0).current.0, 2);
        assert!(c.scene(500.0).incoming.is_none());
    }

    #[test]
    fn skip_with_one_shader_does_nothing() {
        let mut c = Cycle::new(1, 10.0, 2.0, None);
        c.skip(4.0, true);
        c.skip(4.0, false);
        assert!(c.scene(5.0).incoming.is_none());
    }

    #[test]
    fn holding_stops_the_cycle_until_released() {
        let mut c = Cycle::new(3, 10.0, 2.0, None);
        c.hold(true, 5.0);
        assert_eq!(c.scene(500.0).current.0, 0);
        c.hold(false, 500.0);
        assert!(c.scene(509.0).incoming.is_none());
        assert_eq!(c.scene(513.0).current.0, 1);
    }

    #[test]
    fn holding_during_a_fade_keeps_the_incoming_shader() {
        let mut c = Cycle::new(3, 10.0, 2.0, None);
        c.hold(true, 11.0);
        assert!(c.scene(11.0).incoming.is_some());
        assert_eq!(c.scene(500.0).current.0, 1);
    }

    #[test]
    fn select_fades_to_the_chosen_shader() {
        let mut c = Cycle::new(4, 10.0, 2.0, None);
        c.select(2, 3.0, true);
        assert_eq!((c.showing(3.0), c.scene(4.0).incoming.unwrap().0), (2, 2));
        c.select(3, 4.0, true); // during that fade
        let s = c.scene(4.5);
        assert_eq!((s.current.0, s.incoming.unwrap().0), (2, 3));
        c.select(0, 20.0, false);
        let s = c.scene(20.0);
        assert_eq!((s.current.0, s.incoming), (0, None));
        c.hold(true, 20.0);
        c.select(1, 20.0, true);
        assert_eq!(c.scene(900.0).current.0, 1);
    }

    #[test]
    fn a_second_shader_starts_the_cycle() {
        let mut c = Cycle::new(1, 10.0, 2.0, None);
        c.grow(2, 100.0);
        assert!(c.scene(109.0).incoming.is_none());
        assert_eq!(c.scene(111.0).incoming.unwrap().0, 1);
        // Another one leaves the running interval alone.
        c.grow(3, 113.0);
        assert!(c.scene(119.0).incoming.is_none());
        assert_eq!(c.scene(121.0).incoming.unwrap().0, 2);
    }

    #[test]
    fn disabled_cycle_stays_put() {
        let mut c = Cycle::new(3, 0.0, 2.0, None);
        let s = c.scene(500.0);
        assert_eq!(s.current.0, 0);
        assert!(s.incoming.is_none());
    }
}
